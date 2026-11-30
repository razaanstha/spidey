use std::io::{BufRead, Write};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use spider_protocol::{CommandEnvelope, event};

pub struct FetchReply {
    pub url: String,
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub body_state: BodyState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyState {
    Complete,
    Skipped,
    Truncated,
}

impl FetchReply {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

pub trait Fetcher {
    fn get(
        &mut self,
        url: &str,
        max_bytes: usize,
        metadata_only_non_html: bool,
    ) -> Result<FetchReply, String>;
}

/// Keep the blocking HTTP runtime and connection pool alive across page commands.
/// Changing request identity replaces the client; cookies remain disabled.
pub struct FetcherCache<F> {
    current: Option<(String, F)>,
}
impl<F> Default for FetcherCache<F> {
    fn default() -> Self {
        Self { current: None }
    }
}
impl<F> FetcherCache<F> {
    pub fn get(
        &mut self,
        user_agent: &str,
        create: impl FnOnce(&str) -> Result<F, String>,
    ) -> Result<&mut F, String> {
        if self
            .current
            .as_ref()
            .is_none_or(|(agent, _)| agent != user_agent)
        {
            // Release the old helper thread before allocating its replacement.
            self.current = None;
            self.current = Some((user_agent.to_owned(), create(user_agent)?));
        }
        Ok(&mut self.current.as_mut().expect("initialized HTTP client").1)
    }
}

pub fn is_html_content_type(headers: &[(String, String)]) -> bool {
    headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        .map(|(_, value)| {
            let mime = value.split(';').next().unwrap_or("").trim();
            mime.eq_ignore_ascii_case("text/html")
                || mime.eq_ignore_ascii_case("application/xhtml+xml")
        })
        .unwrap_or(true)
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
mod native {
    use super::*;
    use std::io::Read;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

    pub struct NativeFetcher {
        client: reqwest::blocking::Client,
        loopback: Option<LoopbackHttps>,
        scope: Option<ScopedRequest>,
    }

    struct LoopbackHttps {
        user_agent: String,
        client: Option<reqwest::blocking::Client>,
    }

    #[derive(Clone)]
    pub struct ScopedRequest {
        pub origin: reqwest::Url,
        pub headers: reqwest::header::HeaderMap,
        pub basic_auth: Option<(String, String)>,
    }

    impl NativeFetcher {
        pub fn new(insecure_test_certificate: bool) -> Result<Self, String> {
            Self::new_with_user_agent(
                insecure_test_certificate,
                "Spider/0.1 (technical SEO crawler)",
            )
        }

        pub fn new_with_user_agent(
            insecure_test_certificate: bool,
            user_agent: &str,
        ) -> Result<Self, String> {
            let client = native_client_builder(user_agent)
                .danger_accept_invalid_certs(insecure_test_certificate)
                .build()
                .map_err(|error| error.to_string())?;
            Ok(Self {
                client,
                loopback: None,
                scope: None,
            })
        }

        pub fn desktop(user_agent: &str) -> Result<Self, String> {
            let client = desktop_client_builder(user_agent)
                .build()
                .map_err(|error| error.to_string())?;
            Ok(Self {
                client,
                loopback: Some(LoopbackHttps {
                    user_agent: user_agent.into(),
                    client: None,
                }),
                scope: None,
            })
        }

        pub fn with_scope(mut self, scope: Option<ScopedRequest>) -> Self {
            self.scope = scope;
            self
        }
    }

    fn native_client_builder(user_agent: &str) -> reqwest::blocking::ClientBuilder {
        reqwest::blocking::Client::builder()
            .user_agent(user_agent)
            .timeout(std::time::Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .pool_max_idle_per_host(1)
            .pool_idle_timeout(std::time::Duration::from_secs(10))
    }

    fn desktop_client_builder(user_agent: &str) -> reqwest::blocking::ClientBuilder {
        let client = native_client_builder(user_agent);
        #[cfg(target_os = "macos")]
        let client = {
            use reqwest::Certificate;
            use std::sync::OnceLock;

            static SYSTEM_ROOTS: OnceLock<Vec<Certificate>> = OnceLock::new();
            let roots = SYSTEM_ROOTS.get_or_init(|| {
                rustls_native_certs::load_native_certs()
                    .certs
                    .iter()
                    .filter_map(|cert| Certificate::from_der(cert.as_ref()).ok())
                    .collect()
            });
            roots.iter().fold(client, |builder, cert| {
                builder.add_root_certificate(cert.clone())
            })
        };
        client
    }

    fn is_loopback_https(url: &reqwest::Url) -> bool {
        url.scheme() == "https"
            && url.host_str().is_some_and(|host| {
                matches!(host, "localhost" | "localhost.")
                    || host
                        .trim_matches(['[', ']'])
                        .parse::<IpAddr>()
                        .is_ok_and(|ip| ip.to_canonical().is_loopback())
            })
    }

    #[cfg(test)]
    #[test]
    fn certificate_exception_checks_the_actual_https_host() {
        for value in [
            "https://localhost.:3000",
            "https://127.0.0.2",
            "https://[::1]:4000",
            "https://[::ffff:127.0.0.1]",
        ] {
            assert!(is_loopback_https(&reqwest::Url::parse(value).unwrap()));
        }
        for value in [
            "http://localhost:3000",
            "https://localhost.example.org",
            "https://localhost@example.org",
            "https://0.0.0.0",
            "https://[::]",
        ] {
            assert!(!is_loopback_https(&reqwest::Url::parse(value).unwrap()));
        }
    }

    impl LoopbackHttps {
        fn client(&mut self) -> Result<&reqwest::blocking::Client, String> {
            if self.client.is_none() {
                let addresses = [
                    SocketAddr::from((Ipv6Addr::LOCALHOST, 0)),
                    SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
                ];
                // The certificate exception applies to direct loopback connections.
                self.client = Some(
                    native_client_builder(&self.user_agent)
                        .no_proxy()
                        .resolve_to_addrs("localhost", &addresses)
                        .resolve_to_addrs("localhost.", &addresses)
                        .danger_accept_invalid_certs(true)
                        .build()
                        .map_err(|error| error.to_string())?,
                );
            }
            Ok(self.client.as_ref().expect("initialized loopback client"))
        }
    }

    impl Fetcher for NativeFetcher {
        fn get(
            &mut self,
            url: &str,
            max_bytes: usize,
            metadata_only_non_html: bool,
        ) -> Result<FetchReply, String> {
            let url = reqwest::Url::parse(url).map_err(|_| "Invalid request URL")?;
            let client = if is_loopback_https(&url)
                && let Some(loopback) = &mut self.loopback
            {
                loopback.client()?
            } else {
                &self.client
            };
            let mut request = client.get(url.clone());
            if let Some(scope) = self
                .scope
                .as_ref()
                .filter(|scope| scope.origin.origin() == url.origin())
            {
                request = request.headers(scope.headers.clone());
                if let Some((user, password)) = &scope.basic_auth {
                    request = request.basic_auth(user, Some(password));
                }
            }
            let mut response = request
                .send()
                .map_err(|error| crate::network_error_chain(&error))?;
            let headers: Vec<(String, String)> = response
                .headers()
                .iter()
                .filter_map(|(name, value)| {
                    value
                        .to_str()
                        .ok()
                        .map(|value| (name.as_str().to_owned(), value.to_owned()))
                })
                .collect();
            let status = response.status().as_u16();
            let url = response.url().to_string();
            if max_bytes == 0 || (metadata_only_non_html && !is_html_content_type(&headers)) {
                return Ok(FetchReply {
                    url,
                    status,
                    headers,
                    body: Vec::new(),
                    body_state: BodyState::Skipped,
                });
            }
            let mut body = Vec::new();
            response
                .by_ref()
                .take((max_bytes as u64).saturating_add(1))
                .read_to_end(&mut body)
                .map_err(|error| error.to_string())?;
            let body_state = if body.len() > max_bytes {
                BodyState::Truncated
            } else {
                BodyState::Complete
            };
            Ok(FetchReply {
                url,
                status,
                headers,
                body,
                body_state,
            })
        }
    }
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub use native::{NativeFetcher, ScopedRequest};

pub struct ExtensionFetcher<'a, R: BufRead, W: Write> {
    input: &'a mut R,
    output: &'a mut W,
    request_id: String,
    next_id: u64,
    user_agent: String,
}

impl<'a, R: BufRead, W: Write> ExtensionFetcher<'a, R, W> {
    pub fn new(
        input: &'a mut R,
        output: &'a mut W,
        request_id: String,
        user_agent: String,
    ) -> Self {
        Self {
            input,
            output,
            request_id,
            next_id: 0,
            user_agent,
        }
    }
}

impl<R: BufRead, W: Write> Fetcher for ExtensionFetcher<'_, R, W> {
    fn get(
        &mut self,
        url: &str,
        max_bytes: usize,
        metadata_only_non_html: bool,
    ) -> Result<FetchReply, String> {
        self.next_id += 1;
        let fetch_id = format!("{}:{}", self.request_id, self.next_id);
        let request = event(
            Some(self.request_id.clone()),
            "network.fetch_requested",
            json!({
                "fetchId": fetch_id, "url": url, "maxBytes": if max_bytes == usize::MAX { Value::Null } else { json!(max_bytes) }, "metadataOnlyNonHtml": metadata_only_non_html, "userAgent": self.user_agent
            }),
        );
        writeln!(
            self.output,
            "{}",
            serde_json::to_string(&request).map_err(|error| error.to_string())?
        )
        .and_then(|_| self.output.flush())
        .map_err(|error| error.to_string())?;
        let mut reply: Option<FetchReply> = None;
        loop {
            let mut line = String::new();
            if self
                .input
                .read_line(&mut line)
                .map_err(|error| error.to_string())?
                == 0
            {
                return Err("Extension fetch channel closed".to_owned());
            }
            let command =
                CommandEnvelope::parse(line.trim_end()).map_err(|error| error.to_string())?;
            let payload = &command.payload;
            if payload.get("fetchId").and_then(Value::as_str) != Some(fetch_id.as_str()) {
                return Err("Extension fetch response ID mismatch".to_owned());
            }
            match command.command.as_str() {
                "network.fetch_meta" => {
                    if reply.is_some() {
                        return Err("Duplicate extension response metadata".to_owned());
                    }
                    let status = payload
                        .get("status")
                        .and_then(Value::as_u64)
                        .filter(|value| (100..=599).contains(value))
                        .ok_or("Invalid extension response status")?
                        as u16;
                    let final_url = payload
                        .get("url")
                        .and_then(Value::as_str)
                        .ok_or("Invalid extension response URL")?;
                    let parsed =
                        reqwest::Url::parse(final_url).map_err(|error| error.to_string())?;
                    if !matches!(parsed.scheme(), "http" | "https") {
                        return Err("Extension response URL must use HTTP or HTTPS".to_owned());
                    }
                    let headers = payload
                        .get("headers")
                        .and_then(Value::as_array)
                        .ok_or("Invalid extension response headers")?
                        .iter()
                        .take(64)
                        .filter_map(|entry| {
                            Some((
                                entry.get("name")?.as_str()?.to_owned(),
                                entry.get("value")?.as_str()?.to_owned(),
                            ))
                        })
                        .collect();
                    reply = Some(FetchReply {
                        url: final_url.to_owned(),
                        status,
                        headers,
                        body: Vec::new(),
                        body_state: BodyState::Complete,
                    });
                }
                "network.fetch_chunk" => {
                    let response = reply
                        .as_mut()
                        .ok_or("Missing extension response metadata")?;
                    let encoded = payload
                        .get("data")
                        .and_then(Value::as_str)
                        .ok_or("Invalid extension response chunk")?;
                    if encoded.len() > 350_000 {
                        return Err("Extension response chunk too large".to_owned());
                    }
                    let bytes = STANDARD
                        .decode(encoded)
                        .map_err(|error| error.to_string())?;
                    if response.body.len().saturating_add(bytes.len()) > max_bytes.saturating_add(1)
                    {
                        return Err("Extension response exceeds body limit".to_owned());
                    }
                    response.body.extend_from_slice(&bytes);
                }
                "network.fetch_end" => {
                    let mut response =
                        reply.ok_or_else(|| "Missing extension response metadata".to_owned())?;
                    response.body_state = match payload.get("bodyState").and_then(Value::as_str) {
                        Some("complete") => BodyState::Complete,
                        Some("skipped") => BodyState::Skipped,
                        Some("truncated") => BodyState::Truncated,
                        _ => return Err("Invalid extension body state".to_owned()),
                    };
                    if response.body_state == BodyState::Skipped && !response.body.is_empty() {
                        return Err("Skipped extension response has body data".to_owned());
                    }
                    if response.body_state == BodyState::Truncated
                        && response.body.len() < max_bytes
                    {
                        return Err("Truncated extension response is below body limit".to_owned());
                    }
                    return Ok(response);
                }
                "network.fetch_failed" => {
                    return Err(payload
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("Extension fetch failed")
                        .chars()
                        .take(4096)
                        .collect());
                }
                _ => return Err("Unexpected extension fetch command".to_owned()),
            }
        }
    }
}
