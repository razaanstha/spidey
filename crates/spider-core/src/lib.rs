#![forbid(unsafe_code)]

pub mod audit;
pub mod custom;
pub mod robots;

use quick_xml::{Reader, events::Event};
use scraper::{Html, Selector};
use sha2::{Digest, Sha256};
use thiserror::Error;
use url::Url;

#[derive(Debug, Error, PartialEq)]
pub enum CrawlInputError {
    #[error("only http and https URLs are supported")]
    UnsupportedScheme,
    #[error("invalid URL: {0}")]
    Url(String),
    #[error("malformed XML")]
    Xml,
}

pub fn normalize_url(value: &str) -> Result<String, CrawlInputError> {
    let mut url = Url::parse(value).map_err(|error| CrawlInputError::Url(error.to_string()))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(CrawlInputError::UnsupportedScheme);
    }
    if url.host_str().is_none() {
        return Err(CrawlInputError::Url("missing host".to_owned()));
    }
    url.set_fragment(None);
    if (url.scheme() == "https" && url.port() == Some(443))
        || (url.scheme() == "http" && url.port() == Some(80))
    {
        url.set_port(None)
            .map_err(|_| CrawlInputError::Url("invalid port".to_owned()))?;
    }
    if url.path().is_empty() {
        url.set_path("/");
    }
    Ok(url.into())
}

pub fn is_same_host_scope(seed_final_url: &str, target_url: &str) -> Result<bool, CrawlInputError> {
    let seed =
        Url::parse(seed_final_url).map_err(|error| CrawlInputError::Url(error.to_string()))?;
    let target = Url::parse(target_url).map_err(|error| CrawlInputError::Url(error.to_string()))?;
    Ok(seed.host_str() == target.host_str())
}

