#![forbid(unsafe_code)]

pub mod clock;
pub mod fetch;
pub mod step;

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use spider_protocol::MAX_MESSAGE_BYTES;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use std::io::{self, BufRead, Write};

use fetch::{BodyState, Fetcher};
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use fetch::{ExtensionFetcher, FetcherCache, NativeFetcher};
use serde_json::{Value, json};
use spider_core::audit::{AuditInput, AuditIssue, evaluate, evaluate_non_html};
use spider_core::custom::{self, Rule};
use spider_core::robots::Robots;
use spider_core::{
    content_hash, extract_html_with_rules, normalize_url, resolve_url, sitemap_entries,
};
use spider_protocol::{
    CommandEnvelope, LinkTarget, PROTOCOL_VERSION, RedirectHop, ResourceTarget, event,
};

pub fn response(command: &CommandEnvelope) -> Vec<Value> {
    match command.command.as_str() {
        "runtime.initialize" => vec![serde_json::to_value(event(Some(command.request_id.clone()), "runtime.ready", json!({"engine":"spider-wasix", "protocol":PROTOCOL_VERSION}))).expect("serializable")],
        "url.normalize" => {
            let url = command.payload.get("url").and_then(Value::as_str).unwrap_or_default();
            match normalize_url(url) {
                Ok(normalized) => vec![serde_json::to_value(event(Some(command.request_id.clone()), "url.normalized", json!({"normalizedUrl": normalized}))).expect("serializable")],
                Err(error) => vec![serde_json::to_value(event(Some(command.request_id.clone()), "runtime.error", json!({"code":"URL_INVALID", "message": error.to_string()}))).expect("serializable")],
            }
        }
        #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
        "runtime.fetch_proof" => {
            let url = command.payload.get("url").and_then(Value::as_str).unwrap_or_default();
            let insecure_test_certificate = command.payload.get("insecure_test_certificate").and_then(Value::as_bool).unwrap_or(false);
            match fetch_proof(url, insecure_test_certificate) {
                Ok((status, body_length)) => vec![serde_json::to_value(event(Some(command.request_id.clone()), "runtime.fetch_completed", json!({"status": status, "bodyLength": body_length}))).expect("serializable")],
                Err(error) => vec![serde_json::to_value(event(Some(command.request_id.clone()), "runtime.error", json!({"code":"FETCH_PROOF_FAILED", "message": error}))).expect("serializable")],
            }
        }
        "custom.preview" => preview_message(command, rule_preview(&command.payload)),
        "crawl.shutdown" => vec![serde_json::to_value(event(Some(command.request_id.clone()), "crawl.state_changed", json!({"state":"stopped", "reason":"shutdown"}))).expect("serializable")],
        _ => vec![serde_json::to_value(event(Some(command.request_id.clone()), "runtime.error", json!({"code":"COMMAND_UNAVAILABLE", "message":"Command is not available in foundation proof engine"}))).expect("serializable")],
    }
}

pub fn read_custom_rules(value: Option<&Value>) -> Result<Vec<Rule>, String> {
    match value {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(value) => {
            let entries = value.as_array().ok_or("Custom rules must be an array.")?;
            if entries.len() > custom::MAX_RULES {
                return Err("A crawl supports up to 64 custom rules.".into());
            }
            entries
                .iter()
                .cloned()
                .map(|entry| serde_json::from_value(entry).map_err(|error| error.to_string()))
                .collect()
        }
    }
}

pub fn rule_preview(payload: &Value) -> Result<custom::Outcome, String> {
    let rule: Rule =
        serde_json::from_value(payload["rule"].clone()).map_err(|error| error.to_string())?;
    let source = payload["sample"]
        .as_str()
        .ok_or("Enter a sample HTML snippet.")?;
    if source.len() > custom::MAX_SAMPLE_BYTES {
        return Err("Sample HTML is limited to 64 KiB.".into());
    }
    Ok(custom::evaluate(source, &[rule]).remove(0))
}

pub fn preview_page_with_fetcher(
    payload: &Value,
    fetcher: &mut dyn Fetcher,
) -> Result<custom::Outcome, String> {
    const MAX_PAGE_PREVIEW_BYTES: usize = 2 * 1024 * 1024;
    let rule: Rule =
        serde_json::from_value(payload["rule"].clone()).map_err(|error| error.to_string())?;
    let url = payload["url"]
        .as_str()
        .ok_or("Choose an HTML page from this crawl.")?;
    let agent = payload["userAgent"]
        .as_str()
        .unwrap_or("Spider/0.1 (technical SEO crawler)");
    let product = user_agent_product(agent).ok_or("Invalid crawler user agent.")?;
    let robots_mode = payload["robotsMode"].as_str().unwrap_or("respect");
    if !matches!(robots_mode, "respect" | "report" | "ignore") {
        return Err("Invalid robots mode".into());
    }

    let mut current_url = normalize_url(url).map_err(|error| error.to_string())?;
    let mut visited = std::collections::HashSet::new();
    loop {
        if !visited.insert(current_url.clone()) {
            return Err("Page redirect loop detected".into());
        }
        if robots_mode != "ignore" {
            enforce_robots_with_mode(fetcher, &current_url, robots_mode == "report", product)?;
        }
        let response = fetcher.get(&current_url, MAX_PAGE_PREVIEW_BYTES, true)?;
        if let Some(next) = page_redirect_target(&response, visited.len() - 1)? {
            current_url = next;
            continue;
        }
        if response.status >= 500 || response.status == 429 {
            return Err(format!("Preview request returned HTTP {}", response.status));
        }
        if !fetch::is_html_content_type(&response.headers)
            || response.body_state == BodyState::Skipped
        {
            return Err("This page currently does not return HTML.".into());
        }
        if response.body_state == BodyState::Truncated {
            return Err("The page exceeds the 2 MiB preview limit.".into());
        }
        let source = String::from_utf8_lossy(&response.body);
        return Ok(custom::evaluate(&source, &[rule]).remove(0));
    }
}

