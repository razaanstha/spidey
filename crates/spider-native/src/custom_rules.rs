use crate::db::{Database, Result, id, now, required, s};
use serde_json::{Value, json};
use spider_core::custom;

#[derive(serde::Deserialize)]
struct PreviewQueries {
    crawls: String,
    pages: String,
    target: String,
}

fn preview_queries() -> &'static PreviewQueries {
    static QUERIES: std::sync::OnceLock<PreviewQueries> = std::sync::OnceLock::new();
    QUERIES.get_or_init(|| {
        serde_json::from_str(include_str!(
            "../../../packages/workspace/custom-preview-queries.json"
        ))
        .expect("shared preview queries")
    })
}

fn rule_table(kind: &str) -> Result<&'static str> {
    match kind {
        "extraction" => Ok("custom_extractors"),
        "search" => Ok("custom_search_rules"),
        _ => Err("Choose a valid rule kind.".into()),
    }
}

impl Database {
    pub fn custom_rule_snapshot(&self) -> Result<Value> {
        let rules = self.query(
            "SELECT id,name,ordinal,'extraction' AS kind,method,expression,attribute,output,NULL AS scope,NULL AS expectation FROM custom_extractors WHERE project_id='default'
             UNION ALL SELECT id,name,ordinal,'search',method,expression,NULL,NULL,scope,expectation FROM custom_search_rules WHERE project_id='default'
             ORDER BY kind,ordinal,id LIMIT 65", &[])?;
        let snapshot = json!(rules);
        if rules.len() > custom::MAX_RULES || snapshot.to_string().len() > 256 * 1024 {
            return Err(
                "The workspace exceeds the custom rule limit (64 rules or 256 KiB).".into(),
            );
        }
        Ok(snapshot)
    }

    pub fn save_rule(&self, kind: &str, payload: &Value, existing: Option<&str>) -> Result<Value> {
        let table = rule_table(kind)?;
        let name = required(payload, "name")?.trim();
        if !(1..=80).contains(&name.encode_utf16().count()) {
            return Err("Use a name between 1 and 80 characters.".into());
        }
        let mut input = payload.clone();
        input["kind"] = json!(kind);
        if let Some(error) = spider_engine::rule_preview(&json!({"rule":input,"sample":""}))?.error
        {
            return Err(error);
        }
        let snapshot = self.custom_rule_snapshot()?;
        let mut other_rules = snapshot.as_array().unwrap().clone();
        if let Some(existing) = existing {
            let index = other_rules
                .iter()
                .position(|item| item["id"] == existing && item["kind"] == kind)
                .ok_or("This rule no longer exists.")?;
            other_rules.remove(index);
        }
        if other_rules.len() >= custom::MAX_RULES
            || json!(other_rules).to_string().len() + input.to_string().len() + 256 > 256 * 1024
        {
            return Err(
                "The workspace exceeds the custom rule limit (64 rules or 256 KiB).".into(),
            );
        }

        let mut values = vec![
            json!(name),
            payload["method"].clone(),
            json!(required(payload, "expression")?.trim()),
        ];
        let columns = if kind == "extraction" {
            let output = payload["output"].as_str().unwrap_or("text");
            let attribute = payload["attribute"]
                .as_str()
                .map(str::trim)
                .filter(|_| output == "attribute");
            values.extend([json!(attribute), json!(output)]);
            "name,method,expression,attribute,output"
        } else {
            values.extend([
                json!(payload["scope"].as_str().unwrap_or("html")),
                json!(payload["expectation"].as_str().unwrap_or("contains")),
            ]);
            "name,method,expression,scope,expectation"
        };
        if let Some(existing) = existing {
            values.push(json!(existing));
            self.execute(
                &format!(
                    "UPDATE {table} SET ({columns})=(?,?,?,?,?) WHERE project_id='default' AND id=?"
                ),
                &values,
            )?;
        } else {
            values.insert(0, json!(id()));
            values.push(json!(now()));
            self.execute(&format!("INSERT INTO {table}(id,project_id,{columns},ordinal,created_at)
                 VALUES(?,'default',?,?,?,?,?,(SELECT COALESCE(MAX(ordinal),-1)+1 FROM {table} WHERE project_id='default'),?)"), &values)?;
        }
        self.rule_list(kind)
    }

    pub fn delete_rule(&self, kind: &str, id: &str) -> Result<Value> {
        let table = rule_table(kind)?;
        self.execute(
            &format!("DELETE FROM {table} WHERE project_id='default' AND id=?"),
            &[json!(id)],
        )?;
        self.rule_list(kind)
    }

    fn rule_list(&self, kind: &str) -> Result<Value> {
        if kind == "extraction" {
            self.extractors()
        } else {
            self.search_rules()
        }
    }

    pub fn preview_choices(&self, pages: bool, payload: &Value) -> Result<Value> {
        let queries = preview_queries();
        let offset = payload["offset"].as_u64().unwrap_or(0);
        let mut rows = if pages {
            self.query(
                &queries.pages,
                &[
                    json!("default"),
                    json!(required(payload, "crawlId")?),
                    json!(s(payload, "search").trim()),
                    json!(offset),
                ],
            )?
        } else {
            self.query(&queries.crawls, &[json!("default"), json!(offset)])?
        };
        let next = (rows.len() > 20).then_some(offset + 20);
        rows.truncate(20);
        Ok(json!({"rows":rows,"nextOffset":next}))
    }

    pub fn preview_request(&self, payload: &Value) -> Result<Value> {
        let crawl = required(payload, "crawlId")?;
        let url_id = required(payload, "urlId")?;
        let rows = self.query(
            &preview_queries().target,
            &[json!("default"), json!(crawl), json!(url_id)],
        )?;
        let target = rows.first().ok_or("Choose an HTML page from this crawl.")?;
        let policy = self.crawl_custom_policy(crawl)?;
        Ok(
            json!({"rule":payload["rule"],"url":target["url"],"userAgent":policy["userAgent"],"robotsMode":policy["robotsMode"]}),
        )
    }

    pub fn crawl_custom_policy(&self, crawl: &str) -> Result<Value> {
        let rows = self.query(
            "SELECT settings_json FROM crawl_settings WHERE crawl_id=?",
            &[json!(crawl)],
        )?;
        let mut policy: Value = rows
            .first()
            .and_then(|row| serde_json::from_str(s(row, "settings_json")).ok())
            .unwrap_or_else(|| json!({}));
        if !policy["customRules"].is_array() {
            policy["customRules"] = json!([]);
        }
        Ok(policy)
    }

    pub fn persist_custom_values(&self, crawl: &str, url: &str, page: &Value) -> Result<()> {
        let Some(results) = page["customResults"]
            .as_array()
            .filter(|results| !results.is_empty())
        else {
            return Ok(());
        };
        let policy = self.crawl_custom_policy(crawl)?;
        let rules = policy["customRules"].as_array().unwrap();
        for item in results {
            if !item["error"].is_null() {
                continue;
            }
            let rule = &item["id"];
            let kind = s(item, "kind");
            if !rules
                .iter()
                .any(|stored| stored["id"] == *rule && stored["kind"] == kind)
            {
                return Err("Custom result does not belong to the crawl's rules.".into());
            }
            match kind {
                "extraction" => {
                    self.execute(
                    "INSERT OR REPLACE INTO custom_extraction_values(extractor_id,url_id,value,match_count) VALUES(?,?,?,?)",
                    &[rule.clone(),json!(url),item["value"].clone(),item["matchCount"].clone()])?;
                }
                "search" => {
                    self.execute(
                    "INSERT OR REPLACE INTO custom_search_values(rule_id,url_id,match_count) VALUES(?,?,?)",
                    &[rule.clone(),json!(url),item["matchCount"].clone()])?;
                }
                _ => return Err("Invalid custom result kind.".into()),
            }
        }
        Ok(())
    }
}