pub fn resolve_url(base: &str, target: &str) -> Result<(String, Option<String>), CrawlInputError> {
    let base = Url::parse(base).map_err(|error| CrawlInputError::Url(error.to_string()))?;
    let resolved = base
        .join(target)
        .map_err(|error| CrawlInputError::Url(error.to_string()))?;
    let fragment = resolved.fragment().map(str::to_owned);
    Ok((normalize_url(resolved.as_str())?, fragment))
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PageExtract {
    pub base_href: Option<String>,
    pub titles: Vec<String>,
    pub descriptions: Vec<String>,
    pub h2_values: Vec<String>,
    pub language: Option<String>,
    pub meta_robots: Vec<String>,
    pub meta_keywords: Vec<String>,
    pub word_count: usize,
    pub title: Option<String>,
    pub title_count: usize,
    pub description: Option<String>,
    pub description_count: usize,
    pub h1_values: Vec<String>,
    pub canonicals: Vec<String>,
    pub noindex: bool,
    pub image_no_alt_count: usize,
    pub links: Vec<String>,
    pub resources: Vec<ResourceRef>,
    pub content_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceRef {
    pub url: String,
    pub kind: String,
}

fn selector(value: &str) -> Selector {
    Selector::parse(value).expect("static selector is valid")
}
fn compact_text(element: scraper::ElementRef<'_>) -> String {
    element
        .text()
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn visible_body_text(document: &Html) -> impl Iterator<Item = &str> {
    document
        .select(&selector("body"))
        .next()
        .into_iter()
        .flat_map(|body| body.descendants())
        .filter_map(|node| {
            let text = node.value().as_text()?;
            let inert = node
                .ancestors()
                .filter_map(scraper::ElementRef::wrap)
                .any(|parent| {
                    matches!(
                        parent.value().name(),
                        "script" | "style" | "noscript" | "template"
                    )
                });
            (!inert).then_some(text.as_ref())
        })
}

pub fn extract_html(source: &str) -> PageExtract {
    extract_html_document(source, &Html::parse_document(source))
}

pub fn extract_html_with_rules(
    source: &str,
    rules: &[custom::Rule],
) -> (PageExtract, Vec<custom::Outcome>) {
    let document = Html::parse_document(source);
    (
        extract_html_document(source, &document),
        custom::evaluate_document(source, &document, rules),
    )
}

fn extract_html_document(source: &str, document: &Html) -> PageExtract {
    let title_values = document
        .select(&selector("title"))
        .map(compact_text)
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>();
    let descriptions = document
        .select(&selector("meta[name='description' i]"))
        .filter_map(|element| element.value().attr("content"))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let h1_values = document
        .select(&selector("h1"))
        .map(compact_text)
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>();
    let h2_values = document
        .select(&selector("h2"))
        .map(compact_text)
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>();
    let language = document
        .select(&selector("html[lang]"))
        .next()
        .and_then(|element| element.value().attr("lang"))
        .map(str::to_owned);
    let meta_robots = document
        .select(&selector("meta[name='robots' i]"))
        .filter_map(|element| element.value().attr("content"))
        .map(str::to_owned)
        .collect();
    let meta_keywords = document
        .select(&selector("meta[name='keywords' i]"))
        .filter_map(|element| element.value().attr("content"))
        .map(str::to_owned)
        .collect();
    // Source body text only. Exclude executable/inert text and document metadata.
    let word_count = visible_body_text(document)
        .flat_map(str::split_whitespace)
        .count();
    let canonicals = document
        .select(&selector("link[rel~='canonical' i]"))
        .filter_map(|element| element.value().attr("href"))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let noindex = document
        .select(&selector("meta[name='robots' i], meta[name='googlebot' i]"))
        .filter_map(|element| element.value().attr("content"))
        .any(|content| {
            content.split(',').any(|token| {
                matches!(
                    token.trim().to_ascii_lowercase().as_str(),
                    "noindex" | "none"
                )
            })
        });
    let links = document
        .select(&selector("a[href]"))
        .filter_map(|element| element.value().attr("href"))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    // v24.3 parity work: keep resource discovery separate from hyperlinks so
    // fetch policy and inlink kind remain visible in the database.
    let mut resources = Vec::new();
    for element in document.select(&selector(
        "img, source, link[href], script[src], video, audio, iframe, embed, object",
    )) {
        let node = element.value();
        let name = node.name();
        let kind = match name {
            "img" => Some("image"),
            "script" => Some("javascript"),
            "video" | "audio" => Some("media"),
            "source" => Some(
                if element
                    .parent()
                    .and_then(scraper::ElementRef::wrap)
                    .is_some_and(|parent| parent.value().name() == "picture")
                {
                    "image"
                } else {
                    "media"
                },
            ),
            "iframe" => Some("iframe"),
            "embed" | "object" => Some("embed"),
            "link" => {
                let rel = node.attr("rel").unwrap_or("");
                if rel
                    .split_whitespace()
                    .any(|part| part.eq_ignore_ascii_case("stylesheet"))
                {
                    Some("css")
                } else if rel
                    .split_whitespace()
                    .any(|part| part.eq_ignore_ascii_case("icon"))
                {
                    Some("image")
                } else if rel
                    .split_whitespace()
                    .any(|part| part.eq_ignore_ascii_case("preload"))
                {
                    match node.attr("as").unwrap_or("") {
                        "style" => Some("css"),
                        "script" => Some("javascript"),
                        "image" => Some("image"),
                        "font" => Some("font"),
                        _ => None,
                    }
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some(kind) = kind {
            let url = node
                .attr(if name == "link" {
                    "href"
                } else if name == "object" {
                    "data"
                } else {
                    "src"
                })
                .or_else(|| {
                    if name == "video" {
                        node.attr("poster")
                    } else {
                        None
                    }
                });
            if let Some(url) = url.filter(|url| !url.is_empty()) {
                resources.push(ResourceRef {
                    url: url.to_owned(),
                    kind: if name == "video" && node.attr("src").is_none() {
                        "image".into()
                    } else {
                        kind.into()
                    },
                });
            }
            if name == "video"
                && node.attr("src").is_some()
                && let Some(poster) = node.attr("poster").filter(|url| !url.is_empty())
            {
                resources.push(ResourceRef {
                    url: poster.to_owned(),
                    kind: "image".into(),
                });
            }
            if name == "img" || name == "source" {
                for candidate in node.attr("srcset").unwrap_or("").split(',') {
                    if let Some(url) = candidate
                        .split_whitespace()
                        .next()
                        .filter(|url| !url.is_empty())
                    {
                        resources.push(ResourceRef {
                            url: url.to_owned(),
                            kind: if name == "img" {
                                "image".into()
                            } else {
                                kind.into()
                            },
                        });
                    }
                }
            }
        }
    }
    let image_no_alt_count = document.select(&selector("img:not([alt])")).count();
    let content_hash = format!("{:x}", Sha256::digest(source.as_bytes()));
    PageExtract {
        base_href: document
            .select(&selector("base[href]"))
            .next()
            .and_then(|element| element.value().attr("href"))
            .map(str::to_owned),
        title: title_values.first().cloned(),
        title_count: title_values.len(),
        description: descriptions.first().cloned(),
        description_count: descriptions.len(),
        titles: title_values,
        descriptions,
        h2_values,
        language,
        meta_robots,
        meta_keywords,
        word_count,
        h1_values,
        canonicals,
        noindex,
        image_no_alt_count,
        links,
        resources,
        content_hash,
    }
}

pub fn content_hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn sitemap_locations(xml: &str, limit: usize) -> Result<Vec<String>, CrawlInputError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut result = Vec::new();
    let mut in_loc = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) if tag.name().as_ref() == b"loc" => in_loc = true,
            Ok(Event::End(tag)) if tag.name().as_ref() == b"loc" => in_loc = false,
            Ok(Event::Text(text)) if in_loc => {
                let value = text
                    .decode()
                    .map_err(|_| CrawlInputError::Xml)?
                    .into_owned();
                if result.len() < limit {
                    result.push(value);
                } else {
                    return Err(CrawlInputError::Xml);
                }
            }
            Ok(Event::Eof) => return Ok(result),
            Err(_) => return Err(CrawlInputError::Xml),
            _ => {}
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SitemapEntry {
    pub url: String,
    pub last_modified: Option<String>,
    pub priority: Option<String>,
    pub change_frequency: Option<String>,
}

pub fn sitemap_entries(
    xml: &str,
    limit: usize,
) -> Result<(String, Vec<SitemapEntry>), CrawlInputError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut kind = None;
    let mut depth = 0usize;
    let mut root_closed = false;
    let mut field: Option<String> = None;
    let mut current: Option<SitemapEntry> = None;
    let mut entries = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) => {
                let name = String::from_utf8_lossy(tag.local_name().as_ref()).to_ascii_lowercase();
                if depth == 0 {
                    if root_closed || !matches!(name.as_str(), "urlset" | "sitemapindex") {
                        return Err(CrawlInputError::Xml);
                    }
                    kind = Some(
                        if name == "sitemapindex" {
                            "index"
                        } else {
                            "urlset"
                        }
                        .to_owned(),
                    );
                }
                depth += 1;
                if name == "url" || name == "sitemap" {
                    current = Some(SitemapEntry {
                        url: String::new(),
                        last_modified: None,
                        priority: None,
                        change_frequency: None,
                    });
                } else if ["loc", "lastmod", "priority", "changefreq"].contains(&name.as_str()) {
                    field = Some(name);
                }
            }
            Ok(Event::Text(text)) => {
                if depth == 0 && !text.as_ref().is_empty() {
                    return Err(CrawlInputError::Xml);
                }
                if let Some(name) = field.as_deref() {
                    let value = text
                        .decode()
                        .map_err(|_| CrawlInputError::Xml)?
                        .into_owned();
                    if let Some(entry) = current.as_mut() {
                        match name {
                            "loc" => entry.url = value,
                            "lastmod" => entry.last_modified = Some(value),
                            "priority" => entry.priority = Some(value),
                            "changefreq" => entry.change_frequency = Some(value),
                            _ => {}
                        }
                    }
                }
            }
            Ok(Event::End(tag)) => {
                let name = String::from_utf8_lossy(tag.local_name().as_ref()).to_ascii_lowercase();
                depth = depth.checked_sub(1).ok_or(CrawlInputError::Xml)?;
                if depth == 0 {
                    root_closed = true;
                }
                if ["loc", "lastmod", "priority", "changefreq"].contains(&name.as_str()) {
                    field = None;
                }
                if (name == "url" || name == "sitemap")
                    && let Some(entry) = current.take()
                    && !entry.url.is_empty()
                {
                    if entries.len() >= limit {
                        return Err(CrawlInputError::Xml);
                    }
                    entries.push(entry);
                }
            }
            Ok(Event::Empty(tag)) if depth == 0 => {
                let name = String::from_utf8_lossy(tag.local_name().as_ref()).to_ascii_lowercase();
                if root_closed || !matches!(name.as_str(), "urlset" | "sitemapindex") {
                    return Err(CrawlInputError::Xml);
                }
                kind = Some(
                    if name == "sitemapindex" {
                        "index"
                    } else {
                        "urlset"
                    }
                    .to_owned(),
                );
                root_closed = true;
            }
            Ok(Event::Eof) => {
                return if root_closed {
                    Ok((kind.ok_or(CrawlInputError::Xml)?, entries))
                } else {
                    Err(CrawlInputError::Xml)
                };
            }
            Err(_) => return Err(CrawlInputError::Xml),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_base_href_is_preserved_for_relative_canonical_resolution() {
        let page = extract_html(
            "<base href='https://example.test/base/'><base href='/ignored/'><link rel=canonical href='next'>",
        );
        assert_eq!(
            page.base_href.as_deref(),
            Some("https://example.test/base/")
        );
        assert_eq!(page.canonicals, vec!["next"]);
    }

    #[test]
    fn resolves_relative_links_against_final_page_and_preserves_fragment_evidence() {
        assert_eq!(
            resolve_url("https://www.example.com/path/page", "../target?q=1#part").unwrap(),
            (
                "https://www.example.com/target?q=1".to_owned(),
                Some("part".to_owned())
            )
        );
        assert_eq!(
            resolve_url("https://example.com/a", "//other.example/b")
                .unwrap()
                .0,
            "https://other.example/b"
        );
        assert!(resolve_url("https://example.com/", "javascript:alert(1)").is_err());
        assert!(resolve_url("https://example.com/", "mailto:a@example.com").is_err());
    }

    #[test]
    fn normalizes_fragment_and_default_port() {
        assert_eq!(
            normalize_url("HTTPS://Example.COM:443/a#section").unwrap(),
            "https://example.com/a"
        );
    }
    #[test]
    fn rejects_unsafe_scheme() {
        assert_eq!(
            normalize_url("file:///tmp/a").unwrap_err(),
            CrawlInputError::UnsupportedScheme
        );
    }
    #[test]
    fn scope_uses_final_host() {
        assert!(
            is_same_host_scope("https://www.example.com/", "https://www.example.com/about")
                .unwrap()
        );
        assert!(!is_same_host_scope("https://www.example.com/", "https://example.com/").unwrap());
    }
    #[test]
    fn extracts_metadata_links_and_directive() {
        let value = extract_html(
            "<title>One</title><meta name=description content=Desc><meta name=robots content='noindex, follow'><h1>Main</h1><link rel=canonical href='/a'><a href='/x'>X</a>",
        );
        assert_eq!(value.title.as_deref(), Some("One"));
        assert!(value.noindex);
        assert_eq!(value.links, vec!["/x"]);
    }
    #[test]
    fn retains_repeated_metadata_and_counts_body_text_only() {
        let page = extract_html(
            "<html lang='ne'><head><title>One</title><title>Two</title><meta name=description content='First'><meta name=description content='Second'><meta name=keywords content='seo, crawl'><meta name=robots content='noindex'><meta name=robots content='follow'><style>ignored css words</style></head><body><h1>Main &amp; heading</h1><h1>Next</h1><h2>Section</h2><h2>अर्को</h2><p>Hello <b>world</b></p><script>ignored javascript words</script><template>ignored template words</template><noscript>ignored fallback words</noscript></body></html>",
        );
        assert_eq!(page.titles, vec!["One", "Two"]);
        assert_eq!(page.descriptions, vec!["First", "Second"]);
        assert_eq!(page.h1_values, vec!["Main & heading", "Next"]);
        assert_eq!(page.h2_values, vec!["Section", "अर्को"]);
        assert_eq!(page.language.as_deref(), Some("ne"));
        assert_eq!(page.meta_robots, vec!["noindex", "follow"]);
        assert_eq!(page.meta_keywords, vec!["seo, crawl"]);
        assert_eq!(page.word_count, 8);
    }

    #[test]
    fn extracts_resource_urls_with_kinds_from_html() {
        let page = extract_html(
            "<img src='/a.png' srcset='/b.webp 2x, /c.jpg 3x'><link rel='stylesheet' href='/style.css'><script src='/app.js'></script><video poster='/poster.png'><source src='/movie.mp4'></video><audio src='/audio.mp3'></audio><iframe src='/frame'></iframe><a href='/file.pdf'>PDF</a>",
        );
        assert_eq!(
            page.resources
                .iter()
                .map(|item| (item.url.as_str(), item.kind.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("/a.png", "image"),
                ("/b.webp", "image"),
                ("/c.jpg", "image"),
                ("/style.css", "css"),
                ("/app.js", "javascript"),
                ("/poster.png", "image"),
                ("/movie.mp4", "media"),
                ("/audio.mp3", "media"),
                ("/frame", "iframe")
            ]
        );
        assert_eq!(page.links, vec!["/file.pdf"]);
    }
    #[test]
    fn classifies_picture_sources_and_video_poster_separately() {
        let page = extract_html(
            "<picture><source srcset='/wide.webp 2x'><img src='/small.jpg'></picture><video src='/clip.mp4' poster='/still.jpg'></video>",
        );
        assert_eq!(
            page.resources
                .iter()
                .map(|item| (item.url.as_str(), item.kind.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("/wide.webp", "image"),
                ("/small.jpg", "image"),
                ("/clip.mp4", "media"),
                ("/still.jpg", "image")
            ]
        );
    }
    #[test]
    fn parses_sitemap_locs() {
        assert_eq!(
            sitemap_locations(
                "<urlset><url><loc>https://example.com/a</loc></url></urlset>",
                20
            )
            .unwrap(),
            vec!["https://example.com/a"]
        );
    }

    #[test]
    fn parses_sitemap_entry_metadata_and_index_kind() {
        let (kind, entries) = sitemap_entries("<sitemapindex><sitemap><loc>https://example.test/a.xml</loc><lastmod>2026-01-01</lastmod></sitemap></sitemapindex>", 10).unwrap();
        assert_eq!(kind, "index");
        assert_eq!(entries[0].url, "https://example.test/a.xml");
        assert_eq!(entries[0].last_modified.as_deref(), Some("2026-01-01"));
    }

    #[test]
    fn rejects_non_sitemap_and_incomplete_xml_instead_of_reporting_empty_success() {
        for source in ["", "<html><body>Moved</body></html>", "<urlset><url>"] {
            assert!(sitemap_entries(source, 10).is_err(), "{source}");
        }
        assert_eq!(sitemap_entries("<urlset/>", 10).unwrap().1.len(), 0);
    }
}
