use super::*;
use crate::db::{id, now};
struct Fixture {
    path: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        Self {
            path: std::env::temp_dir().join(format!("spider-native-test-{}/crawl.sqlite", id())),
        }
    }
    fn open(&self) -> Database {
        Database::open(&self.path).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.path.parent().unwrap());
    }
}
fn completed(claim: &Value, title: &str) -> Value {
    json!({"crawlId":claim["crawlId"],"urlId":claim["urlId"],"claimToken":claim["claimToken"],"originalUrl":claim["seedUrl"],"normalizedUrl":claim["normalizedUrl"],"finalUrl":claim["normalizedUrl"],"status":200,"contentType":"text/html","headers":[],"responseTimeMs":1,"sizeBytes":20,"sizeState":"measured","bodyState":"complete","title":title,"description":"Fixture","h1":"Heading","canonical":null,"wordCount":3,"indexability":"indexable","isHtml":true,"links":[],"targets":[],"resourceTargets":[],"redirects":[],"issues":[],"contentHash":"fixture","sitemapRecords":[],"robotsRecords":[]})
}
#[test]
fn durable_claims_recover_and_stale_results_cannot_commit() {
    let fixture = Fixture::new();
    let db = fixture.open();
    let start = db.start("https://example.test/").unwrap();
    let crawl = s(&start, "crawlId");
    let claim = db.claim(crawl, 1, &[]).unwrap().remove(0);
    assert!(Database::open(&fixture.path).is_err());
    drop(db);
    let db = fixture.open();
    assert_eq!(db.state(crawl).unwrap(), "paused");
    assert_eq!(db.progress(crawl).unwrap()["queued"], 1);
    assert!(
        db.persist("crawl.page_completed", &completed(&claim, "stale"))
            .is_err()
    );
    db.control(crawl, "resume").unwrap();
    let fresh = db.claim(crawl, 1, &[]).unwrap().remove(0);
    let page = completed(&fresh, "Hello");
    db.persist("crawl.page_completed", &page).unwrap();
    assert!(db.persist("crawl.page_completed", &page).is_err());
    assert_eq!(db.progress(crawl).unwrap()["completed"], 1);
    drop(db);
    let db = fixture.open();
    assert_eq!(db.latest().unwrap()["crawl"]["progress"]["completed"], 1);
}
#[test]
fn pause_stop_and_disk_errors_preserve_transaction_boundaries() {
    let fixture = Fixture::new();
    let db = fixture.open();
    let start = db.start("https://example.test/").unwrap();
    let crawl = s(&start, "crawlId");
    let claim = db.claim(crawl, 1, &[]).unwrap().remove(0);
    db.control(crawl, "pause").unwrap();
    assert!(db.claim(crawl, 8, &[]).unwrap().is_empty());
    db.batch("PRAGMA query_only=ON").unwrap();
    assert!(
        db.persist("crawl.page_completed", &completed(&claim, "Page"))
            .is_err()
    );
    db.batch("PRAGMA query_only=OFF").unwrap();
    assert_eq!(db.progress(crawl).unwrap()["active"], 1);
    db.control(crawl, "stop").unwrap();
    db.persist("crawl.page_completed", &completed(&claim, "Page"))
        .unwrap();
    assert_eq!(db.state(crawl).unwrap(), "stopped");
}

