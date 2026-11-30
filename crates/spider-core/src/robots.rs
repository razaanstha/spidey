//! Robots Exclusion Protocol matching (RFC 9309). Fetching and caching belong
//! to the HTTP engine; this module is deterministic and performs no I/O.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub allow: bool,
    pub path: String,
}

#[derive(Debug, Default, Clone)]
pub struct Group {
    pub agents: Vec<String>,
    pub rules: Vec<Rule>,
}

#[derive(Debug, Default, Clone)]
pub struct Robots {
    pub groups: Vec<Group>,
    pub sitemaps: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Decision<'a> {
    pub allowed: bool,
    pub matched: Option<&'a Rule>,
}

impl Robots {
    pub fn parse(source: &str) -> Self {
        let mut result = Self::default();
        let mut group = Group::default();
        let mut rules_started = false;
        for line in source.trim_start_matches('\u{feff}').split(['\r', '\n']) {
            let line = line.split('#').next().unwrap_or_default().trim();
            let Some((name, value)) = line.split_once(':') else {
                continue;
            };
            let value = value.trim();
            match name.trim().to_ascii_lowercase().as_str() {
                "user-agent" => {
                    if value.is_empty()
                        || (value != "*"
                            && !value
                                .bytes()
                                .all(|c| c.is_ascii_alphabetic() || c == b'_' || c == b'-'))
                    {
                        continue;
                    }
                    if rules_started {
                        result.groups.push(std::mem::take(&mut group));
                        rules_started = false;
                    }
                    group.agents.push(value.to_ascii_lowercase());
                }
                "allow" | "disallow" if !group.agents.is_empty() => {
                    rules_started = true;
                    // Empty patterns impose no restriction but still terminate
                    // the preceding user-agent section.
                    if value.starts_with('/') && !value.chars().any(char::is_control) {
                        group.rules.push(Rule {
                            allow: name.trim().eq_ignore_ascii_case("allow"),
                            path: value.to_owned(),
                        });
                    }
                }
                "sitemap" => {
                    if let Ok(url) = url::Url::parse(value)
                        && matches!(url.scheme(), "http" | "https")
                        && !result.sitemaps.iter().any(|entry| entry == value)
                    {
                        result.sitemaps.push(value.to_owned());
                    }
                }
                _ => {}
            }
        }
        if !group.agents.is_empty() {
            result.groups.push(group);
        }
        result
    }

    /// `path_and_query` is the URL's serialized path followed by its query.
    /// The caller passes a product token, not the full HTTP User-Agent header.
    pub fn decide(&self, product: &str, path_and_query: &str) -> Decision<'_> {
        if path_and_query.split('?').next() == Some("/robots.txt") {
            return Decision {
                allowed: true,
                matched: None,
            };
        }
        let explicit = self.groups.iter().any(|group| {
            group
                .agents
                .iter()
                .any(|agent| agent.eq_ignore_ascii_case(product))
        });
        let target = comparison_octets(path_and_query);
        let matched = self
            .groups
            .iter()
            .filter(|group| {
                group.agents.iter().any(|agent| {
                    if explicit {
                        agent.eq_ignore_ascii_case(product)
                    } else {
                        agent == "*"
                    }
                })
            })
            .flat_map(|group| &group.rules)
            .filter_map(|rule| {
                let pattern = comparison_octets(&rule.path);
                let length = pattern.iter().filter(|&&c| c != b'*' && c != b'$').count();
                matches(&pattern, &target).then_some((rule, length))
            })
            .max_by_key(|(rule, length)| (*length, rule.allow))
            .map(|(rule, _)| rule);
        Decision {
            allowed: matched.is_none_or(|rule| rule.allow),
            matched,
        }
    }
}

fn comparison_octets(value: &str) -> Vec<u8> {
    const HEX: &[u8] = b"0123456789ABCDEF";
    let bytes = value.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2]))
        {
            let decoded = high * 16 + low;
            if decoded.is_ascii_alphanumeric() || b"-._~".contains(&decoded) {
                output.push(decoded);
            } else {
                output.extend([b'%', HEX[usize::from(high)], HEX[usize::from(low)]]);
            }
            index += 3;
            continue;
        }
        if !byte.is_ascii() {
            output.extend([
                b'%',
                HEX[usize::from(byte >> 4)],
                HEX[usize::from(byte & 15)],
            ]);
        } else {
            output.push(byte);
        }
        index += 1;
    }
    output
}

