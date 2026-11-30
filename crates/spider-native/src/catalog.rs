use crate::db::{Database, Result, required, s};
use crate::queries::{MAX_RESULT_ROWS, result_range};
use rusqlite::{Connection, functions::FunctionFlags};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashMap, sync::OnceLock};
use url::Url;

#[derive(Clone, Deserialize)]
struct Expression {
    label: String,
    sql: String,
}
#[derive(Clone, Deserialize)]
struct View {
    scope: String,
    columns: Vec<Expression>,
    filters: Vec<Expression>,
    requirement: Option<String>,
}
#[derive(Deserialize)]
struct Catalog {
    tabs: HashMap<String, View>,
    body: String,
    records: String,
    external: String,
}

fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!(
            "../../../packages/workspace/native-catalog.generated.json"
        ))
        .expect("shared catalog")
    })
}

impl Database {
    fn configured_view(&self, id: &str, crawl: &str) -> Result<std::borrow::Cow<'static, View>> {
        let base = catalog().tabs.get(id).ok_or("Unknown analysis view")?;
        if !matches!(id, "custom-extraction" | "custom-search") {
            return Ok(std::borrow::Cow::Borrowed(base));
        }
        let search = id == "custom-search";
        let (table, values, rule_id, column) = if search {
            (
                "custom_search_rules",
                "custom_search_values",
                "rule_id",
                "match_count",
            )
        } else {
            (
                "custom_extractors",
                "custom_extraction_values",
                "extractor_id",
                "value",
            )
        };
        let policy = self.query(
            "SELECT CASE WHEN json_valid(settings_json) THEN json_type(COALESCE(settings_json->'$.customRules', settings_json->'$.customRuleMetadata')) END AS configured FROM crawl_settings WHERE crawl_id=?",
            &[json!(crawl)],
        )?;
        let definitions = if policy
            .first()
            .is_some_and(|row| row["configured"] == "array")
        {
            self.query(
                "SELECT value->>'id' AS id,value->>'name' AS name,value->>'expectation' AS expectation
                 FROM crawl_settings,json_each(COALESCE(settings_json->'$.customRules', settings_json->'$.customRuleMetadata'))
                 WHERE crawl_id=? AND value->>'kind'=? ORDER BY value->>'ordinal',value->>'id' LIMIT 200",
                &[json!(crawl), json!(if search { "search" } else { "extraction" })],
            )?
        } else {
            let expectation = if search { ",expectation" } else { "" };
            self.query(&format!(
                "SELECT id,name{expectation} FROM {table} WHERE project_id=(SELECT project_id FROM crawls WHERE id=?) ORDER BY ordinal,id LIMIT 200"), &[json!(crawl)])?
        };
        let mut view = base.clone();
        view.requirement = None;
        for rule in &definitions {
            let rule_name = s(rule, "name");
            let negated = rule["expectation"] == "does_not_contain";
            let label = if search {
                format!(
                    "{}: {rule_name}",
                    if negated {
                        "Does Not Contain"
                    } else {
                        "Contains"
                    }
                )
            } else if view.columns.iter().any(|column| column.label == rule_name) {
                format!("{rule_name} (extraction)")
            } else {
                rule_name.into()
            };
            if view.columns.iter().any(|column| column.label == label) {
                continue;
            }
            let id_literal = s(rule, "id").replace('\'', "''");
            let condition = format!("url_id=u.id AND {rule_id}='{id_literal}'");
            view.columns.push(Expression {
                label,
                sql: format!(
                    "CASE WHEN r.hop=11 THEN (SELECT {column} FROM {values} WHERE {condition}) END"
                ),
            });
            let match_value = if !search {
                "value IS NOT NULL"
            } else if negated {
                "match_count=0"
            } else {
                "match_count>0"
            };
            view.filters.push(Expression {
                label: if rule_name == "All" {
                    "Rule: All".into()
                } else {
                    rule_name.into()
                },
                sql: format!("EXISTS(SELECT 1 FROM {values} WHERE {condition} AND {match_value})"),
            });
        }
        if definitions.is_empty()
            || self.query(&format!("SELECT 1 FROM {values} value JOIN urls u ON u.id=value.url_id WHERE u.crawl_id=? LIMIT 1"), &[json!(crawl)])?.is_empty()
        {
            view.requirement = Some("This crawl has no custom results. Start a new crawl with rules configured.".into());
        }
        Ok(std::borrow::Cow::Owned(view))
    }

    pub fn catalog_page(&self, request: &Value) -> Result<Value> {
        let crawl = required(request, "crawlId")?;
        let view_id = required(request, "view")?;
        let range = result_range(request)?;
        let view = self.configured_view(view_id, crawl)?;
        let metadata = if matches!(view_id, "custom-extraction" | "custom-search") {
            json!({"columns": view.columns.iter().map(|column| &column.label).collect::<Vec<_>>(),
                "filters": view.filters.iter().map(|filter| &filter.label).collect::<Vec<_>>()})
        } else {
            json!({})
        };
        if let Some(requirement) = &view.requirement {
            if metadata["columns"].is_null() {
                return Err(requirement.clone());
            }
            return Ok(
                json!({"crawlId":crawl,"rows":[],"total":0,"hasMore":false,"nextCursor":null,"requirement":requirement,"customMetadata":metadata}),
            );
        }
        let filter_name = request["filter"].as_str().unwrap_or("All");
        let filter = view
            .filters
            .iter()
            .find(|filter| filter.label == filter_name)
            .ok_or("Unknown analysis filter")?;
        let columns = view_columns(&view, request)?;
        let search = s(request, "search");
        if search.chars().count() > 512 {
            return Err("Search is limited to 512 characters".into());
        }
        let (offset, limit, include_total) = if let Some(range) = range {
            (range.offset, range.limit, range.include_total)
        } else {
            let offset = match &request["after"] {
                Value::Null => 0,
                Value::Number(n) if n.as_u64() == Some(0) => 0,
                Value::String(s) => s.parse::<u32>().map_err(|_| "Invalid result cursor")?,
                _ => return Err("Invalid result cursor".into()),
            };
            (offset, MAX_RESULT_ROWS, true)
        };
        let external = view_id == "external";
        let cte = if external {
            &catalog().external
        } else {
            &catalog().records
        };
        let mut binds = vec![json!(crawl), json!(crawl)];
        let search_clause = if search.is_empty() {
            ""
        } else {
            let search = format!("%{search}%");
            if external {
                binds.push(json!(search));
                " AND r.url LIKE ?"
            } else {
                binds.extend([json!(search), json!(search), json!(search)]);
                " AND (r.url LIKE ? OR pm.title LIKE ? OR pm.meta_description LIKE ?)"
            }
        };
        let source = if external {
            format!("FROM grouped r WHERE 1=1{search_clause}")
        } else {
            format!(
                "{} WHERE ({}) AND ({}){search_clause}",
                catalog().body,
                view.scope,
                filter.sql
            )
        };
        let total = if include_total {
            Some(
                self.query(&format!("{cte} SELECT COUNT(*) AS total {source}"), &binds)?
                    .first()
                    .and_then(|row| row["total"].as_u64())
                    .unwrap_or(0),
            )
        } else {
            None
        };
        let order = columns
            .iter()
            .position(|column| column.label == s(request, "sort"))
            .map_or_else(|| "r.url".into(), |index| format!("v{index}"));
        let direction = if s(request, "direction") == "desc" {
            "DESC"
        } else {
            "ASC"
        };
        let fields = columns
            .iter()
            .enumerate()
            .map(|(index, column)| format!("{} AS v{index}", column.sql))
            .collect::<Vec<_>>()
            .join(",");
        let identity = if external {
            "NULL AS id, 11 AS hop"
        } else {
            "r.id,r.hop"
        };
        let ties = if external {
            "r.url"
        } else {
            "r.url,r.id,r.hop"
        };
        binds.extend([json!(limit + usize::from(total.is_none())), json!(offset)]);
        let data = self.query(&format!("{cte} SELECT {identity},r.url,{fields} {source} ORDER BY {order} {direction},{ties} LIMIT ? OFFSET ?"), &binds)?;
        let fetched = data.len();
        let mut rows = Vec::new();
        let mut size = 0;
        for row in data.into_iter().take(limit) {
            let mut out = json!({"id":row["id"],"hop":row["hop"],"url":row["url"]});
            for (index, column) in columns.iter().enumerate() {
                out[&column.label] = row[format!("v{index}")].clone();
            }
            size += out.to_string().len() + 1;
            if size > 900_000 {
                if rows.is_empty() {
                    return Err("A result row exceeds the protocol limit".into());
                }
                break;
            }
            rows.push(out);
        }
        let next = u64::from(offset) + rows.len() as u64;
        let has_more = total.map_or(rows.len() < fetched, |total| next < total);
        let mut page = json!({"crawlId":crawl,"rows":rows,"hasMore":has_more,
            "nextCursor":has_more.then(|| next.to_string()), "customMetadata":metadata});
        if let Some(total) = total {
            page["total"] = json!(total);
        }
        Ok(page)
    }

    pub fn export_catalog(&self, request: &Value) -> Result<Value> {
        let view =
            self.configured_view(required(request, "view")?, required(request, "crawlId")?)?;
        if let Some(requirement) = &view.requirement {
            return Err(requirement.clone());
        }
        let columns = view_columns(&view, request)?;
        let labels: Vec<_> = columns.iter().map(|column| column.label.as_str()).collect();
        self.export_rows(request, &labels, true, |query| self.catalog_page(query))
    }
}

