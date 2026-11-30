use fs2::FileExt;
use rusqlite::{
    Connection, OpenFlags, params_from_iter,
    types::{Value as SqlValue, ValueRef},
};
use serde_json::{Value, json};
use std::{
    fs::{File, OpenOptions},
    path::Path,
};

pub type Result<T> = std::result::Result<T, String>;
pub fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}
pub fn now() -> String {
    chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now()).to_rfc3339()
}
pub fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
pub fn required<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key]
        .as_str()
        .filter(|x| !x.is_empty() && x.len() <= 8192)
        .ok_or_else(|| format!("{key} is required"))
}
pub fn items<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map(Vec::as_slice).unwrap_or(&[])
}
pub fn sql_value(v: &Value) -> SqlValue {
    match v {
        Value::Null => SqlValue::Null,
        Value::Bool(x) => SqlValue::Integer(i64::from(*x)),
        Value::Number(n) => n
            .as_i64()
            .map(SqlValue::Integer)
            .unwrap_or_else(|| SqlValue::Real(n.as_f64().unwrap_or(0.))),
        Value::String(x) => SqlValue::Text(x.clone()),
        _ => SqlValue::Text(v.to_string()),
    }
}
const MIGRATIONS: &[&str] = &[
    include_str!("../../../migrations/0001_initial.sql"),
    include_str!("../../../migrations/0002_frontier_indexes.sql"),
    include_str!("../../../migrations/0003_result_lookup_indexes.sql"),
    include_str!("../../../migrations/0004_custom_extraction.sql"),
    include_str!("../../../migrations/0005_resource_refs.sql"),
    include_str!("../../../migrations/0006_response_sizes.sql"),
    include_str!("../../../migrations/0007_single_workspace.sql"),
    include_str!("../../../migrations/0008_crawl_policy.sql"),
    include_str!("../../../migrations/0009_audit_lookup_indexes.sql"),
    include_str!("../../../migrations/0010_redirect_target_lookup.sql"),
    include_str!("../../../migrations/0011_crawl_user_agent.sql"),
    include_str!("../../../migrations/0012_crawl_reliability.sql"),
    include_str!("../../../migrations/0013_fingerprint_lookup.sql"),
    include_str!("../../../migrations/0014_result_view_indexes.sql"),
    include_str!("../../../migrations/0015_html_evidence.sql"),
    include_str!("../../../migrations/0016_redirect_headers.sql"),
    include_str!("../../../migrations/0017_duplicate_final_urls.sql"),
    include_str!("../../../migrations/0018_sitemap_discovery_depth.sql"),
    include_str!("../../../migrations/0019_custom_search_result_lookup.sql"),
    include_str!("../../../migrations/0020_preserve_deleted_rule_results.sql"),
    include_str!("../../../migrations/0021_crawl_javascript_rendering.sql"),
];

pub fn schema_version() -> usize {
    MIGRATIONS.len()
}

