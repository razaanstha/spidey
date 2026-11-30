#![forbid(unsafe_code)]
mod archive;
mod catalog;
mod crawl_cleanup;
mod custom_rules;
mod database_thread;
mod db;
mod favicon;
mod mcp;
mod preferences;
use database_thread::DatabaseThread;
mod queries;
mod render;
mod request_options;
mod request_rate;
use crossbeam_channel::{Sender, bounded};
use db::{Database, Result, required, s};
use request_rate::{MeteredFetcher, RequestMeter};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use spider_engine::fetch::{Fetcher, NativeFetcher, ScopedRequest};
use std::{
    collections::HashMap,
    io::{self, BufRead, Read, Write},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
const VERSION: &str = "spider.desktop.v13";
const MAX: usize = spider_protocol::MAX_MESSAGE_BYTES;
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    version: String,
    request_id: String,
    command: String,
    payload: Value,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Event {
    version: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    request_id: Option<String>,
    event: String,
    payload: Value,
}
enum Input {
    Command(Request),
    Invalid(String),
    Closed,
    Completed(Value),
    Proof(String, Result<(u16, usize)>),
    RulePreview(String, Result<Value>),
}
fn emit(out: &Sender<Event>, request: Option<String>, name: &str, payload: Value) {
    let _ = out.send(Event {
        version: VERSION,
        request_id: request,
        event: name.into(),
        payload,
    });
}
fn failure(out: &Sender<Event>, request: Option<String>, message: String) {
    emit(out, request, "runtime.error", json!({"message":message}));
}
fn main() {
    if let Err(error) = run() {
        eprintln!("Spider native: {error}");
        std::process::exit(1)
    }
}
fn workspace_has_data(path: &std::path::Path) -> Result<bool> {
    if !preferences::saved_views(path, "views.saved_list", &Value::Null)?["views"]
        .as_array()
        .is_none_or(Vec::is_empty)
    {
        return Ok(true);
    }
    match std::fs::metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.to_string()),
        Ok(_) => {}
    }
    let db = Database::open_reader(path)?;
    for table in ["crawls", "custom_extractors", "custom_search_rules"] {
        let exists = db
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?)",
                [table],
                |row| row.get::<_, bool>(0),
            )
            .map_err(|error| error.to_string())?;
        if exists
            && db
                .conn
                .query_row(
                    &format!("SELECT EXISTS(SELECT 1 FROM {table})"),
                    [],
                    |row| row.get::<_, bool>(0),
                )
                .map_err(|error| error.to_string())?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn run() -> Result<()> {
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().map(String::as_str) == Some("--favicon") {
        args.next();
        let site = args.next().ok_or("Missing favicon site URL")?;
        if args.next().is_some() {
            return Err("Usage: spider-native --favicon SITE".into());
        }
        if let Some(icon) = favicon::fetch(&site) {
            io::stdout()
                .write_all(&icon)
                .map_err(|error| error.to_string())?;
        }
        return Ok(());
    }
    if args.peek().map(String::as_str) == Some("--workspace-has-data") {
        args.next();
        let path = args
            .next()
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or("An absolute workspace database path is required")?;
        if args.next().is_some() {
            return Err("Usage: spider-native --workspace-has-data DATABASE".into());
        }
        println!("{}", workspace_has_data(&path)?);
        return Ok(());
    }
    let mcp = args.peek().map(String::as_str) == Some("--mcp");
    if mcp {
        args.next();
    }
    let code_mode = mcp && args.peek().map(String::as_str) == Some("--code-mode");
    if code_mode {
        args.next();
    }
    let path = match (args.next().as_deref(), args.next()) {
        (Some("--database"), Some(p)) => PathBuf::from(p),
        _ => return Err("Usage: spider-native --database /absolute/path/spider.sqlite".into()),
    };
    if !path.is_absolute() {
        return Err("Database path must be absolute".into());
    }
    if mcp {
        if args.next().is_some() {
            return Err("Usage: spider-native --mcp [--code-mode] --database DATABASE".into());
        }
        return mcp::serve(&path, code_mode);
    }
    let db = DatabaseThread::open(path.clone())?;
    let (tx, rx) = bounded::<Input>(32);
    let (out, output) = bounded::<Event>(32);
    let output_thread = std::thread::spawn(move || {
        let mut stdout = io::BufWriter::new(io::stdout().lock());
        for mut event in output {
            let mut line = serde_json::to_vec(&event).unwrap();
            if line.len() > MAX {
                event.event = "runtime.error".into();
                event.payload =
                    json!({"message":"Response exceeds 1 MiB protocol limit; narrow the query"});
                line = serde_json::to_vec(&event).unwrap();
            }
            if stdout
                .write_all(&line)
                .and_then(|_| stdout.write_all(b"\n"))
                .and_then(|_| stdout.flush())
                .is_err()
            {
                break;
            }
        }
    });
    let input = tx.clone();
    std::thread::spawn(move || {
        let mut stdin = io::BufReader::new(io::stdin());
        loop {
            let mut line = Vec::new();
            let result = (&mut stdin)
                .take((MAX + 2) as u64)
                .read_until(b'\n', &mut line);
            match result {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            if line.len() > MAX {
                let _ = input.send(Input::Invalid(
                    "Request exceeds 1 MiB protocol limit".into(),
                ));
                break;
            }
            let request = serde_json::from_slice::<Request>(&line)
                .map_err(|e| e.to_string())
                .and_then(|r| {
                    if r.version != VERSION
                        || r.request_id.is_empty()
                        || r.request_id.len() > 100
                        || !r.payload.is_object()
                    {
                        Err("Invalid protocol version, request ID, or payload".into())
                    } else {
                        Ok(r)
                    }
                });
            let message = match request {
                Ok(r) => Input::Command(r),
                Err(e) => Input::Invalid(e),
            };
            if input.send(message).is_err() {
                return;
            }
        }
        let _ = input.send(Input::Closed);
    });
    let mut initialized = false;
    let mut mcp_url = None;
    let mut closing = false;
    let mut shutdown_request = None;
    let mut active = 0usize;
    let mut delayed: HashMap<String, Instant> = HashMap::new();
    let mut meter: Option<(String, Arc<RequestMeter>)> = None;
    let mut scoped_request: Option<(String, ScopedRequest)> = None;
    let mut last_rate = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(Input::Invalid(e)) => failure(&out, None, e),
            Ok(Input::Closed) => {
                closing = true;
                pause_all(&db)?;
            }
            Ok(Input::Completed(event)) => {
                active = active.saturating_sub(1);
                match db.call(move |db| db.persist(s(&event, "event"), &event["payload"])) {
                    Ok(result) => {
                        if let Some(ms) = result["retryAfterMs"].as_u64() {
                            delayed.insert(
                                s(&result, "urlId").into(),
                                Instant::now() + Duration::from_millis(ms),
                            );
                        }
                        emit(&out, None, "crawl.updated", result);
                    }
                    Err(e) => {
                        pause_all(&db)?;
                        failure(&out, None, e)
                    }
                }
            }
            Ok(Input::Proof(request, result)) => {
                active = active.saturating_sub(1);
                match result {
                    Ok((status, body_length)) => emit(
                        &out,
                        Some(request),
                        "runtime.fetch_completed",
                        json!({"status":status,"bodyLength":body_length}),
                    ),
                    Err(e) => failure(&out, Some(request), e),
                }
            }
            Ok(Input::RulePreview(request, result)) => {
                active = active.saturating_sub(1);
                match result {
                    Ok(preview) => emit(&out, Some(request), "custom.preview", preview),
                    Err(error) => failure(&out, Some(request), error),
                }
            }
            Ok(Input::Command(r)) => {
                if closing {
                    failure(
                        &out,
                        Some(r.request_id),
                        "Desktop engine is shutting down".into(),
                    );
                    continue;
                }
                if let Err(error) = validate_payload(&r.command, &r.payload) {
                    failure(&out, Some(r.request_id), error);
                    continue;
                }
                if r.command == "runtime.initialize" {
                    initialized = true;
                    emit(
                        &out,
                        Some(r.request_id),
                        "runtime.ready",
                        json!({"engine":"native-rust","protocol":VERSION,"storage":"sqlite","maxPageRows":200,"maxConcurrentFetches":8}),
                    );
                    continue;
                }
                if !initialized {
                    failure(
                        &out,
                        Some(r.request_id),
                        "Initialize desktop protocol first".into(),
                    );
                    continue;
                }
                if r.command == "mcp.open.v1" {
                    let url = match &mcp_url {
                        Some(url) => Ok(url),
                        None => mcp::listen(&path).map(|url| &*mcp_url.insert(url)),
                    };
                    match url {
                        Ok(url) => emit(
                            &out,
                            Some(r.request_id),
                            "mcp.opened.v1",
                            json!({"url":url}),
                        ),
                        Err(error) => failure(&out, Some(r.request_id), error),
                    }
                    continue;
                }
                if r.command == "runtime.shutdown" {
                    closing = true;
                    shutdown_request = Some(r.request_id);
                    pause_all(&db)?;
                    continue;
                }
                if r.command == "runtime.fetch_proof" {
                    match required(&r.payload, "url") {
                        Ok(url) if active < 8 => {
                            let url = url.to_string();
                            let options = r.payload;
                            let request = r.request_id;
                            let tx = tx.clone();
                            active += 1;
                            std::thread::spawn(move || {
                                let result = std::panic::catch_unwind(|| {
                                    let agent = request_options::user_agent(&options)?;
                                    let scope = request_options::scope(&options, &url)?;
                                    let response = NativeFetcher::desktop(agent)?
                                        .with_scope(scope)
                                        .get(&url, 1024 * 1024, false)?;
                                    Ok((response.status, response.body.len()))
                                })
                                .unwrap_or_else(|_| Err("Connection test failed".into()));
                                let _ = tx.send(Input::Proof(request, result));
                            });
                        }
                        Ok(_) => failure(&out, Some(r.request_id), "Crawler is busy".into()),
                        Err(e) => failure(&out, Some(r.request_id), e),
                    }
                    continue;
                }
                if r.command == "custom.preview_page" {
                    if active >= 8 {
                        failure(
                            &out,
                            Some(r.request_id),
                            "Crawler is busy. Try the preview again shortly.".into(),
                        );
                        continue;
                    }
                    let preview = db.call(move |db| db.preview_request(&r.payload));
                    match preview {
                        Ok(payload) => {
                            active += 1;
                            let tx = tx.clone();
                            let request = r.request_id;
                            std::thread::spawn(move || {
                                let result = std::panic::catch_unwind(|| {
                                    let agent = payload["userAgent"]
                                        .as_str()
                                        .unwrap_or("Spider/0.1 (technical SEO crawler)");
                                    let mut fetcher = NativeFetcher::desktop(agent)?;
                                    let preview = spider_engine::preview_page_with_fetcher(
                                        &payload,
                                        &mut fetcher,
                                    )?;
                                    Ok(json!(preview))
                                })
                                .unwrap_or_else(|_| Err("Page preview failed".into()));
                                let _ = tx.send(Input::RulePreview(request, result));
                            });
                        }
                        Err(error) => failure(&out, Some(r.request_id), error),
                    }
                    continue;
                }
                let path = path.clone();
                let resume =
                    (r.command == "crawl.resume").then(|| s(&r.payload, "crawlId").to_owned());
                let update_scope = r.command == "crawl.start"
                    || resume.as_ref().is_some_and(|crawl| {
                        scoped_request.as_ref().is_none_or(|(id, _)| id != crawl)
                    });
                let next_scope = if update_scope {
                    let result = if let Some(crawl) = &resume {
                        let crawl = crawl.clone();
                        db.call(move |db| Ok((
                            db.query("SELECT seed_url AS seed FROM crawls WHERE id=?", &[json!(crawl)])?.into_iter().next().ok_or("Crawl does not exist")?,
                            db.crawl_custom_policy(&crawl)?["hasScopedRequest"] == true,
                        ))).and_then(|(seed, required)| {
                            if required {
                                request_options::scope(&r.payload, s(&seed, "seed"))?.map(Some).ok_or("Re-enter the request headers or HTTP authentication in Crawl settings before resuming.".into())
                            } else { Ok(None) }
                        })
                    } else {
                        request_options::scope(&r.payload, s(&r.payload, "seedUrl"))
                    };
                    match result {
                        Ok(scope) => scope,
                        Err(error) => {
                            failure(&out, Some(r.request_id), error);
                            continue;
                        }
                    }
                } else {
                    None
                };
                let has_scope = next_scope.is_some();
                let result =
                    db.call(move |db| dispatch(db, &r.command, &r.payload, &path, has_scope));
                match result {
                    Ok((event, payload)) => {
                        if update_scope {
                            scoped_request =
                                next_scope.map(|scope| (s(&payload, "crawlId").to_owned(), scope));
                        }
                        if let Some(crawl) = resume {
                            meter = Some((crawl, Arc::new(RequestMeter::new())));
                        }
                        if event == "workspace.restored"
                            || (event == "crawl.deleted"
                                && meter.as_ref().is_some_and(|(id, _)| {
                                    payload["crawlId"].is_null()
                                        || payload["crawlId"] == id.as_str()
                                }))
                        {
                            meter = None;
                            delayed.clear();
                        }
                        if event == "workspace.restored"
                            || (event == "crawl.deleted"
                                && scoped_request.as_ref().is_some_and(|(id, _)| {
                                    payload["crawlId"].is_null()
                                        || payload["crawlId"] == id.as_str()
                                }))
                        {
                            scoped_request = None;
                        }
                        emit(&out, Some(r.request_id), event, payload);
                    }
                    Err(e) => failure(&out, Some(r.request_id), e),
                }
            }
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                closing = true;
                pause_all(&db)?;
            }
            Err(_) => {}
        }
        if closing && active == 0 {
            db.call(|db| db.batch("PRAGMA wal_checkpoint(TRUNCATE)"))?;
            emit(&out, shutdown_request, "runtime.closed", json!({}));
            break;
        }
        if initialized && !closing && last_rate.elapsed() >= Duration::from_secs(1) {
            last_rate = Instant::now();
            if let Some((crawl, meter)) = &meter {
                let crawl_id = crawl.clone();
                let running = db.call(move |db| db.state(&crawl_id))? == "running";
                let (rate, total) = meter.snapshot();
                emit(
                    &out,
                    None,
                    "crawl.rate",
                    json!({"crawlId":crawl,"requestsPerSecond":if running {rate} else {0.0},"totalRequests":total}),
                );
            }
        }
        if !closing && initialized && active < 8 {
            delayed.retain(|_, until| *until > Instant::now());
            let blocked = delayed.keys().cloned().collect::<Vec<_>>();
            let claims = db.call(move |db| {
                if let Some(crawl) = db
                    .query(
                        "SELECT id FROM crawls WHERE state='running' ORDER BY rowid DESC LIMIT 1",
                        &[],
                    )?
                    .first()
                {
                    let crawl_id = s(crawl, "id");
                    let slots: usize =
                        if db.crawl_custom_policy(crawl_id)?["javascriptRendering"] == true {
                            2
                        } else {
                            8
                        };
                    db.claim(crawl_id, slots.saturating_sub(active), &blocked)
                } else {
                    Ok(vec![])
                }
            })?;
            {
                for claim in claims {
                    active += 1;
                    let tx = tx.clone();
                    let crawl = s(&claim, "crawlId");
                    if meter.as_ref().is_none_or(|(id, _)| id != crawl) {
                        meter = Some((crawl.into(), Arc::new(RequestMeter::new())));
                    }
                    let worker_meter = meter.as_ref().unwrap().1.clone();
                    let scope = scoped_request
                        .as_ref()
                        .filter(|(id, _)| id == crawl)
                        .map(|(_, scope)| scope.clone());
                    std::thread::spawn(move || {
                        let command = spider_protocol::CommandEnvelope {
                            version: spider_protocol::PROTOCOL_VERSION.into(),
                            request_id: db::id(),
                            command: "crawl.start".into(),
                            payload: claim.clone(),
                        };
                        let event=std::panic::catch_unwind(|| {
                            let agent = request_options::user_agent(&claim).ok()?;
                            let fetcher = NativeFetcher::desktop(agent).ok()?.with_scope(scope);
                            let mut fetcher = MeteredFetcher { inner: fetcher, meter: worker_meter };
                            let render_page = |url: &str, html: &str, headers: &[(String, String)]| render::page(url, html, headers, agent);
                            let renderer = (claim["javascriptRendering"] == true)
                                .then_some(&render_page as &spider_engine::RenderPage<'_>);
                            spider_engine::crawl_seed_with_renderer(&command, &mut fetcher, renderer).into_iter().next()
                        }).ok().flatten().unwrap_or_else(||json!({"event":"crawl.page_failed","payload":{"crawlId":claim["crawlId"],"urlId":claim["urlId"],"claimToken":claim["claimToken"],"originalUrl":claim["seedUrl"],"normalizedUrl":claim["normalizedUrl"],"finalUrl":claim["normalizedUrl"],"redirects":[],"code":"ENGINE_FAILED","message":"Crawler worker failed"}}));
                        let _ = tx.send(Input::Completed(event));
                    });
                }
            }
        }
    }
    drop(out);
    let _ = output_thread.join();
    Ok(())
}
fn pause_all(db: &DatabaseThread) -> Result<()> {
    db.call(|db| {
        for row in db.query("SELECT id FROM crawls WHERE state='running'", &[])? {
            db.control(s(&row, "id"), "pause")?;
        }
        Ok(())
    })
}
fn dispatch(
    db: &Database,
    command: &str,
    p: &Value,
    path: &std::path::Path,
    has_scope: bool,
) -> Result<(&'static str, Value)> {
    Ok(match command {
        "project.open" => (
            "project.opened",
            json!({"project":{"id":"default","name":"Spider workspace"}}),
        ),
        "crawl.start" => {
            let javascript_rendering = p["javascriptRendering"] == true;
            if javascript_rendering {
                if has_scope {
                    return Err("Choose HTML only to use custom request headers or HTTP Basic authentication.".into());
                }
                render::executable()?;
            }
            (
                "crawl.state_changed",
                db.start_with_request(
                    required(p, "seedUrl")?,
                    p.get("robotsMode")
                        .and_then(Value::as_str)
                        .unwrap_or("respect"),
                    request_options::user_agent(p)?,
                    has_scope,
                    javascript_rendering,
                )?,
            )
        }
        "crawl.pause" | "crawl.resume" | "crawl.stop" => {
            let crawl = required(p, "crawlId")?;
            if command == "crawl.resume"
                && db.crawl_custom_policy(crawl)?["javascriptRendering"] == true
            {
                render::executable()?;
            }
            (
                "crawl.state_changed",
                db.control(crawl, command.split('.').nth(1).unwrap())?,
            )
        }
        "crawl.latest" => ("crawl.latest", db.latest()?),
        "crawl.history" => ("crawl.history", db.history(p)?),
        "crawl.delete" => (
            "crawl.deleted",
            db.delete_crawls(Some(required(p, "crawlId")?))?,
        ),
        "workspace.clear_crawls" => ("crawl.deleted", db.delete_crawls(None)?),
        "urls.page" => ("urls.page", db.page(p)?),
        "views.page" => ("urls.page", db.catalog_page(p)?),
        "urls.inspect" => {
            let hop = match p.get("hop") {
                Some(value) => Some(
                    value
                        .as_u64()
                        .filter(|hop| (1..=10).contains(hop))
                        .ok_or("Invalid redirect hop")?,
                ),
                None => None,
            };
            ("urls.inspect", db.inspect(required(p, "urlId")?, hop)?)
        }
        "issues.summary" => ("issues.summary", db.summary(required(p, "crawlId")?)?),
        "workspace.export" => {
            let destination = archive_path(p, path)?;
            ("workspace.exported", db.backup(destination)?)
        }
        "workspace.import" => ("workspace.restored", db.restore(archive_path(p, path)?)?),
        "views.saved_list" | "views.saved_create" | "views.saved_delete" => {
            ("views.saved", preferences::saved_views(path, command, p)?)
        }
        "custom.preview" => ("custom.preview", json!(spider_engine::rule_preview(p)?)),
        "custom.extractors" => ("custom.extractors", db.extractors()?),
        "custom.search_rules" => ("custom.search_rules", db.search_rules()?),
        "custom.search_rule_create" => ("custom.search_rules", db.save_rule("search", p, None)?),
        "custom.extractor_create" => ("custom.extractors", db.save_rule("extraction", p, None)?),
        "custom.rule_update" | "custom.rule_delete" => {
            let kind = required(p, "kind")?;
            let id = required(p, "id")?;
            let rules = if command == "custom.rule_update" {
                db.save_rule(kind, p, Some(id))?
            } else {
                db.delete_rule(kind, id)?
            };
            (
                if kind == "extraction" {
                    "custom.extractors"
                } else {
                    "custom.search_rules"
                },
                rules,
            )
        }
        "custom.preview_crawls" => ("custom.preview_crawls", db.preview_choices(false, p)?),
        "custom.preview_pages" => ("custom.preview_pages", db.preview_choices(true, p)?),
        "urls.export_csv" => ("urls.exported", db.export(p)?),
        "views.export_csv" => ("urls.exported", db.export_catalog(p)?),
        "storage.estimate" => (
            "storage.estimate",
            json!({"usage":std::fs::metadata(path).map(|m|m.len()).unwrap_or(0),"path":path}),
        ),
        _ => return Err("Unknown desktop command".into()),
    })
}

