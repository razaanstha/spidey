#[path = "workspace_features.rs"]
pub mod features;
#[path = "projects.rs"]
pub mod projects;
#[path = "workspace_toasts.rs"]
mod toasts;
use toasts::Toast;
#[path = "workspace_results.rs"]
mod results;
use features::{ArchiveAction, Features, RuleAction, RuleKind};
pub use results::ROW_HEIGHT;
use results::{ResultRows, RowRequest};

use crate::engine::{Engine, Reply};
use rune::{FileDialogOptions, TextEdit, Tx, Waker};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    ops::{Deref, DerefMut},
    path::PathBuf,
    time::Duration,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    None,
    History,
    Settings,
    Mcp,
}

pub const MIN_COLUMN_WIDTH: f32 = 72.0;
pub const MAX_COLUMN_WIDTH: f32 = 960.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Request {
    Init,
    Latest,
    Rows(RowRequest),
    Issues(u64),
    Inspect,
    Control,
    History,
    DeleteCrawl,
    ClearCrawls,
    Proof,
    Mcp,
    Export,
    Archive(ArchiveAction),
    SavedList,
    SavedChange,
    SavedCreate,
    Rules(RuleKind, RuleAction),
    RuleCrawls(bool),
    RulePages(bool),
    RulePreview,
}

pub struct ProjectWorkspace {
    database: PathBuf,
    engine: Option<Engine>,
    sequence: u64,
    pending: HashMap<u64, Request>,
    mcp_url: Option<String>,
    pub ready: bool,
    has_activity: bool,
    pub features: Features,
    pub url: TextEdit,
    pub search: TextEdit,
    applied_search: String,
    pub crawl: Value,
    pub viewing: Value,
    pub results: ResultRows,
    pub issue_groups: Vec<Value>,
    issue_epoch: u64,
    pub history: Vec<Value>,
    history_next: Value,
    pub selected: Value,
    pub evidence: Value,
    pub panel: Panel,
    pub menu: bool,
    pub group_menu: bool,
    pub group: usize,
    pub view: &'static str,
    pub detail: &'static str,
    pub issue_rule: Option<String>,
    pub only_html: bool,
    pub filter: String,
    pub filter_menu: bool,
    pub column_menu: bool,
    pub hidden_columns: Vec<String>,
    column_widths: HashMap<String, f32>,
    pub rule_columns: Vec<String>,
    pub rule_filters: Vec<String>,
    pub rule_requirement: Option<String>,
    pub sort: String,
    pub descending: bool,
    pub query_epoch: u64,
    pub notifications: Vec<Toast>,
    toast_sequence: u64,
    pub inspector_height: Option<f32>,
    refresh_at: Option<f64>,
    pub rate: f64,
    pub robots: &'static str,
    pub javascript_rendering: bool,
    pub user_agent: TextEdit,
    pub request_headers: TextEdit,
    pub auth_user: TextEdit,
    pub auth_password: TextEdit,
    request_credentials_origin: Option<String>,
    agent_loaded: bool,
    pub delete_crawl: Option<Value>,
    pub(super) home_cleanup: Option<HomeCleanup>,
    pub export_open: bool,
}

impl Default for ProjectWorkspace {
    fn default() -> Self {
        Self {
            database: PathBuf::new(),
            engine: None,
            sequence: 0,
            pending: HashMap::new(),
            mcp_url: None,
            ready: false,
            has_activity: false,
            features: Features {
                preset: "all",
                legacy_filter: "all",
                ..Features::default()
            },
            url: TextEdit::new(""),
            search: TextEdit::new(""),
            applied_search: String::new(),
            crawl: Value::Null,
            viewing: Value::Null,
            results: ResultRows::default(),
            issue_groups: Vec::new(),
            issue_epoch: 0,
            history: Vec::new(),
            history_next: Value::Null,
            selected: Value::Null,
            evidence: Value::Null,
            panel: Panel::None,
            menu: false,
            group_menu: false,
            group: 0,
            view: "internal",
            detail: "url-details",
            issue_rule: None,
            only_html: false,
            filter: "All".into(),
            filter_menu: false,
            column_menu: false,
            hidden_columns: Vec::new(),
            column_widths: HashMap::new(),
            rule_columns: Vec::new(),
            rule_filters: Vec::new(),
            rule_requirement: None,
            sort: "Address".into(),
            descending: false,
            query_epoch: 0,
            notifications: Vec::new(),
            toast_sequence: 0,
            inspector_height: None,
            refresh_at: None,
            rate: 0.0,
            robots: "respect",
            javascript_rendering: false,
            user_agent: TextEdit::new(""),
            request_headers: TextEdit::new(""),
            auth_user: TextEdit::new(""),
            auth_password: TextEdit::new(""),
            request_credentials_origin: None,
            agent_loaded: false,
            delete_crawl: None,
            home_cleanup: None,
            export_open: false,
        }
    }
}