pub(crate) fn preview_message(
    command: &CommandEnvelope,
    result: Result<custom::Outcome, String>,
) -> Vec<Value> {
    let (kind, payload) = match result {
        Ok(outcome) => ("custom.preview", json!(outcome)),
        Err(message) => (
            "runtime.error",
            json!({"code":"RULE_PREVIEW_FAILED","message":message}),
        ),
    };
    vec![json!(event(
        Some(command.request_id.clone()),
        kind,
        payload
    ))]
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub fn crawl_seed(command: &CommandEnvelope) -> Vec<Value> {
    let user_agent = command
        .payload
        .get("userAgent")
        .and_then(Value::as_str)
        .unwrap_or("Spider/0.1 (technical SEO crawler)");
    if user_agent_product(user_agent).is_none() {
        return vec![
            serde_json::to_value(event(
                Some(command.request_id.clone()),
                "runtime.error",
                json!({"code":"INVALID_USER_AGENT", "message":"Invalid crawler user agent"}),
            ))
            .expect("serializable"),
        ];
    }
    let mut fetcher = match NativeFetcher::new_with_user_agent(false, user_agent) {
        Ok(fetcher) => fetcher,
        Err(error) => {
            return vec![
                serde_json::to_value(event(
                    Some(command.request_id.clone()),
                    "runtime.error",
                    json!({"code":"FETCH_FAILED", "message":error}),
                ))
                .expect("serializable"),
            ];
        }
    };
    crawl_seed_with_fetcher(command, &mut fetcher)
}

pub fn crawl_seed_with_fetcher(command: &CommandEnvelope, fetcher: &mut dyn Fetcher) -> Vec<Value> {
    crawl_seed_with_renderer(command, fetcher, None)
}

pub struct RenderedHtml {
    pub html: String,
    pub engine_version: String,
}

pub type RenderPage<'a> =
    dyn Fn(&str, &str, &[(String, String)]) -> Result<RenderedHtml, String> + 'a;

pub fn crawl_seed_with_renderer(
    command: &CommandEnvelope,
    fetcher: &mut dyn Fetcher,
    renderer: Option<&RenderPage<'_>>,
) -> Vec<Value> {
    let user_agent = command
        .payload
        .get("userAgent")
        .and_then(Value::as_str)
        .unwrap_or("Spider/0.1 (technical SEO crawler)");
    let Some(product) = user_agent_product(user_agent) else {
        return vec![
            serde_json::to_value(event(
                Some(command.request_id.clone()),
                "runtime.error",
                json!({"code":"INVALID_USER_AGENT", "message":"Invalid crawler user agent"}),
            ))
            .expect("serializable"),
        ];
    };
    let crawl_id = command
        .payload
        .get("crawlId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty());
    let url = command
        .payload
        .get("seedUrl")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let url_id = command
        .payload
        .get("urlId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty());
    let claim_token = command
        .payload
        .get("claimToken")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty());
    let depth = command
        .payload
        .get("depth")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let (Some(crawl_id), Some(url_id), Some(claim_token)) = (crawl_id, url_id, claim_token) else {
        return vec![
            serde_json::to_value(event(
                Some(command.request_id.clone()),
                "runtime.error",
                json!({"code":"CLAIM_REQUIRED", "message":"crawlId, urlId, and claimToken are required"}),
            ))
            .expect("serializable"),
        ];
    };
    let mut redirects = Vec::new();
    let collect_sitemaps = depth == 0
        || command
            .payload
            .get("collectSitemaps")
            .and_then(Value::as_bool)
            == Some(true);
    let rules = match read_custom_rules(command.payload.get("customRules")) {
        Ok(rules) => rules,
        Err(message) => {
            return vec![json!(event(
                Some(command.request_id.clone()),
                "runtime.error",
                json!({"code":"INVALID_CUSTOM_RULES","message":message})
            ))];
        }
    };
    match crawl_page_with_rules(url, &mut redirects, collect_sitemaps, fetcher, command.payload.get("robotsMode").and_then(Value::as_str).unwrap_or("respect"), product, (&rules, renderer)) {
        Ok(mut page) => {
            for record in &page.robots_records {
                if record["allowed"] == false {
                    page.issues.push(AuditIssue { rule_id: "robots.blocked", rule_version: "1", priority: "high", title: "Blocked by robots.txt", evidence: format!("Report mode fetched {} despite robots rule {}", record["targetUrl"], record["matchedRule"]) });
                }
            }
            let (indexability, indexability_reason) = effective_indexability(&page);
            vec![
            serde_json::to_value(event(
                Some(command.request_id.clone()),
                "crawl.page_completed",
                json!({
                    "crawlId": crawl_id,
                    "urlId": url_id,
                    "claimToken": claim_token,
                    "originalUrl": url,
                    "normalizedUrl": page.normalized_url,
                    "finalUrl": page.final_url,
                    "redirects": page.redirects,
                    "status": page.status,
                    "contentType": page.content_type,
                    "headers": page.headers,
                    "responseTimeMs": page.response_time_ms,
                    "sizeBytes": page.size_bytes,
                    "sizeState": page.size_state,
                    "bodyState": page.body_state,
                    "htmlEvidence": page.html_evidence,
                    "customResults": page.custom_results,
                    "title": page.title,
                    "description": page.description,
                    "h1": page.h1,
                    "canonical": page.canonical,
                    "wordCount": page.word_count,
                    "indexability": indexability,
                    "indexabilityReason": indexability_reason,
                    "isHtml": page.is_html,
                    "links": page.links,
                    "targets": page.targets,
                    "resourceTargets": page.resource_targets,
                    "sitemapTargets": page.sitemap_targets,
                    "sitemapSources": page.sitemap_sources,
                    "sitemapRecords": page.sitemap_records,
                    "robotsRecords": page.robots_records,
                    "contentHash": page.content_hash,
                    "issues": page.issues.iter().map(|issue| json!({"ruleId": issue.rule_id, "ruleVersion": issue.rule_version, "priority": issue.priority, "title": issue.title, "evidence": issue.evidence})).collect::<Vec<_>>()
                }),
            ))
            .expect("serializable"),
        ]},
        Err(error) => vec![
            serde_json::to_value(event(
                Some(command.request_id.clone()),
                "crawl.page_failed",
                json!({
                    "crawlId": crawl_id,
                    "urlId": url_id,
                    "claimToken": claim_token,
                    "originalUrl": url,
                    "normalizedUrl": normalize_url(url).unwrap_or_else(|_| url.to_owned()),
                    "finalUrl": redirects.last().map(|hop| hop.to_url.clone()).unwrap_or_else(|| normalize_url(url).unwrap_or_else(|_| url.to_owned())),
                    "redirects": redirects,
                    "code": failure_code(&error),
                    "message": error
                }),
            ))
            .expect("serializable"),
        ],
    }
}

struct CrawledPage {
    normalized_url: String,
    final_url: String,
    redirects: Vec<RedirectHop>,
    status: u16,
    content_type: Option<String>,
    headers: Vec<Value>,
    response_time_ms: u64,
    size_bytes: u64,
    size_state: &'static str,
    body_state: &'static str,
    html_evidence: Option<Value>,
    custom_results: Vec<custom::Outcome>,
    title: Option<String>,
    description: Option<String>,
    h1: Option<String>,
    canonical: Option<String>,
    word_count: usize,
    noindex: bool,
    is_html: bool,
    links: Vec<String>,
    targets: Vec<LinkTarget>,
    resource_targets: Vec<ResourceTarget>,
    sitemap_targets: Vec<LinkTarget>,
    sitemap_sources: Vec<String>,
    sitemap_records: Vec<Value>,
    robots_records: Vec<Value>,
    content_hash: String,
    issues: Vec<spider_core::audit::AuditIssue>,
}

fn failure_code(message: &str) -> &'static str {
    if message.starts_with("Blocked by robots.txt") {
        "ROBOTS_BLOCKED"
    } else if message.contains("robots.txt") {
        "ROBOTS_UNAVAILABLE"
    } else if message.contains("Page redirect loop") {
        "REDIRECT_LOOP"
    } else if message.contains("ten redirect steps") {
        "REDIRECT_LIMIT"
    } else if message.contains("no valid Location") {
        "REDIRECT_INVALID"
    } else {
        "FETCH_FAILED"
    }
}

fn effective_indexability(page: &CrawledPage) -> (&'static str, Option<String>) {
    let reason = if !(200..300).contains(&page.status) {
        Some(format!("HTTP {}", page.status))
    } else if page
        .issues
        .iter()
        .any(|issue| issue.rule_id == "directives.header_noindex")
    {
        Some("X-Robots-Tag noindex".into())
    } else if page.noindex {
        Some("meta robots noindex".into())
    } else if !page.is_html {
        Some("non-HTML resource".into())
    } else {
        None
    };
    if reason.is_some() {
        ("non_indexable", reason)
    } else if page.body_state == "truncated" {
        ("unknown", Some("body too large to analyze".into()))
    } else {
        ("indexable", None)
    }
}

fn headers_noindex(headers: &[(String, String)]) -> bool {
    headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("x-robots-tag"))
        .any(|(_, value)| {
            let mut applicable = true;
            for token in value.split(',') {
                let lower = token.trim().to_ascii_lowercase();
                let rule = if let Some((prefix, rule)) = lower.split_once(':') {
                    if matches!(
                        prefix.trim(),
                        "unavailable_after"
                            | "max-snippet"
                            | "max-image-preview"
                            | "max-video-preview"
                    ) {
                        continue;
                    }
                    // The raw HTML extractor also considers Googlebot meta directives.
                    applicable = prefix.trim() == "googlebot";
                    rule.trim()
                } else {
                    lower.as_str()
                };
                if applicable && matches!(rule, "noindex" | "none") {
                    return true;
                }
            }
            false
        })
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
fn network_error_chain(error: &dyn std::error::Error) -> String {
    let mut detail = error.to_string();
    let mut source = error.source();
    for _ in 0..5 {
        let Some(cause) = source else { break };
        detail.push_str(": ");
        detail.push_str(&cause.to_string());
        source = cause.source();
    }
    detail.chars().take(4_096).collect()
}

#[cfg(test)]
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
fn crawl_page(url: &str) -> Result<CrawledPage, String> {
    crawl_page_with_evidence(url, &mut Vec::new(), true)
}

#[cfg(test)]
fn crawl_page_with_evidence(
    url: &str,
    redirects: &mut Vec<RedirectHop>,
    include_sitemaps: bool,
) -> Result<CrawledPage, String> {
    let mut fetcher = NativeFetcher::new(false)?;
    crawl_page_with_fetcher(url, redirects, include_sitemaps, &mut fetcher)
}

#[cfg(test)]
fn crawl_page_with_fetcher(
    url: &str,
    redirects: &mut Vec<RedirectHop>,
    include_sitemaps: bool,
    fetcher: &mut dyn Fetcher,
) -> Result<CrawledPage, String> {
    crawl_page_with_policy(
        url,
        redirects,
        include_sitemaps,
        fetcher,
        "respect",
        "Spider",
    )
}

pub fn user_agent_product(user_agent: &str) -> Option<&str> {
    if user_agent.is_empty()
        || user_agent.len() > 256
        || !user_agent.bytes().all(|byte| (0x20..=0x7e).contains(&byte))
    {
        return None;
    }
    let product = user_agent.split(['/', ' ']).next()?;
    if product.is_empty()
        || !product
            .bytes()
            .all(|byte| byte.is_ascii_alphabetic() || byte == b'_' || byte == b'-')
    {
        return None;
    }
    Some(product)
}

#[cfg(test)]
fn crawl_page_with_policy(
    url: &str,
    redirects: &mut Vec<RedirectHop>,
    include_sitemaps: bool,
    fetcher: &mut dyn Fetcher,
    robots_mode: &str,
    product: &str,
) -> Result<CrawledPage, String> {
    crawl_page_with_rules(
        url,
        redirects,
        include_sitemaps,
        fetcher,
        robots_mode,
        product,
        (&[], None),
    )
}

fn page_redirect_target(
    response: &fetch::FetchReply,
    redirects: usize,
) -> Result<Option<String>, String> {
    if !matches!(response.status, 301 | 302 | 303 | 307 | 308) {
        return Ok(None);
    }
    if redirects == 10 {
        return Err("Page exceeds ten redirect steps".into());
    }
    let location = response
        .header("location")
        .filter(|value| !value.trim().is_empty())
        .ok_or("Page redirect has no valid Location")?;
    let next = reqwest::Url::parse(&response.url)
        .and_then(|current| current.join(location))
        .map_err(|error| error.to_string())?;
    normalize_url(next.as_str())
        .map(Some)
        .map_err(|error| error.to_string())
}

fn crawl_page_with_rules(
    url: &str,
    redirects: &mut Vec<RedirectHop>,
    include_sitemaps: bool,
    fetcher: &mut dyn Fetcher,
    robots_mode: &str,
    product: &str,
    analysis: (&[Rule], Option<&RenderPage<'_>>),
) -> Result<CrawledPage, String> {
    let (rules, renderer) = analysis;
    if !["respect", "ignore", "report"].contains(&robots_mode) {
        return Err("Invalid robots mode".into());
    }
    let normalized_url = normalize_url(url).map_err(|error| error.to_string())?;
    let started = clock::Stopwatch::start();
    let mut current_url = normalized_url.clone();
    let mut visited = std::collections::HashSet::new();
    let mut sitemap_targets = Vec::new();
    let mut sitemap_sources = Vec::new();
    let mut sitemap_records = Vec::new();
    let mut robots_records = Vec::new();
    let response = loop {
        if !visited.insert(current_url.clone()) {
            return Err("Page redirect loop detected".to_owned());
        }
        let sitemap_urls = if robots_mode == "ignore" {
            Vec::new()
        } else {
            let (sitemaps, mut record) =
                enforce_robots_with_mode(fetcher, &current_url, robots_mode == "report", product)?;
            record["targetUrl"] = json!(current_url);
            robots_records.push(record);
            sitemaps
        };
        if include_sitemaps && sitemap_targets.is_empty() {
            sitemap_sources.extend(sitemap_urls.iter().cloned());
            for sitemap_url in sitemap_urls {
                let (records, locations) = fetch_sitemap_bundle(fetcher, &sitemap_url);
                sitemap_records.extend(records);
                for location in locations {
                    if let Ok((normalized_url, fragment)) = resolve_url(&current_url, &location) {
                        sitemap_targets.push(LinkTarget {
                            raw_target: location,
                            normalized_url,
                            fragment,
                        });
                    }
                }
            }
        }
        let response = fetcher.get(&current_url, usize::MAX, true)?;
        let Some(next) = page_redirect_target(&response, redirects.len())? else {
            break response;
        };
        let status = response.status;
        redirects.push(RedirectHop {
            hop: redirects.len() as u8 + 1,
            from_url: current_url,
            to_url: next.clone(),
            status,
            headers: response.headers.iter().take(64).cloned().collect(),
        });
        current_url = next;
    };
    let status = response.status;
    if status >= 500 || status == 429 {
        return Err(format!("transient HTTP response {status}"));
    }
    let final_url = normalize_url(&response.url).map_err(|error| error.to_string())?;
    let content_type = response.header("content-type").map(str::to_owned);
    let headers = response
        .headers
        .iter()
        .take(64)
        .map(|(name, value)| {
            json!({
                "name": name.to_ascii_lowercase(),
                "value": value.chars().take(4096).collect::<String>()
            })
        })
        .collect::<Vec<_>>();
    let header_noindex = headers_noindex(&response.headers);
    let declared_size = response
        .header("content-length")
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value <= 9_007_199_254_740_991);
    let body_state = response.body_state;
    let body = response.body;
    let (size_bytes, size_state) = match body_state {
        BodyState::Complete => (body.len() as u64, "measured"),
        BodyState::Skipped => declared_size.map_or((0, "unknown"), |size| (size, "declared")),
        BodyState::Truncated => declared_size
            .filter(|size| *size > body.len() as u64)
            .map_or((body.len() as u64, "partial"), |size| (size, "declared")),
    };
    let body_state_label = match body_state {
        BodyState::Complete => "complete",
        BodyState::Skipped => "skipped",
        BodyState::Truncated => "truncated",
    };
    let is_html = content_type
        .as_deref()
        .map(|value| {
            let mime = value.split(';').next().unwrap_or("").trim();
            mime.eq_ignore_ascii_case("text/html")
                || mime.eq_ignore_ascii_case("application/xhtml+xml")
        })
        .unwrap_or(true);
    if !is_html {
        let is_https = final_url.starts_with("https://");
        return Ok(CrawledPage {
            normalized_url,
            final_url,
            redirects: redirects.clone(),
            status,
            content_type,
            headers,
            response_time_ms: started.elapsed_ms(),
            size_bytes,
            size_state,
            body_state: body_state_label,
            html_evidence: None,
            custom_results: Vec::new(),
            title: None,
            description: None,
            h1: None,
            canonical: None,
            word_count: 0,
            noindex: header_noindex,
            is_html: false,
            links: Vec::new(),
            targets: Vec::new(),
            resource_targets: Vec::new(),
            sitemap_targets,
            sitemap_sources,
            sitemap_records,
            robots_records,
            content_hash: if body_state == BodyState::Complete {
                content_hash(&body)
            } else {
                String::new()
            },
            issues: evaluate_non_html(status, is_https, header_noindex, redirects.len()),
        });
    }
    if body_state == BodyState::Truncated {
        let mut issues = evaluate_non_html(
            status,
            final_url.starts_with("https://"),
            header_noindex,
            redirects.len(),
        );
        issues.push(AuditIssue {
            rule_id: "response.body_too_large",
            rule_version: "1",
            priority: "high",
            title: "Body too large to analyze",
            evidence: "HTML response transfer was truncated".to_owned(),
        });
        return Ok(CrawledPage {
            normalized_url,
            final_url,
            redirects: redirects.clone(),
            status,
            content_type,
            headers,
            response_time_ms: started.elapsed_ms(),
            size_bytes,
            size_state,
            body_state: body_state_label,
            html_evidence: None,
            custom_results: Vec::new(),
            title: None,
            description: None,
            h1: None,
            canonical: None,
            word_count: 0,
            noindex: header_noindex,
            is_html: true,
            links: Vec::new(),
            targets: Vec::new(),
            resource_targets: Vec::new(),
            sitemap_targets,
            sitemap_sources,
            sitemap_records,
            robots_records,
            content_hash: String::new(),
            issues,
        });
    }
    let source = String::from_utf8_lossy(&body);
    let before_render = started.elapsed_ms();
    let mut rendering = Value::Null;
    let mut original = None;
    let rendered = renderer
        .filter(|_| status == 200 && body_state == BodyState::Complete)
        .and_then(
            |render| match render(&final_url, &source, &response.headers) {
                Ok(page) => {
                    let raw = spider_core::extract_html(&source);
                    let preview = |value: Option<&str>| {
                        value.map(|value| value.chars().take(4096).collect::<String>())
                    };
                    rendering = json!({
                        "status": "rendered",
                        "engine": "WebKit",
                        "engineVersion": page.engine_version,
                        "originalTitle": preview(raw.title.as_deref()),
                        "originalDescription": preview(raw.description.as_deref()),
                        "originalH1": preview(raw.h1_values.first().map(String::as_str)),
                        "originalCanonical": preview(raw.canonicals.first().map(String::as_str)),
                        "originalNoindex": raw.noindex
                    });
                    original = Some(raw);
                    Some(page.html)
                }
                Err(message) => {
                    rendering = json!({"status": "failed", "engine": "WebKit", "error": message});
                    None
                }
            },
        );
    let (extract, custom_results) =
        extract_html_with_rules(rendered.as_deref().unwrap_or(&source), rules);
    let page_base = |base: Option<&str>| {
        base.and_then(|base| resolve_url(&final_url, base).ok())
            .map(|(url, _)| url)
            .unwrap_or_else(|| final_url.clone())
    };
    let base = if rendered.is_some() {
        page_base(extract.base_href.as_deref())
    } else {
        final_url.clone()
    };
    let canonical_target_redirect = extract
        .canonicals
        .first()
        .and_then(|canonical| resolve_url(&base, canonical).ok())
        .and_then(|(canonical, _)| fetcher.get(&canonical, 0, false).ok())
        .map(|response| (300..400).contains(&response.status))
        .unwrap_or(false);
    let issues = evaluate(AuditInput {
        status,
        is_https: final_url.starts_with("https://"),
        redirect_count: redirects.len(),
        header_noindex,
        canonical_target_redirect,
        extracted: &extract,
    });
    let mut links = Vec::new();
    let mut targets = Vec::new();
    let (first_links, first_base) = original.as_ref().map_or_else(
        || (&extract.links, base.clone()),
        |raw| (&raw.links, page_base(raw.base_href.as_deref())),
    );
    for raw_target in first_links {
        links.push(raw_target.clone());
        if let Ok((normalized_url, fragment)) = resolve_url(&first_base, raw_target) {
            targets.push(LinkTarget {
                raw_target: raw_target.clone(),
                normalized_url,
                fragment,
            });
        }
    }
    if original.is_some() {
        let mut discovered: std::collections::HashSet<_> = targets
            .iter()
            .map(|target| (target.normalized_url.clone(), target.fragment.clone()))
            .collect();
        let mut added = 0;
        for href in &extract.links {
            let Ok((normalized_url, fragment)) = resolve_url(&base, href) else {
                continue;
            };
            if discovered.insert((normalized_url.clone(), fragment.clone())) {
                let raw_target = fragment.as_ref().map_or_else(
                    || normalized_url.clone(),
                    |fragment| format!("{normalized_url}#{fragment}"),
                );
                links.push(raw_target.clone());
                targets.push(LinkTarget {
                    raw_target,
                    normalized_url,
                    fragment,
                });
                added += 1;
            }
        }
        rendering["renderedOnlyLinks"] = json!(added);
    }
    let resource_targets = extract
        .resources
        .iter()
        .filter_map(|resource| {
            resolve_url(&base, &resource.url)
                .ok()
                .map(|(normalized_url, fragment)| ResourceTarget {
                    raw_target: resource.url.clone(),
                    normalized_url,
                    fragment,
                    kind: resource.kind.clone(),
                })
        })
        .collect();
    let mut html_evidence = json!({
        "titles": extract.titles, "descriptions": extract.descriptions,
        "h1": extract.h1_values, "h2": extract.h2_values,
        "canonicals": extract.canonicals, "language": extract.language, "baseHref": extract.base_href,
        "metaRobots": extract.meta_robots, "metaKeywords": extract.meta_keywords
    });
    if !rendering.is_null() {
        html_evidence["rendering"] = rendering;
    }
    Ok(CrawledPage {
        normalized_url,
        final_url,
        redirects: redirects.clone(),
        status,
        content_type,
        headers,
        response_time_ms: if renderer.is_some() {
            before_render
        } else {
            started.elapsed_ms()
        },
        size_bytes,
        size_state,
        body_state: body_state_label,
        custom_results,
        html_evidence: Some(html_evidence),
        title: extract.title,
        description: extract.description,
        h1: extract.h1_values.first().cloned(),
        canonical: extract.canonicals.first().cloned(),
        word_count: extract.word_count,
        noindex: extract.noindex || original.is_some_and(|raw| raw.noindex),
        is_html: true,
        links,
        targets,
        resource_targets,
        sitemap_targets,
        sitemap_sources,
        sitemap_records,
        robots_records,
        content_hash: extract.content_hash,
        issues,
    })
}

fn enforce_robots_with_mode(
    fetcher: &mut dyn Fetcher,
    target: &str,
    report: bool,
    product: &str,
) -> Result<(Vec<String>, Value), String> {
    let target = reqwest::Url::parse(target).map_err(|error| error.to_string())?;
    let mut robots_url = target
        .join("/robots.txt")
        .map_err(|error| error.to_string())?;
    let mut visited = std::collections::HashSet::new();
    // Five redirects are supported, including a different authority. WISP
    // remains the destination-policy boundary for every connection.
    for hop in 0..=5 {
        if !visited.insert(robots_url.to_string()) {
            return Err("robots.txt redirect loop; crawl deferred".to_owned());
        }
        let response = fetcher
            .get(robots_url.as_str(), usize::MAX, false)
            .map_err(|error| format!("robots.txt unavailable; crawl deferred: {}", error))?;
        let status = response.status;
        if (300..400).contains(&status) {
            if hop == 5 {
                return Err("robots.txt exceeds five redirects; crawl deferred".to_owned());
            }
            let location = response.header("location").ok_or_else(|| {
                "robots.txt redirect has no valid Location; crawl deferred".to_owned()
            })?;
            let next = robots_url
                .join(location)
                .map_err(|error| error.to_string())?;
            robots_url = reqwest::Url::parse(
                &normalize_url(next.as_str()).map_err(|error| error.to_string())?,
            )
            .map_err(|error| error.to_string())?;
            continue;
        }
        if (400..500).contains(&status) && status != 429 {
            return Ok((
                Vec::new(),
                json!({"url": robots_url.to_string(), "status": status, "groups": [], "sitemaps": []}),
            ));
        }
        if !(200..300).contains(&status) {
            return Err(format!("robots.txt returned {status}; crawl deferred"));
        }
        if response.body_state == BodyState::Truncated {
            return Err("robots.txt transfer incomplete; crawl deferred".into());
        }
        let robots = Robots::parse(&String::from_utf8_lossy(&response.body));
        let mut path = target.path().to_owned();
        if let Some(query) = target.query() {
            path.push('?');
            path.push_str(query);
        }
        let decision = robots.decide(product, &path);
        if !decision.allowed && !report {
            return Err(format!(
                "Blocked by robots.txt: {}",
                decision.matched.map_or("", |rule| rule.path.as_str())
            ));
        }
        let groups = robots.groups.iter().map(|group| json!({
            "agents": group.agents,
            "rules": group.rules.iter().map(|rule| json!({"allow": rule.allow, "path": rule.path})).collect::<Vec<_>>()
        })).collect::<Vec<_>>();
        return Ok((
            robots.sitemaps.clone(),
            json!({"url": robots_url.to_string(), "status": status, "groups": groups, "sitemaps": robots.sitemaps, "allowed": decision.allowed, "matchedRule": decision.matched.map(|rule| rule.path.as_str()), "mode": if report { "report" } else { "respect" }}),
        ));
    }
    Err("robots.txt redirect limit reached; crawl deferred".to_owned())
}

fn fetch_sitemap_bundle(fetcher: &mut dyn Fetcher, sitemap_url: &str) -> (Vec<Value>, Vec<String>) {
    let mut pending = std::collections::VecDeque::from([sitemap_url.to_owned()]);
    let mut visited = std::collections::HashSet::new();
    let mut redirect_depths = std::collections::HashMap::new();
    let mut records = Vec::new();
    let mut pages = Vec::new();
    while let Some(url) = pending.pop_front() {
        if !visited.insert(url.clone()) {
            continue;
        }
        let response = match fetcher.get(&url, usize::MAX, false) {
            Ok(response) => response,
            Err(_) => {
                records.push(json!({"url":url,"type":"error","status":0,"entries":[]}));
                continue;
            }
        };
        let status = response.status;
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let hops = *redirect_depths.get(&url).unwrap_or(&0usize);
            let target = response
                .header("location")
                .and_then(|location| reqwest::Url::parse(&response.url).ok()?.join(location).ok())
                .and_then(|next| normalize_url(next.as_str()).ok());
            if let Some(next) = target.filter(|next| hops < 10 && !visited.contains(next)) {
                records.push(json!({"url":url,"type":"redirect","status":status,"entries":[]}));
                redirect_depths.insert(next.clone(), hops + 1);
                pending.push_front(next);
            } else {
                records.push(json!({"url":url,"type":"error","status":status,"entries":[]}));
            }
            continue;
        }
        let entries = if (200..300).contains(&status) && response.body_state == BodyState::Complete
        {
            sitemap_entries(&String::from_utf8_lossy(&response.body), usize::MAX).ok()
        } else {
            None
        };
        let Some((kind, entries)) = entries else {
            records.push(json!({"url":url,"type":"error","status":status,"entries":[]}));
            continue;
        };
        let locations = entries
            .iter()
            .map(|entry| entry.url.clone())
            .collect::<Vec<_>>();
        records.push(json!({"url":url,"type":kind,"status":status,"entries":entries.iter().map(|entry|json!({"url":entry.url,"lastModified":entry.last_modified,"priority":entry.priority,"changeFrequency":entry.change_frequency})).collect::<Vec<_>>()}));
        if kind == "index" {
            pending.extend(locations);
        } else {
            pages.extend(locations);
        }
    }
    (records, pages)
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub fn fetch_proof(url: &str, insecure_test_certificate: bool) -> Result<(u16, usize), String> {
    let normalized = normalize_url(url).map_err(|error| error.to_string())?;
    let reply =
        NativeFetcher::new(insecure_test_certificate)?.get(&normalized, usize::MAX, true)?;
    if reply.body_state == BodyState::Truncated {
        return Err("response transfer incomplete".to_owned());
    }
    Ok((reply.status, reply.body.len()))
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub fn run_stdio() {
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    let mut fetchers = FetcherCache::<NativeFetcher>::default();
    loop {
        let mut line = String::new();
        match input.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let results = match CommandEnvelope::parse(&line) {
            Ok(command)
                if command.command == "crawl.start"
                    && command.payload.get("transport").and_then(Value::as_str)
                        == Some("extension") =>
            {
                let mut fetcher = ExtensionFetcher::new(
                    &mut input,
                    &mut stdout,
                    command.request_id.clone(),
                    command
                        .payload
                        .get("userAgent")
                        .and_then(Value::as_str)
                        .unwrap_or("Spider/0.1 (technical SEO crawler)")
                        .to_owned(),
                );
                crawl_seed_with_fetcher(&command, &mut fetcher)
            }
            Ok(command)
                if command.command == "runtime.fetch_proof"
                    && command.payload.get("transport").and_then(Value::as_str)
                        == Some("extension") =>
            {
                let url = command
                    .payload
                    .get("url")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let mut fetcher = ExtensionFetcher::new(
                    &mut input,
                    &mut stdout,
                    command.request_id.clone(),
                    "Spider/0.1 (technical SEO crawler)".to_owned(),
                );
                match normalize_url(url).map_err(|error| error.to_string()).and_then(|url| fetcher.get(&url, usize::MAX, true)) {
                    Ok(reply) if reply.body_state != BodyState::Truncated => vec![serde_json::to_value(event(Some(command.request_id), "runtime.fetch_completed", json!({"status":reply.status, "bodyLength":reply.body.len()}))).expect("serializable")],
                    Ok(_) => vec![serde_json::to_value(event(Some(command.request_id), "runtime.error", json!({"code":"FETCH_PROOF_FAILED", "message":"response transfer incomplete"}))).expect("serializable")],
                    Err(error) => vec![serde_json::to_value(event(Some(command.request_id), "runtime.error", json!({"code":"FETCH_PROOF_FAILED", "message":error}))).expect("serializable")],
                }
            }
            Ok(command) if command.command == "custom.preview_page" => {
                let agent = command.payload["userAgent"]
                    .as_str()
                    .unwrap_or("Spider/0.1 (technical SEO crawler)");
                let result = if command.payload["transport"] == "extension" {
                    let mut fetcher = ExtensionFetcher::new(
                        &mut input,
                        &mut stdout,
                        command.request_id.clone(),
                        agent.to_owned(),
                    );
                    preview_page_with_fetcher(&command.payload, &mut fetcher)
                } else {
                    fetchers
                        .get(agent, |agent| {
                            NativeFetcher::new_with_user_agent(false, agent)
                        })
                        .and_then(|fetcher| preview_page_with_fetcher(&command.payload, fetcher))
                };
                preview_message(&command, result)
            }
            Ok(command) if command.command == "crawl.start" => {
                let agent = command
                    .payload
                    .get("userAgent")
                    .and_then(Value::as_str)
                    .unwrap_or("Spider/0.1 (technical SEO crawler)");
                if user_agent_product(agent).is_none() {
                    response(&command)
                } else {
                    match fetchers.get(agent, |agent| {
                        NativeFetcher::new_with_user_agent(false, agent)
                    }) {
                        Ok(fetcher) => crawl_seed_with_fetcher(&command, fetcher),
                        Err(error) => vec![
                            serde_json::to_value(event(
                                Some(command.request_id),
                                "runtime.error",
                                json!({"code":"FETCH_FAILED","message":error}),
                            ))
                            .expect("serializable"),
                        ],
                    }
                }
            }
            Ok(command) => response(&command),
            Err(error) => vec![
                serde_json::to_value(event(
                    None,
                    "runtime.error",
                    json!({"code":"PROTOCOL_INVALID", "message": error.to_string()}),
                ))
                .expect("serializable"),
            ],
        };
        for result in results {
            if write_result(result, &mut input, &mut stdout).is_err() {
                return;
            }
        }
    }
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
const PAGE_CHUNK_BYTES: usize = 256 * 1024;

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
fn write_result<R: BufRead, W: Write>(
    mut result: Value,
    input: &mut R,
    output: &mut W,
) -> io::Result<()> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    if result["event"] == "crawl.page_completed" {
        let bytes = serde_json::to_vec(&result["payload"])?;
        if bytes.len() > MAX_MESSAGE_BYTES / 2 {
            let page = &result["payload"];
            let request_id = result["requestId"].as_str().unwrap_or_default();
            for (index, bytes) in bytes.chunks(PAGE_CHUNK_BYTES).enumerate() {
                let chunk = event(
                    Some(request_id.into()),
                    "crawl.page_chunk",
                    json!({
                        "crawlId":page["crawlId"], "urlId":page["urlId"], "claimToken":page["claimToken"],
                        "engineRequestId":request_id, "chunkIndex":index, "data":STANDARD.encode(bytes)
                    }),
                );
                writeln!(output, "{}", serde_json::to_string(&chunk)?)?;
                output.flush()?;
                let mut line = String::new();
                input.read_line(&mut line)?;
                let ack = CommandEnvelope::parse(line.trim_end())
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
                if ack.command != "crawl.page_chunk_ack"
                    || ack.payload["engineRequestId"] != request_id
                    || ack.payload["chunkIndex"] != index
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Invalid page chunk acknowledgement",
                    ));
                }
            }
            result["payload"] = json!({"crawlId":page["crawlId"], "urlId":page["urlId"], "claimToken":page["claimToken"], "chunkCount":bytes.len().div_ceil(PAGE_CHUNK_BYTES)});
        }
    }
    writeln!(output, "{result}")?;
    output.flush()
}

