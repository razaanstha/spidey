use super::{Request, Workspace, field};
use rune::{FileDialogOptions, TextEdit, Tx};
use serde_json::{Value, json};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RuleKind {
    Extraction,
    Search,
}
impl RuleKind {
    fn name(self) -> &'static str {
        match self {
            Self::Extraction => "extraction",
            Self::Search => "search",
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RuleAction {
    List,
    Create,
    Update,
    Delete,
}

#[derive(Default)]
pub struct PreviewChoices {
    pub rows: Vec<Value>,
    pub next: Option<u64>,
    pub loaded: bool,
}

impl PreviewChoices {
    fn apply(&mut self, payload: Value, append: bool) {
        if !append {
            self.rows.clear();
        }
        self.rows
            .extend(payload["rows"].as_array().into_iter().flatten().cloned());
        self.next = payload["nextOffset"].as_u64();
        self.loaded = true;
    }
}

#[derive(Default)]
pub struct RulePagePreview {
    pub live: bool,
    pub crawls: PreviewChoices,
    pub pages: PreviewChoices,
    pub crawl: String,
    pub page: String,
    pub search: TextEdit,
    pub applied_search: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ArchiveAction {
    Backup,
    Restore,
}

pub struct RuleEditor {
    pub id: Option<String>,
    pub page_preview: RulePagePreview,
    pub name: TextEdit,
    pub expression: TextEdit,
    pub method: &'static str,
    pub scope: &'static str,
    pub expectation: &'static str,
    pub output: &'static str,
    pub attribute: TextEdit,
    pub sample: TextEdit,
    pub preview_open: bool,
    pub preview: Value,
    preview_input: Option<Value>,
    pub examples: bool,
    pub advanced: bool,
}

impl RuleEditor {
    fn definition(&self, kind: RuleKind) -> Value {
        let mut rule = json!({"name":self.name.text.trim(),"expression":self.expression.text.trim(),"method":self.method});
        if kind == RuleKind::Search {
            rule["scope"] = json!(self.scope);
            rule["expectation"] = json!(self.expectation);
        } else if self.method == "css" {
            rule["output"] = json!(self.output);
            if self.output == "attribute" {
                rule["attribute"] = json!(self.attribute.text.trim());
            }
        }
        rule
    }
    fn preview_command(&self, kind: RuleKind) -> (&'static str, Value) {
        let mut rule = self.definition(kind);
        rule["kind"] = json!(kind.name());
        let choices = &self.page_preview;
        if choices.live {
            (
                "custom.preview_page",
                json!({"rule":rule,"crawlId":choices.crawl,"urlId":choices.page}),
            )
        } else {
            (
                "custom.preview",
                json!({"rule":rule,"sample":self.sample.text}),
            )
        }
    }
}

pub struct Condition {
    pub id: u64,
    pub field: &'static str,
    pub operator: &'static str,
    pub value: TextEdit,
}

impl Condition {
    pub fn needs_value(&self) -> bool {
        !matches!(self.operator, "isEmpty" | "isNotEmpty")
    }
    fn payload(&self) -> Option<Value> {
        let value = self.value.text.trim();
        if self.needs_value() && (value.is_empty() || value.len() > 8192) {
            return None;
        }
        if filter_operators(self.field) == &FILTER_OPERATORS[4..10]
            && value
                .parse::<f64>()
                .ok()
                .is_none_or(|n| !n.is_finite() || n < 0.0)
        {
            return None;
        }
        Some(
            json!({"field":self.field,"operator":self.operator,"value":if self.needs_value() {value} else {""}}),
        )
    }
}

#[derive(Default)]
pub struct Features {
    pub saved_open: bool,
    pub saved_expanded: bool,
    pub saved: Vec<Value>,
    pub view_name: TextEdit,
    pub view_message: Option<String>,
    pub preset: &'static str,
    pub legacy_filter: &'static str,
    pub conditions: Vec<Value>,
    pub filter_editor: bool,
    pub draft_conditions: Vec<Condition>,
    pub conditions_expanded: bool,
    pub(super) condition_sequence: u64,
    pub archive_dialog: bool,
    pub archive: Option<ArchiveAction>,
    pub restore_path: Option<PathBuf>,
    pub restore_error: Option<String>,
    pub rules_open: Option<RuleKind>,
    pub rules: Vec<Value>,
    pub rule_editor: Option<RuleEditor>,
    pub rules_message: Option<String>,
    pub rule_deleting: Option<Value>,
}

pub const PRESETS: &[(&str, &str, &[&str])] = &[
    (
        "overview",
        "Overview",
        &["status", "url", "title", "indexability", "issueCount"],
    ),
    (
        "seo",
        "SEO",
        &[
            "url",
            "title",
            "description",
            "h1",
            "canonical",
            "indexability",
        ],
    ),
    (
        "performance",
        "Performance",
        &[
            "url",
            "status",
            "responseTimeMs",
            "sizeBytes",
            "contentType",
        ],
    ),
    ("all", "All columns", &[]),
];

pub const LEGACY_FILTERS: &[(&str, &str)] = &[
    ("all", "All URLs"),
    ("html", "HTML"),
    ("issues", "Issues"),
    ("failed", "Failed links"),
];
pub const FILTER_FIELDS: &[(&str, &str)] = &[
    ("url", "Address"),
    ("status", "Status code"),
    ("title", "Title"),
    ("description", "Meta description"),
    ("indexability", "Indexability"),
    ("contentType", "Content type"),
    ("h1", "Heading"),
    ("canonical", "Canonical"),
    ("wordCount", "Word count"),
    ("inlinks", "Inlinks"),
    ("depth", "Crawl depth"),
    ("responseTimeMs", "Response time"),
    ("sizeBytes", "Size"),
    ("issueCount", "Issue count"),
];
pub const FILTER_OPERATORS: &[(&str, &str)] = &[
    ("contains", "contains"),
    ("notContains", "does not contain"),
    ("startsWith", "starts with"),
    ("endsWith", "ends with"),
    ("equals", "equals"),
    ("notEquals", "does not equal"),
    ("greaterThan", "greater than"),
    ("greaterThanOrEquals", "at least"),
    ("lessThan", "less than"),
    ("lessThanOrEquals", "at most"),
    ("isEmpty", "is empty"),
    ("isNotEmpty", "is not empty"),
];

pub fn filter_operators(field: &str) -> &'static [(&'static str, &'static str)] {
    match field {
        "status" | "wordCount" | "inlinks" | "depth" | "responseTimeMs" | "sizeBytes"
        | "issueCount" => &FILTER_OPERATORS[4..10],
        "indexability" => &FILTER_OPERATORS[4..6],
        _ => FILTER_OPERATORS,
    }
}

impl Workspace {
    pub fn archive_ready(&self) -> bool {
        self.engine_available()
            && !self.control_pending()
            && !self.export_open
            && !self.features.archive_dialog
            && self.features.archive.is_none()
            && !matches!(self.status(), "running" | "stopping")
            && self.crawl["progress"]["active"].as_u64().unwrap_or(0) == 0
    }

    pub fn choose_archive(&mut self, action: ArchiveAction, tx: &mut Tx) {
        if !self.archive_ready() {
            return;
        }
        self.menu = false;
        self.features.archive_dialog = true;
        let options = FileDialogOptions {
            title: match action {
                ArchiveAction::Backup => "Back up workspace",
                ArchiveAction::Restore => "Restore workspace",
            }
            .into(),
            file_name: (action == ArchiveAction::Backup)
                .then(|| "crawl-workspace.spider.ndjson".into()),
            ..FileDialogOptions::default()
        }
        .filter(
            "Crawl workspace backup",
            if action == ArchiveAction::Backup {
                &["ndjson"]
            } else {
                &["ndjson", "json"]
            },
        );
        let answer = move |s: &mut Self, result: rune::FileDialogResult, _: &mut Tx| {
            s.features.archive_dialog = false;
            match result {
                Ok(Some(path)) if action == ArchiveAction::Restore => {
                    s.features.restore_path = Some(path);
                    s.features.restore_error = None;
                }
                Ok(Some(path)) => s.run_archive(action, path),
                Ok(None) => {}
                Err(error) => s.notify(true, error.to_string()),
            }
        };
        match action {
            ArchiveAction::Backup => tx.save_file(options, answer),
            ArchiveAction::Restore => tx.open_file(options, answer),
        }
    }

    pub fn dismiss_restore(&mut self) {
        if self.features.archive.is_none() {
            self.features.restore_path = None;
            self.features.restore_error = None;
        }
    }

    pub fn confirm_restore(&mut self) {
        if let Some(path) = self.features.restore_path.clone() {
            self.run_archive(ArchiveAction::Restore, path);
        }
    }

    fn run_archive(&mut self, action: ArchiveAction, path: PathBuf) {
        if !self.archive_ready() {
            self.features.restore_error = Some("Wait for the current operation to finish.".into());
            return;
        }
        self.features.restore_error = None;
        let before = self.pending.len();
        self.send(
            Request::Archive(action),
            match action {
                ArchiveAction::Backup => "workspace.export",
                ArchiveAction::Restore => "workspace.import",
            },
            json!({"path":path.to_string_lossy()}),
        );
        if self.pending.len() > before {
            self.features.archive = Some(action);
        }
    }

    pub fn open_saved_views(&mut self) {
        self.features.saved_open = !self.features.saved_open;
        self.features.view_message = None;
        self.column_menu = false;
        self.filter_menu = false;
        if self.features.saved_open {
            self.send(Request::SavedList, "views.saved_list", json!({}));
        }
    }

    pub fn can_save_view(&self) -> bool {
        self.engine_available()
            && !self
                .pending
                .values()
                .any(|r| *r == Request::SavedChange || *r == Request::SavedCreate)
            && self.features.saved.len() < 20
            && (1..=60).contains(&self.features.view_name.text.trim().encode_utf16().count())
    }

    pub fn save_view(&mut self) {
        if !self.can_save_view() {
            return;
        }
        self.features.view_message = None;
        self.send(Request::SavedCreate, "views.saved_create", json!({
            "name":self.features.view_name.text.trim(),
            "view": {
                "tab":self.view,"filter":self.filter,"search":self.applied_search,"sort":self.sort,
                "descending":self.descending,"issueRule":self.issue_rule,"htmlOnly":self.only_html,
                "hiddenColumns":self.hidden_columns,"preset":self.features.preset,
                "legacyFilter":self.features.legacy_filter,"conditions":self.features.conditions,
            }
        }));
    }

    pub fn delete_view(&mut self, id: &str) {
        self.send(Request::SavedChange, "views.saved_delete", json!({"id":id}));
    }

    pub fn apply_view(&mut self, view: &Value) {
        let Some((group, tab)) = crate::view::saved_tab(field(view, "tab")) else {
            self.features.view_message = Some("This saved table is unavailable.".into());
            return;
        };
        if let Some(reason) = crate::view::requirement(tab) {
            self.features.view_message = Some(reason.into());
            return;
        }
        self.group = group;
        self.view = tab;
        self.reset_rule_view();
        self.sort = field(view, "sort").to_owned();
        if self.sort.is_empty() {
            self.sort = if self.legacy_view() {
                "rowid"
            } else {
                "Address"
            }
            .into();
        }
        self.descending = view["descending"] == true;
        self.filter = if self.custom_view() {
            view["filter"].as_str().unwrap_or("All").into()
        } else {
            crate::view::filters(tab)
                .find(|f| *f == field(view, "filter"))
                .unwrap_or("All")
                .into()
        };
        self.applied_search = field(view, "search").into();
        self.search = TextEdit::new(&self.applied_search);
        self.only_html = view["htmlOnly"] == true;
        self.issue_rule = view["issueRule"].as_str().map(str::to_owned);
        self.hidden_columns = view["hiddenColumns"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        self.features.preset = PRESETS
            .iter()
            .find(|(id, _, _)| *id == field(view, "preset"))
            .map_or("all", |(id, _, _)| *id);
        self.features.legacy_filter = LEGACY_FILTERS
            .iter()
            .find(|(id, _)| *id == field(view, "legacyFilter"))
            .map_or("all", |(id, _)| *id);
        self.features.conditions = view["conditions"].as_array().cloned().unwrap_or_default();
        self.features.saved_open = false;
        self.features.filter_editor = false;
        self.filter_menu = false;
        self.column_menu = false;
        self.reset_results();
        self.refresh_issue_groups();
    }

    pub fn set_preset(&mut self, preset: &'static str, fields: &[&str]) {
        self.features.preset = preset;
        self.hidden_columns = crate::view::columns(self.view)
            .into_iter()
            .filter(|column| !fields.is_empty() && !fields.contains(&column.key))
            .map(|column| column.key.to_owned())
            .collect();
        if self.hidden_columns.contains(&self.sort) {
            self.sort = "rowid".into();
            self.descending = false;
        }
        self.reset_results();
    }

    pub fn clear_sort(&mut self) {
        self.sort = if self.legacy_view() {
            "rowid"
        } else {
            "Address"
        }
        .into();
        self.descending = false;
        self.reset_results();
    }

    pub fn legacy_filter(&mut self, filter: &'static str) {
        self.features.legacy_filter = filter;
        self.only_html = filter == "html";
        self.reset_results();
    }

    pub fn open_filters(&mut self) {
        self.features.filter_editor = true;
        self.features.saved_open = false;
        self.features.conditions_expanded = !self.features.conditions.is_empty();
        self.features.draft_conditions.clear();
        for condition in self.features.conditions.clone() {
            let field = FILTER_FIELDS
                .iter()
                .find(|(key, _)| *key == field(&condition, "field"))
                .map_or("url", |(key, _)| *key);
            let operator = filter_operators(field)
                .iter()
                .find(|(key, _)| *key == condition["operator"])
                .map_or(filter_operators(field)[0].0, |(key, _)| *key);
            self.push_condition(field, operator, condition["value"].as_str().unwrap_or(""));
        }
    }

    fn push_condition(&mut self, field: &'static str, operator: &'static str, value: &str) {
        if self.features.draft_conditions.len() >= 8 {
            return;
        }
        self.features.condition_sequence += 1;
        let id = self.features.condition_sequence;
        self.features.draft_conditions.push(Condition {
            id,
            field,
            operator,
            value: TextEdit::new(value),
        });
    }

    pub fn add_condition(&mut self) {
        self.push_condition("url", "contains", "");
    }

    pub fn close_filters(&mut self) {
        self.features.filter_editor = false;
        self.features.draft_conditions.clear();
    }

    pub fn can_apply_filters(&self) -> bool {
        self.features
            .draft_conditions
            .iter()
            .all(|draft| draft.payload().is_some())
    }

    pub fn apply_filters(&mut self) {
        if let Some(conditions) = self
            .features
            .draft_conditions
            .iter()
            .map(Condition::payload)
            .collect::<Option<Vec<_>>>()
        {
            self.set_conditions(conditions);
        }
    }

    pub fn set_conditions(&mut self, conditions: Vec<Value>) {
        self.features.conditions = conditions;
        self.close_filters();
        self.reset_results();
    }

    pub fn quick_filter(&mut self, rules: &[(&str, &str, &str)]) {
        let conditions: Vec<_> = rules
            .iter()
            .map(
                |(field, operator, value)| json!({"field":field,"operator":operator,"value":value}),
            )
            .collect();
        self.features.legacy_filter = "all";
        self.only_html = false;
        self.set_conditions(if self.features.conditions == conditions {
            Vec::new()
        } else {
            conditions
        });
    }

    pub fn remove_condition(&mut self, index: usize) {
        if index < self.features.conditions.len() {
            self.features.conditions.remove(index);
            self.reset_results();
        }
    }

    pub fn open_rules(&mut self, kind: RuleKind) {
        self.menu = false;
        self.features.rules_open = Some(kind);
        self.features.rule_editor = None;
        self.features.rule_deleting = None;
        self.features.rules.clear();
        self.features.rules_message = None;
        self.send(
            Request::Rules(kind, RuleAction::List),
            match kind {
                RuleKind::Extraction => "custom.extractors",
                RuleKind::Search => "custom.search_rules",
            },
            json!({}),
        );
    }

    pub fn rules_busy(&self) -> bool {
        self.pending.values().any(|r| {
            matches!(
                r,
                Request::Rules(..)
                    | Request::RulePreview
                    | Request::RuleCrawls(_)
                    | Request::RulePages(_)
            )
        })
    }

    pub fn edit_rule(&mut self, rule: Option<&Value>, duplicate: bool, tx: &mut Tx) {
        let kind = self.features.rules_open.unwrap_or(RuleKind::Extraction);
        let source = rule.cloned().unwrap_or(Value::Null);
        let method = match (kind, field(&source, "method")) {
            (RuleKind::Extraction, "xpath") => "xpath",
            (_, "regex") => "regex",
            (RuleKind::Extraction, _) => "css",
            _ => "text",
        };
        let name = if duplicate {
            let base: String = field(&source, "name")
                .chars()
                .take_while({
                    let mut units = 0;
                    move |ch: &char| {
                        units += ch.len_utf16();
                        units <= 70
                    }
                })
                .collect();
            let mut name = format!("{base} copy");
            let mut suffix = 2;
            while self.features.rules.iter().any(|rule| rule["name"] == name) {
                name = format!("{base} copy {suffix}");
                suffix += 1;
            }
            name
        } else {
            field(&source, "name").to_owned()
        };
        self.features.rules_message = None;
        self.features.rule_editor = Some(RuleEditor {
            id: rule
                .filter(|_| !duplicate)
                .map(|row| field(row, "id").to_owned()),
            page_preview: RulePagePreview::default(),
            name: TextEdit::new(&name),
            expression: TextEdit::new(field(&source, "expression")),
            method,
            scope: if source["scope"] == "text" {
                "text"
            } else {
                "html"
            },
            expectation: if source["expectation"] == "does_not_contain" {
                "does_not_contain"
            } else {
                "contains"
            },
            output: match field(&source, "output") {
                "html" => "html",
                "all" => "all",
                "attribute" => "attribute",
                _ => "text",
            },
            attribute: TextEdit::new(field(&source, "attribute")),
            sample: TextEdit::new(
                include_str!("../../../packages/workspace/custom-rule-sample.html").trim_end(),
            ),
            preview_open: false,
            preview: Value::Null,
            preview_input: None,
            examples: false,
            advanced: kind == RuleKind::Search
                || method != "css"
                || matches!(field(&source, "output"), "html" | "all" | "attribute"),
        });
        tx.focus("rule-name", false);
    }

    pub fn close_rules(&mut self) {
        if !self.rules_busy() {
            if self.features.rule_deleting.take().is_some() {
                self.features.rules_message = None;
            } else {
                self.features.rules_open = None;
                self.features.rule_editor = None;
            }
        }
    }

    pub fn rule_valid(&self) -> bool {
        self.engine_available()
            && !self.rules_busy()
            && self.features.rule_editor.as_ref().is_some_and(|editor| {
                (1..=80).contains(&editor.name.text.trim().encode_utf16().count())
                    && (1..=4096).contains(&editor.expression.text.trim().encode_utf16().count())
                    && (editor.method != "css"
                        || editor.output != "attribute"
                        || (1..=256).contains(&editor.attribute.text.trim().encode_utf16().count()))
            })
    }

    pub fn save_rule(&mut self) {
        if !self.rule_valid() {
            return;
        }
        let Some(kind) = self.features.rules_open else {
            return;
        };
        let editor = self.features.rule_editor.as_ref().unwrap();
        let mut payload = editor.definition(kind);
        let (action, command) = if let Some(id) = &editor.id {
            payload["id"] = json!(id);
            payload["kind"] = json!(kind.name());
            (RuleAction::Update, "custom.rule_update")
        } else {
            (
                RuleAction::Create,
                match kind {
                    RuleKind::Extraction => "custom.extractor_create",
                    RuleKind::Search => "custom.search_rule_create",
                },
            )
        };
        self.features.rules_message = None;
        self.send(Request::Rules(kind, action), command, payload);
    }

    pub fn delete_rule(&mut self) {
        if self.rules_busy() {
            return;
        }
        if let (Some(kind), Some(rule)) = (self.features.rules_open, &self.features.rule_deleting) {
            let payload = json!({"kind":kind.name(),"id":rule["id"]});
            self.features.rules_message = None;
            self.send(
                Request::Rules(kind, RuleAction::Delete),
                "custom.rule_delete",
                payload,
            );
        }
    }

    pub fn rule_saving(&self) -> bool {
        self.pending.values().any(|r| {
            matches!(
                r,
                Request::Rules(_, RuleAction::Create | RuleAction::Update)
            )
        })
    }

    pub fn choose_preview_source(&mut self, live: bool) {
        let editor = self.features.rule_editor.as_mut().unwrap();
        editor.preview = Value::Null;
        editor.page_preview.live = live;
        if live && !editor.page_preview.crawls.loaded {
            self.load_preview_crawls(0);
        }
    }

    pub fn load_preview_crawls(&mut self, offset: u64) {
        self.features.rules_message = None;
        self.send(
            Request::RuleCrawls(offset != 0),
            "custom.preview_crawls",
            json!({"offset":offset}),
        );
    }

    pub fn choose_preview_crawl(&mut self, id: &str) {
        let editor = self.features.rule_editor.as_mut().unwrap();
        let choices = &mut editor.page_preview;
        choices.crawl = id.to_owned();
        choices.search = TextEdit::new("");
        choices.pages = PreviewChoices::default();
        self.search_preview_pages();
    }

    pub fn search_preview_pages(&mut self) {
        if self.rules_busy() {
            return;
        }
        let editor = self.features.rule_editor.as_mut().unwrap();
        let choices = &mut editor.page_preview;
        if choices.crawl.is_empty() {
            return;
        }
        choices.applied_search = choices.search.text.trim().chars().take(512).collect();
        choices.page.clear();
        choices.pages = PreviewChoices::default();
        editor.preview = Value::Null;
        self.load_preview_pages(0);
    }

    pub fn load_preview_pages(&mut self, offset: u64) {
        let choices = &self.features.rule_editor.as_ref().unwrap().page_preview;
        let payload =
            json!({"offset":offset,"crawlId":choices.crawl,"search":choices.applied_search});
        self.features.rules_message = None;
        self.send(
            Request::RulePages(offset != 0),
            "custom.preview_pages",
            payload,
        );
    }

    pub fn rule_preview_pending(&self) -> bool {
        self.pending.values().any(|r| *r == Request::RulePreview)
    }

    pub fn rule_preview_valid(&self) -> bool {
        self.engine_available()
            && !self.rules_busy()
            && self.features.rule_editor.as_ref().is_some_and(|editor| {
                !editor.expression.text.trim().is_empty()
                    && editor.expression.text.trim().encode_utf16().count() <= 4096
                    && (editor.method != "css"
                        || editor.output != "attribute"
                        || (1..=256).contains(&editor.attribute.text.trim().encode_utf16().count()))
                    && if editor.page_preview.live {
                        !editor.page_preview.crawl.is_empty()
                            && !editor.page_preview.page.is_empty()
                    } else {
                        !editor.sample.text.trim().is_empty()
                            && editor.sample.text.len() <= 64 * 1024
                    }
            })
    }

    pub fn preview_rule(&mut self) {
        if !self.rule_preview_valid() {
            return;
        }
        let Some(kind) = self.features.rules_open else {
            return;
        };
        let editor = self.features.rule_editor.as_mut().unwrap();
        editor.preview = Value::Null;
        let (command, payload) = editor.preview_command(kind);
        editor.preview_input = Some(payload.clone());
        self.features.rules_message = None;
        self.send(Request::RulePreview, command, payload);
    }

    pub(super) fn feature_error(&mut self, request: Option<Request>, message: String) -> bool {
        match request {
            Some(Request::Archive(action)) => {
                self.features.archive = None;
                if action == ArchiveAction::Restore {
                    self.features.restore_error = Some(message);
                } else {
                    self.notify(true, message);
                }
            }
            Some(Request::SavedList | Request::SavedChange | Request::SavedCreate) => {
                self.features.view_message = Some(message)
            }
            Some(
                Request::Rules(..)
                | Request::RulePreview
                | Request::RuleCrawls(_)
                | Request::RulePages(_),
            ) => self.features.rules_message = Some(message),
            _ => return false,
        }
        true
    }

    pub(super) fn feature_reply(
        &mut self,
        request: Option<Request>,
        event: &str,
        payload: Value,
        tx: &mut Tx,
    ) {
        match event {
            "workspace.exported" => {
                self.features.archive = None;
                self.notify(false, "Workspace backup saved.");
            }
            "workspace.restored" => {
                self.features.archive = None;
                self.dismiss_restore();
                self.crawl = Value::Null;
                self.viewing = Value::Null;
                self.reset_rule_view();
                self.rate = 0.0;
                self.history.clear();
                self.history_next = Value::Null;
                self.clear_issue_groups();
                self.pending.retain(|_, kind| {
                    !matches!(
                        kind,
                        Request::Latest
                            | Request::History
                            | Request::Inspect
                            | Request::Issues(_)
                            | Request::Rows(_)
                    )
                });
                self.refresh_at = None;
                self.reset_results();
                self.latest();
                if self.panel == super::Panel::History {
                    self.history_page(false);
                }
                self.notify(false, "Workspace restored.");
            }
            "views.saved" => {
                self.features.saved = payload["views"].as_array().cloned().unwrap_or_default();
                if request == Some(Request::SavedCreate) {
                    self.features.view_name = TextEdit::new("");
                    self.features.view_message = Some("View saved.".into());
                }
            }
            "custom.preview_crawls" | "custom.preview_pages" => {
                if let Some(editor) = self.features.rule_editor.as_mut() {
                    match request {
                        Some(Request::RuleCrawls(append)) => {
                            editor.page_preview.crawls.apply(payload, append);
                            if !append {
                                tx.scroll_into_view("rule-preview-crawl");
                            }
                        }
                        Some(Request::RulePages(append)) => {
                            editor.page_preview.pages.apply(payload, append);
                            if !append {
                                tx.scroll_into_view("rule-preview-page");
                            }
                        }
                        _ => {}
                    }
                }
            }
            "custom.preview" if request == Some(Request::RulePreview) => {
                if let (Some(kind), Some(editor)) =
                    (self.features.rules_open, self.features.rule_editor.as_mut())
                {
                    if editor
                        .preview_input
                        .take()
                        .is_some_and(|sent| sent == editor.preview_command(kind).1)
                    {
                        editor.preview = payload;
                        tx.scroll_into_view("rule-save");
                    }
                }
            }
            "custom.extractors" | "custom.search_rules" => {
                if let Some(Request::Rules(kind, action)) = request {
                    if self.features.rules_open == Some(kind) {
                        self.features.rules = payload[if kind == RuleKind::Extraction {
                            "extractors"
                        } else {
                            "rules"
                        }]
                        .as_array()
                        .cloned()
                        .unwrap_or_default();
                        if action != RuleAction::List {
                            self.features.rule_editor = None;
                            self.features.rule_deleting = None;
                            self.features.rules_message = Some(
                                match action {
                                    RuleAction::Update => "Rule updated.",
                                    RuleAction::Delete => "Rule deleted.",
                                    _ if kind == RuleKind::Extraction => {
                                        "Extraction definition saved."
                                    }
                                    _ => "Search rule saved.",
                                }
                                .into(),
                            );
                        }
                    }
                }
            }
            _ => {}
        }
    }
}
