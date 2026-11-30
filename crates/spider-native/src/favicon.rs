use reqwest::blocking::{Client, Response};
use scraper::{Html, Selector};
use std::{
    io::Read,
    time::{Duration, Instant},
};
use url::Url;

const MAX_PAGE: u64 = 256 * 1024;
const MAX_ICON: u64 = 128 * 1024;
const TIMEOUT: Duration = Duration::from_secs(4);

pub fn fetch(site: &str) -> Option<Vec<u8>> {
    let site = Url::parse(site).ok()?;
    if !web_url(&site) {
        return None;
    }

    // A project represents a website. The home page can advertise its icon, and starting
    // at the origin avoids sending a saved URL's path or query merely to find a favicon.
    let home = site.join("/").ok()?;
    let scope = home.clone();
    let client = Client::builder()
        .user_agent("Spidey desktop")
        .connect_timeout(Duration::from_secs(2))
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() < 4 && same_site(&scope, attempt.url()) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .ok()?;
    let deadline = Instant::now() + TIMEOUT;

    let mut candidates = Vec::new();
    if let Some(page) = get(&client, home.clone(), deadline) {
        let effective = page.url().clone();
        if let Ok(bytes) = read(page, MAX_PAGE) {
            candidates = declared_icons(&home, &effective, &String::from_utf8_lossy(&bytes));
        }
        if let Ok(icon) = effective.join("/favicon.ico") {
            candidates.push(icon);
        }
    }
    if let Ok(icon) = home.join("/favicon.ico")
        && !candidates.contains(&icon)
    {
        candidates.push(icon);
    }

    for candidate in candidates {
        let Some(result) = get(&client, candidate, deadline) else {
            continue;
        };
        let svg = result.url().path().to_ascii_lowercase().ends_with(".svg")
            || result
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .and_then(|mime| mime.split(';').next())
                .is_some_and(|media| media.trim().eq_ignore_ascii_case("image/svg+xml"));
        if let Ok(bytes) = read(result, MAX_ICON + 1)
            && bytes.len() <= MAX_ICON as usize
            && icon_bytes(&bytes, svg)
        {
            return Some(bytes);
        }
    }
    None
}

fn web_url(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
}

fn same_site(site: &Url, target: &Url) -> bool {
    if !web_url(target) {
        return false;
    }
    if site.origin() == target.origin() {
        return true;
    }

    // Follow the site's customary root/www redirects and HTTP-to-HTTPS upgrades. A link
    // authored by the site cannot direct the app to another host or another local service.
    let hostname = |url: &Url| {
        url.host_str().map(|host| {
            host.trim_end_matches('.')
                .strip_prefix("www.")
                .unwrap_or(host.trim_end_matches('.'))
                .to_owned()
        })
    };
    site.port().is_none()
        && target.port().is_none()
        && hostname(site) == hostname(target)
        && (site.scheme() == target.scheme() || target.scheme() == "https")
}

fn get(client: &Client, url: Url, deadline: Instant) -> Option<Response> {
    let remaining = deadline.checked_duration_since(Instant::now())?;
    if remaining.is_zero() {
        return None;
    }
    let response = client.get(url).timeout(remaining).send().ok()?;
    response.status().is_success().then_some(response)
}

fn read(response: Response, limit: u64) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    response.take(limit).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn declared_icons(site: &Url, page: &Url, html: &str) -> Vec<Url> {
    let document = Html::parse_document(html);
    let links = Selector::parse("head link[rel][href]").expect("valid static selector");
    let mut icons = Vec::new();
    for link in document.select(&links) {
        let attrs = link.value();
        let rel = attrs.attr("rel").unwrap_or_default();
        if !rel.split_ascii_whitespace().any(|token| {
            token.eq_ignore_ascii_case("icon") || token.eq_ignore_ascii_case("apple-touch-icon")
        }) {
            continue;
        }
        let Some(mut icon) = attrs.attr("href").and_then(|href| page.join(href).ok()) else {
            continue;
        };
        if !same_site(site, &icon) {
            continue;
        }
        icon.set_fragment(None);
        if !icons.contains(&icon) {
            icons.push(icon);
        }
    }
    // Browsers resolve equally suitable icons in reverse document order.
    icons.into_iter().rev().take(3).collect()
}

fn icon_bytes(bytes: &[u8], svg: bool) -> bool {
    if let Ok(xml) = std::str::from_utf8(bytes) {
        let markup = xml.trim_start_matches('\u{feff}').trim_start();
        if markup.starts_with("<svg") || (svg && markup.starts_with('<')) {
            return true;
        }
    }

    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(b"\0\0\x01\0")
        || bytes.starts_with(b"\xff\xd8\xff")
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
        || (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"))
        || bytes.starts_with(b"BM")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_discovery_resolves_relative_icons_and_rejects_external_services() {
        let site = Url::parse("https://example.test/").unwrap();
        let page = site.join("docs/").unwrap();
        let icons = declared_icons(
            &site,
            &page,
            r#"
                <link rel="shortcut ICON" href="../favorite.ico#asset">
                <link rel="icon" href="http://example.test/downgrade.png">
                <link rel="icon" href="https://127.0.0.1/admin.png">
                <link rel="icon" href="https://example.test:444/admin.png">
                <link rel="icon" href="file:///etc/passwd">
                <link rel="icon" href="https://user:secret@example.test/asset.png">
                <link rel="icon" href="/svg" type="image/svg+xml">
                <link rel="apple-touch-icon" href="/mobile.png">
                <link rel="icon" href="logo.png">
            "#,
        );
        assert_eq!(
            icons.iter().map(Url::as_str).collect::<Vec<_>>(),
            [
                "https://example.test/docs/logo.png",
                "https://example.test/mobile.png",
                "https://example.test/svg",
            ]
        );
        let shortcut = declared_icons(
            &site,
            &page,
            r#"<link rel="shortcut ICON" href="../favorite.ico#asset">"#,
        );
        assert_eq!(shortcut[0].as_str(), "https://example.test/favorite.ico");
        assert!(icon_bytes(
            b"<?xml version=\"1.0\"?><svg xmlns=\"http://www.w3.org/2000/svg\"/>",
            true
        ));
        assert!(!icon_bytes(
            b"<html><svg xmlns=\"http://www.w3.org/2000/svg\"/></html>",
            false
        ));
    }
}
