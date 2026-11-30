//! Resumable crawl steps for hosts that cannot block on I/O (non-threaded wasm).
//!
//! A step runs one protocol command to completion, or stops at the first network fetch it has no
//! answer for. The host performs that fetch and calls `step` again with every reply so far. The
//! engine replays the command from the start, consuming recorded replies in call order, so
//! crawl logic is shared unchanged with the blocking engines. Aborted passes are discarded, so
//! work done before the pending fetch is repeated; a page needs a handful of fetches at most.

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use spider_protocol::{CommandEnvelope, event};

use crate::fetch::{BodyState, FetchReply, Fetcher};

const DEFAULT_USER_AGENT: &str = "Spider/0.1 (technical SEO crawler)";
const MAX_REPLIES: usize = 64;

/// A fetch the host must perform before the command can continue.
#[derive(Debug, PartialEq, Eq)]
pub struct PendingFetch {
    pub url: String,
    pub max_bytes: Option<usize>,
    pub metadata_only_non_html: bool,
    pub user_agent: String,
}

#[derive(Debug)]
pub enum Step {
    Done(Vec<Value>),
    NeedFetch(PendingFetch),
}

/// Host answer to one `PendingFetch`, in the order the fetches were requested.
pub struct Reply {
    pub result: Result<FetchReply, String>,
    pub elapsed_ms: u64,
}

impl Reply {
    /// Parse `{status,url,headers:[{name,value}],bodyBase64,bodyState,elapsedMs}` or `{error}`.
    pub fn from_json(value: &Value) -> Result<Self, String> {
        let elapsed_ms = value.get("elapsedMs").and_then(Value::as_u64).unwrap_or(0);
        if let Some(message) = value.get("error").and_then(Value::as_str) {
            return Ok(Self {
                result: Err(message.chars().take(4096).collect()),
                elapsed_ms,
            });
        }
        let status = value
            .get("status")
            .and_then(Value::as_u64)
            .filter(|status| (100..=599).contains(status))
            .ok_or("Invalid reply status")? as u16;
        let url = value
            .get("url")
            .and_then(Value::as_str)
            .ok_or("Invalid reply URL")?;
        if !matches!(
            reqwest::Url::parse(url)
                .map(|url| url.scheme().to_owned())
                .as_deref(),
            Ok("http" | "https")
        ) {
            return Err("Reply URL must use HTTP or HTTPS".to_owned());
        }
        let headers = value
            .get("headers")
            .and_then(Value::as_array)
            .ok_or("Invalid reply headers")?
            .iter()
            .take(64)
            .filter_map(|entry| {
                Some((
                    entry.get("name")?.as_str()?.to_owned(),
                    entry.get("value")?.as_str()?.to_owned(),
                ))
            })
            .collect();
        let body = match value.get("bodyBase64").and_then(Value::as_str) {
            Some(encoded) => STANDARD
                .decode(encoded)
                .map_err(|error| error.to_string())?,
            None => Vec::new(),
        };
        let body_state = match value.get("bodyState").and_then(Value::as_str) {
            Some("complete") => BodyState::Complete,
            Some("skipped") => BodyState::Skipped,
            Some("truncated") => BodyState::Truncated,
            _ => return Err("Invalid reply body state".to_owned()),
        };
        if body_state == BodyState::Skipped && !body.is_empty() {
            return Err("Skipped reply has body data".to_owned());
        }
        Ok(Self {
            result: Ok(FetchReply {
                url: url.to_owned(),
                status,
                headers,
                body,
                body_state,
            }),
            elapsed_ms,
        })
    }
}

struct ReplayFetcher<'a> {
    replies: &'a [Reply],
    cursor: usize,
    user_agent: &'a str,
    pending: Option<PendingFetch>,
}