fn archive_path<'a>(p: &'a Value, database: &std::path::Path) -> Result<&'a std::path::Path> {
    let path = std::path::Path::new(required(p, "path")?);
    if !path.is_absolute()
        || !matches!(
            path.extension().and_then(|v| v.to_str()),
            Some("ndjson" | "json")
        )
    {
        return Err("Choose an absolute .ndjson or .json workspace backup path".into());
    }
    let normalized = |path: &std::path::Path| {
        path.canonicalize()
            .ok()
            .or_else(|| Some(path.parent()?.canonicalize().ok()?.join(path.file_name()?)))
    };
    let destination = normalized(path);
    if destination.is_some()
        && [
            database.to_path_buf(),
            database.with_extension("views.json"),
        ]
        .iter()
        .any(|protected| normalized(protected) == destination)
    {
        return Err(
            "Choose a backup file outside the workspace database and settings files".into(),
        );
    }
    Ok(path)
}

fn validate_payload(command: &str, p: &Value) -> Result<()> {
    let allowed: &[&str] = match command {
        "runtime.initialize"
        | "runtime.shutdown"
        | "mcp.open.v1"
        | "crawl.latest"
        | "custom.extractors"
        | "storage.estimate"
        | "views.saved_list"
        | "custom.search_rules" => &[],
        "workspace.export" | "workspace.import" => &["path"],
        "views.saved_create" => &["name", "view"],
        "views.saved_delete" => &["id"],
        "custom.preview" => &["rule", "sample"],
        "custom.preview_page" => &["rule", "crawlId", "urlId"],
        "custom.preview_crawls" => &["offset"],
        "custom.preview_pages" => &["crawlId", "search", "offset"],
        "custom.rule_update" => &[
            "kind",
            "id",
            "name",
            "method",
            "expression",
            "output",
            "attribute",
            "scope",
            "expectation",
        ],
        "custom.rule_delete" => &["kind", "id"],
        "custom.search_rule_create" => &["name", "method", "expression", "scope", "expectation"],
        "crawl.history" => &["after"],
        "project.open" => &["projectId"],
        "runtime.fetch_proof" => &[
            "url",
            "userAgent",
            "requestHeaders",
            "authUser",
            "authPassword",
        ],
        "crawl.start" => &[
            "seedUrl",
            "robotsMode",
            "javascriptRendering",
            "userAgent",
            "requestHeaders",
            "authUser",
            "authPassword",
        ],
        "crawl.resume" => &[
            "crawlId",
            "userAgent",
            "requestHeaders",
            "authUser",
            "authPassword",
        ],
        "crawl.pause" | "crawl.stop" | "crawl.delete" | "issues.summary" => &["crawlId"],
        "workspace.clear_crawls" => &[],
        "urls.inspect" => &["urlId", "hop"],
        "custom.extractor_create" => &["name", "method", "expression", "output", "attribute"],
        "views.page" => &[
            "crawlId",
            "view",
            "after",
            "sort",
            "direction",
            "search",
            "filter",
            "columns",
            "offset",
            "limit",
            "includeTotal",
        ],
        "views.export_csv" => &[
            "crawlId",
            "view",
            "after",
            "sort",
            "direction",
            "search",
            "filter",
            "columns",
            "path",
        ],
        "urls.page" => &[
            "crawlId",
            "after",
            "sort",
            "direction",
            "search",
            "filters",
            "issueRule",
            "issueOnly",
            "htmlOnly",
            "failedOnly",
            "offset",
            "limit",
            "includeTotal",
        ],
        "urls.export_csv" => &[
            "crawlId",
            "after",
            "sort",
            "direction",
            "search",
            "filters",
            "issueRule",
            "issueOnly",
            "htmlOnly",
            "failedOnly",
            "columns",
            "path",
        ],
        _ => return Err("Unknown desktop command".into()),
    };
    for (key, value) in p.as_object().ok_or("Payload must be an object")? {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("Unknown payload field: {key}"));
        }
        let valid = match key.as_str() {
            "view" if command == "views.saved_create" => {
                value.is_object() && value.to_string().len() <= 32_000
            }
            "issueOnly" | "htmlOnly" | "failedOnly" | "includeTotal" | "javascriptRendering" => {
                value.is_boolean()
            }
            "limit" => value.as_u64().is_some(),
            "hop" => value.as_u64().is_some_and(|hop| (1..=10).contains(&hop)),
            "filters" => value.as_array().is_some_and(|v| {
                v.len() <= 20
                    && v.iter().all(|f| {
                        f.as_object().is_some_and(|o| {
                            o.len() == 3
                                && ["field", "operator", "value"]
                                    .iter()
                                    .all(|k| f[*k].as_str().is_some_and(|s| s.len() <= 8192))
                        })
                    })
            }),
            "columns" => value
                .as_array()
                .is_some_and(|v| v.len() <= 100 && v.iter().all(Value::is_string)),
            "offset" => value
                .as_u64()
                .is_some_and(|value| value <= 9_007_199_254_740_991),
            "after" => value.as_u64().is_some() || value.as_str().is_some_and(|s| s.len() <= 16384),
            "rule" if matches!(command, "custom.preview" | "custom.preview_page") => {
                value.is_object() && value.to_string().len() <= 48_000
            }
            "sample" if command == "custom.preview" => {
                value.as_str().is_some_and(|s| s.len() <= 64 * 1024)
            }
            "expression" => value
                .as_str()
                .is_some_and(|s| s.trim().encode_utf16().count() <= 4096),
            "attribute" => value
                .as_str()
                .is_some_and(|s| s.encode_utf16().count() <= 256),
            "seedUrl" | "url" => value.is_string(),
            "robotsMode" => value
                .as_str()
                .is_some_and(|s| ["respect", "ignore", "report"].contains(&s)),
            "direction" => value.as_str().is_some_and(|s| ["asc", "desc"].contains(&s)),
            _ => value.as_str().is_some_and(|s| s.len() <= 8192),
        };
        if !valid {
            return Err(format!("Invalid payload field: {key}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