#[test]
fn inspector_uses_latest_attempt_for_redirects_headers_and_failure() {
    let fixture = Fixture::new();
    let db = fixture.open();
    let start = db.start("https://example.test/start").unwrap();
    let crawl = s(&start, "crawlId");
    let claim = db.claim(crawl, 1, &[]).unwrap().remove(0);
    let url = s(&claim, "urlId");
    db.persist(
        "crawl.page_failed",
        &json!({
            "crawlId": crawl, "urlId": url, "claimToken": claim["claimToken"],
            "originalUrl": claim["seedUrl"], "normalizedUrl": claim["normalizedUrl"],
            "finalUrl": "https://example.test/target", "code": "FETCH_FAILED", "message": "Target unavailable",
            "redirects": [{"hop": 1, "fromUrl": claim["normalizedUrl"], "toUrl": "https://example.test/target", "status": 302,
                "headers": [["Location", "/target"], ["Set-Cookie", "fixture=redirect; SameSite=Lax"]]}]
        }),
    )
    .unwrap();
    let failed = db.inspect(url, None).unwrap();
    assert_eq!(failed["error"]["message"], "Target unavailable");
    assert!(failed["error"]["fetchId"].is_string());
    assert_eq!(failed["redirects"][0]["status"], 302);
    assert_eq!(
        failed["redirects"][0]["toUrl"],
        "https://example.test/target"
    );
    let redirect = db.inspect(url, Some(1)).unwrap();
    assert_eq!(redirect["hop"], 1);
    assert_eq!(redirect["status"], 302);
    assert_eq!(redirect["headers"][1]["name"], "Set-Cookie");
    assert_eq!(redirect["error"]["message"], "Target unavailable");
    assert!(redirect["metadata"].is_null());

    db.batch("UPDATE crawl_events SET payload_json=json_remove(payload_json,'$.fetchId') WHERE type='page_failed'")
        .unwrap();
    db.execute(
        "INSERT INTO crawl_events VALUES('unrelated-failure',?,'page_failed',?,'9999-01-01')",
        &[json!(crawl), json!(json!({"urlId":url,"fetchId":"other-attempt","code":"FETCH_FAILED","message":"Unrelated failure"}).to_string())],
    )
    .unwrap();
    assert_eq!(
        db.inspect(url, None).unwrap()["error"]["message"],
        "Target unavailable"
    );

    let retry = db.claim(crawl, 1, &[]).unwrap().remove(0);
    let mut page = completed(&retry, "Recovered");
    page["headers"] = json!([{"name":"content-type","value":"text/html"}]);
    db.persist("crawl.page_completed", &page).unwrap();
    let recovered = db.inspect(url, None).unwrap();
    assert_eq!(recovered["status"], 200);
    assert_eq!(recovered["headers"][0]["value"], "text/html");
    assert_eq!(recovered["redirects"], json!([]));
    assert_eq!(recovered["error"], Value::Null);
}

#[test]
fn inspection_exposes_stored_metadata_image_responses_and_exact_duplicates() {
    let fixture = Fixture::new();
    let db = fixture.open();
    let start = db.start("https://example.test/").unwrap();
    let crawl = s(&start, "crawlId");
    let claim = db.claim(crawl, 1, &[]).unwrap().remove(0);
    let url = s(&claim, "urlId");
    let mut page = completed(&claim, "Fixture page");
    page["htmlEvidence"] = json!({"titles":["Fixture page"],"h2":["Stored heading"],"metaRobots":["index,follow"],"language":"en"});
    page["targets"] = json!([{"rawTarget":"/copy","normalizedUrl":"https://example.test/copy"}]);
    page["resourceTargets"] = json!([{"rawTarget":"/image.png","normalizedUrl":"https://example.test/image.png","kind":"image"},
        {"rawTarget":"https://assets.example.net/app.js","normalizedUrl":"https://assets.example.net/app.js","kind":"script"}]);
    db.persist("crawl.page_completed", &page).unwrap();

    for claim in db.claim(crawl, 8, &[]).unwrap() {
        let mut response = completed(&claim, "Fixture copy");
        if s(&claim, "normalizedUrl").ends_with("/image.png") {
            response["contentHash"] = json!("image-only");
            response["contentType"] = json!("image/png");
        }
        db.persist("crawl.page_completed", &response).unwrap();
    }

    let inspection = db.inspect(url, None).unwrap();
    assert!(
        inspection["metadata"]
            .as_array()
            .unwrap()
            .contains(&json!({"label":"H2","value":"Stored heading"}))
    );
    assert_eq!(
        inspection["images"],
        json!([{"address":"https://example.test/image.png","status":200,"contentType":"image/png","sizeBytes":20}])
    );
    assert_eq!(inspection["resources"].as_array().unwrap().len(), 2);
    assert_eq!(
        inspection["duplicates"],
        json!([{"address":"https://example.test/copy","title":"Fixture copy","status":200}])
    );
}