pub(super) enum HomeCleanup {
    Waiting,
    Running,
    Finished(Result<(), String>),
}

pub struct Workspace {
    work: ProjectWorkspace,
    pub projects: projects::Projects,
    pub theme: Option<bool>,
    pub window_size: [f32; 2],
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            work: ProjectWorkspace::default(),
            projects: projects::Projects::default(),
            theme: Some(true),
            window_size: [0.0; 2],
        }
    }
}

impl Deref for Workspace {
    type Target = ProjectWorkspace;

    fn deref(&self) -> &Self::Target {
        &self.work
    }
}

impl DerefMut for Workspace {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.work
    }
}

pub fn field<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("")
}

impl Workspace {
    fn start_engine(&mut self, wake: Waker) {
        if self.engine.is_some() || self.ready {
            return;
        }
        self.engine = Some(Engine::launch(wake, self.database.clone()));
        self.send(Request::Init, "runtime.initialize", json!({}));
    }

    fn send(&mut self, request: Request, command: &str, payload: Value) {
        if self.engine.is_none()
            && self.projects.draft_active()
            && let Some(wake) = self.projects.wake()
        {
            self.start_engine(wake);
        }
        self.sequence += 1;
        if self
            .engine
            .as_ref()
            .is_some_and(|engine| engine.send(self.sequence, command, payload))
        {
            self.work.pending.insert(self.work.sequence, request);
        } else if self.engine.is_some() {
            self.notify(true, "The crawl engine is unavailable or busy.");
        }
    }

    pub fn status(&self) -> &str {
        self.crawl["state"].as_str().unwrap_or("idle")
    }

    pub fn current(&self) -> &Value {
        if self.viewing.is_null() {
            &self.crawl
        } else {
            &self.viewing
        }
    }

    pub fn can_start(&self) -> bool {
        self.engine_available()
            && (self.projects.unnamed_project().is_none() || self.projects.can_manage())
            && self.features.archive.is_none()
            && self.features.restore_path.is_none()
            && !self.control_pending()
            && !self.url.text.trim().is_empty()
            && !matches!(self.status(), "running" | "paused" | "stopping")
    }

    pub fn engine_available(&self) -> bool {
        self.ready || (self.engine.is_none() && self.projects.draft_active())
    }

    pub fn control_pending(&self) -> bool {
        self.pending
            .values()
            .any(|request| *request == Request::Control)
    }

    pub fn start_or_pause(&mut self) {
        if self.status() == "running" {
            self.control("crawl.pause");
        } else if self.can_start()
            && let Some(address) = self.address_for_request()
        {
            let payload = self.request_options(json!({
                "seedUrl":address.as_str(),
                "robotsMode":self.robots,
                "javascriptRendering":self.javascript_rendering
            }));
            self.start_crawl(&address, payload);
        }
    }

    fn address_for_request(&mut self) -> Option<url::Url> {
        match projects::website_url(&self.url.text) {
            Ok(address) => Some(address),
            Err(error) => {
                self.notify(true, error);
                None
            }
        }
    }

    pub fn control(&mut self, command: &str) {
        if self.ready
            && !self.control_pending()
            && self.features.archive.is_none()
            && !self.crawl.is_null()
        {
            let mut payload = json!({"crawlId":self.crawl["crawlId"]});
            if command == "crawl.resume" {
                payload = self.request_options(payload);
            }
            self.send(Request::Control, command, payload);
        }
    }

