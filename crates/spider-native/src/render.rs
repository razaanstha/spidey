use crate::db::Result;
use serde::Deserialize;
use serde_json::json;
use spider_engine::RenderedHtml;
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
};

const VERSION: &str = "spider.webkit.v1";
const MAX_HTML: usize = 4 * 1024 * 1024;
// JSON can use up to six bytes to represent a single source byte.
const MAX_REPLY: usize = 6 * MAX_HTML + 4096;

pub fn executable() -> Result<PathBuf> {
    if !cfg!(target_os = "macos") {
        return Err("JavaScript rendering is available on macOS. Choose HTML only for this build.".into());
    }
    let path = std::env::current_exe()
        .map_err(|error| error.to_string())?
        .with_file_name("spidey-webkit");
    if path.is_file() {
        Ok(path)
    } else {
        Err("JavaScript rendering requires the packaged Spidey WebKit helper.".into())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Reply {
    version: String,
    engine_version: String,
    html: Option<String>,
    error: Option<String>,
}

pub fn page(
    url: &str,
    html: &str,
    headers: &[(String, String)],
    user_agent: &str,
) -> Result<RenderedHtml> {
    if html.len() > MAX_HTML {
        return Err("Original HTML exceeds the 4 MiB WebKit limit.".into());
    }
    let mut policy_headers = BTreeMap::<_, String>::new();
    for (name, value) in headers {
        let name = name.to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "content-type"
                | "content-security-policy"
                | "referrer-policy"
                | "cross-origin-embedder-policy"
                | "cross-origin-opener-policy"
                | "cross-origin-resource-policy"
        ) {
            policy_headers
                .entry(name)
                .and_modify(|stored| {
                    stored.push_str(", ");
                    stored.push_str(value);
                })
                .or_insert_with(|| value.clone());
        }
    }
    let request = serde_json::to_vec(&json!({"version":VERSION,"url":url,"html":html,"headers":policy_headers,"userAgent":user_agent}))
        .map_err(|error| error.to_string())?;
    let mut child = Command::new(executable()?)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("Could not start WebKit: {error}"))?;
    let result = (|| {
        child
            .stdin
            .take()
            .expect("piped stdin")
            .write_all(&request)?;
        let mut bytes = Vec::new();
        child
            .stdout
            .take()
            .expect("piped stdout")
            .take((MAX_REPLY + 1) as u64)
            .read_to_end(&mut bytes)?;
        Ok::<_, std::io::Error>(bytes)
    })();
    if !result.as_ref().is_ok_and(|bytes| bytes.len() <= MAX_REPLY) {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|error| error.to_string())?;
    let bytes = result.map_err(|_| "WebKit closed the rendering connection.")?;
    if !status.success() || bytes.len() > MAX_REPLY {
        return Err("WebKit rendering stopped without a usable result.".into());
    }
    let reply: Reply =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid WebKit rendering response.")?;
    if reply.version != VERSION {
        return Err("Incompatible WebKit rendering protocol.".into());
    }
    match reply.html {
        Some(html) if html.len() <= MAX_HTML => Ok(RenderedHtml {
            html,
            engine_version: reply.engine_version,
        }),
        _ => Err(reply
            .error
            .unwrap_or_else(|| "WebKit did not return usable HTML.".into())),
    }
}