fn view_columns<'a>(view: &'a View, request: &Value) -> Result<Vec<&'a Expression>> {
    let Some(labels) = request["columns"].as_array() else {
        return Ok(view.columns.iter().collect());
    };
    let mut used = std::collections::HashSet::new();
    if labels.is_empty() {
        return Err("Choose at least one column".into());
    }
    labels
        .iter()
        .map(|label| {
            let label = label.as_str().ok_or("Invalid analysis column")?;
            if !used.insert(label) {
                return Err("Duplicate analysis column".into());
            }
            view.columns
                .iter()
                .find(|column| column.label == label)
                .ok_or_else(|| "Unknown analysis column".into())
        })
        .collect()
}

fn http_url(value: &str) -> Option<Url> {
    Url::parse(value)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
}

fn resolve(target: &str, base: &str) -> Option<Url> {
    let target = target.trim();
    if target.is_empty() {
        return None;
    }
    http_url(base)?
        .join(target)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
}

fn split_outside(input: &str, sep: char) -> Vec<&str> {
    let (mut start, mut quoted, mut angled, mut escaped) = (0, false, false, false);
    let mut parts = Vec::new();
    for (index, ch) in input.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if quoted => escaped = true,
            '"' if !angled => quoted = !quoted,
            '<' if !quoted => angled = true,
            '>' if !quoted => angled = false,
            ch if ch == sep && !quoted && !angled => {
                parts.push(&input[start..index]);
                start = index + ch.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&input[start..]);
    parts
}