fn hex(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

// Iterative glob matching avoids recursion and a path-sized matrix per rule.
fn matches(pattern: &[u8], target: &[u8]) -> bool {
    let anchored = pattern.last() == Some(&b'$');
    let pattern = if anchored {
        &pattern[..pattern.len() - 1]
    } else {
        pattern
    };
    let (mut p, mut t) = (0, 0);
    let mut star = None;
    let mut retry = 0;
    loop {
        if p == pattern.len() && (!anchored || t == target.len()) {
            return true;
        }
        if pattern.get(p) == Some(&b'*') {
            star = Some(p);
            p += 1;
            retry = t;
        } else if t < target.len() && pattern.get(p) == target.get(t) {
            p += 1;
            t += 1;
        } else if let Some(previous) = star {
            if retry == target.len() {
                return false;
            }
            retry += 1;
            t = retry;
            p = previous + 1;
        } else {
            return false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combines_explicit_groups_and_ignores_wildcard_when_matched() {
        let robots = Robots::parse(
            "User-agent: *\nDisallow: /\nUser-agent: Spider\nDisallow: /a\nUser-agent: Other\nUser-agent: SPIDER\nDisallow: /b",
        );
        assert!(robots.decide("Spider", "/c").allowed);
        assert!(!robots.decide("Spider", "/a").allowed);
        assert!(!robots.decide("Spider", "/b").allowed);
        assert!(!robots.decide("Unknown", "/c").allowed);
    }

    #[test]
    fn longest_rule_wins_and_allow_breaks_ties() {
        let robots = Robots::parse(
            "User-agent: *\nDisallow: /private\nAllow: /private/public\nDisallow: /same\nAllow: /same",
        );
        assert!(!robots.decide("Spider", "/private/file").allowed);
        assert!(robots.decide("Spider", "/private/public/file").allowed);
        assert!(robots.decide("Spider", "/same").allowed);
        assert!(robots.decide("Spider", "/Private").allowed);
    }

    #[test]
    fn wildcard_anchor_and_query_are_matched() {
        let robots = Robots::parse("User-agent: *\nDisallow: /*.pdf$\nDisallow: /*?secret=*");
        assert!(!robots.decide("Spider", "/a/b.pdf").allowed);
        assert!(robots.decide("Spider", "/a.pdf?download=1").allowed);
        assert!(!robots.decide("Spider", "/a?secret=1").allowed);
        assert!(robots.decide("Spider", "/a.pdf/next").allowed);
    }

    #[test]
    fn percent_encoding_preserves_reserved_and_normalizes_unicode() {
        let robots = Robots::parse(
            "User-agent: *\nDisallow: /a%2Fb\nDisallow: /café\nDisallow: /~private\nDisallow: /literal%2A",
        );
        for target in [
            "/a%2fb",
            "/caf%C3%A9",
            "/caf%c3%a9",
            "/café",
            "/%7eprivate",
            "/literal%2a",
        ] {
            assert!(!robots.decide("Spider", target).allowed, "{target}");
        }
        assert!(robots.decide("Spider", "/a/b").allowed);
        assert!(robots.decide("Spider", "/literal-anything").allowed);
    }

    #[test]
    fn tolerates_comments_bom_malformed_lines_and_empty_rules() {
        let robots = Robots::parse(
            "\u{feff}Disallow: /orphan\rUser-agent: Spider\rDisallow: # empty\rgarbage\rSitemap: https://example.test/sitemap.xml\rUnknown: record\rUser-agent: Other\rDisallow: /\rSitemap: javascript:bad",
        );
        assert!(robots.decide("Spider", "/orphan").allowed);
        assert!(robots.decide("Spider", "/anything").allowed);
        assert!(!robots.decide("Other", "/anything").allowed);
        assert!(robots.decide("Other", "/robots.txt").allowed);
        assert_eq!(robots.sitemaps, ["https://example.test/sitemap.xml"]);
        assert_eq!(robots.groups.len(), 2);
    }

    #[test]
    fn empty_or_unmatched_rules_allow_and_evidence_identifies_winner() {
        assert!(Robots::parse("").decide("Spider", "/").allowed);
        let robots = Robots::parse("User-agent: Other\nDisallow: /");
        assert!(robots.decide("Spider", "/").allowed);
        let robots = Robots::parse("User-agent: *\nDisallow: /a\nDisallow: /abc");
        assert_eq!(
            robots.decide("Spider", "/abcd").matched.unwrap().path,
            "/abc"
        );
    }
}