    fn has_request_credentials(&self) -> bool {
        !self.request_headers.text.trim().is_empty()
            || !self.auth_user.text.is_empty()
            || !self.auth_password.text.is_empty()
    }

    pub fn prepare_request_credentials(&mut self) {
        if !self.has_request_credentials() {
            self.work.request_credentials_origin = projects::website_url(&self.url.text)
                .ok()
                .map(|address| address.origin().ascii_serialization());
        }
    }

    fn request_options(&mut self, mut payload: Value) -> Value {
        payload["userAgent"] = json!(self.user_agent.text.trim());
        if !self.has_request_credentials() {
            return payload;
        }
        let origin = payload["seedUrl"]
            .as_str()
            .or(payload["url"].as_str())
            .or(self.crawl["seedUrl"].as_str())
            .and_then(|address| url::Url::parse(address).ok())
            .map(|address| address.origin().ascii_serialization());
        if self.request_credentials_origin.is_none() {
            self.work.request_credentials_origin = origin.clone();
        }
        if origin.is_some() && origin == self.request_credentials_origin {
            payload["requestHeaders"] = json!(self.request_headers.text);
            payload["authUser"] = json!(self.auth_user.text);
            payload["authPassword"] = json!(self.auth_password.text);
        }
        payload
    }

    pub fn confirm_delete_crawl(&mut self) {
        if let Some(crawl) = self.work.delete_crawl.take() {
            self.send(
                Request::DeleteCrawl,
                "crawl.delete",
                json!({"crawlId":crawl["crawlId"]}),
            );
        }
    }

    pub(super) fn clear_home_crawls(&mut self) {
        if !self.ready {
            return;
        }
        self.work.home_cleanup = Some(HomeCleanup::Running);
        self.send(Request::ClearCrawls, "workspace.clear_crawls", json!({}));
        if !self
            .pending
            .values()
            .any(|request| *request == Request::ClearCrawls)
        {
            self.work.home_cleanup = Some(HomeCleanup::Finished(Err(
                "Could not reach the crawl engine.".into(),
            )));
        }
    }

    pub fn legacy_view(&self) -> bool {
        matches!(self.view, "legacy" | "issues")
    }

    pub fn has_view(&self) -> bool {
        self.legacy_view() || crate::view::requirement(self.view).is_none()
    }

    fn query(&self) -> Value {
        let mut query = json!({
            "crawlId":self.current()["crawlId"],
            "sort":self.sort,
            "direction":if self.descending { "desc" } else { "asc" },
            "search":self.applied_search,
        });
        if self.legacy_view() {
            query["htmlOnly"] = json!(self.only_html);
            query["issueOnly"] =
                json!(self.view == "issues" || self.features.legacy_filter == "issues");
            query["failedOnly"] = json!(self.features.legacy_filter == "failed");
            query["filters"] = json!(self.features.conditions);
            if let Some(rule) = &self.issue_rule {
                query["issueRule"] = json!(rule);
            }
        } else {
            query["view"] = json!(self.view);
            query["filter"] = json!(self.filter);
            if !self.custom_view() || !self.rule_columns.is_empty() {
                query["columns"] = json!(
                    self.visible_columns()
                        .into_iter()
                        .map(|column| column.key)
                        .collect::<Vec<_>>()
                );
            }
        }
        query
    }

    pub fn custom_view(&self) -> bool {
        matches!(self.view, "custom-extraction" | "custom-search")
    }

    pub fn table_columns(&self) -> Vec<crate::view::TableColumn> {
        let defaults = crate::view::columns(self.view);
        if self.custom_view() && !self.rule_columns.is_empty() {
            self.rule_columns
                .iter()
                .map(|name| {
                    let width = defaults
                        .iter()
                        .find(|column| column.key == name)
                        .map_or(210.0, |column| column.width);
                    self.table_column(name, name, width)
                })
                .collect()
        } else {
            defaults
                .into_iter()
                .map(|column| self.table_column(column.key, column.name, column.width))
                .collect()
        }
    }

