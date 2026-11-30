use crate::PageExtract;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditRule {
    pub id: &'static str,
    pub version: &'static str,
    pub category: &'static str,
    pub priority: &'static str,
    pub title: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditIssue {
    pub rule_id: &'static str,
    pub rule_version: &'static str,
    pub priority: &'static str,
    pub title: &'static str,
    pub evidence: String,
}

#[derive(Debug, Clone, Copy)]
pub struct AuditInput<'a> {
    pub status: u16,
    pub is_https: bool,
    pub redirect_count: usize,
    pub header_noindex: bool,
    pub canonical_target_redirect: bool,
    pub extracted: &'a PageExtract,
}

macro_rules! rules {
    ($(($id:literal, $category:literal, $priority:literal, $title:literal)),+ $(,)?) => {
        &[$(AuditRule { id: $id, version: "1", category: $category, priority: $priority, title: $title }),+]
    };
}

pub fn registry() -> &'static [AuditRule] {
    rules!(
        (
            "response.client_error",
            "response",
            "high",
            "Client error response"
        ),
        (
            "response.server_error",
            "response",
            "critical",
            "Server error response"
        ),
        (
            "response.redirect",
            "response",
            "medium",
            "Redirect response"
        ),
        (
            "response.redirect_chain",
            "response",
            "medium",
            "Redirect chain"
        ),
        (
            "response.redirect_loop",
            "response",
            "high",
            "Redirect loop"
        ),
        (
            "response.body_too_large",
            "response",
            "high",
            "Body too large to analyze"
        ),
        ("response.timeout", "response", "high", "Request timeout"),
        (
            "metadata.title_missing",
            "metadata",
            "high",
            "Missing title"
        ),
        (
            "metadata.title_multiple",
            "metadata",
            "medium",
            "Multiple titles"
        ),
        (
            "metadata.description_missing",
            "metadata",
            "medium",
            "Missing meta description"
        ),
        ("headings.h1_missing", "headings", "medium", "Missing H1"),
        (
            "directives.noindex",
            "directives",
            "low",
            "Noindex directive"
        ),
        (
            "directives.header_noindex",
            "directives",
            "low",
            "Header noindex directive"
        ),
        (
            "canonical.missing",
            "canonical",
            "medium",
            "Missing canonical"
        ),
        (
            "canonical.multiple",
            "canonical",
            "high",
            "Multiple canonicals"
        ),
        (
            "canonical.target_redirect",
            "canonical",
            "medium",
            "Canonical target redirects"
        ),
        (
            "links.internal_broken",
            "links",
            "high",
            "Broken internal link"
        ),
        (
            "images.alt_missing",
            "images",
            "medium",
            "Image alt text missing"
        ),
        ("security.http_page", "security", "high", "HTTP page"),
        ("robots.blocked", "crawl", "high", "Blocked by robots.txt"),
        (
            "sitemap.url_error",
            "sitemap",
            "medium",
            "Sitemap URL error"
        ),
    )
}

fn issue(rule_id: &'static str, evidence: String) -> AuditIssue {
    let rule = registry()
        .iter()
        .find(|rule| rule.id == rule_id)
        .expect("registered audit rule");
    AuditIssue {
        rule_id,
        rule_version: rule.version,
        priority: rule.priority,
        title: rule.title,
        evidence,
    }
}