impl Fetcher for ReplayFetcher<'_> {
    fn get(
        &mut self,
        url: &str,
        max_bytes: usize,
        metadata_only_non_html: bool,
    ) -> Result<FetchReply, String> {
        let Some(reply) = self.replies.get(self.cursor) else {
            // Record only the first unanswered fetch; later calls belong to a discarded pass.
            self.pending.get_or_insert_with(|| PendingFetch {
                url: url.to_owned(),
                max_bytes: (max_bytes != usize::MAX).then_some(max_bytes),
                metadata_only_non_html,
                user_agent: self.user_agent.to_owned(),
            });
            return Err("Fetch pending".to_owned());
        };
        self.cursor += 1;
        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        crate::clock::advance_virtual_clock(reply.elapsed_ms);
        match &reply.result {
            Ok(reply) => {
                if reply.body_state == BodyState::Truncated && reply.body.len() < max_bytes {
                    return Err("Truncated reply is below body limit".to_owned());
                }
                if reply.body.len() > max_bytes.saturating_add(1) {
                    return Err("Reply exceeds body limit".to_owned());
                }
                Ok(FetchReply {
                    url: reply.url.clone(),
                    status: reply.status,
                    headers: reply.headers.clone(),
                    body: reply.body.clone(),
                    body_state: reply.body_state,
                })
            }
            Err(message) => Err(message.clone()),
        }
    }
}

/// Run `command_json` with the replies gathered so far.
pub fn step(command_json: &str, replies: &[Reply]) -> Step {
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    crate::clock::reset_virtual_clock();
    let command = match CommandEnvelope::parse(command_json) {
        Ok(command) => command,
        Err(error) => {
            return Step::Done(vec![
                serde_json::to_value(event(
                    None,
                    "runtime.error",
                    json!({"code":"PROTOCOL_INVALID", "message": error.to_string()}),
                ))
                .expect("serializable"),
            ]);
        }
    };
    if replies.len() > MAX_REPLIES {
        return Step::Done(vec![
            serde_json::to_value(event(
                Some(command.request_id),
                "runtime.error",
                json!({"code":"FETCH_FAILED", "message":"Too many fetches for one command"}),
            ))
            .expect("serializable"),
        ]);
    }
    let user_agent = command
        .payload
        .get("userAgent")
        .and_then(Value::as_str)
        .unwrap_or(DEFAULT_USER_AGENT)
        .to_owned();
    let mut fetcher = ReplayFetcher {
        replies,
        cursor: 0,
        user_agent: &user_agent,
        pending: None,
    };
    let results = match command.command.as_str() {
        "crawl.start" => crate::crawl_seed_with_fetcher(&command, &mut fetcher),
        "custom.preview_page" => {
            let result = crate::preview_page_with_fetcher(&command.payload, &mut fetcher);
            crate::preview_message(&command, result)
        }
        _ => crate::response(&command),
    };
    match fetcher.pending {
        Some(pending) => Step::NeedFetch(pending),
        None => Step::Done(results),
    }
}