    fn table_column(&self, key: &str, name: &str, default_width: f32) -> crate::view::TableColumn {
        crate::view::TableColumn {
            key: key.to_owned(),
            name: name.to_owned(),
            width: self.column_width(key, default_width),
            default_width,
        }
    }

    pub fn column_width(&self, key: &str, default_width: f32) -> f32 {
        self.column_widths
            .get(key)
            .copied()
            .filter(|width| width.is_finite())
            .map_or(default_width, |width| {
                width.clamp(MIN_COLUMN_WIDTH, MAX_COLUMN_WIDTH)
            })
    }

    pub fn resize_column(&mut self, key: &str, default_width: f32, width: f32) {
        if !width.is_finite() {
            return;
        }
        let width = width.round().clamp(MIN_COLUMN_WIDTH, MAX_COLUMN_WIDTH);
        if width == default_width {
            self.column_widths.remove(key);
        } else if self.column_widths.get(key) != Some(&width) {
            self.column_widths.insert(key.to_owned(), width);
        }
    }

    pub fn visible_columns(&self) -> Vec<crate::view::TableColumn> {
        let mut columns: Vec<_> = self
            .table_columns()
            .into_iter()
            .filter(|column| !self.hidden_columns.contains(&column.key))
            .collect();
        if self.legacy_view() {
            if let Some((_, _, keys)) = features::PRESETS
                .iter()
                .find(|(id, _, _)| *id == self.features.preset)
            {
                columns.sort_by_key(|column| {
                    keys.iter()
                        .position(|key| *key == column.key)
                        .unwrap_or(usize::MAX)
                });
            }
        }
        if columns.is_empty() {
            self.table_columns()
        } else {
            columns
        }
    }

    pub fn reset_rule_view(&mut self) {
        self.rule_columns.clear();
        self.rule_filters.clear();
        self.rule_requirement = None;
    }

    pub fn loading_results(&self) -> bool {
        (self.results.len() == 0 && self.viewing.is_null() && matches!(self.status(), "running" | "stopping")) || self.pending
            .values()
            .any(|request| matches!(request, Request::Rows(request) if request.epoch == self.query_epoch))
    }

    pub fn toggle_column(&mut self, key: &str) {
        if let Some(index) = self.hidden_columns.iter().position(|column| *column == key) {
            self.hidden_columns.remove(index);
        } else if self.visible_columns().len() > 1 {
            self.hidden_columns.push(key.into());
            if self.sort == key {
                self.sort = if self.legacy_view() { "url" } else { "Address" }.into();
            }
        }
        self.reset_results();
    }

    pub fn set_filter(&mut self, filter: &str) {
        self.filter = filter.into();
        self.filter_menu = false;
        self.reset_results();
    }

    fn refresh_issue_groups(&mut self) {
        if self.view == "issues"
            && self.current()["crawlId"].is_string()
            && !self
                .pending
                .values()
                .any(|request| *request == Request::Issues(self.issue_epoch))
        {
            self.send(
                Request::Issues(self.issue_epoch),
                "issues.summary",
                json!({"crawlId":self.current()["crawlId"]}),
            );
        }
    }

    fn clear_results(&mut self) {
        self.query_epoch += 1;
        self.results = ResultRows::default();
        self.results.restore_y = Some(0.0);
        self.selected = Value::Null;
        self.evidence = Value::Null;
    }

    fn reset_results(&mut self) {
        self.clear_results();
        self.load_visible_results();
    }

    pub fn choose_view(&mut self, group: usize, view: &'static str) {
        self.group = group;
        self.view = view;
        self.reset_rule_view();
        self.group_menu = false;
        self.issue_rule = None;
        self.only_html = false;
        self.features.legacy_filter = "all";
        self.features.preset = "all";
        self.features.conditions.clear();
        self.features.filter_editor = false;
        self.features.saved_open = false;
        self.sort = if self.legacy_view() { "url" } else { "Address" }.into();
        self.filter = "All".into();
        self.filter_menu = false;
        self.column_menu = false;
        self.hidden_columns.clear();
        self.descending = false;
        self.reset_results();
        self.refresh_issue_groups();
    }