pub struct Database {
    pub conn: Connection,
    _lock: Option<File>,
}
impl Database {
    pub fn open_reader(path: &Path) -> Result<Self> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|_| "Open Spidey before connecting this workspace".to_string())?;
        conn.busy_timeout(std::time::Duration::from_secs(3))
            .map_err(|e| e.to_string())?;
        Ok(Self { conn, _lock: None })
    }

    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path.with_extension("lock"))
            .map_err(|e| e.to_string())?;
        lock.try_lock_exclusive()
            .map_err(|_| "This desktop workspace is already open".to_string())?;
        let conn = Connection::open(path).map_err(|e| e.to_string())?;
        crate::catalog::register(&conn)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|e| e.to_string())?;
        conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);").map_err(|e| e.to_string())?;
        let db = Self {
            conn,
            _lock: Some(lock),
        };
        let current = db.query(
            "SELECT COALESCE(MAX(version),0) AS version FROM schema_migrations",
            &[],
        )?[0]["version"]
            .as_u64()
            .unwrap_or(0);
        if current > MIGRATIONS.len() as u64 {
            return Err("Database was created by a newer Spider version".into());
        }
        for (index, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
            db.transaction(|| {
                db.batch(sql)?;
                db.execute(
                    "INSERT INTO schema_migrations VALUES (?,?)",
                    &[json!(index + 1), json!(now())],
                )?;
                Ok(())
            })?;
        }
        db.transaction(|| {
   db.batch("UPDATE urls SET state='cancelled' WHERE state IN ('queued','claimed','fetching','fetched','parsing','analysed') AND crawl_id IN (SELECT id FROM crawls WHERE state='stopping'); UPDATE crawls SET state='stopped',completed_at=CURRENT_TIMESTAMP WHERE state='stopping'; UPDATE urls SET state='queued' WHERE state IN ('claimed','fetching','fetched','parsing','analysed'); DELETE FROM url_claims; UPDATE crawls SET state='paused' WHERE state='running';")
  })?;
        Ok(db)
    }
    pub fn batch(&self, sql: &str) -> Result<()> {
        self.conn.execute_batch(sql).map_err(|e| e.to_string())
    }
    pub fn execute(&self, sql: &str, values: &[Value]) -> Result<usize> {
        self.conn
            .execute(sql, params_from_iter(values.iter().map(sql_value)))
            .map_err(|e| e.to_string())
    }
    pub fn query(&self, sql: &str, values: &[Value]) -> Result<Vec<Value>> {
        let mut stmt = self.conn.prepare(sql).map_err(|e| e.to_string())?;
        let names: Vec<String> = stmt.column_names().iter().map(|x| (*x).into()).collect();
        let rows = stmt
            .query_map(params_from_iter(values.iter().map(sql_value)), |row| {
                let mut object = serde_json::Map::new();
                for (i, name) in names.iter().enumerate() {
                    let value = match row.get_ref(i)? {
                        ValueRef::Null => Value::Null,
                        ValueRef::Integer(n) => json!(n),
                        ValueRef::Real(n) => json!(n),
                        ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
                        ValueRef::Blob(_) => Value::Null,
                    };
                    object.insert(name.clone(), value);
                }
                Ok(Value::Object(object))
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }
    pub fn transaction<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        self.batch("BEGIN IMMEDIATE")?;
        match f() {
            Ok(value) => {
                if let Err(e) = self.batch("COMMIT") {
                    let _ = self.batch("ROLLBACK");
                    return Err(e);
                }
                Ok(value)
            }
            Err(e) => {
                let _ = self.batch("ROLLBACK");
                Err(e)
            }
        }
    }
    pub fn progress(&self, crawl: &str) -> Result<Value> {
        Ok(self.query("SELECT COUNT(*) AS total, COALESCE(SUM(state='completed'),0) AS completed, COALESCE(SUM(state='queued'),0) AS queued, COALESCE(SUM(state='claimed'),0) AS active, COALESCE(SUM(state='failed'),0) AS failed, COALESCE(SUM(state='excluded'),0) AS excluded FROM urls WHERE crawl_id=?", &[json!(crawl)])?.remove(0))
    }
    pub fn latest(&self) -> Result<Value> {
        let mut list = Vec::new();
        for mut row in self.query("SELECT id AS crawlId, state, seed_url AS seedUrl, started_at AS startedAt FROM crawls ORDER BY rowid DESC LIMIT 2", &[])? {
   row["progress"]=self.progress(s(&row,"crawlId"))?;
   let policy=self.crawl_custom_policy(s(&row,"crawlId"))?;
   row["limited"]=json!(policy["limited"] == true);
   row["userAgent"]=policy["userAgent"].clone();
   row["hasScopedRequest"]=json!(policy["hasScopedRequest"] == true);
   row["issueCount"]=self.query("SELECT COUNT(*) AS count FROM issue_occurrences WHERE crawl_id=?", &[row["crawlId"].clone()])?[0]["count"].clone();
   list.push(row);
  }
        Ok(json!({"crawl":list.first(),"previous":list.get(1)}))
    }
    pub fn history(&self, p: &Value) -> Result<Value> {
        let after = match p.get("after") {
            Some(value) => value
                .as_i64()
                .filter(|v| *v >= 0)
                .ok_or("Invalid history cursor")?,
            None => i64::MAX,
        };
        let mut rows = self.query("SELECT rowid AS cursor, id AS crawlId, state, seed_url AS seedUrl, started_at AS startedAt FROM crawls WHERE rowid < ? ORDER BY rowid DESC LIMIT 51", &[json!(after)])?;
        let next = if rows.len() > 50 {
            rows.truncate(50);
            rows.last()
                .map(|row| row["cursor"].clone())
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        for row in &mut rows {
            row["progress"] = self.progress(s(row, "crawlId"))?;
            row["issueCount"] = self.query(
                "SELECT COUNT(*) AS count FROM issue_occurrences WHERE crawl_id=?",
                &[row["crawlId"].clone()],
            )?[0]["count"]
                .clone();
        }
        Ok(json!({"rows": rows, "nextCursor": next}))
    }
    pub fn state(&self, crawl: &str) -> Result<String> {
        self.query("SELECT state FROM crawls WHERE id=?", &[json!(crawl)])?
            .first()
            .and_then(|v| v["state"].as_str())
            .map(str::to_string)
            .ok_or_else(|| "Crawl does not exist".into())
    }
    #[cfg(test)]
    pub fn start(&self, seed: &str) -> Result<Value> {
        self.start_with_mode(seed, "respect")
    }
    #[cfg(test)]
    pub fn start_with_mode(&self, seed: &str, mode: &str) -> Result<Value> {
        self.start_with_request(
            seed,
            mode,
            crate::request_options::DEFAULT_AGENT,
            false,
            false,
        )
    }
    pub fn start_with_request(
        &self,
        seed: &str,
        mode: &str,
        agent: &str,
        scoped: bool,
        javascript_rendering: bool,
    ) -> Result<Value> {
        if !["respect", "ignore", "report"].contains(&mode) {
            return Err("Invalid robots mode".into());
        }
        let normalized = spider_core::normalize_url(seed).map_err(|e| e.to_string())?;
        self.transaction(|| {
   if !self.query("SELECT id FROM crawls WHERE state IN ('running','paused','stopping') LIMIT 1", &[])?.is_empty(){return Err("Stop or resume the existing crawl first".into())}
   let crawl=id();
   let custom_rules=self.custom_rule_snapshot()?;
   self.execute("INSERT INTO crawls(id,project_id,state,started_at,seed_url) VALUES(?,'default','running',?,?)", &[json!(crawl),json!(now()),json!(seed)])?;
   self.execute("INSERT INTO crawl_settings VALUES(?,?)", &[json!(crawl),json!(json!({"maxUrls":null,"scopeHost":null,"limited":false,"robotsMode":mode,"customRules":custom_rules,"userAgent":agent,"hasScopedRequest":scoped,"javascriptRendering":javascript_rendering}).to_string())])?;
   self.enqueue(&crawl, &normalized,seed,0,None,"seed",seed,None)?;
   Ok(json!({"crawlId":crawl,"state":"running"}))
  })
    }
    #[allow(clippy::too_many_arguments)]
    fn enqueue(
        &self,
        crawl: &str,
        url: &str,
        original: &str,
        depth: u64,
        parent: Option<&str>,
        source: &str,
        raw: &str,
        fragment: Option<&str>,
    ) -> Result<String> {
        self.execute("INSERT OR IGNORE INTO urls(id,crawl_id,original_url,normalized_url,requested_url,state,depth,first_discovery_at) VALUES(?,?,?,?,?,'queued',?,?)", &[json!(id()),json!(crawl),json!(original),json!(url),json!(original),json!(depth),json!(now())])?;
        let target = self.query(
            "SELECT id FROM urls WHERE crawl_id=? AND normalized_url=?",
            &[json!(crawl), json!(url)],
        )?[0]["id"]
            .as_str()
            .unwrap()
            .to_string();
        self.execute(
            "INSERT INTO url_discoveries VALUES(?,?,?,?,?,?,?,?)",
            &[
                json!(id()),
                json!(crawl),
                json!(target),
                json!(parent),
                json!(raw),
                json!(fragment),
                json!(source),
                json!(now()),
            ],
        )?;
        Ok(target)
    }
    pub fn claim(&self, crawl: &str, limit: usize, delayed: &[String]) -> Result<Vec<Value>> {
        if limit == 0 || self.state(crawl)? != "running" {
            return Ok(vec![]);
        }
        self.transaction(|| {
   let marks=delayed.iter().map(|_|"?").collect::<Vec<_>>().join(",");
   let mut args=vec![json!(crawl)];args.extend(delayed.iter().map(|x|json!(x)));args.push(json!(limit.min(8)));
   let mut rows=self.query(&format!("SELECT id AS urlId,crawl_id AS crawlId,original_url AS seedUrl,normalized_url AS normalizedUrl,depth FROM urls WHERE crawl_id=? AND state='queued' {} ORDER BY depth,first_discovery_at,rowid LIMIT ?",if delayed.is_empty(){String::new()}else{format!("AND id NOT IN ({marks})")}),&args)?;
   let policy = self.crawl_custom_policy(crawl)?;
   for row in &mut rows {
       row["robotsMode"] = policy["robotsMode"].clone();
       row["javascriptRendering"] = json!(policy["javascriptRendering"] == true);
       row["userAgent"] = policy["userAgent"].clone();
       row["customRules"] = policy["customRules"].clone();
       row["claimToken"] = json!(id());
       self.execute("INSERT INTO url_claims VALUES(?,?,?,?)", &[row["urlId"].clone(),json!(crawl),row["claimToken"].clone(),json!(now())])?;
       self.execute("UPDATE urls SET state='claimed' WHERE id=?",&[row["urlId"].clone()])?;
   }
   Ok(rows)
  })
    }
    pub fn control(&self, crawl: &str, action: &str) -> Result<Value> {
        self.transaction(|| {
            let current = self.state(crawl)?;
            let state = match action {
                "pause" if ["running", "paused"].contains(&current.as_str()) => "paused",
                "resume" if current == "paused" => "running",
                "stop"
                    if ["running", "paused", "stopping", "stopped"].contains(&current.as_str()) =>
                {
                    self.execute(
                        "UPDATE urls SET state='cancelled' WHERE crawl_id=? AND state='queued'",
                        &[json!(crawl)],
                    )?;
                    if self.progress(crawl)?["active"].as_u64().unwrap_or(0) > 0 {
                        "stopping"
                    } else {
                        "stopped"
                    }
                }
                _ => return Err(format!("Cannot {action} a {current} crawl")),
            };
            self.execute(
                "UPDATE crawls SET state=?,completed_at=? WHERE id=?",
                &[
                    json!(state),
                    if state == "stopped" {
                        json!(now())
                    } else {
                        Value::Null
                    },
                    json!(crawl),
                ],
            )?;
            let state = if action == "resume" {
                self.settle(crawl)?
            } else {
                state.to_string()
            };
            Ok(json!({"crawlId":crawl,"state":state,"progress":self.progress(crawl)?}))
        })
    }
    fn settle(&self, crawl: &str) -> Result<String> {
        let progress = self.progress(crawl)?;
        let current = self.state(crawl)?;
        let active = progress["active"].as_u64().unwrap_or(0);
        let queued = progress["queued"].as_u64().unwrap_or(0);
        let state = if current == "stopping" {
            if active > 0 { "stopping" } else { "stopped" }
        } else if current == "paused" {
            "paused"
        } else if queued + active > 0 {
            "running"
        } else if progress["completed"].as_u64().unwrap_or(0) > 0 {
            "completed"
        } else {
            "failed"
        };
        self.execute(
            "UPDATE crawls SET state=?,completed_at=? WHERE id=?",
            &[
                json!(state),
                if ["running", "paused", "stopping"].contains(&state) {
                    Value::Null
                } else {
                    json!(now())
                },
                json!(crawl),
            ],
        )?;
        Ok(state.into())
    }
    #[allow(clippy::too_many_arguments)]
    fn issue(
        &self,
        crawl: &str,
        url: &str,
        rule: &str,
        version: &str,
        title: &str,
        priority: &str,
        evidence: &str,
    ) -> Result<()> {
        self.execute(
            "INSERT OR REPLACE INTO issues VALUES(?,?,?,?)",
            &[json!(rule), json!(version), json!(title), json!(priority)],
        )?;
        self.execute(
            "INSERT INTO issue_occurrences VALUES(?,?,?,?,?,?)",
            &[
                json!(id()),
                json!(crawl),
                json!(url),
                json!(rule),
                json!(version),
                json!(json!({"evidence":evidence}).to_string()),
            ],
        )?;
        Ok(())
    }
    pub fn persist(&self, event: &str, p: &Value) -> Result<Value> {
        let crawl = required(p, "crawlId")?;
        let url = required(p, "urlId")?;
        let claim = required(p, "claimToken")?;
        self.transaction(|| {
   if self.query("SELECT u.id FROM urls u JOIN url_claims c ON u.id=c.url_id WHERE u.id=? AND u.crawl_id=? AND c.claim_token=? AND u.state='claimed' AND u.normalized_url=? AND u.original_url=?", &[json!(url),json!(crawl),json!(claim),p["normalizedUrl"].clone(),p["originalUrl"].clone()])?.is_empty(){return Err("Stale or invalid URL claim".into())}
   let attempt=self.query("SELECT COALESCE(MAX(attempt),0)+1 AS attempt FROM fetches WHERE url_id=?", &[json!(url)])?[0]["attempt"].as_u64().unwrap();
   let fetch=id();let failed=event=="crawl.page_failed";
   self.execute("UPDATE urls SET final_url=?,requested_url=? WHERE id=?", &[p["finalUrl"].clone(),p["originalUrl"].clone(),json!(url)])?;
   self.execute("INSERT INTO fetches(id,crawl_id,url_id,attempt,status,content_type,response_time_ms,size_bytes,error_category,fetched_at,size_state,body_state) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)", &[json!(fetch),json!(crawl),json!(url),json!(attempt),p["status"].clone(),p["contentType"].clone(),p["responseTimeMs"].clone(),p.get("sizeBytes").cloned().unwrap_or(json!(0)),if failed{p["code"].clone()}else{Value::Null},json!(now()),p.get("sizeState").cloned().unwrap_or(json!("unknown")),p.get("bodyState").cloned().unwrap_or(json!("skipped"))])?;
   for hop in items(p,"redirects") {self.execute("INSERT INTO redirects(id,fetch_id,hop,from_url,to_url,status,headers_json) VALUES(?,?,?,?,?,?,?)", &[json!(id()),json!(fetch),hop["hop"].clone(),hop["fromUrl"].clone(),hop["toUrl"].clone(),hop["status"].clone(),hop["headers"].as_array().map(|headers| json!(json!(headers).to_string())).unwrap_or(Value::Null)])?;}
   let mut retry=None;
   let mut state="completed";
   if failed {
    self.execute("INSERT INTO crawl_events VALUES(?,?,'page_failed',?,?)", &[json!(id()),json!(crawl),json!(json!({"urlId":url,"fetchId":fetch,"code":p["code"],"message":p["message"]}).to_string()),json!(now())])?;
    let code=s(p,"code");
    retry=if ["ROBOTS_UNAVAILABLE","FETCH_FAILED","ENGINE_FAILED"].contains(&code)&&attempt<3&&self.state(crawl)?!="stopping" {Some(500 * 2_u64.pow(attempt as u32-1))}else{None};
    state=if retry.is_some(){"queued"}else if code=="ROBOTS_BLOCKED"{"excluded"}else{"failed"};
    let rule=if code=="REDIRECT_LOOP"{Some(("response.redirect_loop","Redirect loop"))}else if code=="ROBOTS_BLOCKED"{Some(("robots.blocked","Blocked by robots.txt"))}else if s(p,"message").to_lowercase().contains("timeout"){Some(("response.timeout","Request timeout"))}else{None};
    if let Some((rule,title))=rule {self.issue(crawl,url,rule,"1",title,"high",s(p,"message"))?;}
   }else{self.persist_page(p,&fetch)?;}
   self.execute("UPDATE urls SET state=? WHERE id=?", &[json!(state),json!(url)])?;
   self.execute("DELETE FROM url_claims WHERE url_id=? AND claim_token=?", &[json!(url),json!(claim)])?;
   let state=self.settle(crawl)?;
   Ok(json!({"crawlId":crawl,"urlId":url,"state":state,"progress":self.progress(crawl)?,"retryAfterMs":retry}))
  })
    }
    fn persist_page(&self, p: &Value, fetch: &str) -> Result<()> {
        let crawl = s(p, "crawlId");
        let url = s(p, "urlId");
        self.persist_custom_values(crawl, url, p)?;
        for header in items(p, "headers") {
            self.execute(
                "INSERT INTO response_headers VALUES(?,?,?,?)",
                &[
                    json!(id()),
                    json!(fetch),
                    header["name"].clone(),
                    header["value"].clone(),
                ],
            )?;
        }
        let evidence = &p["htmlEvidence"];
        let count = |key: &str, fallback: &str| {
            evidence[key]
                .as_array()
                .map_or_else(|| usize::from(p[fallback].is_string()), Vec::len)
        };
        self.execute(
            "INSERT OR REPLACE INTO page_metadata(url_id,title,title_count,meta_description,description_count,word_count,indexability,indexability_reason,language,html_evidence) VALUES(?,?,?,?,?,?,?,?,?,?)",
            &[json!(url), p["title"].clone(), json!(count("titles", "title")), p["description"].clone(),
                json!(count("descriptions", "description")), p["wordCount"].clone(), p["indexability"].clone(),
                json!(s(p, "indexabilityReason")), evidence["language"].clone(),
                if evidence.is_null() { Value::Null } else { json!(evidence.to_string()) }],
        )?;
        self.execute("DELETE FROM headings WHERE url_id=?", &[json!(url)])?;
        self.execute("DELETE FROM canonicals WHERE url_id=?", &[json!(url)])?;
        for (level, key) in [(1, "h1"), (2, "h2")] {
            let headings = if evidence.is_null() {
                p[key].as_str().into_iter().collect::<Vec<_>>()
            } else {
                items(evidence, key)
                    .iter()
                    .filter_map(Value::as_str)
                    .collect()
            };
            for (ordinal, heading) in headings.into_iter().enumerate() {
                self.execute(
                    "INSERT INTO headings(id,url_id,level,ordinal,value) VALUES(?,?,?,?,?)",
                    &[
                        json!(id()),
                        json!(url),
                        json!(level),
                        json!(ordinal),
                        json!(heading),
                    ],
                )?;
            }
        }
        let canonicals = if evidence.is_null() {
            p["canonical"].as_str().into_iter().collect::<Vec<_>>()
        } else {
            items(evidence, "canonicals")
                .iter()
                .filter_map(Value::as_str)
                .collect()
        };
        for (ordinal, target) in canonicals.into_iter().enumerate() {
            self.execute(
                "INSERT INTO canonicals(id,url_id,target,ordinal) VALUES(?,?,?,?)",
                &[json!(id()), json!(url), json!(target), json!(ordinal)],
            )?;
        }
        for issue in items(p, "issues") {
            self.issue(
                crawl,
                url,
                s(issue, "ruleId"),
                s(issue, "ruleVersion"),
                s(issue, "title"),
                s(issue, "priority"),
                s(issue, "evidence"),
            )?;
        }
        if s(p, "bodyState") == "complete" {
            self.execute(
                "INSERT OR REPLACE INTO content_fingerprints VALUES(?,?,'sha256')",
                &[json!(url), p["contentHash"].clone()],
            )?;
            let duplicates=self.query("SELECT u.id,COALESCE(u.final_url,u.normalized_url) AS url FROM content_fingerprints f JOIN urls u ON u.id=f.url_id WHERE u.crawl_id=? AND f.content_hash=? AND u.id<>? LIMIT 100", &[json!(crawl),p["contentHash"].clone(),json!(url)])?;
            if let Some(first) = duplicates.first() {
                let mut occurrences = vec![(url.to_string(), s(first, "url").to_string())];
                occurrences.extend(
                    duplicates
                        .iter()
                        .map(|d| (s(d, "id").to_string(), s(p, "finalUrl").to_string())),
                );
                for (target, other) in occurrences {
                    if self.query("SELECT id FROM issue_occurrences WHERE url_id=? AND rule_id='content.duplicate' LIMIT 1", &[json!(target)])?.is_empty(){self.issue(crawl,&target,"content.duplicate","1","Duplicate content","medium",&format!("sha256={};duplicate_url={other}",s(p,"contentHash")))?;}
                }
            }
        }
        self.persist_discovery(p)?;
        for record in items(p, "sitemapRecords") {
            let sitemap = id();
            self.execute(
                "INSERT INTO sitemaps VALUES(?,?,?,?,?)",
                &[
                    json!(sitemap),
                    json!(crawl),
                    record["url"].clone(),
                    record["type"].clone(),
                    record["status"].clone(),
                ],
            )?;
            if s(record, "type") == "error" {
                self.issue(
                    crawl,
                    url,
                    "sitemap.url_error",
                    "1",
                    "Sitemap URL error",
                    "medium",
                    &format!("url={};status={}", s(record, "url"), record["status"]),
                )?;
            }
            for entry in items(record, "entries") {
                self.execute(
                    "INSERT INTO sitemap_entries VALUES(?,?,?,?,?,?)",
                    &[
                        json!(id()),
                        json!(sitemap),
                        entry["url"].clone(),
                        entry["lastModified"].clone(),
                        entry["priority"].clone(),
                        entry["changeFrequency"].clone(),
                    ],
                )?;
            }
        }
        if items(p, "sitemapRecords").is_empty() {
            for source in items(p, "sitemapSources") {
                self.execute(
                    "INSERT INTO sitemaps VALUES(?,?,?,'declared',NULL)",
                    &[json!(id()), json!(crawl), source.clone()],
                )?;
            }
        }
        for record in items(p, "robotsRecords") {
            let robots = id();
            self.execute(
                "INSERT INTO robots_files VALUES(?,?,?,?,?)",
                &[
                    json!(robots),
                    json!(crawl),
                    record["url"].clone(),
                    record["status"].clone(),
                    json!(now()),
                ],
            )?;
            let mut ordinal = 0;
            for group in items(record, "groups") {
                for agent in items(group, "agents") {
                    for rule in items(group, "rules") {
                        self.execute(
                            "INSERT INTO robots_rules VALUES(?,?,?,?,?,?)",
                            &[
                                json!(id()),
                                json!(robots),
                                agent.clone(),
                                json!(if rule["allow"] == true {
                                    "allow"
                                } else {
                                    "disallow"
                                }),
                                rule["path"].clone(),
                                json!(ordinal),
                            ],
                        )?;
                        ordinal += 1;
                    }
                }
            }
        }
        if p["status"].as_u64().unwrap_or(0) >= 400 {
            for source in self.query("SELECT DISTINCT source_url_id AS id FROM links WHERE crawl_id=? AND target_url_id=? AND is_internal=1", &[json!(crawl),json!(url)])? {
    self.execute("DELETE FROM issue_occurrences WHERE crawl_id=? AND url_id=? AND rule_id='links.internal_broken' AND rule_version='1'", &[json!(crawl),source["id"].clone()])?;
    self.issue(crawl,s(&source,"id"),"links.internal_broken","1","Broken internal link","high",&format!("target={};status={}",s(p,"finalUrl"),p["status"]))?;
   }
        }
        Ok(())
    }
    fn persist_discovery(&self, p: &Value) -> Result<()> {
        let crawl = s(p, "crawlId");
        let url = s(p, "urlId");
        let depth = self.query("SELECT depth FROM urls WHERE id=?", &[json!(url)])?[0]["depth"]
            .as_u64()
            .unwrap_or(0);
        let mut settings: Value = serde_json::from_str(s(
            &self.query(
                "SELECT settings_json FROM crawl_settings WHERE crawl_id=?",
                &[json!(crawl)],
            )?[0],
            "settings_json",
        ))
        .map_err(|e| e.to_string())?;
        if depth == 0 {
            settings["scopeHost"] = json!(req_host(s(p, "finalUrl"))?);
        }
        let host = s(&settings, "scopeHost").to_string();
        if host.is_empty() {
            return Err("Crawl scope missing".into());
        }
        let expand = self.state(crawl)? != "stopping";

        for (field, source) in [
            ("targets", "link"),
            ("resourceTargets", "resource"),
            ("sitemapTargets", "sitemap"),
        ] {
            for target in items(p, field) {
                let normalized = s(target, "normalizedUrl");
                let internal = req_host(normalized).is_ok_and(|h| h == host);
                if expand && internal {
                    {
                        self.enqueue(
                            crawl,
                            normalized,
                            normalized,
                            depth + 1,
                            Some(url),
                            source,
                            s(target, "rawTarget"),
                            target["fragment"].as_str(),
                        )?;
                    }
                }
            }
        }
        self.execute(
            "UPDATE crawl_settings SET settings_json=? WHERE crawl_id=?",
            &[json!(settings.to_string()), json!(crawl)],
        )?;
        for raw in items(p, "links") {
            let target = items(p, "targets").iter().find(|t| t["rawTarget"] == *raw);
            let target_id = if let Some(t) = target {
                self.query(
                    "SELECT id FROM urls WHERE crawl_id=? AND normalized_url=?",
                    &[json!(crawl), t["normalizedUrl"].clone()],
                )?
                .first()
                .map(|r| r["id"].clone())
                .unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            self.execute("INSERT INTO links(id,crawl_id,source_url_id,target_url_id,raw_target,normalized_target,is_internal,fragment) VALUES(?,?,?,?,?,?,?,?)", &[json!(id()),json!(crawl),json!(url),target_id,raw.clone(),target.map(|t|t["normalizedUrl"].clone()).unwrap_or(Value::Null),json!(target.is_some_and(|t|req_host(s(t,"normalizedUrl")).is_ok_and(|h|h==host))),target.map(|t|t["fragment"].clone()).unwrap_or(Value::Null)])?;
        }
        for target in items(p, "resourceTargets") {
            let target_id = self
                .query(
                    "SELECT id FROM urls WHERE crawl_id=? AND normalized_url=?",
                    &[json!(crawl), target["normalizedUrl"].clone()],
                )?
                .first()
                .map(|r| r["id"].clone())
                .unwrap_or(Value::Null);
            self.execute(
                "INSERT INTO resource_refs VALUES(?,?,?,?,?,?,?,?)",
                &[
                    json!(id()),
                    json!(crawl),
                    json!(url),
                    target_id,
                    target["rawTarget"].clone(),
                    target["normalizedUrl"].clone(),
                    target["kind"].clone(),
                    target["fragment"].clone(),
                ],
            )?;
        }
        Ok(())
    }
}
fn req_host(value: &str) -> Result<String> {
    url::Url::parse(value)
        .map_err(|e| e.to_string())?
        .host_str()
        .map(str::to_owned)
        .ok_or_else(|| "URL host missing".into())
}
