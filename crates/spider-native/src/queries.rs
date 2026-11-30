use crate::db::{Database, Result, id, required, s};
use serde_json::{Value, json};
use std::{
    fs::OpenOptions,
    io::{BufWriter, Write},
    path::Path,
};
const ROWS: &str = include_str!("result-rows.sql");
pub const MAX_RESULT_ROWS: usize = 200;
const INSPECTION_ISSUES: &str = "SELECT o.rule_id AS ruleId,o.rule_version AS ruleVersion,i.title,i.priority,json_extract(o.evidence_json,'$.evidence') AS evidence FROM issue_occurrences o JOIN issues i ON i.rule_id=o.rule_id AND i.rule_version=o.rule_version WHERE o.url_id=?";
const FIELDS: &[&str] = &[
    "status",
    "indexability",
    "contentType",
    "depth",
    "url",
    "title",
    "description",
    "h1",
    "canonical",
    "wordCount",
    "inlinks",
    "responseTimeMs",
    "sizeBytes",
    "issueCount",
];
fn numeric(field: &str) -> bool {
    [
        "status",
        "depth",
        "wordCount",
        "inlinks",
        "responseTimeMs",
        "sizeBytes",
        "issueCount",
    ]
    .contains(&field)
}
fn expression(field: &str) -> Result<String> {
    if field == "rowid" {
        return Ok("r.cursorRow".into());
    }
    if !FIELDS.contains(&field) {
        return Err("Unknown result field".into());
    }
    Ok(format!(
        "COALESCE(r.{field},{})",
        if numeric(field) {
            if ["status", "responseTimeMs"].contains(&field) {
                "-1"
            } else {
                "0"
            }
        } else {
            "''"
        }
    ))
}
fn like(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

pub struct ResultRange {
    pub offset: u32,
    pub limit: usize,
    pub include_total: bool,
}

pub fn result_range(request: &Value) -> Result<Option<ResultRange>> {
    let Some(offset) = request.get("offset") else {
        return Ok(None);
    };
    if !request["after"].is_null() {
        return Err("Use either a result offset or a cursor".into());
    }
    let offset = offset
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
        .ok_or("Invalid result offset")?;
    let limit = match request.get("limit") {
        None => MAX_RESULT_ROWS,
        Some(value) => value
            .as_u64()
            .filter(|limit| (1..=MAX_RESULT_ROWS as u64).contains(limit))
            .ok_or("Invalid result limit")? as usize,
    };
    Ok(Some(ResultRange {
        offset,
        limit,
        include_total: request["includeTotal"] != false,
    }))
}

impl Database {
    pub fn page(&self, p: &Value) -> Result<Value> {
        let crawl = required(p, "crawlId")?;
        let range = result_range(p)?;
        let sort = p["sort"].as_str().unwrap_or("rowid");
        let expr = expression(sort)?;
        let order = if sort != "rowid" && s(p, "direction") == "desc" {
            "DESC"
        } else {
            "ASC"
        };
        let comparator = if order == "DESC" { "<" } else { ">" };
        let failed = p["failedOnly"] == true;
        let mut args = vec![json!(crawl), json!(crawl)];
        let mut conditions = String::new();
        if p["issueOnly"] == true {
            conditions.push_str(" AND r.issueCount>0");
        }
        if !s(p, "issueRule").is_empty() {
            conditions.push_str(" AND EXISTS (SELECT 1 FROM issue_occurrences io WHERE io.url_id=r.id AND io.crawl_id=? AND io.rule_id=?)");
            args.extend([json!(crawl), p["issueRule"].clone()]);
        }
        if failed {
            conditions.push_str(" AND r.urlState='failed' AND r.hop=11");
        }
        if p["htmlOnly"] == true {
            conditions.push_str(" AND (lower(trim(substr(r.contentType,1,instr(r.contentType||';',';')-1))) IN ('text/html','application/xhtml+xml'))");
        }
        if !s(p, "search").is_empty() {
            conditions.push_str(" AND (r.url LIKE ? ESCAPE '\\' OR COALESCE(r.title,'') LIKE ? ESCAPE '\\' OR COALESCE(r.description,'') LIKE ? ESCAPE '\\')");
            let term = json!(format!("%{}%", like(s(p, "search"))));
            args.extend([term.clone(), term.clone(), term]);
        }
        let filters = p["filters"].as_array();
        if filters.is_some_and(|x| x.len() > 20) {
            return Err("Too many filters".into());
        }
        for f in filters.into_iter().flatten() {
            let field = required(f, "field")?;
            let e = expression(field)?;
            let op = required(f, "operator")?;
            let text = s(f, "value");
            if text.len() > 8192 {
                return Err("Filter value too long".into());
            }
            let operator = match op {
                "contains" | "startsWith" | "endsWith" => "LIKE",
                "notContains" => "NOT LIKE",
                "equals" => "=",
                "notEquals" => "!=",
                "greaterThan" => ">",
                "greaterThanOrEquals" => ">=",
                "lessThan" => "<",
                "lessThanOrEquals" => "<=",
                "isEmpty" => {
                    conditions.push_str(&format!(" AND {e}=''"));
                    continue;
                }
                "isNotEmpty" => {
                    conditions.push_str(&format!(" AND {e}!=''"));
                    continue;
                }
                _ => return Err("Unknown filter operator".into()),
            };
            conditions.push_str(&format!(
                " AND {e} {operator} ?{}",
                if operator.contains("LIKE") {
                    " ESCAPE '\\'"
                } else {
                    ""
                }
            ));
            args.push(if operator.contains("LIKE") {
                json!(match op {
                    "startsWith" => format!("{}%", like(text)),
                    "endsWith" => format!("%{}", like(text)),
                    _ => format!("%{}%", like(text)),
                })
            } else if numeric(field) {
                let n = text.parse::<f64>().map_err(|_| "Numeric filter required")?;
                if !n.is_finite() {
                    return Err("Finite number required".into());
                }
                json!(n)
            } else {
                json!(text)
            });
        }
        let cursor = if let Some(text) = p["after"].as_str() {
            Some(serde_json::from_str::<Value>(text).map_err(|_| "Invalid result cursor")?)
        } else {
            None
        };
        if let Some(cursor) = cursor {
            let row = cursor["rowid"].as_u64().ok_or("Invalid cursor row")?;
            let hop = cursor["hop"]
                .as_u64()
                .filter(|h| *h <= 11)
                .ok_or("Invalid cursor hop")?;
            conditions.push_str(&format!(" AND ({expr} {comparator} ? OR ({expr}=? AND (r.cursorRow {comparator} ? OR (r.cursorRow=? AND r.hop {comparator} ?))))"));
            args.extend([
                cursor["value"].clone(),
                cursor["value"].clone(),
                json!(row),
                json!(row),
                json!(hop),
            ]);
        } else if let Some(after) = p["after"].as_u64().filter(|x| *x > 0) {
            conditions.push_str(" AND r.cursorRow>?");
            args.push(json!(after));
        }
        let base = ROWS.replace(
            "__RESULT_URL__",
            if failed {
                "u.normalized_url"
            } else {
                "COALESCE(u.final_url,u.normalized_url)"
            },
        );
        let source = format!("FROM result_rows r WHERE 1=1{conditions}");
        let total = if range.as_ref().is_some_and(|range| range.include_total) {
            self.query(&format!("{base} SELECT COUNT(*) AS total {source}"), &args)?
                .into_iter()
                .next()
                .and_then(|row| row["total"].as_u64())
        } else {
            None
        };
        let (limit, offset) = range
            .as_ref()
            .map_or((MAX_RESULT_ROWS, 0), |range| (range.limit, range.offset));
        args.extend([json!(limit + 1), json!(offset)]);
        let mut rows = self.query(
            &format!("{base} SELECT r.*, {expr} AS sortCursor {source} ORDER BY {expr} {order},r.cursorRow {order},r.hop {order} LIMIT ? OFFSET ?"),
            &args,
        )?;
        let mut has_more = rows.len() > limit;
        rows.truncate(limit);
        // Reserve envelope space and bound the serialized page, including large titles.
        let mut bytes = 0;
        let mut keep = 0;
        for row in &rows {
            let size = serde_json::to_vec(row).map_err(|e| e.to_string())?.len() + 1;
            if bytes + size > 900_000 {
                break;
            }
            bytes += size;
            keep += 1;
        }
        if keep == 0 && !rows.is_empty() {
            return Err("A result row exceeds the protocol limit".into());
        }
        has_more |= keep < rows.len();
        rows.truncate(keep);
        let next = rows
            .last()
            .map(|r| {
                json!(
                    json!({"value":r["sortCursor"],"rowid":r["cursorRow"],"hop":r["hop"]})
                        .to_string()
                )
            })
            .unwrap_or(Value::Null);
        for row in &mut rows {
            row["cursor"] = row["cursorRow"].clone();
            row.as_object_mut().unwrap().remove("sortCursor");
            row.as_object_mut().unwrap().remove("urlState");
        }
        let mut page = json!({"crawlId":crawl,"rows":rows,"nextCursor":if has_more{next}else{Value::Null},"hasMore":has_more});
        if let Some(total) = total {
            page["total"] = json!(total);
        }
        Ok(page)
    }
    pub fn inspect(&self, url: &str, hop: Option<u64>) -> Result<Value> {
        let mut p=self.query("SELECT id AS urlId,requested_url AS requestedUrl,normalized_url AS normalizedUrl,final_url AS finalUrl FROM urls WHERE id=?",&[json!(url)])?.into_iter().next().ok_or("URL does not exist")?;
        let latest = self.query(
            "SELECT id AS fetchId,error_category AS errorCategory,status,content_type AS contentType,size_bytes AS sizeBytes,size_state AS sizeState,body_state AS bodyState FROM fetches WHERE url_id=? ORDER BY attempt DESC,fetched_at DESC,rowid DESC LIMIT 1",
            &[json!(url)],
        )?;
        let mut fetch_id = Value::Null;
        let mut error_category = Value::Null;
        if let Some(row) = latest.first() {
            let mut metadata = row.as_object().unwrap().clone();
            fetch_id = metadata.remove("fetchId").unwrap_or(Value::Null);
            error_category = metadata.remove("errorCategory").unwrap_or(Value::Null);
            p.as_object_mut().unwrap().extend(metadata);
        }
        p["redirects"] = json!(self.query(
            "SELECT hop,from_url AS fromUrl,to_url AS toUrl,status FROM redirects WHERE fetch_id=? ORDER BY hop LIMIT 10",
            std::slice::from_ref(&fetch_id),
        )?);
        p["hop"] = json!(hop);
        if let Some(hop) = hop {
            let response = self.query(
                "SELECT from_url AS address,status,headers_json AS headers FROM redirects WHERE fetch_id=? AND hop=?",
                &[fetch_id.clone(), json!(hop)],
            )?.into_iter().next().ok_or("Redirect response does not exist")?;
            let headers: Vec<(String, String)> =
                serde_json::from_str(s(&response, "headers")).unwrap_or_default();
            p["requestedUrl"] = response["address"].clone();
            p["status"] = response["status"].clone();
            p["contentType"] = json!(
                headers
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
                    .map(|(_, value)| value)
            );
            p["sizeBytes"] = Value::Null;
            p["sizeState"] = json!("unknown");
            p["bodyState"] = json!("skipped");
            p["headers"] = json!(
                headers
                    .into_iter()
                    .take(64)
                    .map(|(name, value)| json!({"name":name,"value":value}))
                    .collect::<Vec<_>>()
            );
        } else {
            p["headers"] = json!(self.query(
                "SELECT name,value FROM response_headers WHERE fetch_id=? ORDER BY rowid LIMIT 64",
                std::slice::from_ref(&fetch_id),
            )?);
        }
        p["error"] = if error_category.is_string() {
            self.query(
                "SELECT payload_json FROM crawl_events WHERE type='page_failed' AND json_extract(payload_json,'$.urlId')=? AND (json_extract(payload_json,'$.fetchId')=? OR (json_extract(payload_json,'$.fetchId') IS NULL AND json_extract(payload_json,'$.code')=?)) ORDER BY created_at DESC,rowid DESC LIMIT 1",
                &[json!(url), fetch_id, error_category],
            )?
            .first()
            .and_then(|event| serde_json::from_str(s(event, "payload_json")).ok())
            .unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        if hop.is_some() {
            if p["error"].is_object() {
                p["issues"] = json!(self.query(
                    &format!("{INSPECTION_ISSUES} AND o.rule_id IN ('response.redirect_loop','response.timeout','robots.blocked') ORDER BY o.rule_id LIMIT 20"),
                    &[json!(url)],
                )?);
            }
            return Ok(bound_inspection(p));
        }
        if let Some(metadata) = self.query(
            "SELECT title,meta_description AS description,indexability,indexability_reason AS indexabilityReason,language,word_count AS wordCount,html_evidence AS htmlEvidence FROM page_metadata WHERE url_id=?",
            &[json!(url)],
        )?.into_iter().next() {
            let mut values = metadata.as_object().unwrap().clone();
            let html: Value = serde_json::from_str(s(&metadata, "htmlEvidence")).unwrap_or_default();
            values.remove("htmlEvidence");
            p.as_object_mut().unwrap().extend(values);
            let mut fields: Vec<_> = [("Language", "language"), ("Word count", "wordCount"), ("Indexability reason", "indexabilityReason")]
                .into_iter().filter(|(_, key)| !p[key].is_null() && p[key].as_str() != Some(""))
                .map(|(label, key)| json!({"label":label,"value":p[key]})).collect();
            let rendering = &html["rendering"];
            if rendering.is_object() {
                p["rendering"] = rendering.clone();
                if rendering["status"] == "rendered" {
                    fields.push(json!({"label":"Rendering","value":format!("WebKit {}", s(rendering, "engineVersion"))}));
                    fields.push(json!({"label":"Links found only after rendering","value":rendering["renderedOnlyLinks"]}));
                    for (label, original, current) in [
                        ("Original title", "originalTitle", p["title"].as_str()),
                        ("Original meta description", "originalDescription", p["description"].as_str()),
                        ("Original H1", "originalH1", html["h1"][0].as_str()),
                        ("Original canonical", "originalCanonical", html["canonicals"][0].as_str()),
                    ] {
                        if rendering[original].as_str() != current {
                            fields.push(json!({"label":label,"value":rendering[original].as_str().unwrap_or("Missing")}));
                        }
                    }
                } else {
                    fields.push(json!({"label":"Rendering","value":format!("HTML fallback. {}", s(rendering, "error"))}));
                }
            }
            for (label, key, fallback) in [("Title", "titles", "title"), ("Meta description", "descriptions", "description"), ("Robots directive", "metaRobots", ""), ("Meta keywords", "metaKeywords", ""), ("Base URL", "baseHref", "")] {
                if let Some(values) = html[key].as_array().filter(|values| !values.is_empty()) {
                    fields.extend(values.iter().take(20).map(|value| json!({"label":label,"value":value})));
                } else if let Some(value) = html[key].as_str().or_else(|| p[fallback].as_str()) {
                    fields.push(json!({"label":label,"value":value}));
                }
            }
            fields.extend(self.query(
                "SELECT 'H' || level AS label,value FROM headings WHERE url_id=? ORDER BY level,ordinal LIMIT 100",
                &[json!(url)],
            )?);
            p["metadata"] = json!(fields);
        }
        for (key, sql) in [
            (
                "canonicals",
                "SELECT target FROM canonicals WHERE url_id=? ORDER BY ordinal LIMIT 20",
            ),
            (
                "outlinks",
                "SELECT raw_target AS rawTarget,normalized_target AS normalizedTarget,fragment,is_internal AS isInternal FROM links WHERE source_url_id=? ORDER BY rowid LIMIT 1000",
            ),
            (
                "resources",
                "SELECT raw_target AS rawTarget,normalized_target AS normalizedTarget,kind,fragment FROM resource_refs WHERE source_url_id=? ORDER BY rowid LIMIT 1000",
            ),
            (
                "images",
                "SELECT r.normalized_target AS address,f.status,f.content_type AS contentType,
                    CASE WHEN f.size_state<>'unknown' THEN f.size_bytes END AS sizeBytes
                 FROM resource_refs r LEFT JOIN fetches f ON f.id=(SELECT id FROM fetches WHERE url_id=r.target_url_id ORDER BY attempt DESC,fetched_at DESC,rowid DESC LIMIT 1)
                 WHERE r.source_url_id=? AND r.kind='image' ORDER BY r.rowid LIMIT 1000",
            ),
        ] {
            p[key] = json!(self.query(sql, &[json!(url)])?);
        }
        p["issues"] = json!(self.query(
            &format!("{INSPECTION_ISSUES} ORDER BY i.priority,o.rule_id LIMIT 1000"),
            &[json!(url)],
        )?);
        p["inlinks"]=json!(self.query("SELECT sourceUrl,rawTarget,fragment FROM (SELECT COALESCE(u.final_url,u.normalized_url) AS sourceUrl,l.raw_target AS rawTarget,l.fragment FROM links l JOIN urls u ON u.id=l.source_url_id WHERE l.target_url_id=? UNION ALL SELECT COALESCE(u.final_url,u.normalized_url),r.raw_target,r.fragment FROM resource_refs r JOIN urls u ON u.id=r.source_url_id WHERE r.target_url_id=?) ORDER BY sourceUrl LIMIT 1000",&[json!(url),json!(url)])?);
        if p["bodyState"] == "complete" {
            p["duplicates"] = json!(self.query(
                "SELECT COALESCE(other.final_url,other.normalized_url) AS address,meta.title,f.status
                 FROM urls own JOIN content_fingerprints own_hash ON own_hash.url_id=own.id
                 JOIN content_fingerprints same ON same.content_hash=own_hash.content_hash AND same.algorithm=own_hash.algorithm
                 JOIN urls other ON other.id=same.url_id AND other.crawl_id=own.crawl_id
                 JOIN fetches f ON f.id=(SELECT id FROM fetches WHERE url_id=other.id ORDER BY attempt DESC,fetched_at DESC,rowid DESC LIMIT 1)
                 LEFT JOIN page_metadata meta ON meta.url_id=other.id
                 WHERE own.id=? AND f.body_state='complete'
                 AND COALESCE(other.final_url,other.normalized_url)<>COALESCE(own.final_url,own.normalized_url)
                 GROUP BY address ORDER BY address LIMIT 100",
                &[json!(url)],
            )?);
        }
        Ok(bound_inspection(p))
    }
    pub fn summary(&self, crawl: &str) -> Result<Value> {
        Ok(
            json!({"groups":self.query("SELECT o.rule_id AS ruleId,o.rule_version AS ruleVersion,i.title,i.priority,COUNT(*) AS count FROM issue_occurrences o JOIN issues i ON i.rule_id=o.rule_id AND i.rule_version=o.rule_version WHERE o.crawl_id=? GROUP BY o.rule_id,o.rule_version ORDER BY count DESC",&[json!(crawl)])?}),
        )
    }
    pub fn extractors(&self) -> Result<Value> {
        Ok(
            json!({"extractors":self.query("SELECT id,name,method,expression,attribute,output,ordinal FROM custom_extractors WHERE project_id='default' ORDER BY ordinal",&[])?}),
        )
    }
    pub fn search_rules(&self) -> Result<Value> {
        Ok(json!({"rules":self.query(
            "SELECT id,name,method,expression,scope,expectation,ordinal FROM custom_search_rules WHERE project_id='default' ORDER BY ordinal",
            &[],
        )?}))
    }

    pub fn export(&self, p: &Value) -> Result<Value> {
        let columns: Vec<&str> = p["columns"]
            .as_array()
            .ok_or("Export columns required")?
            .iter()
            .map(|v| {
                v.as_str()
                    .filter(|x| FIELDS.contains(x))
                    .ok_or("Unknown export column".to_string())
            })
            .collect::<Result<_>>()?;
        if columns.is_empty() || columns.len() > FIELDS.len() {
            return Err("Invalid export columns".into());
        }
        self.export_rows(p, &columns, false, |request| self.page(request))
    }

    pub fn export_rows(
        &self,
        p: &Value,
        columns: &[&str],
        quote_labels: bool,
        read_page: impl Fn(&Value) -> Result<Value>,
    ) -> Result<Value> {
        let destination = Path::new(required(p, "path")?);
        if !destination.is_absolute() {
            return Err("Export destination must be absolute".into());
        }
        let temp = destination.with_extension(format!("{}.part", id()));
        let result = (|| {
            let mut out = BufWriter::new(
                OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&temp)
                    .map_err(|e| e.to_string())?,
            );
            let mut count = 0;
            let mut request = p.clone();
            request.as_object_mut().unwrap().remove("offset");
            request["after"] = json!(0);
            self.batch("BEGIN")?;
            let streamed = (|| {
                let header = if quote_labels {
                    columns
                        .iter()
                        .map(|label| csv_cell(&json!(label)))
                        .collect::<Vec<_>>()
                        .join(",")
                } else {
                    columns.join(",")
                };
                writeln!(out, "{header}\r").map_err(|e| e.to_string())?;
                loop {
                    let page = read_page(&request)?;
                    for row in page["rows"].as_array().unwrap() {
                        let line = columns
                            .iter()
                            .map(|c| csv_cell(&row[*c]))
                            .collect::<Vec<_>>()
                            .join(",");
                        writeln!(out, "{line}\r").map_err(|e| e.to_string())?;
                        count += 1;
                    }
                    if page["hasMore"] != true {
                        break;
                    }
                    request["after"] = page["nextCursor"].clone();
                }
                Ok(())
            })();
            match streamed {
                Ok(()) => self.batch("COMMIT")?,
                Err(e) => {
                    let _ = self.batch("ROLLBACK");
                    return Err(e);
                }
            }
            out.flush().map_err(|e| e.to_string())?;
            out.get_ref().sync_all().map_err(|e| e.to_string())?;
            drop(out);
            std::fs::rename(&temp, destination).map_err(|e| e.to_string())?;
            Ok(json!({"path":destination,"rows":count}))
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(temp);
        }
        result
    }
}
fn csv_cell(v: &Value) -> String {
    let text = if v.is_null() {
        String::new()
    } else if let Some(s) = v.as_str() {
        s.to_owned()
    } else {
        v.to_string()
    };
    let safe = if text.starts_with(['=', '+', '-', '@', '\t', '\r', '\n']) {
        format!("'{text}")
    } else {
        text
    };
    format!("\"{}\"", safe.replace('"', "\"\""))
}

fn bound_inspection(mut value: Value) -> Value {
    fn shorten(value: &mut Value, preview: &mut bool) {
        match value {
            Value::String(text) => {
                if let Some((end, _)) = text.char_indices().nth(4096) {
                    text.truncate(end);
                    text.push('…');
                    *preview = true;
                }
            }
            Value::Object(fields) => fields
                .values_mut()
                .for_each(|value| shorten(value, preview)),
            Value::Array(items) => items.iter_mut().for_each(|item| shorten(item, preview)),
            _ => {}
        }
    }
    let mut preview = false;
    shorten(&mut value, &mut preview);
    while value.to_string().len() > 900_000 {
        let Some(rows) = value
            .as_object_mut()
            .unwrap()
            .values_mut()
            .filter_map(Value::as_array_mut)
            .filter(|rows| !rows.is_empty())
            .max_by_key(|rows| rows.len())
        else {
            break;
        };
        rows.truncate(rows.len() / 2);
        preview = true;
    }
    if preview {
        value["preview"] = json!(true);
    }
    value
}
