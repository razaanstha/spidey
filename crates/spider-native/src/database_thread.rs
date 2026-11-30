//! The SQLite connection never leaves its dedicated owner thread.
use crate::db::{Database, Result};
use crossbeam_channel::{Sender, bounded};
use std::{path::PathBuf, thread::JoinHandle};
type Job = Box<dyn FnOnce(&Database) + Send>;
pub struct DatabaseThread {
    sender: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}
impl DatabaseThread {
    pub fn open(path: PathBuf) -> Result<Self> {
        let (sender, jobs) = bounded::<Job>(8);
        let (ready, initialized) = bounded(1);
        let thread = std::thread::Builder::new()
            .name("spider-sqlite".into())
            .spawn(move || match Database::open(&path) {
                Ok(database) => {
                    let _ = ready.send(Ok(()));
                    for job in jobs {
                        job(&database);
                    }
                }
                Err(error) => {
                    let _ = ready.send(Err(error));
                }
            })
            .map_err(|e| e.to_string())?;
        initialized.recv().map_err(|e| e.to_string())??;
        Ok(Self {
            sender: Some(sender),
            thread: Some(thread),
        })
    }
    pub fn call<T: Send + 'static>(
        &self,
        job: impl FnOnce(&Database) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let (reply, response) = bounded(1);
        self.sender
            .as_ref()
            .ok_or("Database closed")?
            .send(Box::new(move |database| {
                let _ = reply.send(job(database));
            }))
            .map_err(|e| e.to_string())?;
        response.recv().map_err(|e| e.to_string())?
    }
}
impl Drop for DatabaseThread {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