/// JSON entry point for a wasm-bindgen or C-ABI wrapper: replies in, outcome out.
pub fn step_json(command_json: &str, replies: &[Value]) -> Value {
    let replies: Result<Vec<Reply>, String> = replies.iter().map(Reply::from_json).collect();
    match replies.map(|replies| step(command_json, &replies)) {
        Ok(Step::Done(events)) => json!({"state":"done", "events": events}),
        Ok(Step::NeedFetch(fetch)) => json!({
            "state":"need_fetch",
            "url": fetch.url,
            "maxBytes": fetch.max_bytes,
            "metadataOnlyNonHtml": fetch.metadata_only_non_html,
            "userAgent": fetch.user_agent,
        }),
        Err(message) => json!({"state":"error", "message": message}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Site;
    impl Site {
        fn reply(url: &str) -> Value {
            let (status, headers, body): (u16, Vec<(&str, &str)>, &str) =
                if url.ends_with("/robots.txt") {
                    (
                        200,
                        vec![],
                        "User-agent: *\nSitemap: https://example.test/sitemap.xml",
                    )
                } else if url.ends_with("/sitemap.xml") {
                    (
                        200,
                        vec![],
                        "<urlset><url><loc>https://example.test/other</loc></url></urlset>",
                    )
                } else {
                    (
                        200,
                        vec![("content-type", "text/html")],
                        "<title>Home</title><h1>Home</h1><a href=/other>Other</a>",
                    )
                };
            json!({
                "status": status, "url": url, "bodyState": "complete", "elapsedMs": 7,
                "headers": headers.iter().map(|(n, v)| json!({"name": n, "value": v})).collect::<Vec<_>>(),
                "bodyBase64": STANDARD.encode(body),
            })
        }
    }
    impl Fetcher for Site {
        fn get(&mut self, url: &str, _: usize, _: bool) -> Result<FetchReply, String> {
            let reply = Reply::from_json(&Self::reply(url))?;
            reply.result
        }
    }

    fn command(extra: Value) -> String {
        let mut payload = json!({"crawlId":"c","urlId":"u","claimToken":"t","seedUrl":"https://example.test/","depth":2,"collectSitemaps":true});
        payload
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        json!({"version": spider_protocol::PROTOCOL_VERSION, "requestId":"r", "command":"crawl.start", "payload": payload}).to_string()
    }

    fn strip_timing(value: &mut Value) {
        match value {
            Value::Object(map) => {
                map.remove("responseTimeMs");
                map.values_mut().for_each(strip_timing);
            }
            Value::Array(items) => items.iter_mut().for_each(strip_timing),
            _ => {}
        }
    }

    #[test]
    fn resumable_crawl_requests_each_fetch_and_matches_the_blocking_engine() {
        let line = command(json!({}));
        let mut replies = Vec::new();
        let mut requested = Vec::new();
        let mut events = loop {
            match step(&line, &replies) {
                Step::NeedFetch(fetch) => {
                    requested.push(fetch.url.clone());
                    replies.push(Reply::from_json(&Site::reply(&fetch.url)).unwrap());
                }
                Step::Done(events) => break events,
            }
        };
        // Robots, then the sitemap it advertises, then the page, each requested exactly once in order.
        assert_eq!(
            requested,
            [
                "https://example.test/robots.txt",
                "https://example.test/sitemap.xml",
                "https://example.test/"
            ]
        );
        let parsed = CommandEnvelope::parse(&line).unwrap();
        let mut expected = crate::crawl_seed_with_fetcher(&parsed, &mut Site);
        events
            .iter_mut()
            .chain(expected.iter_mut())
            .for_each(strip_timing);
        assert_eq!(events[0]["event"], "crawl.page_completed");
        assert_eq!(events, expected);
    }

    #[test]
    fn failed_fetch_replies_reach_the_engine_as_errors() {
        let line = command(json!({"collectSitemaps": false}));
        let replies = vec![
            Reply::from_json(&json!({"error":"offline"})).unwrap(),
            Reply::from_json(&json!({"error":"offline"})).unwrap(),
        ];
        match step(&line, &replies) {
            Step::Done(events) => assert_eq!(events[0]["event"], "crawl.page_failed"),
            Step::NeedFetch(fetch) => panic!("unexpected fetch of {}", fetch.url),
        }
    }

    #[test]
    fn malformed_replies_are_rejected() {
        for reply in [
            json!({"status": 200, "url": "file:///etc/passwd", "headers": [], "bodyState": "complete"}),
            json!({"status": 99, "url": "https://example.test/", "headers": [], "bodyState": "complete"}),
            json!({"status": 200, "url": "https://example.test/", "headers": [], "bodyState": "skipped", "bodyBase64": "AA=="}),
        ] {
            assert!(Reply::from_json(&reply).is_err());
        }
        assert_eq!(step_json("not json", &[])["state"], "done");
    }
}