#[cfg(test)]
mod tests {
    #[test]
    fn http_runtime_is_reused_and_agent_changes_replace_request_identity() {
        let mut created = 0;
        let mut cache = FetcherCache::<String>::default();
        for _ in 0..100 {
            assert_eq!(
                cache
                    .get("Spider/1", |agent| {
                        created += 1;
                        Ok(agent.to_owned())
                    })
                    .unwrap(),
                "Spider/1"
            );
        }
        assert_eq!(created, 1);
        assert_eq!(
            cache
                .get("AuditBot/2", |agent| {
                    created += 1;
                    Ok(agent.to_owned())
                })
                .unwrap(),
            "AuditBot/2"
        );
        assert_eq!(created, 2);
        assert!(
            cache
                .get("BadAgent", |_| Err("Invalid header".into()))
                .is_err()
        );
        assert_eq!(
            cache
                .get("AuditBot/2", |agent| {
                    created += 1;
                    Ok(agent.to_owned())
                })
                .unwrap(),
            "AuditBot/2"
        );
        assert_eq!(created, 3);
    }
    #[test]
    fn header_directives_merge_repeated_fields_and_respect_agent_scope() {
        for (values, expected) in [
            (vec!["follow", "noindex"], true),
            (vec!["Googlebot: none"], true),
            (vec!["OtherBot: noindex, follow"], false),
            (vec!["max-image-preview:none"], false),
            (vec!["unavailable_after: 25 Jun 2030, noindex"], true),
        ] {
            assert_eq!(
                headers_noindex(
                    &values
                        .into_iter()
                        .map(|value| ("X-Robots-Tag".into(), value.into()))
                        .collect::<Vec<_>>()
                ),
                expected
            );
        }
    }
    #[test]
    fn large_page_transfer_is_bounded_acknowledged_and_lossless() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let page = json!({"crawlId":"crawl", "urlId":"url", "claimToken":"claim", "sitemapTargets":(0..10_050).map(|i| json!({"rawTarget":format!("https://example.test/page-{i}"), "normalizedUrl":format!("https://example.test/page-{i}"), "fragment":null})).collect::<Vec<_>>(), "title":"Unicode 🕷️"});
        let bytes = serde_json::to_vec(&page).unwrap();
        assert!(bytes.len() > MAX_MESSAGE_BYTES);
        let acknowledgements = (0..bytes.len().div_ceil(PAGE_CHUNK_BYTES)).map(|index| json!({"version":PROTOCOL_VERSION, "requestId":"ack", "command":"crawl.page_chunk_ack", "payload":{"engineRequestId":"source", "chunkIndex":index}}).to_string() + "\n").collect::<String>();
        let mut output = Vec::new();
        write_result(
            serde_json::to_value(event(
                Some("source".into()),
                "crawl.page_completed",
                page.clone(),
            ))
            .unwrap(),
            &mut io::Cursor::new(acknowledgements),
            &mut output,
        )
        .unwrap();
        let mut reconstructed = Vec::new();
        let lines = String::from_utf8(output).unwrap();
        for line in lines.lines() {
            assert!(line.len() < MAX_MESSAGE_BYTES);
            let value: Value = serde_json::from_str(line).unwrap();
            if value["event"] == "crawl.page_chunk" {
                reconstructed.extend(
                    STANDARD
                        .decode(value["payload"]["data"].as_str().unwrap())
                        .unwrap(),
                );
            } else {
                assert_eq!(value["event"], "crawl.page_completed");
                assert!(value["payload"]["chunkCount"].as_u64().unwrap() > 1);
            }
        }
        assert_eq!(
            serde_json::from_slice::<Value>(&reconstructed).unwrap(),
            page
        );
        assert!(
            write_result(
                serde_json::to_value(event(Some("source".into()), "crawl.page_completed", page))
                    .unwrap(),
                &mut io::Cursor::new(""),
                &mut Vec::new()
            )
            .is_err()
        );
    }
    use super::*;
    use crate::fetch::FetchReply;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::io::Read;
    use std::net::TcpListener;
    use std::thread;
    use std::time::Duration;

    #[test]
    fn extension_fetch_stream_preserves_robots_and_page_extraction() {
        let id = "123e4567-e89b-12d3-a456-426614174000";
        let make = |command: &str, number: u8, payload: Value| {
            json!({"version": PROTOCOL_VERSION, "requestId": id, "command": command,
                "payload": {"fetchId":format!("{id}:{number}"), "url":payload["url"], "status":payload["status"], "headers":payload["headers"], "data":payload["data"], "bodyState":payload["bodyState"]}}).to_string()
        };
        let commands = [
            make(
                "network.fetch_meta",
                1,
                json!({"url":"https://example.com/robots.txt", "status":200, "headers":[]}),
            ),
            make(
                "network.fetch_chunk",
                1,
                json!({"data":STANDARD.encode(b"User-agent: *\nAllow: /")}),
            ),
            make("network.fetch_end", 1, json!({"bodyState":"complete"})),
            make(
                "network.fetch_meta",
                2,
                json!({"url":"https://example.com/", "status":200, "headers":[{"name":"content-type","value":"text/html"}]}),
            ),
            make(
                "network.fetch_chunk",
                2,
                json!({"data":STANDARD.encode(b"<title>Extension page</title><h1>Hello</h1>")}),
            ),
            make("network.fetch_end", 2, json!({"bodyState":"complete"})),
        ];
        let mut input = io::Cursor::new(format!("{}\n", commands.join("\n")));
        let mut output = Vec::new();
        let mut fetcher = ExtensionFetcher::new(
            &mut input,
            &mut output,
            id.to_owned(),
            "Spider/0.1 (technical SEO crawler)".to_owned(),
        );
        let page =
            crawl_page_with_fetcher("https://example.com/", &mut Vec::new(), true, &mut fetcher)
                .unwrap();
        assert_eq!(page.title.as_deref(), Some("Extension page"));
        let evidence = page.html_evidence.as_ref().unwrap();
        assert_eq!(evidence["titles"], json!(["Extension page"]));
        assert_eq!(evidence["h1"], json!(["Hello"]));
        assert_eq!(evidence["h2"], json!([]));
        assert_eq!(page.word_count, 1);
        assert_eq!(page.robots_records[0]["status"], 200);
        let requests = String::from_utf8(output).unwrap();
        assert!(requests.contains("network.fetch_requested"));
        assert!(requests.contains("https://example.com/robots.txt"));
    }

    fn fixture<P: AsRef<str> + Send + 'static, H: AsRef<str> + Send + 'static>(
        responses: Vec<(P, u16, H, String)>,
    ) -> (String, thread::JoinHandle<()>) {
        fixture_with_user_agent(responses, "Spider/0.1")
    }

    fn fixture_with_user_agent<P: AsRef<str> + Send + 'static, H: AsRef<str> + Send + 'static>(
        responses: Vec<(P, u16, H, String)>,
        user_agent: &'static str,
    ) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let origin_for_server = origin.clone();
        let server = thread::spawn(move || {
            for (expected_path, status, headers, body) in responses {
                let expected_path = expected_path.as_ref();
                let headers = headers.as_ref().replace("{origin}", &origin_for_server);
                let body = body.replace("{origin}", &origin_for_server);
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    stream.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                    assert!(request.len() < 16_384);
                }
                let request = String::from_utf8(request).unwrap();
                assert!(
                    request.starts_with(&format!("GET {expected_path} HTTP/1.1\r\n")),
                    "{request}"
                );
                assert!(
                    request
                        .to_ascii_lowercase()
                        .contains(&format!("user-agent: {}", user_agent.to_ascii_lowercase())),
                    "{request}"
                );
                write!(stream, "HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}", body.len()).unwrap();
            }
        });
        (origin, server)
    }

    #[test]
    fn disallowed_seed_is_not_fetched() {
        let (origin, server) = fixture(vec![(
            "/robots.txt",
            200,
            "",
            "User-agent: *\nDisallow: /private".into(),
        )]);
        let result = crawl_page(&format!("{origin}/private"));
        assert_eq!(
            result.err().as_deref(),
            Some("Blocked by robots.txt: /private")
        );
        server.join().unwrap();
    }

    #[test]
    fn custom_user_agent_changes_header_and_robots_group() {
        let (origin, server) = fixture_with_user_agent(
            vec![
                (
                    "/robots.txt",
                    200,
                    "",
                    "User-agent: Spider\nDisallow: /page\nUser-agent: AuditBot\nAllow: /page"
                        .into(),
                ),
                (
                    "/page",
                    200,
                    "Content-Type: text/html\r\n",
                    "<title>Allowed</title>".into(),
                ),
            ],
            "AuditBot/2.0",
        );
        let command = CommandEnvelope {
            version: PROTOCOL_VERSION.to_owned(),
            request_id: "custom-agent".into(),
            command: "crawl.start".into(),
            payload: json!({"crawlId":"crawl", "urlId":"url", "claimToken":"claim", "seedUrl":format!("{origin}/page"), "userAgent":"AuditBot/2.0"}),
        };
        let events = crawl_seed(&command);
        assert_eq!(events[0]["event"], "crawl.page_completed");
        assert_eq!(events[0]["payload"]["title"], "Allowed");
        server.join().unwrap();
    }

    #[test]
    fn image_response_is_stored_without_html_only_audits() {
        let (origin, server) = fixture(vec![
            ("/robots.txt", 404, "", String::new()),
            (
                "/image.png",
                200,
                "Content-Type: image/png\r\n",
                "not HTML <a href='/wrong'>".into(),
            ),
        ]);
        let page = crawl_page(&format!("{origin}/image.png")).unwrap();
        assert_eq!(page.content_type.as_deref(), Some("image/png"));
        assert!(!page.is_html);
        assert!(page.html_evidence.is_none());
        assert!(page.links.is_empty());
        assert!(page.resource_targets.is_empty());
        assert!(
            page.issues
                .iter()
                .all(|issue| !issue.rule_id.starts_with("metadata.")
                    && !issue.rule_id.starts_with("headings.")
                    && !issue.rule_id.starts_with("canonical."))
        );
        assert_eq!(page.word_count, 0);
        server.join().unwrap();
    }

    #[test]
    fn response_limit_keeps_metadata_for_large_html_and_non_html() {
        struct SizedFetcher {
            body_len: usize,
            content_type: &'static str,
            body_state: BodyState,
        }
        impl Fetcher for SizedFetcher {
            fn get(
                &mut self,
                url: &str,
                max_bytes: usize,
                metadata_only_non_html: bool,
            ) -> Result<FetchReply, String> {
                if url.ends_with("/robots.txt") {
                    return Ok(FetchReply {
                        url: url.to_owned(),
                        status: 404,
                        headers: Vec::new(),
                        body: Vec::new(),
                        body_state: BodyState::Complete,
                    });
                }
                assert_eq!(max_bytes, usize::MAX);
                assert!(metadata_only_non_html);
                Ok(FetchReply {
                    url: url.to_owned(),
                    status: 200,
                    headers: vec![
                        ("content-type".to_owned(), self.content_type.to_owned()),
                        ("content-length".to_owned(), "62914560".to_owned()),
                    ],
                    body: vec![0; self.body_len],
                    body_state: self.body_state,
                })
            }
        }
        let url = "https://example.com/large";
        let page = crawl_page_with_fetcher(
            url,
            &mut Vec::new(),
            false,
            &mut SizedFetcher {
                body_len: 0,
                content_type: "image/png",
                body_state: BodyState::Skipped,
            },
        )
        .unwrap();
        assert_eq!(page.size_bytes, 60 * 1024 * 1024);
        assert_eq!(page.size_state, "declared");
        assert_eq!(page.body_state, "skipped");
        assert_eq!(page.status, 200);
        let page = crawl_page_with_fetcher(
            url,
            &mut Vec::new(),
            false,
            &mut SizedFetcher {
                body_len: 50 * 1024 * 1024 + 1,
                content_type: "text/html",
                body_state: BodyState::Truncated,
            },
        )
        .unwrap();
        assert_eq!(page.size_state, "declared");
        assert_eq!(page.body_state, "truncated");
        assert_eq!(page.issues[0].rule_id, "response.body_too_large");
    }

    #[test]
    fn native_fetcher_skips_declared_large_binary_body() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/large.png", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                stream.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: 62914560\r\nConnection: close\r\n\r\n").unwrap();
        });
        let reply = NativeFetcher::new(false)
            .unwrap()
            .get(&url, usize::MAX, true)
            .unwrap();
        assert_eq!(reply.status, 200);
        assert_eq!(reply.body_state, BodyState::Skipped);
        assert!(reply.body.is_empty());
        assert_eq!(reply.header("content-length"), Some("62914560"));
        server.join().unwrap();
    }

    #[test]
    fn unavailable_robots_allows_page_and_preserves_fetch_result() {
        let (origin, server) = fixture(vec![
            ("/robots.txt", 404, "", String::new()),
            (
                "/page",
                200,
                "Content-Type: text/html\r\n",
                "<title>Allowed</title>".into(),
            ),
        ]);
        let page = crawl_page(&format!("{origin}/page")).unwrap();
        assert_eq!(page.title.as_deref(), Some("Allowed"));
        assert_eq!(page.status, 200);
        server.join().unwrap();
    }

    #[test]
    fn robots_sitemap_locations_are_discovered_before_page_result() {
        let (origin, server) = fixture(vec![
            (
                "/robots.txt",
                200,
                "",
                "User-agent: *\nSitemap: {origin}/sitemap.xml".into(),
            ),
            (
                "/sitemap.xml",
                200,
                "Content-Type: application/xml\r\n",
                "<urlset><url><loc>{origin}/from-sitemap</loc></url></urlset>".into(),
            ),
            ("/page", 200, "", "<title>Allowed</title>".into()),
        ]);
        let page = crawl_page(&format!("{origin}/page")).unwrap();
        assert_eq!(page.sitemap_targets.len(), 1);
        assert_eq!(
            page.sitemap_targets[0].normalized_url,
            format!("{origin}/from-sitemap")
        );
        assert_eq!(page.robots_records.len(), 1);
        assert_eq!(page.robots_records[0]["status"], 200);
        server.join().unwrap();
    }

    #[test]
    fn sitemap_index_is_followed_to_page_locations() {
        let (origin, server) = fixture(vec![
            (
                "/robots.txt",
                200,
                "",
                "User-agent: *\nSitemap: {origin}/index.xml".into(),
            ),
            (
                "/index.xml",
                200,
                "",
                "<sitemapindex><sitemap><loc>{origin}/child.xml</loc></sitemap></sitemapindex>"
                    .into(),
            ),
            (
                "/child.xml",
                200,
                "",
                "<urlset><url><loc>{origin}/from-index</loc></url></urlset>".into(),
            ),
            ("/page", 200, "", "<title>Allowed</title>".into()),
        ]);
        let page = crawl_page(&format!("{origin}/page")).unwrap();
        assert_eq!(
            page.sitemap_targets
                .iter()
                .map(|item| item.normalized_url.as_str())
                .collect::<Vec<_>>(),
            vec![format!("{origin}/from-index")]
        );
        server.join().unwrap();
    }

    #[test]
    fn server_failure_and_rate_limit_defer_page_fetch() {
        for status in [503, 429] {
            let (origin, server) = fixture(vec![("/robots.txt", status, "", String::new())]);
            let error = crawl_page(&format!("{origin}/page")).err().unwrap();
            assert!(error.contains("crawl deferred"));
            assert!(error.contains(&status.to_string()));
            server.join().unwrap();
        }
    }

    #[test]
    fn redirected_robots_still_applies_to_original_target() {
        let (origin, server) = fixture(vec![
            (
                "/robots.txt",
                302,
                "Location: /policy.txt\r\n",
                String::new(),
            ),
            (
                "/policy.txt",
                200,
                "",
                "User-agent: Spider\nDisallow: /page".into(),
            ),
        ]);
        assert_eq!(
            crawl_page(&format!("{origin}/page")).err().as_deref(),
            Some("Blocked by robots.txt: /page")
        );
        server.join().unwrap();
    }

    #[test]
    fn oversized_redirected_html_robots_does_not_block_page_fetch() {
        let prefix = "<!doctype html><html><body>";
        let body = format!("{prefix}{}", "x".repeat(512 * 1024 + 1 - prefix.len()));
        let (origin, server) = fixture(vec![
            ("/robots.txt", 308, "Location: /homepage\r\n", String::new()),
            ("/homepage", 200, "Content-Type: text/html\r\n", body),
            (
                "/page",
                200,
                "Content-Type: text/html\r\n",
                "<title>Fetched page</title><h1>Page</h1>".into(),
            ),
        ]);
        let page = crawl_page(&format!("{origin}/page")).unwrap();
        assert_eq!(page.status, 200);
        assert_eq!(page.title.as_deref(), Some("Fetched page"));
        server.join().unwrap();
    }

    #[test]
    fn oversized_robots_keeps_complete_rules_without_inventing_cutoff_rules() {
        let prefix = "User-agent: Spider\nDisallow: /blocked\n";
        let cutoff = "Disallow: /open";
        let padding = 512 * 1024 - cutoff.len() - prefix.len() - 2;
        let body = format!("{prefix}#{}\n{cutoff}-more", "x".repeat(padding));
        let (origin, server) = fixture(vec![("/robots.txt", 200, "", body.clone())]);
        assert_eq!(
            crawl_page(&format!("{origin}/blocked")).err().as_deref(),
            Some("Blocked by robots.txt: /blocked")
        );
        server.join().unwrap();
        let (origin, server) = fixture(vec![
            ("/robots.txt", 200, "", body),
            (
                "/open",
                200,
                "Content-Type: text/html\r\n",
                "<title>Allowed</title>".into(),
            ),
        ]);
        assert_eq!(
            crawl_page(&format!("{origin}/open"))
                .unwrap()
                .title
                .as_deref(),
            Some("Allowed")
        );
        server.join().unwrap();
    }

    #[test]
    fn robots_redirect_loop_defers_page_fetch() {
        let (origin, server) = fixture(vec![(
            "/robots.txt",
            302,
            "Location: /robots.txt\r\n",
            String::new(),
        )]);
        assert!(
            crawl_page(&format!("{origin}/page"))
                .err()
                .unwrap()
                .contains("redirect loop")
        );
        server.join().unwrap();
    }

    #[test]
    fn page_redirect_chain_preserves_order_and_removes_fragments() {
        let (origin, server) = fixture(vec![
            ("/robots.txt", 404, "", String::new()),
            ("/start", 302, "Location: next#anchor\r\n", String::new()),
            ("/robots.txt", 404, "", String::new()),
            ("/next", 301, "Location: /final?query=1\r\n", String::new()),
            ("/robots.txt", 404, "", String::new()),
            ("/final?query=1", 200, "", "<title>Final</title>".into()),
        ]);
        let page = crawl_page(&format!("{origin}/start")).unwrap();
        assert_eq!(page.normalized_url, format!("{origin}/start"));
        assert_eq!(page.final_url, format!("{origin}/final?query=1"));
        assert_eq!(page.redirects.len(), 2);
        assert_eq!(page.redirects[0].status, 302);
        assert_eq!(page.redirects[0].hop, 1);
        assert_eq!(page.redirects[0].to_url, format!("{origin}/next"));
        assert_eq!(page.redirects[1].from_url, page.redirects[0].to_url);
        assert_eq!(page.redirects[1].status, 301);
        assert_eq!(page.redirects[1].hop, 2);
        assert_eq!(page.title.as_deref(), Some("Final"));
        server.join().unwrap();
    }

    #[test]
    fn response_header_noindex_becomes_audited_issue() {
        let (origin, server) = fixture(vec![
            ("/robots.txt", 404, "", String::new()),
            (
                "/page",
                200,
                "X-Robots-Tag: noindex\r\n",
                "<title>Page</title><h1>Page</h1>".into(),
            ),
        ]);
        let page = crawl_page(&format!("{origin}/page")).unwrap();
        assert!(
            page.issues
                .iter()
                .any(|issue| issue.rule_id == "directives.header_noindex"
                    && issue.evidence == "x-robots-tag noindex")
        );
        server.join().unwrap();
    }

    #[test]
    fn effective_indexability_includes_http_errors_and_header_directives() {
        for (status, header, expected_reason) in [
            (404, "", "HTTP 404"),
            (503, "", "HTTP 503"),
            (200, "noindex", "X-Robots-Tag noindex"),
            (200, "none", "X-Robots-Tag noindex"),
        ] {
            struct IndexFetcher(u16, &'static str);
            impl Fetcher for IndexFetcher {
                fn get(&mut self, url: &str, _: usize, _: bool) -> Result<FetchReply, String> {
                    Ok(FetchReply {
                        url: url.into(),
                        status: if url.ends_with("robots.txt") {
                            404
                        } else {
                            self.0
                        },
                        headers: vec![
                            ("content-type".into(), "text/html".into()),
                            ("x-robots-tag".into(), self.1.into()),
                        ],
                        body: b"<title>Fixture</title><h1>Fixture</h1>".to_vec(),
                        body_state: BodyState::Complete,
                    })
                }
            }
            let command = CommandEnvelope {
                version: PROTOCOL_VERSION.into(),
                request_id: "index-test".into(),
                command: "crawl.start".into(),
                payload: json!({"crawlId":"crawl", "urlId":"url", "claimToken":"claim", "seedUrl":"https://example.test/", "depth":1}),
            };
            let response = crawl_seed_with_fetcher(&command, &mut IndexFetcher(status, header));
            if status == 503 {
                assert_eq!(response[0]["event"], "crawl.page_failed");
                continue;
            }
            assert_eq!(response[0]["payload"]["indexability"], "non_indexable");
            assert_eq!(
                response[0]["payload"]["indexabilityReason"],
                expected_reason
            );
        }
    }

    #[test]
    fn canonical_target_redirect_becomes_audited_issue() {
        let (origin, server) = fixture(vec![
            ("/robots.txt", 404, "", String::new()),
            (
                "/page",
                200,
                "",
                "<title>Page</title><h1>Page</h1><link rel=canonical href=/redirect>".into(),
            ),
            ("/redirect", 301, "Location: /final\r\n", String::new()),
        ]);
        let page = crawl_page(&format!("{origin}/page")).unwrap();
        assert!(
            page.issues
                .iter()
                .any(|issue| issue.rule_id == "canonical.target_redirect")
        );
        server.join().unwrap();
    }

    #[test]
    fn page_redirect_destination_must_pass_robots() {
        let (origin, server) = fixture(vec![
            ("/robots.txt", 404, "", String::new()),
            ("/start", 307, "Location: /private\r\n", String::new()),
            (
                "/robots.txt",
                200,
                "",
                "User-agent: *\nDisallow: /private".into(),
            ),
        ]);
        assert_eq!(
            crawl_page(&format!("{origin}/start")).err().as_deref(),
            Some("Blocked by robots.txt: /private")
        );
        server.join().unwrap();
    }

    #[test]
    fn page_redirect_rejects_loops_unsupported_schemes_and_missing_location() {
        for (headers, expected) in [
            ("Location: /start#fragment\r\n", "redirect loop"),
            ("Location: file:///tmp/secret\r\n", "only http and https"),
            ("", "no valid Location"),
        ] {
            let (origin, server) = fixture(vec![
                ("/robots.txt", 404, "", String::new()),
                ("/start", 308, headers, String::new()),
            ]);
            assert!(
                crawl_page(&format!("{origin}/start"))
                    .err()
                    .unwrap()
                    .contains(expected)
            );
            server.join().unwrap();
        }
    }

    #[test]
    fn accepts_ten_redirects_but_rejects_eleven() {
        for excessive in [false, true] {
            let mut responses = Vec::new();
            for index in 0..=10 {
                responses.push(("/robots.txt".to_owned(), 404, String::new(), String::new()));
                let redirect = index < 10 || excessive;
                responses.push((
                    format!("/r{index}"),
                    if redirect { 303 } else { 200 },
                    if redirect {
                        format!("Location: /r{}\r\n", index + 1)
                    } else {
                        String::new()
                    },
                    String::new(),
                ));
            }
            let (origin, server) = fixture(responses);
            let result = crawl_page(&format!("{origin}/r0"));
            if excessive {
                assert!(result.err().unwrap().contains("ten redirect steps"));
            } else {
                assert_eq!(result.unwrap().redirects.len(), 10);
            }
            server.join().unwrap();
        }
    }

    #[test]
    fn failed_seed_emits_crawl_identity_and_partial_redirect_evidence() {
        let (origin, server) = fixture(vec![
            ("/robots.txt", 404, "", String::new()),
            (
                "/start",
                302,
                "Location: /start#fragment\r\n",
                String::new(),
            ),
        ]);
        let command = CommandEnvelope {
            version: PROTOCOL_VERSION.to_owned(),
            request_id: "request".to_owned(),
            command: "crawl.start".to_owned(),
            payload: json!({"crawlId":"crawl", "urlId":"url", "claimToken":"claim", "seedUrl":format!("{origin}/start")}),
        };
        let events = crawl_seed(&command);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["event"], "crawl.page_failed");
        assert_eq!(events[0]["requestId"], "request");
        assert_eq!(events[0]["payload"]["crawlId"], "crawl");
        assert_eq!(events[0]["payload"]["code"], "REDIRECT_LOOP");
        assert_eq!(
            events[0]["payload"]["redirects"].as_array().unwrap().len(),
            1
        );
        assert_eq!(events[0]["payload"]["finalUrl"], format!("{origin}/start"));
        server.join().unwrap();
    }
    #[test]
    fn robots_modes_skip_download_or_report_without_blocking() {
        let (origin, server) = fixture(vec![(
            "/blocked",
            200,
            "Content-Type: text/html\r\n",
            "<title>Ignored</title>".into(),
        )]);
        let mut fetcher = NativeFetcher::new(false).unwrap();
        let page = crawl_page_with_policy(
            &format!("{origin}/blocked"),
            &mut Vec::new(),
            true,
            &mut fetcher,
            "ignore",
            "Spider",
        )
        .unwrap();
        assert!(page.robots_records.is_empty());
        assert_eq!(page.title.as_deref(), Some("Ignored"));
        server.join().unwrap();
        let (origin, server) = fixture(vec![
            (
                "/robots.txt",
                200,
                "",
                "User-agent: *\nDisallow: /blocked".into(),
            ),
            (
                "/blocked",
                200,
                "Content-Type: text/html\r\n",
                "<title>Reported</title>".into(),
            ),
        ]);
        let command = CommandEnvelope {
            version: spider_protocol::PROTOCOL_VERSION.into(),
            request_id: "robots-mode-test".into(),
            command: "crawl.start".into(),
            payload: json!({"crawlId":"crawl","urlId":"url","claimToken":"claim","seedUrl":format!("{origin}/blocked"),"robotsMode":"report"}),
        };
        let events = crawl_seed_with_fetcher(&command, &mut fetcher);
        assert_eq!(events[0]["event"], "crawl.page_completed");
        assert_eq!(events[0]["payload"]["robotsRecords"][0]["allowed"], false);
        assert!(
            events[0]["payload"]["issues"]
                .as_array()
                .unwrap()
                .iter()
                .any(|issue| issue["ruleId"] == "robots.blocked")
        );
        server.join().unwrap();
    }
    #[test]
    fn robots_rule_beyond_old_size_limit_is_enforced() {
        let body = format!(
            "User-agent: *\n#{}\nDisallow: /late",
            "x".repeat(600 * 1024)
        );
        let (origin, server) = fixture(vec![("/robots.txt", 200, "", body)]);
        assert_eq!(
            crawl_page(&format!("{origin}/late")).err().as_deref(),
            Some("Blocked by robots.txt: /late")
        );
        server.join().unwrap();
    }
    #[test]
    fn html_beyond_former_fifty_megabyte_limit_is_fully_parsed() {
        let body = format!(
            "<!--{}--><title>After former limit</title>",
            "x".repeat(51 * 1024 * 1024)
        );
        let (origin, server) = fixture(vec![("/large", 200, "Content-Type: text/html\r\n", body)]);
        let mut fetcher = NativeFetcher::new(false).unwrap();
        let page = crawl_page_with_policy(
            &format!("{origin}/large"),
            &mut Vec::new(),
            false,
            &mut fetcher,
            "ignore",
            "Spider",
        )
        .unwrap();
        assert_eq!(page.title.as_deref(), Some("After former limit"));
        assert_eq!(page.body_state, "complete");
        assert!(page.size_bytes > 50 * 1024 * 1024);
        server.join().unwrap();
    }
    #[test]
    fn sitemap_depth_entries_and_discovery_are_unlimited_with_cycle_protection() {
        struct SitemapFetcher;
        impl Fetcher for SitemapFetcher {
            fn get(&mut self, url: &str, max_bytes: usize, _: bool) -> Result<FetchReply, String> {
                assert_eq!(max_bytes, usize::MAX);
                let body = if url.ends_with("robots.txt") {
                    "User-agent: *\nSitemap: https://example.test/0.xml".to_owned()
                } else if url.ends_with(".xml") {
                    let depth = url
                        .trim_end_matches(".xml")
                        .rsplit('/')
                        .next()
                        .unwrap()
                        .parse::<usize>()
                        .unwrap();
                    if depth < 5 {
                        format!(
                            "<sitemapindex><sitemap><loc>https://example.test/{}.xml</loc></sitemap><sitemap><loc>https://example.test/0.xml</loc></sitemap></sitemapindex>",
                            depth + 1
                        )
                    } else {
                        format!(
                            "<urlset>{}</urlset>",
                            (0..10_050)
                                .map(|i| format!(
                                    "<url><loc>https://example.test/page-{i}</loc></url>"
                                ))
                                .collect::<String>()
                        )
                    }
                } else {
                    "<title>Seed</title>".to_owned()
                };
                Ok(FetchReply {
                    url: url.into(),
                    status: 200,
                    headers: vec![],
                    body: body.into_bytes(),
                    body_state: BodyState::Complete,
                })
            }
        }
        let page = crawl_page_with_fetcher(
            "https://example.test/",
            &mut Vec::new(),
            true,
            &mut SitemapFetcher,
        )
        .unwrap();
        assert_eq!(page.sitemap_targets.len(), 10_050);
        assert_eq!(page.sitemap_records.len(), 6);
        assert_eq!(
            page.sitemap_records.last().unwrap()["entries"]
                .as_array()
                .unwrap()
                .len(),
            10_050
        );
    }

    #[test]
    fn sitemap_redirects_resolve_relative_locations_and_preserve_terminal_entries() {
        struct RedirectedSitemap;
        impl Fetcher for RedirectedSitemap {
            fn get(&mut self, url: &str, _: usize, _: bool) -> Result<FetchReply, String> {
                let (status, headers, body) = if url.ends_with("sitemap.xml") {
                    (
                        301,
                        vec![("location".into(), "/maps/final.xml".into())],
                        "<html>Moved</html>",
                    )
                } else if url.ends_with("robots.txt") {
                    (
                        200,
                        vec![],
                        "User-agent: *\nSitemap: https://example.test/sitemap.xml",
                    )
                } else if url.ends_with("/body") {
                    (
                        200,
                        vec![("content-type".into(), "text/html".into())],
                        "<title>Body</title>",
                    )
                } else {
                    assert_eq!(url, "https://example.test/maps/final.xml");
                    (
                        200,
                        vec![],
                        "<urlset><url><loc>https://example.test/page</loc></url></urlset>",
                    )
                };
                Ok(FetchReply {
                    url: url.into(),
                    status,
                    headers,
                    body: body.as_bytes().to_vec(),
                    body_state: BodyState::Complete,
                })
            }
        }
        let (records, pages) =
            fetch_sitemap_bundle(&mut RedirectedSitemap, "https://example.test/sitemap.xml");
        assert_eq!(pages, vec!["https://example.test/page"]);
        assert_eq!(records[0]["type"], "redirect");
        assert_eq!(records[0]["status"], 301);
        assert_eq!(records[1]["type"], "urlset");
        assert_eq!(records[1]["entries"][0]["url"], "https://example.test/page");
        let command = CommandEnvelope {
            version: spider_protocol::PROTOCOL_VERSION.into(),
            request_id: "refresh".into(),
            command: "crawl.start".into(),
            payload: json!({"crawlId":"crawl","urlId":"url","claimToken":"claim","seedUrl":"https://example.test/body","depth":3,"collectSitemaps":true}),
        };
        let events = crawl_seed_with_fetcher(&command, &mut RedirectedSitemap);
        assert_eq!(events[0]["event"], "crawl.page_completed");
        assert_eq!(
            events[0]["payload"]["sitemapTargets"][0]["normalizedUrl"],
            "https://example.test/page"
        );
    }

    #[test]
    fn sitemap_redirect_loops_missing_locations_and_excess_hops_are_errors() {
        struct InvalidSitemap {
            mode: u8,
            calls: usize,
        }
        impl Fetcher for InvalidSitemap {
            fn get(&mut self, url: &str, _: usize, _: bool) -> Result<FetchReply, String> {
                self.calls += 1;
                let headers = match self.mode {
                    0 => vec![("location".into(), url.into())],
                    1 => vec![],
                    _ => vec![("location".into(), format!("/{}.xml", self.calls))],
                };
                Ok(FetchReply {
                    url: url.into(),
                    status: 302,
                    headers,
                    body: vec![],
                    body_state: BodyState::Complete,
                })
            }
        }
        for mode in 0..3 {
            let mut fetcher = InvalidSitemap { mode, calls: 0 };
            let (records, pages) =
                fetch_sitemap_bundle(&mut fetcher, "https://example.test/sitemap.xml");
            assert!(pages.is_empty());
            assert_eq!(records.last().unwrap()["type"], "error");
            assert!(fetcher.calls <= 11);
        }
    }
}
