use regex::{Regex, RegexBuilder};
use scraper::{ElementRef, Html, Selector};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use sxd_document::{Package, dom};
use sxd_xpath::{Context, Factory, Value, XPath};

pub const MAX_RULES: usize = 64;
pub const MAX_SAMPLE_BYTES: usize = 64 * 1024;
const MAX_VALUE_BYTES: usize = 4096;
const MAX_MATCHES: usize = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Extraction,
    Search,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Rule {
    #[serde(default)]
    pub id: String,
    pub kind: Kind,
    pub method: String,
    pub expression: String,
    pub attribute: Option<String>,
    pub output: Option<String>,
    pub scope: Option<String>,
    pub expectation: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub id: String,
    pub kind: Kind,
    pub value: Option<String>,
    pub match_count: usize,
    pub matched: bool,
    pub truncated: bool,
    pub error: Option<String>,
}

enum Matcher<'a> {
    Css(Selector),
    XPath(XPath),
    Regex(Regex),
    Text(&'a str),
}

fn compile(rule: &Rule) -> Result<Matcher<'_>, String> {
    let expression = rule.expression.trim();
    if expression.is_empty() || expression.encode_utf16().count() > 4096 {
        return Err("Enter an expression between 1 and 4096 characters.".into());
    }
    if rule.kind == Kind::Search {
        if !matches!(rule.scope.as_deref().unwrap_or("html"), "html" | "text")
            || !matches!(
                rule.expectation.as_deref().unwrap_or("contains"),
                "contains" | "does_not_contain"
            )
        {
            return Err("Choose a valid search scope and expectation.".into());
        }
    } else {
        let output = rule.output.as_deref().unwrap_or("text");
        if !matches!(output, "text" | "html" | "all" | "attribute")
            || (output == "attribute"
                && rule
                    .attribute
                    .as_ref()
                    .is_none_or(|v| !(1..=256).contains(&v.trim().encode_utf16().count())))
            || (rule.method != "css" && output != "text")
        {
            return Err("Choose a valid extraction output. Markup and attribute output require a CSS selector.".into());
        }
    }
    match (rule.kind, rule.method.as_str()) {
        (Kind::Extraction, "css") => Selector::parse(expression)
            .map(Matcher::Css)
            .map_err(|error| format!("Invalid CSS selector: {error}")),
        (Kind::Extraction, "xpath") => Factory::new()
            .build(expression)
            .map_err(|error| format!("Invalid XPath: {error}"))?
            .map(Matcher::XPath)
            .ok_or_else(|| "Enter an XPath expression.".into()),
        (_, "regex") => RegexBuilder::new(expression)
            .size_limit(4 * 1024 * 1024)
            .build()
            .map(Matcher::Regex)
            .map_err(|error| format!("Invalid regex: {error}")),
        (Kind::Search, "text") => Ok(Matcher::Text(expression)),
        _ => Err("Choose a valid rule method.".into()),
    }
}

fn visible_text(document: &Html) -> String {
    let mut result = String::new();
    for word in super::visible_body_text(document).flat_map(str::split_whitespace) {
        if !result.is_empty() {
            result.push(' ');
        }
        result.push_str(word);
    }
    result
}

fn append_xpath_element<'a>(doc: dom::Document<'a>, source: ElementRef<'_>) -> dom::Element<'a> {
    let element = doc.create_element(source.value().name());
    for (name, value) in source.value().attrs() {
        element.set_attribute_value(name, value);
    }
    element
}

fn xpath_document(html: &Html) -> Package {
    let package = Package::new();
    let doc = package.as_document();
    let source = html.root_element();
    let root = append_xpath_element(doc, source);
    doc.root().append_child(root);
    let mut parents = vec![(source, root)];
    while let Some((source, target)) = parents.pop() {
        for node in source.children() {
            if let Some(element) = ElementRef::wrap(node) {
                let child = append_xpath_element(doc, element);
                target.append_child(child);
                parents.push((element, child));
            } else if let Some(text) = node.value().as_text() {
                target.append_child(doc.create_text(text));
            } else if let Some(comment) = node.value().as_comment() {
                target.append_child(doc.create_comment(comment));
            }
        }
    }
    package
}

fn append_value<'a>(result: &mut Outcome, value: impl FnOnce() -> Cow<'a, str>) {
    if result.match_count == MAX_MATCHES {
        result.truncated = true;
        return;
    }
    result.match_count += 1;
    if result.truncated {
        return;
    }
    let output = result.value.get_or_insert_with(String::new);
    let separator = usize::from(result.match_count > 1);
    let available = MAX_VALUE_BYTES.saturating_sub(output.len());
    if available < separator {
        result.truncated = true;
        return;
    }
    let value = value();
    if available == separator && !value.is_empty() {
        result.truncated = true;
        return;
    }
    if separator > 0 {
        output.push('\n');
    }
    let mut keep = value.len().min(available - separator);
    while !value.is_char_boundary(keep) {
        keep -= 1;
    }
    output.push_str(&value[..keep]);
    result.truncated |= keep < value.len();
}

fn count_matches(iter: impl Iterator, result: &mut Outcome) {
    let count = iter.take(MAX_MATCHES + 1).count();
    result.match_count = count.min(MAX_MATCHES);
    result.truncated = count > MAX_MATCHES;
}

