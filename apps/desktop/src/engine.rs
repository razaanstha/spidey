use rune::Waker;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, SyncSender, sync_channel},
    },
    thread::JoinHandle,
};

const VERSION: &str = "spider.desktop.v13";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reply {
    pub request_id: Option<String>,
    pub event: String,
    pub payload: Value,
}

pub struct Engine {
    requests: SyncSender<Value>,
    pub replies: Receiver<Reply>,
    process: Arc<Mutex<EngineProcess>>,
    worker: JoinHandle<()>,
}

#[derive(Default)]
struct EngineProcess {
    child: Option<Child>,
    cancelled: bool,
}

pub fn executable() -> PathBuf {
    std::env::var_os("SPIDER_NATIVE_ENGINE")
        .map(PathBuf::from)
        .or_else(|| {
            Some(
                std::env::current_exe()
                    .ok()?
                    .parent()?
                    .join("spider-native"),
            )
        })
        .unwrap_or_else(|| PathBuf::from("spider-native"))
}

pub fn data_directory() -> PathBuf {
    std::env::var_os("SPIDER_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                .join("Library/Application Support/Spider")
        })
}

impl Engine {
    pub fn launch(wake: Waker, database: PathBuf) -> Self {
        let (requests, commands) = sync_channel::<Value>(32);
        let (events, replies) = sync_channel(32);
        let process = Arc::new(Mutex::new(EngineProcess::default()));
        let running = Arc::clone(&process);
        let worker = std::thread::spawn(move || {
            let run = || -> Result<String, Box<dyn std::error::Error>> {
                let (mut input, output) = {
                    let mut running = running.lock().unwrap();
                    if running.cancelled {
                        return Ok(String::new());
                    }
                    let mut child = Command::new(executable())
                        .arg("--database")
                        .arg(database)
                        .stdin(Stdio::piped())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::inherit())
                        .spawn()?;
                    let input = child.stdin.take().expect("piped stdin");
                    let output = child.stdout.take().expect("piped stdout");
                    running.child = Some(child);
                    (input, output)
                };
                std::thread::spawn(move || {
                    for request in commands {
                        if writeln!(input, "{request}").is_err() {
                            break;
                        }
                    }
                });
                for line in BufReader::new(output).lines() {
                    let reply = serde_json::from_str(&line?)?;
                    if events.send(reply).is_err() {
                        break;
                    }
                    wake();
                }
                Ok(String::new())
            };
            let result = run();
            let child = running.lock().unwrap().child.take();
            let status = child.and_then(|mut child| {
                if result.is_err() {
                    let _ = child.kill();
                }
                child.wait().ok()
            });
            let message = match result {
                Err(error) => format!("Crawler service: {error}"),
                Ok(_) => status.map_or_else(
                    || "Crawler service exited".into(),
                    |status| format!("Crawler service exited ({status})"),
                ),
            };
            let _ = events.send(Reply {
                request_id: None,
                event: "engine.closed".into(),
                payload: json!({"message":message}),
            });
            wake();
        });
        Self {
            requests,
            replies,
            process,
            worker,
        }
    }

    pub fn shutdown(self) {
        {
            let mut process = self.process.lock().unwrap();
            process.cancelled = true;
            if let Some(child) = &mut process.child {
                let _ = child.kill();
            }
        }
        drop(self.requests);
        drop(self.replies);
        let _ = self.worker.join();
    }

    pub fn send(&self, id: u64, command: &str, payload: Value) -> bool {
        self.requests
            .try_send(json!({
                "version": VERSION,
                "requestId": id.to_string(),
                "command": command,
                "payload": payload,
            }))
            .is_ok()
    }
}
