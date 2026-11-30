use crate::db::{Result, s};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde_json::Value;
use spider_engine::fetch::ScopedRequest;

pub const DEFAULT_AGENT: &str = "Spider/0.1 (technical SEO crawler)";

pub fn user_agent(payload: &Value) -> Result<&str> {
    let agent = payload["userAgent"]
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_AGENT);
    if spider_engine::user_agent_product(agent).is_none() || HeaderValue::from_str(agent).is_err() {
        return Err("Enter a valid crawler user agent.".into());
    }
    Ok(agent)
}

pub fn scope(payload: &Value, seed: &str) -> Result<Option<ScopedRequest>> {
    let mut headers = HeaderMap::new();
    for (index, line) in s(payload, "requestHeaders")
        .lines()
        .filter(|line| !line.trim().is_empty())
        .enumerate()
    {
        if index >= 32 {
            return Err("A crawl supports up to 32 extra headers.".into());
        }
        let (name, value) = line
            .split_once(':')
            .ok_or("Enter one header per line as Name: value.")?;
        let name = HeaderName::from_bytes(name.trim().as_bytes())
            .map_err(|_| "A request header name is invalid.")?;
        if matches!(
            name.as_str(),
            "host"
                | "user-agent"
                | "content-length"
                | "connection"
                | "transfer-encoding"
                | "upgrade"
                | "te"
                | "trailer"
                | "keep-alive"
                | "expect"
        ) || name.as_str().starts_with("proxy-")
        {
            return Err(format!(
                "The {} header is managed by the crawler. Use the dedicated setting where available.",
                name.as_str()
            ));
        }
        if headers.contains_key(&name) {
            return Err(format!(
                "The {} header appears more than once.",
                name.as_str()
            ));
        }
        let mut value = HeaderValue::from_str(value.trim())
            .map_err(|_| "A request header value is invalid.")?;
        value.set_sensitive(true);
        headers.insert(name, value);
    }
    let user = s(payload, "authUser");
    let password = s(payload, "authPassword");
    let basic_auth = if user.is_empty() && password.is_empty() {
        None
    } else {
        if user.is_empty()
            || user.contains(':')
            || user.chars().chain(password.chars()).any(char::is_control)
        {
            return Err(
                "Enter a Basic Auth username without a colon or control characters.".into(),
            );
        }
        Some((user.to_owned(), password.to_owned()))
    };
    if basic_auth.is_some() && headers.contains_key(reqwest::header::AUTHORIZATION) {
        return Err("Use either an Authorization header or Basic Auth credentials.".into());
    }
    if headers.is_empty() && basic_auth.is_none() {
        return Ok(None);
    }
    let origin = reqwest::Url::parse(seed).map_err(|_| "Enter an HTTP or HTTPS crawl URL.")?;
    if !matches!(origin.scheme(), "http" | "https")
        || !origin.username().is_empty()
        || origin.password().is_some()
    {
        return Err("Enter an HTTP or HTTPS crawl URL without embedded credentials.".into());
    }
    Ok(Some(ScopedRequest {
        origin,
        headers,
        basic_auth,
    }))
}