pub fn evaluate(source: &str, rules: &[Rule]) -> Vec<Outcome> {
    evaluate_document(source, &Html::parse_document(source), rules)
}

pub(crate) fn evaluate_document(source: &str, document: &Html, rules: &[Rule]) -> Vec<Outcome> {
    let mut text = None;
    let mut xpath = None;
    rules
        .iter()
        .take(MAX_RULES)
        .map(|rule| {
            let mut result = Outcome {
                id: rule.id.clone(),
                kind: rule.kind,
                value: None,
                match_count: 0,
                matched: false,
                truncated: false,
                error: None,
            };
            let matcher = match compile(rule) {
                Ok(matcher) => matcher,
                Err(error) => {
                    result.error = Some(error);
                    return result;
                }
            };
            let haystack = if rule.kind == Kind::Search && rule.scope.as_deref() == Some("text") {
                text.get_or_insert_with(|| visible_text(document))
            } else {
                source
            };
            match matcher {
                Matcher::Css(selector) => {
                    let elements = document.select(&selector);
                    if let Some("attribute") = rule.output.as_deref() {
                        let name = rule.attribute.as_deref().unwrap().trim();
                        for value in elements
                            .filter_map(|element| element.value().attr(name))
                            .take(MAX_MATCHES + 1)
                        {
                            append_value(&mut result, || Cow::Borrowed(value));
                        }
                    } else {
                        for element in elements.take(MAX_MATCHES + 1) {
                            append_value(&mut result, || {
                                Cow::Owned(match rule.output.as_deref() {
                                    Some("html") => element.inner_html(),
                                    Some("all") => element.html(),
                                    _ => super::compact_text(element),
                                })
                            });
                        }
                    }
                }
                Matcher::XPath(query) => {
                    let package = xpath.get_or_insert_with(|| xpath_document(document));
                    match query.evaluate(&Context::new(), package.as_document().root()) {
                        Ok(Value::Nodeset(nodes)) => {
                            for node in nodes.document_order().into_iter().take(MAX_MATCHES + 1) {
                                append_value(&mut result, || Cow::Owned(node.string_value()));
                            }
                        }
                        Ok(value) => append_value(&mut result, || Cow::Owned(value.string())),
                        Err(error) => {
                            result.error = Some(format!("Could not evaluate XPath: {error}"))
                        }
                    }
                }
                Matcher::Regex(regex) if rule.kind == Kind::Search => {
                    count_matches(regex.find_iter(haystack), &mut result)
                }
                Matcher::Regex(regex) => {
                    for capture in regex.captures_iter(source).take(MAX_MATCHES + 1) {
                        let hit = capture.get(1).or_else(|| capture.get(0)).unwrap();
                        append_value(&mut result, || Cow::Borrowed(hit.as_str()));
                    }
                }
                Matcher::Text(pattern) => {
                    count_matches(haystack.match_indices(pattern), &mut result)
                }
            }
            if result.error.is_none() {
                result.matched = if rule.kind == Kind::Search
                    && rule.expectation.as_deref() == Some("does_not_contain")
                {
                    result.match_count == 0
                } else {
                    result.match_count > 0
                };
            }
            result
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extraction_and_search_use_the_same_ordered_html_sample() {
        let html = r#"<h1>Tea &amp; Coffee</h1><p data-price="12">In stock</p><p data-price="20">In stock</p><script>In stock</script>"#;
        let rules: Vec<Rule> = serde_json::from_str(r#"[
          {"kind":"extraction","method":"css","expression":"[data-price]","output":"attribute","attribute":"data-price"},
          {"kind":"extraction","method":"xpath","expression":"//p[@data-price > 13]/@data-price"},
          {"kind":"extraction","method":"regex","expression":"data-price=\"([0-9]+)\""},
          {"kind":"search","method":"text","scope":"text","expression":"In stock"},
          {"kind":"search","method":"regex","scope":"html","expression":"In stock"},
          {"kind":"search","method":"text","expression":"sold out","expectation":"does_not_contain"},
          {"kind":"extraction","method":"css","expression":"[=]"}
        ]"#).unwrap();
        let values = evaluate(html, &rules);
        assert_eq!(values[0].value.as_deref(), Some("12\n20"));
        assert_eq!(values[1].value.as_deref(), Some("20"));
        assert_eq!(values[2].value.as_deref(), Some("12\n20"));
        assert_eq!(values[3].match_count, 2);
        assert_eq!(values[4].match_count, 3);
        assert!(values[5].matched);
        assert!(values[6].error.is_some());
    }
    #[test]
    fn preserves_utf8_when_extraction_hits_the_value_limit() {
        let source = format!("<h1>{}</h1><h1>second</h1>", "€".repeat(1400));
        let rule: Rule =
            serde_json::from_str(r#"{"kind":"extraction","method":"css","expression":"h1"}"#)
                .unwrap();
        let result = evaluate(&source, &[rule]).remove(0);
        assert_eq!(result.match_count, 2);
        assert!(result.truncated);
        assert_eq!(result.value.unwrap(), "€".repeat(1365));
    }
}