#[test]
fn ten_thousand_row_fixture_has_bounded_stable_pages_and_database_wide_filters() {
    let fixture = Fixture::new();
    let db = fixture.open();
    let start = db.start("https://example.test/").unwrap();
    let crawl = s(&start, "crawlId");
    db.transaction(||{
  db.execute("DELETE FROM urls WHERE crawl_id=?",&[json!(crawl)])?;
  db.execute("WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<10000) INSERT INTO urls(id,crawl_id,original_url,normalized_url,final_url,state,depth,first_discovery_at) SELECT 'u'||x,?,'https://example.test/'||x,'https://example.test/'||x,'https://example.test/'||x,'completed',1,? FROM n",&[json!(crawl),json!(now())])?;
  db.execute("INSERT INTO fetches(id,crawl_id,url_id,attempt,status,size_bytes,fetched_at) SELECT 'f'||id,crawl_id,id,1,200,1,? FROM urls WHERE crawl_id=?",&[json!(now()),json!(crawl)])?;
  db.batch("UPDATE crawls SET state='completed'")
 }).unwrap();
    let mut query = json!({"crawlId":crawl,"after":0,"sort":"url","direction":"desc","filters":[]});
    let mut seen = std::collections::HashSet::new();
    loop {
        let page = db.page(&query).unwrap();
        let rows = page["rows"].as_array().unwrap();
        assert!(rows.len() <= 200);
        assert!(page.to_string().len() < MAX);
        for row in rows {
            assert!(seen.insert(s(row, "id").to_owned()));
        }
        if page["hasMore"] != true {
            break;
        }
        query["after"] = page["nextCursor"].clone();
    }
    assert_eq!(seen.len(), 10000);
    let sorted = db
        .query(
            "SELECT id FROM urls WHERE crawl_id=? ORDER BY normalized_url DESC",
            &[json!(crawl)],
        )
        .unwrap();
    for catalog in [false, true] {
        let method = if catalog {
            Database::catalog_page
        } else {
            Database::page
        };
        let mut window = json!({
            "crawlId":crawl,"view":"internal","columns":["Address"],
            "sort":if catalog {"Address"} else {"url"},"direction":"desc",
            "offset":7998,"limit":5
        });
        let middle = method(&db, &window).unwrap();
        assert_eq!(middle["total"], 10000);
        assert_eq!(middle["hasMore"], true);
        assert_eq!(
            middle["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| &row["id"])
                .collect::<Vec<_>>(),
            sorted[7998..8003]
                .iter()
                .map(|row| &row["id"])
                .collect::<Vec<_>>()
        );
        window["includeTotal"] = json!(false);
        assert!(method(&db, &window).unwrap().get("total").is_none());
        window["offset"] = json!(9998);
        let tail = method(&db, &window).unwrap();
        assert_eq!(tail["rows"].as_array().unwrap().len(), 2);
        assert_eq!(tail["hasMore"], false);
        assert!(tail["nextCursor"].is_null());
        window["limit"] = json!(201);
        assert!(method(&db, &window).is_err());
        window["limit"] = json!(5);
        window["after"] = json!("1");
        assert!(method(&db, &window).is_err());
    }
    let page = db
        .page(&json!({"crawlId":crawl,"search":"/9999","filters":[]}))
        .unwrap();
    assert_eq!(page["rows"][0]["id"], "u9999");
    let page=db.page(&json!({"crawlId":crawl,"filters":[{"field":"url","operator":"endsWith","value":"/10000"}]})).unwrap();
    assert_eq!(page["rows"].as_array().unwrap().len(), 1);
    assert!(
        db.page(&json!({"crawlId":crawl,"sort":"id; DROP TABLE urls"}))
            .is_err()
    );
}
#[test]
fn export_streams_selected_view_and_escapes_formulas() {
    let fixture = Fixture::new();
    let db = fixture.open();
    let start = db.start("https://example.test/").unwrap();
    let crawl = s(&start, "crawlId");
    let claim = db.claim(crawl, 1, &[]).unwrap().remove(0);
    db.persist("crawl.page_completed", &completed(&claim, "=1+1"))
        .unwrap();
    let path = fixture.path.with_extension("csv");
    db.export(&json!({"crawlId":crawl,"path":path,"columns":["title","url"],"filters":[]}))
        .unwrap();
    let data = std::fs::read_to_string(path).unwrap();
    assert!(data.contains("\"'=1+1\""));
    assert!(data.starts_with("title,url\r\n"));
}
#[test]
fn migrations_reject_future_database_and_preserve_baseline() {
    let fixture = Fixture::new();
    let db = fixture.open();
    let schema: serde_json::Value =
        serde_json::from_str(include_str!("../../../migrations/schema-version.json")).unwrap();
    assert_eq!(
        db.query("SELECT MAX(version) AS version FROM schema_migrations", &[])
            .unwrap()[0]["version"],
        schema["version"]
    );
    db.execute(
        "INSERT INTO schema_migrations VALUES(99,?)",
        &[json!(now())],
    )
    .unwrap();
    drop(db);
    assert!(Database::open(&fixture.path).is_err());
}

#[test]
fn protocol_rejects_invalid_payloads_and_zero_work_resume_settles() {
    assert!(validate_payload("urls.inspect", &json!({"urlId":"u","hop":1})).is_ok());
    for hop in [json!(0), json!(11), json!("1"), json!(1.5)] {
        assert!(validate_payload("urls.inspect", &json!({"urlId":"u","hop":hop})).is_err());
    }
    assert!(validate_payload("urls.page", &json!({"crawlId":"c","issueOnly":"yes"})).is_err());
    assert!(
        validate_payload(
            "urls.page",
            &json!({"crawlId":"c","direction":"DROP TABLE"})
        )
        .is_err()
    );
    assert!(
        validate_payload(
            "crawl.start",
            &json!({"seedUrl":"https://example.test","extra":true})
        )
        .is_err()
    );
    assert!(
        validate_payload(
            "urls.page",
            &json!({"crawlId":"c","filters":[{"field":"status","operator":"equals"}]})
        )
        .is_err()
    );
    let fixture = Fixture::new();
    let db = fixture.open();
    let start = db.start("https://example.test/").unwrap();
    let crawl = s(&start, "crawlId");
    let claim = db.claim(crawl, 1, &[]).unwrap().remove(0);
    db.control(crawl, "pause").unwrap();
    db.persist("crawl.page_completed", &completed(&claim, "Page"))
        .unwrap();
    assert_eq!(db.control(crawl, "resume").unwrap()["state"], "completed");
}

#[test]
fn sqlite_full_rolls_back_and_oversized_pages_remain_bounded() {
    let fixture = Fixture::new();
    let db = fixture.open();
    let pages = db.query("PRAGMA page_count", &[]).unwrap()[0]["page_count"]
        .as_u64()
        .unwrap();
    db.batch(&format!("PRAGMA max_page_count={pages}")).unwrap();
    let original = db
        .query("SELECT name FROM projects WHERE id='default'", &[])
        .unwrap();
    let result = db.transaction(|| {
        db.execute(
            "UPDATE projects SET name=? WHERE id='default'",
            &[json!("x".repeat(2_000_000))],
        )
    });
    let error = result.unwrap_err();
    assert!(error.contains("full"), "{error}");
    assert_eq!(
        db.query("SELECT name FROM projects WHERE id='default'", &[])
            .unwrap(),
        original
    );
    db.batch("PRAGMA max_page_count=10000").unwrap();
    let start = db.start("https://example.test/").unwrap();
    let crawl = s(&start, "crawlId");
    let claim = db.claim(crawl, 1, &[]).unwrap().remove(0);
    db.persist(
        "crawl.page_completed",
        &completed(&claim, &"x".repeat(200_000)),
    )
    .unwrap();
    let page = db.page(&json!({"crawlId":crawl})).unwrap();
    assert!(page.to_string().len() < MAX);
    assert_eq!(page["rows"].as_array().unwrap().len(), 1);
}

#[test]
fn unlimited_discovery_and_robots_mode_survive_recovery() {
    let fixture = Fixture::new();
    let db = fixture.open();
    assert!(
        db.start_with_mode("https://example.test/", "invalid")
            .is_err()
    );
    let start = db
        .start_with_mode("https://example.test/", "report")
        .unwrap();
    let crawl = s(&start, "crawlId");
    let claim = db.claim(crawl, 1, &[]).unwrap().remove(0);
    assert_eq!(claim["robotsMode"], "report");
    let mut page = completed(&claim, "Uncapped");
    page["targets"] = json!((0..10_050).map(|i|json!({"normalizedUrl":format!("https://example.test/{i}"),"rawTarget":format!("/{i}"),"fragment":null})).collect::<Vec<_>>());
    db.persist("crawl.page_completed", &page).unwrap();
    assert_eq!(db.progress(crawl).unwrap()["total"], 10_051);
    db.claim(crawl, 1, &[]).unwrap();
    drop(db);
    let db = fixture.open();
    assert_eq!(db.state(crawl).unwrap(), "paused");
    db.control(crawl, "resume").unwrap();
    assert_eq!(db.claim(crawl, 1, &[]).unwrap()[0]["robotsMode"], "report");
    assert_eq!(db.progress(crawl).unwrap()["total"], 10_051);
}

#[test]
fn crawl_history_pages_all_saved_crawls_without_duplicates() {
    let fixture = Fixture::new();
    let db = fixture.open();
    for index in 0..55 {
        let crawl = db.start(&format!("https://example.test/{index}")).unwrap();
        db.control(s(&crawl, "crawlId"), "stop").unwrap();
    }
    let first = db.history(&json!({})).unwrap();
    assert_eq!(first["rows"].as_array().unwrap().len(), 50);
    assert_eq!(first["rows"][0]["seedUrl"], "https://example.test/54");
    assert_eq!(first["rows"][0]["issueCount"], 0);
    assert_eq!(first["rows"][0]["state"], "stopped");
    assert_eq!(first["rows"][0]["progress"]["active"], 0);
    let second = db.history(&json!({"after":first["nextCursor"]})).unwrap();
    assert_eq!(second["rows"].as_array().unwrap().len(), 5);
    assert_eq!(second["nextCursor"], Value::Null);
    let mut seen = std::collections::HashSet::new();
    for page in [&first, &second] {
        for row in page["rows"].as_array().unwrap() {
            assert!(seen.insert(s(row, "crawlId").to_owned()));
        }
    }
    assert_eq!(seen.len(), 55);
    for cursor in [json!(-1), json!("50"), json!(1.5)] {
        assert!(db.history(&json!({"after":cursor})).is_err());
    }
}

#[test]
fn issue_shortcuts_and_csv_select_only_exact_rule_occurrences() {
    let fixture = Fixture::new();
    let db = fixture.open();
    let start = db.start("https://example.test/").unwrap();
    let crawl = s(&start, "crawlId");
    let claim = db.claim(crawl, 1, &[]).unwrap().remove(0);
    let mut page = completed(&claim, "Selected");
    page["issues"] = json!([{"ruleId":"response.not_found","ruleVersion":"1","title":"Not found","priority":"high","evidence":"fixture"}]);
    db.persist("crawl.page_completed", &page).unwrap();
    let selected = db
        .page(&json!({"crawlId":crawl,"issueRule":"response.not_found"}))
        .unwrap();
    assert_eq!(selected["rows"].as_array().unwrap().len(), 1);
    for rule in ["different.rule", "response.not_found' OR 1=1 --"] {
        assert!(
            db.page(&json!({"crawlId":crawl,"issueRule":rule})).unwrap()["rows"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
    let path = fixture.path.with_extension("csv");
    db.export(
        &json!({"crawlId":crawl,"path":path,"columns":["title"],"issueRule":"different.rule"}),
    )
    .unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "title\r\n");
    db.export(
        &json!({"crawlId":crawl,"path":path,"columns":["title"],"issueRule":"response.not_found"}),
    )
    .unwrap();
    assert!(std::fs::read_to_string(&path).unwrap().contains("Selected"));
    let history = db.history(&json!({})).unwrap();
    assert!(history["rows"][0]["issueCount"].as_u64().unwrap() >= 1);
    assert_eq!(history["rows"][0]["progress"]["completed"], 1);
}