fn canonical_targets(value: &str, base: &str) -> String {
    let mut targets = Vec::new();
    for link in split_outside(value, ',') {
        let Some((target, parameters)) = link
            .trim()
            .strip_prefix('<')
            .and_then(|s| s.split_once('>'))
        else {
            continue;
        };
        let mut rel = None;
        let mut anchor = None;
        for part in split_outside(parameters, ';') {
            let Some((name, value)) = part.split_once('=') else {
                continue;
            };
            let value = value.trim().trim_matches('"');
            match name.trim().to_ascii_lowercase().as_str() {
                "rel" if rel.is_none() => rel = Some(value),
                "anchor" if anchor.is_none() => anchor = Some(value),
                _ => {}
            }
        }
        if rel.is_some_and(|value| {
            value
                .split_ascii_whitespace()
                .any(|rel| rel.eq_ignore_ascii_case("canonical"))
        }) && anchor.is_none_or(|anchor| resolve(anchor, base) == http_url(base))
            && resolve(target, base).is_some()
        {
            targets.push(target);
        }
    }
    json!(targets).to_string()
}

pub fn register(conn: &Connection) -> Result<()> {
    let flags = FunctionFlags::SQLITE_UTF8
        | FunctionFlags::SQLITE_DETERMINISTIC
        | FunctionFlags::SQLITE_INNOCUOUS;
    let result = (|| -> rusqlite::Result<()> {
        conn.create_scalar_function("spider_resolve_url", 2, flags, |ctx| {
            let target: Option<String> = ctx.get(0)?;
            let base: Option<String> = ctx.get(1)?;
            Ok(target
                .zip(base)
                .and_then(|(target, base)| resolve(&target, &base))
                .map(|url| url.to_string()))
        })?;
        conn.create_scalar_function("spider_hostname", 1, flags, |ctx| {
            let value: Option<String> = ctx.get(0)?;
            Ok(value
                .and_then(|value| http_url(&value))
                .and_then(|url| url.host_str().map(str::to_owned)))
        })?;
        conn.create_scalar_function("spider_http_canonicals", 2, flags, |ctx| {
            let header: Option<String> = ctx.get(0)?;
            let base: Option<String> = ctx.get(1)?;
            Ok(header.zip(base).map_or_else(
                || "[]".to_owned(),
                |(header, base)| canonical_targets(&header, &base),
            ))
        })?;
        conn.create_scalar_function("spider_url_flags", 1, flags, |ctx| {
            let raw = ctx.get::<Option<String>>(0)?.unwrap_or_default();
            let decoded = percent_encoding::percent_decode_str(&raw)
                .decode_utf8()
                .unwrap_or(std::borrow::Cow::Borrowed(&raw));
            let tracking = http_url(&raw).is_some_and(|url| {
                url.query_pairs().any(|(key, _)| {
                    let key = key.to_ascii_lowercase();
                    key == "_ga"
                        || key == "_gl"
                        || key
                            .strip_prefix("utm_")
                            .is_some_and(|suffix| !suffix.is_empty())
                })
            });
            Ok(
                json!({"nonAscii":decoded.chars().any(|ch| !(' '..='~').contains(&ch)),
                "uppercase":decoded!=decoded.to_lowercase(),"tracking":tracking})
                .to_string(),
            )
        })
    })();
    result.map_err(|error| error.to_string())
}