pub fn evaluate(input: AuditInput<'_>) -> Vec<AuditIssue> {
    let page = input.extracted;
    let mut issues = Vec::new();
    if (400..500).contains(&input.status) {
        issues.push(issue("response.client_error", input.status.to_string()));
    }
    if (500..600).contains(&input.status) {
        issues.push(issue("response.server_error", input.status.to_string()));
    }
    if input.redirect_count > 0 {
        issues.push(issue("response.redirect", input.redirect_count.to_string()));
    }
    if input.redirect_count > 1 {
        issues.push(issue(
            "response.redirect_chain",
            input.redirect_count.to_string(),
        ));
    }
    if page.title.is_none() {
        issues.push(issue("metadata.title_missing", "title count=0".to_owned()));
    }
    if page.title_count > 1 {
        issues.push(issue(
            "metadata.title_multiple",
            page.title_count.to_string(),
        ));
    }
    if page.description.is_none() {
        issues.push(issue(
            "metadata.description_missing",
            "description count=0".to_owned(),
        ));
    }
    if page.h1_values.is_empty() {
        issues.push(issue("headings.h1_missing", "h1 count=0".to_owned()));
    }
    if page.noindex {
        issues.push(issue(
            "directives.noindex",
            "meta robots noindex".to_owned(),
        ));
    }
    if input.header_noindex {
        issues.push(issue(
            "directives.header_noindex",
            "x-robots-tag noindex".to_owned(),
        ));
    }
    if page.canonicals.is_empty() {
        issues.push(issue("canonical.missing", "canonical count=0".to_owned()));
    }
    if page.canonicals.len() > 1 {
        issues.push(issue(
            "canonical.multiple",
            page.canonicals.len().to_string(),
        ));
    }
    if input.canonical_target_redirect {
        issues.push(issue(
            "canonical.target_redirect",
            "canonical target returned a redirect".to_owned(),
        ));
    }
    if page.image_no_alt_count > 0 {
        issues.push(issue(
            "images.alt_missing",
            page.image_no_alt_count.to_string(),
        ));
    }
    if !input.is_https {
        issues.push(issue("security.http_page", "scheme=http".to_owned()));
    }
    issues
}

pub fn evaluate_non_html(
    status: u16,
    is_https: bool,
    header_noindex: bool,
    redirect_count: usize,
) -> Vec<AuditIssue> {
    let mut issues = Vec::new();
    if (400..500).contains(&status) {
        issues.push(issue("response.client_error", status.to_string()));
    }
    if (500..600).contains(&status) {
        issues.push(issue("response.server_error", status.to_string()));
    }
    if redirect_count > 0 {
        issues.push(issue("response.redirect", redirect_count.to_string()));
    }
    if redirect_count > 1 {
        issues.push(issue("response.redirect_chain", redirect_count.to_string()));
    }
    if header_noindex {
        issues.push(issue(
            "directives.header_noindex",
            "x-robots-tag noindex".to_owned(),
        ));
    }
    if !is_https {
        issues.push(issue("security.http_page", "scheme=http".to_owned()));
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_contains_required_rule_ids() {
        assert_eq!(registry().len(), 21);
        assert!(registry().iter().any(|rule| rule.id == "robots.blocked"));
        assert!(
            registry()
                .iter()
                .any(|rule| rule.id == "response.body_too_large")
        );
    }

    #[test]
    fn evaluator_is_deterministic_and_evidence_bearing() {
        let page = PageExtract {
            title: None,
            title_count: 0,
            description: None,
            description_count: 0,
            h1_values: Vec::new(),
            canonicals: Vec::new(),
            noindex: true,
            image_no_alt_count: 2,
            links: Vec::new(),
            resources: Vec::new(),
            content_hash: "hash".into(),
            ..Default::default()
        };
        let input = AuditInput {
            status: 404,
            is_https: false,
            redirect_count: 2,
            header_noindex: true,
            canonical_target_redirect: true,
            extracted: &page,
        };
        let first = evaluate(input);
        assert_eq!(first, evaluate(input));
        assert!(
            first
                .iter()
                .any(|issue| issue.rule_id == "response.client_error" && issue.evidence == "404")
        );
        assert!(
            first
                .iter()
                .any(|issue| issue.rule_id == "images.alt_missing" && issue.evidence == "2")
        );
        assert!(
            first
                .iter()
                .any(|issue| issue.rule_id == "directives.header_noindex")
        );
        assert!(
            first
                .iter()
                .any(|issue| issue.rule_id == "canonical.target_redirect")
        );
    }
}