    pub fn search(&mut self) {
        self.applied_search = self.search.text.trim().to_owned();
        self.reset_results();
    }

    pub fn sort(&mut self, field: &str) {
        self.descending = self.sort == field && !self.descending;
        self.sort = field.into();
        self.reset_results();
    }

    pub fn issue_filter_title(&self) -> &str {
        self.issue_rule.as_deref().map_or("All issues", |rule| {
            self.issue_groups
                .iter()
                .find(|group| field(group, "ruleId") == rule)
                .map_or(rule, |group| field(group, "title"))
        })
    }

    pub fn filter_issue(&mut self, rule: Option<String>) {
        if self.issue_rule != rule {
            self.issue_rule = rule;
            self.reset_results();
        }
    }

    fn clear_issue_groups(&mut self) {
        self.issue_groups.clear();
        self.issue_epoch += 1;
    }

    pub fn inspect(&mut self, row: Value) {
        self.pending
            .retain(|_, request| *request != Request::Inspect);
        self.selected = row;
        self.detail = "url-details";
        self.evidence = Value::Null;
        if self.selected["id"].is_string() {
            let mut payload = json!({"urlId":self.selected["id"]});
            if let Some(hop) = self.selected_redirect_hop() {
                payload["hop"] = json!(hop);
            }
            self.send(Request::Inspect, "urls.inspect", payload);
            if !self
                .pending
                .values()
                .any(|request| *request == Request::Inspect)
            {
                self.evidence =
                    json!({"inspectionError":"The crawl engine could not load this response."});
            }
        }
    }

    fn selected_redirect_hop(&self) -> Option<u64> {
        self.selected["hop"]
            .as_u64()
            .filter(|hop| (1..=10).contains(hop))
    }

    pub fn show_panel(&mut self, panel: Panel) {
        self.menu = false;
        self.panel = if self.panel == panel {
            Panel::None
        } else {
            panel
        };
        if self.panel == Panel::History {
            self.history_page(false);
        }
    }

    pub fn close_crawl_settings(&mut self, tx: &mut Tx) {
        self.panel = Panel::None;
        tx.animated();
        tx.return_focus("workspace-tools", true);
    }

    pub fn has_older_crawls(&self) -> bool {
        self.history_next.is_number()
    }

    pub fn history_page(&mut self, next: bool) {
        if next && !self.history_next.is_number() {
            return;
        }
        let query = if next {
            json!({"after":self.history_next})
        } else {
            json!({})
        };
        self.send(Request::History, "crawl.history", query);
    }

    pub fn select_crawl(&mut self, crawl: Value) {
        self.reset_rule_view();
        self.viewing = if crawl["crawlId"] == self.crawl["crawlId"] {
            Value::Null
        } else {
            crawl
        };
        self.clear_issue_groups();
        self.reset_results();
        self.refresh_issue_groups();
    }

    pub fn test_connection(&mut self) {
        self.menu = false;
        if !self.connection_pending()
            && let Some(address) = self.address_for_request()
        {
            let payload = self.request_options(json!({"url":address.as_str()}));
            self.send(Request::Proof, "runtime.fetch_proof", payload);
        }
    }

    pub fn export(&mut self, tx: &mut Tx) {
        if self.results.len() == 0 || self.export_open || self.features.archive.is_some() {
            return;
        }
        self.export_open = true;
        let mut request = self.query();
        request["columns"] = json!(
            self.visible_columns()
                .into_iter()
                .map(|column| column.key)
                .collect::<Vec<_>>()
        );
        let command = if self.legacy_view() {
            "urls.export_csv"
        } else {
            "views.export_csv"
        };
        tx.save_file(
            FileDialogOptions {
                title: "Export crawl CSV".into(),
                file_name: Some("spidey-crawl.csv".into()),
                ..FileDialogOptions::default()
            }
            .filter("CSV", &["csv"]),
            move |state: &mut Workspace, result, _| match result {
                Ok(Some(path)) => {
                    let mut request = request;
                    request["path"] = json!(path.to_string_lossy());
                    let before = state.pending.len();
                    state.send(Request::Export, command, request);
                    if state.pending.len() == before {
                        state.export_open = false;
                    }
                }
                Ok(None) => state.export_open = false,
                Err(error) => {
                    state.export_open = false;
                    state.notify(true, error.to_string());
                }
            },
        );
    }

    fn latest(&mut self) {
        self.send(Request::Latest, "crawl.latest", json!({}));
    }

    fn receive(&mut self, mut reply: Reply, now: f64, tx: &mut Tx, foreground: bool) {
        let pending = reply
            .request_id
            .as_deref()
            .and_then(|id| id.parse().ok())
            .and_then(|id| self.pending.remove(&id));
        if reply.request_id.is_some() && pending.is_none() {
            return;
        }
        if matches!(pending, Some(Request::Rows(request)) if request.epoch != self.query_epoch)
            || matches!(pending, Some(Request::Issues(epoch)) if epoch != self.issue_epoch)
        {
            return;
        }
        self.work.has_activity |= match (reply.event.as_str(), pending) {
            ("crawl.state_changed", Some(Request::Control)) => reply.payload["state"] == "running",
            ("workspace.restored", Some(Request::Archive(ArchiveAction::Restore)))
            | ("views.saved", Some(Request::SavedCreate))
            | (
                "custom.extractors" | "custom.search_rules",
                Some(Request::Rules(_, RuleAction::Create)),
            ) => true,
            _ => false,
        };
        match reply.event.as_str() {
            "mcp.opened.v1" if pending == Some(Request::Mcp) => {
                if let Some(url) = reply.payload["url"].as_str() {
                    self.work.mcp_url = Some(url.to_owned());
                    self.copy_mcp_url(tx);
                }
            }
            "runtime.ready" => {
                self.ready = true;
                if matches!(self.home_cleanup, Some(HomeCleanup::Waiting)) {
                    self.clear_home_crawls();
                } else {
                    self.latest();
                }
            }
            "runtime.error" | "engine.closed" => {
                if let Some(Request::Rows(request)) = pending {
                    self.fail_results(request);
                }
                let message = field(&reply.payload, "message").to_owned();
                if pending == Some(Request::ClearCrawls)
                    || (reply.event == "engine.closed"
                        && matches!(
                            self.home_cleanup,
                            Some(HomeCleanup::Waiting | HomeCleanup::Running)
                        ))
                {
                    self.work.home_cleanup = Some(HomeCleanup::Finished(Err(message.clone())));
                    if reply.event != "engine.closed" {
                        self.latest();
                    }
                } else if pending == Some(Request::Inspect) {
                    self.evidence = json!({"inspectionError":message});
                } else if !self.feature_error(pending, message.clone()) {
                    if pending == Some(Request::Proof) {
                        self.notify(true, format!("Connection test failed. {message}"));
                    } else {
                        self.notify(true, message);
                    }
                }
                if pending == Some(Request::Export) {
                    self.export_open = false;
                }
                if reply.event == "engine.closed" {
                    self.work.engine = None;
                    self.work.mcp_url = None;
                    self.ready = false;
                    self.export_open = false;
                    self.features.archive = None;
                    self.pending.clear();
                }
            }
            "crawl.latest" => {
                let before = self.crawl["crawlId"].clone();
                self.crawl = reply.payload["crawl"].clone();
                if !self.agent_loaded {
                    self.work.agent_loaded = true;
                    if self.user_agent.text.is_empty()
                        && let Some(agent) = self.crawl["userAgent"].as_str()
                    {
                        self.work.user_agent = TextEdit::new(agent);
                    }
                }
                if self.url.text.is_empty()
                    && let Some(seed) = self.crawl["seedUrl"].as_str()
                {
                    self.work.url = TextEdit::new(seed);
                }
                if before != self.crawl["crawlId"] {
                    self.reset_rule_view();
                    if self.viewing.is_null() {
                        self.clear_issue_groups();
                    }
                    if foreground {
                        self.reset_results();
                    } else {
                        self.clear_results();
                    }
                }
                if foreground {
                    self.refresh_issue_groups();
                }
            }
            "crawl.deleted" => {
                let deleted = &reply.payload["crawlId"];
                let affects_view = deleted.is_null() || *deleted == self.current()["crawlId"];
                if deleted.is_null() || *deleted == self.crawl["crawlId"] {
                    self.crawl = Value::Null;
                    self.rate = 0.0;
                }
                if affects_view {
                    self.viewing = Value::Null;
                    self.clear_issue_groups();
                    self.clear_results();
                }
                self.history.clear();
                self.history_next = Value::Null;
                self.latest();
                if pending == Some(Request::ClearCrawls) {
                    self.work.home_cleanup = Some(HomeCleanup::Finished(Ok(())));
                } else {
                    self.history_page(false);
                    self.load_visible_results();
                    self.notify(false, "Crawl deleted.");
                }
            }
            "crawl.state_changed" => {
                if self.crawl["crawlId"] != reply.payload["crawlId"] {
                    self.viewing = Value::Null;
                    self.rate = 0.0;
                } else {
                    self.crawl["state"] = reply.payload["state"].clone();
                }
                self.latest();
            }
            "crawl.updated" if reply.payload["crawlId"] == self.crawl["crawlId"] => {
                self.crawl["state"] = reply.payload["state"].clone();
                self.crawl["progress"] = reply.payload["progress"].clone();
                if self.viewing.is_null() {
                    if foreground {
                        self.refresh_at.get_or_insert(now + 0.35);
                    } else {
                        self.mark_background_results_dirty();
                    }
                }
            }
            "crawl.rate" if reply.payload["crawlId"] == self.crawl["crawlId"] => {
                self.rate = reply.payload["requestsPerSecond"].as_f64().unwrap_or(0.0);
            }
            "urls.page" if let Some(Request::Rows(request)) = pending => {
                self.receive_results(request, &mut reply.payload);
                if self.custom_view() {
                    let labels = |field: &str| {
                        reply.payload["customMetadata"][field]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    };
                    self.rule_columns = labels("columns");
                    self.rule_filters = labels("filters");
                    self.rule_requirement =
                        reply.payload["requirement"].as_str().map(str::to_owned);
                }
                if foreground {
                    self.load_visible_results();
                }
            }
            "urls.inspect"
                if reply.payload["urlId"] == self.selected["id"]
                    && reply.payload["hop"].as_u64() == self.selected_redirect_hop() =>
            {
                self.evidence = reply.payload
            }
            "issues.summary" => {
                self.issue_groups = reply.payload["groups"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
            }
            "crawl.history" => {
                self.history = reply.payload["rows"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                self.history_next = reply.payload["nextCursor"].clone();
            }
            "runtime.fetch_completed" => {
                let status = reply.payload["status"].as_u64().unwrap_or(0);
                self.notify(status >= 400, format!("Connection returned HTTP {status}."));
            }
            "urls.exported" => {
                self.export_open = false;
                self.notify(false, "CSV saved.");
            }
            _ => self.feature_reply(pending, &reply.event, reply.payload, tx),
        }
    }

    fn poll_project(&mut self, now: f64, tx: &mut Tx, foreground: bool) -> bool {
        let mut changed = false;
        while let Some(reply) = self
            .engine
            .as_ref()
            .and_then(|engine| engine.replies.try_recv().ok())
        {
            self.receive(reply, now, tx, foreground);
            changed = true;
        }
        if foreground && let Some(deadline) = self.refresh_at {
            if now >= deadline {
                self.refresh_at = None;
                self.reload_visible_results();
                self.refresh_issue_groups();
            } else {
                tx.wake_after(Duration::from_secs_f64(deadline - now));
            }
        }
        changed
    }

    pub fn mcp_connecting(&self) -> bool {
        self.pending
            .values()
            .any(|request| *request == Request::Mcp)
    }

    pub fn copy_mcp_url(&mut self, tx: &mut Tx) {
        if let Some(url) = &self.mcp_url {
            tx.copy(url.clone());
            self.notify(false, "MCP URL copied.");
        } else if self.engine_available() && !self.mcp_connecting() {
            self.send(Request::Mcp, "mcp.open.v1", json!({}));
        }
    }
}
