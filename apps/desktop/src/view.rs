#[path = "view_features.rs"]
mod features;
#[path = "inspector_split.rs"]
mod inspector_split;
#[path = "project_view.rs"]
mod project_view;
#[path = "table_columns.rs"]
mod table_columns;
#[path = "view_toasts.rs"]
mod toasts;

use crate::icons;
use crate::workspace::{Panel, ROW_HEIGHT, Workspace, field};
use rune::{
    Align, Anim, Color, Curve, Cx, Easing, El, GrowthSpec, Icon, Key, ScrollFade, ScrollSpec,
    TextEdit, TextStyle, Transition, Tx, col, color::hex, el, row, spacer, text, text_input,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    sync::OnceLock,
};

const THEME: &str = include_str!("../assets/theme.json");
pub const TITLEBAR_HEIGHT: f32 = 48.0;
const CHROME_INSET: f32 = 8.0;
const CONTROL_GAP: f32 = 8.0;
const TOOLBAR_CONTROL_HEIGHT: f32 = 36.0;
const NAV_ROW_HEIGHT: f32 = 36.0;
const COMPACT_SEARCH_ROW_HEIGHT: f32 = 34.0;
const PANEL_INSET: f32 = 12.0;
const FORM_CONTROL_HEIGHT: f32 = 32.0;
const FIELD_GAP: f32 = 4.0;
const INPUT_INSET: f32 = 10.0;
const MENU_INSET: f32 = 4.0;
const MENU_ITEM_HEIGHT: f32 = 32.0;
const NATIVE_CATALOG: &str =
    include_str!("../../../packages/workspace/native-catalog.generated.json");
const CATALOG: &str = include_str!("../../../packages/workspace/result-catalog.json");
const BODY: TextStyle = TextStyle::new(13.0, 400.0).lh(18.0);
const SMALL: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0);
const STRONG: TextStyle = TextStyle::new(13.0, 500.0).lh(18.0);
const GROUPS: &[(&str, &[&str])] = &[
    (
        "Crawl",
        &[
            "internal",
            "issues",
            "external",
            "response-codes",
            "security",
            "url",
            "links",
            "sitemaps",
            "legacy",
        ],
    ),
    (
        "Metadata",
        &[
            "page-titles",
            "meta-description",
            "h1",
            "h2",
            "meta-keywords",
        ],
    ),
    (
        "Content",
        &[
            "content",
            "images",
            "canonicals",
            "pagination",
            "directives",
            "hreflang",
        ],
    ),
    (
        "Advanced",
        &[
            "javascript",
            "amp",
            "structured-data",
            "pagespeed",
            "mobile",
            "accessibility",
            "validation",
        ],
    ),
    (
        "Custom",
        &[
            "custom-search",
            "custom-extraction",
            "custom-javascript",
            "ai",
        ],
    ),
    (
        "Integrations",
        &[
            "analytics",
            "search-console",
            "link-metrics",
            "change-detection",
        ],
    ),
];

#[derive(Deserialize)]
struct Tab {
    id: String,
    label: String,
}

fn catalog() -> &'static [Tab] {
    static TABS: OnceLock<Vec<Tab>> = OnceLock::new();
    TABS.get_or_init(|| {
        #[derive(Deserialize)]
        struct Catalog {
            tabs: Vec<Tab>,
        }
        serde_json::from_str::<Catalog>(CATALOG)
            .expect("shared result catalog")
            .tabs
    })
}

fn title(id: &'static str) -> &'static str {
    match id {
        "legacy" => "All URLs",
        "issues" => "Issues",
        _ => catalog()
            .iter()
            .find(|tab| tab.id == id)
            .map_or(id, |tab| tab.label.as_str()),
    }
}

struct Palette(HashMap<String, Color>);

impl Palette {
    fn load(dark: bool) -> &'static Self {
        static THEMES: OnceLock<[Palette; 2]> = OnceLock::new();
        &THEMES.get_or_init(|| {
            let value: Value = serde_json::from_str(THEME).expect("shared theme");
            ["light", "dark"].map(|key| {
                Palette(
                    value["themes"][key]
                        .as_object()
                        .unwrap()
                        .iter()
                        .map(|(name, v)| (name.clone(), hex(v.as_str().unwrap()).unwrap()))
                        .collect(),
                )
            })
        })[usize::from(dark)]
    }

    fn get(&self, key: &str) -> Color {
        self.0[key]
    }
}

pub struct Column {
    pub key: &'static str,
    pub name: &'static str,
    pub width: f32,
}
pub struct TableColumn {
    pub key: String,
    pub name: String,
    pub width: f32,
    pub default_width: f32,
}

const URL: Column = Column {
    key: "url",
    name: "Address",
    width: 350.0,
};
const STATUS: Column = Column {
    key: "status",
    name: "Status Code",
    width: 94.0,
};
const TYPE: Column = Column {
    key: "contentType",
    name: "Content Type",
    width: 175.0,
};
const INDEX: Column = Column {
    key: "indexability",
    name: "Indexability",
    width: 120.0,
};
const TITLE: Column = Column {
    key: "title",
    name: "Title",
    width: 244.0,
};
const DESCRIPTION: Column = Column {
    key: "description",
    name: "Meta Description",
    width: 330.0,
};
const H1: Column = Column {
    key: "h1",
    name: "h1",
    width: 256.0,
};
const CANONICAL: Column = Column {
    key: "canonical",
    name: "Canonical Link Element",
    width: 270.0,
};
const WORDS: Column = Column {
    key: "wordCount",
    name: "Word Count",
    width: 116.0,
};
const INLINKS: Column = Column {
    key: "inlinks",
    name: "Inlinks",
    width: 86.0,
};
const DEPTH: Column = Column {
    key: "depth",
    name: "Crawl Depth",
    width: 112.0,
};
const TIME: Column = Column {
    key: "responseTimeMs",
    name: "Response Time",
    width: 120.0,
};
const SIZE: Column = Column {
    key: "sizeBytes",
    name: "Size (Bytes)",
    width: 110.0,
};
const ISSUES: Column = Column {
    key: "issueCount",
    name: "Issues",
    width: 80.0,
};

pub(crate) fn saved_tab(tab: &str) -> Option<(usize, &'static str)> {
    GROUPS.iter().enumerate().find_map(|(index, (_, tabs))| {
        tabs.iter()
            .copied()
            .find(|id| *id == tab)
            .map(|id| (index, id))
    })
}

fn native_catalog() -> &'static Value {
    static CATALOG: OnceLock<Value> = OnceLock::new();
    CATALOG.get_or_init(|| serde_json::from_str(NATIVE_CATALOG).expect("shared native catalog"))
}

pub fn requirement(view: &str) -> Option<&'static str> {
    if view == "javascript" {
        return Some(if cfg!(target_os = "macos") {
            "Enable JavaScript (WebKit) in Crawl settings, then open a crawled URL’s Page Metadata to inspect rendering results."
        } else {
            "JavaScript rendering is available on macOS. This build crawls HTML."
        });
    }
    native_catalog()["tabs"][view]["requirement"].as_str()
}

pub(crate) fn filters(view: &str) -> impl Iterator<Item = &'static str> {
    native_catalog()["tabs"][view]["filters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item["label"].as_str())
}

pub fn columns(view: &str) -> Vec<Column> {
    if let Some(columns) = native_catalog()["tabs"][view]["columns"].as_array() {
        return columns
            .iter()
            .filter_map(|item| item["label"].as_str())
            .map(|label| {
                let width = match label {
                    "Address" | "URL" => 340.0,
                    "Content" | "Content Type" => 190.0,
                    "Status Code" | "Inlinks" | "Outlinks" | "Size" | "Length" | "Occurrences" => {
                        112.0
                    }
                    _ if label.contains("Description") => 280.0,
                    _ if label.contains("Title")
                        || label.contains("Canonical")
                        || label.contains("URL") =>
                    {
                        240.0
                    }
                    _ => 145.0,
                };
                Column {
                    key: label,
                    name: label,
                    width,
                }
            })
            .collect();
    }
    match view {
        "legacy" => vec![
            URL,
            TYPE,
            STATUS,
            INDEX,
            TITLE,
            DESCRIPTION,
            H1,
            CANONICAL,
            WORDS,
            DEPTH,
            INLINKS,
            SIZE,
            TIME,
            ISSUES,
        ],
        "issues" => vec![URL, ISSUES, STATUS, TITLE, INDEX],
        _ => vec![],
    }
}

fn label(value: impl Into<String>, style: TextStyle, color: Color) -> El {
    text(value).font(style).color(color)
}

fn selectable_label(value: impl Into<String>, style: TextStyle, color: Color, p: &Palette) -> El {
    label(value, style, color)
        .selectable(true)
        .selection_color(p.get("text-selection"))
}

fn button(
    key: impl Into<String>,
    name: impl Into<String>,
    p: &Palette,
    enabled: bool,
    accent: bool,
    action: impl Fn(&mut Workspace, &mut Tx) + 'static,
) -> El {
    button_content(key, name, p, enabled, accent, None, action)
}

fn form_button(
    key: impl Into<String>,
    name: impl Into<String>,
    p: &Palette,
    enabled: bool,
    accent: bool,
    action: impl Fn(&mut Workspace, &mut Tx) + 'static,
) -> El {
    button(key, name, p, enabled, accent, action).h(FORM_CONTROL_HEIGHT)
}

fn action_button(
    key: impl Into<String>,
    name: impl Into<String>,
    icon: &'static Icon,
    p: &Palette,
    enabled: bool,
    accent: bool,
    action: impl Fn(&mut Workspace, &mut Tx) + 'static,
) -> El {
    button_content(key, name, p, enabled, accent, Some((icon, false)), action)
}

fn dropdown_button(
    key: impl Into<String>,
    name: impl Into<String>,
    p: &Palette,
    enabled: bool,
    action: impl Fn(&mut Workspace, &mut Tx) + 'static,
) -> El {
    button_content(
        key,
        name,
        p,
        enabled,
        false,
        Some((&icons::CARET_DOWN, true)),
        action,
    )
}

fn button_content(
    key: impl Into<String>,
    name: impl Into<String>,
    p: &Palette,
    enabled: bool,
    accent: bool,
    adornment: Option<(&'static Icon, bool)>,
    action: impl Fn(&mut Workspace, &mut Tx) + 'static,
) -> El {
    let name = name.into();
    let fill = p.get(if accent { "accent" } else { "panel" });
    let ink = p.get(if !enabled {
        "muted"
    } else if accent {
        "accent-ink"
    } else {
        "text"
    });
    let mut control = row()
        .key(key.into())
        .role("button")
        .label(name.clone())
        .focusable(enabled)
        .disabled(!enabled)
        .min_w(0.0)
        .h(30.0)
        .focus_ring(2.0, -2.0, p.get("focus"))
        .focus_ring_radius(0.0)
        .px(9.0)
        .gap(6.0)
        .center()
        .fill(if enabled { fill } else { p.get("panel-raised") })
        .border(
            1.0,
            if accent && enabled {
                fill
            } else {
                p.get("line")
            },
        );
    if let Some((icon, false)) = adornment {
        control = control.child(rune::icon(icon, 15.0).min_w(15.0).color(ink));
    }
    control = control.child(label(name, STRONG, ink).min_w(0.0).truncate());
    if let Some((icon, true)) = adornment {
        control = control.child(rune::icon(icon, 13.0).min_w(13.0).color(p.get("muted")));
    }
    if enabled {
        control = control
            .cursor(rune::Cursor::Pointer)
            .hover_fill(p.get(if accent { "accent-hover" } else { "hover" }))
            .hover_motion(Anim::INSTANT, Anim::INSTANT)
            .on_press_tx(action);
    }
    control
}

fn tab(
    key: impl Into<String>,
    name: &str,
    p: &Palette,
    active: bool,
    action: impl Fn(&mut Workspace) + 'static,
) -> El {
    let key = key.into();
    let mut control = row()
        .key(key.clone())
        .role("tab")
        .label(name)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .checked(active)
        .h(28.0)
        .px(9.0)
        .gap(6.0)
        .center_y()
        .focus_ring(2.0, -2.0, p.get("focus"))
        .focus_ring_radius(0.0)
        .hover_fill(p.get(if active { "selected-hover" } else { "hover" }))
        .hover_motion(Anim::INSTANT, Anim::INSTANT)
        .fill(p.get(if active { "selected" } else { "panel" }))
        .border_sides(
            [0.0, 0.0, 2.0, 0.0],
            if active {
                p.get("focus")
            } else {
                Color::TRANSPARENT
            },
        )
        .on_press_tx(move |s, tx| {
            action(s);
            tx.scroll_into_view(key.clone());
        });
    if name == "Home" {
        control = control.child(rune::icon(&icons::HOUSE, 14.0).color(p.get("muted")));
    }
    control.child(label(
        name,
        STRONG,
        p.get(if active { "text" } else { "muted" }),
    ))
}

fn subnav_control(control: El, p: &Palette) -> El {
    control
        .h_full()
        .px(10.0)
        .justify_start()
        .border_sides([0.0, 1.0, 0.0, 0.0], p.get("line"))
}

fn rule(p: &Palette) -> El {
    el().w_full().h(1.0).fill(p.get("line"))
}

fn panel_surface(panel: El, p: &Palette) -> El {
    panel
        .fill(p.get("panel"))
        .border(1.0, p.get("line"))
        .clip_rounded(0.0)
}

fn panel_header(content: El, action: El) -> El {
    row()
        .h(40.0)
        .w_full()
        .px(PANEL_INSET)
        .gap(CONTROL_GAP)
        .center_y()
        .child(content.grow(1.0).min_w(0.0))
        .child(action)
}

fn form_field(name: &str, control: El, p: &Palette) -> El {
    col()
        .w_full()
        .min_w(0.0)
        .gap(FIELD_GAP)
        .child(label(name, SMALL, p.get("text")).w_full().wrap())
        .child(control.w_full())
}

fn form_select(control: El) -> El {
    control.h(FORM_CONTROL_HEIGHT).px(10.0).justify_between()
}

fn form_row() -> El {
    row().w_full().min_w(0.0).gap(CONTROL_GAP).center_y()
}

fn popover_surface(surface: El, p: &Palette) -> El {
    surface
        .fill(p.get("panel-raised"))
        .border(1.0, p.get("line-strong"))
        .clip_rounded(0.0)
}

fn footer_row(p: &Palette) -> El {
    row()
        .h(32.0)
        .w_full()
        .gap(CONTROL_GAP)
        .px(CHROME_INSET)
        .center_y()
        .border_sides([1.0, 0.0, 0.0, 0.0], p.get("line"))
}

fn input_frame(field: El, p: &Palette) -> El {
    field
        .min_w(0.0)
        .px(INPUT_INSET)
        .focus_ring(2.0, -2.0, p.get("focus"))
        .focus_ring_radius(0.0)
        .fill(p.get("panel"))
        .border(1.0, p.get("line-strong"))
        .color(p.get("text"))
}

fn single_line_input(edit: &TextEdit, p: &Palette) -> El {
    input_frame(text_input(edit, BODY), p)
        .single_line()
        .h(FORM_CONTROL_HEIGHT)
        .align_y(Align::Center)
}

fn input(
    key: &'static str,
    name: &'static str,
    placeholder: &'static str,
    p: &Palette,
    edit: &TextEdit,
    bind: fn(&mut Workspace) -> &mut TextEdit,
    submit: fn(&mut Workspace),
) -> El {
    single_line_input(edit, p)
        .key(key)
        .label(name)
        .placeholder(placeholder, p.get("placeholder"))
        .on_edit(bind)
        .on_submit(move |workspace, _| submit(workspace))
}

fn search_pair(field: El, action: El, p: &Palette) -> El {
    row()
        .min_w(0.0)
        .center_y()
        .child(
            field
                .h(FORM_CONTROL_HEIGHT)
                .grow(1.0)
                .border(0.0, Color::TRANSPARENT),
        )
        .child(
            action
                .h(FORM_CONTROL_HEIGHT)
                .fill(p.get("panel"))
                .border_sides([0.0, 1.0, 0.0, 0.0], p.get("line")),
        )
}

fn request_setting(
    (key, name, placeholder): (&'static str, &'static str, &'static str),
    edit: &TextEdit,
    bind: fn(&mut Workspace) -> &mut TextEdit,
    p: &Palette,
) -> El {
    let control = if key == "request-headers" {
        input_frame(text_input(edit, BODY), p).h(80.0).py(6.0)
    } else {
        single_line_input(edit, p)
    };
    let mut field = control
        .key(key)
        .label(name)
        .on_edit(move |workspace: &mut Workspace| {
            if key != "crawler-user-agent" {
                workspace.prepare_request_credentials();
            }
            bind(workspace)
        })
        .w_full()
        .placeholder(placeholder, p.get("placeholder"));
    if key == "http-auth-password" {
        field = field.secure();
    }
    form_field(name, field, p)
}

pub fn render(state: &Workspace, cx: &mut Cx<Workspace>) -> El {
    let p = Palette::load(state.theme.unwrap_or(cx.system_dark()));
    let window = if state.window_size[0] > 0.0 {
        state.window_size
    } else {
        [1240.0, 800.0]
    };
    let settings_width = if state.panel == Panel::Settings {
        (window[0] * 0.42).clamp(360.0, 440.0)
    } else {
        0.0
    };
    let mut shell = col()
        .key("spidey")
        .instant_changes()
        .w_full()
        .h_full()
        .fill(p.get("background"))
        .on_layout(|s: &mut Workspace, [_, _, w, h]| s.window_size = [w, h])
        .child(project_view::navigation(
            state,
            p,
            cx.titlebar_inset(),
            window[0],
        ));
    if let Some(id) = state
        .projects
        .active()
        .or_else(|| state.projects.opening_empty_workspace())
    {
        shell =
            shell.child(render_workspace(state, p, window).key(format!("project-workspace-{id}")));
        shell = features::overlays(shell, state, cx, p);
        if settings_width > 0.0 {
            shell = shell
                .child(settings_backdrop(p))
                .child(settings_drawer(state, p, settings_width));
        }
    } else {
        shell = shell.child(project_view::home(state, p));
        if let Some(dialog) = features::home_cleanup_dialog(state, window, p) {
            shell = shell.child(dialog);
        }
    }
    if let Some(toasts) = toasts::stack(state, p, settings_width + CHROME_INSET) {
        shell = shell.child(toasts);
    }
    shell
}

fn render_workspace(
    state: &Workspace,
    p: &'static Palette,
    [window_width, window_height]: [f32; 2],
) -> El {
    let narrow = window_width < 970.0;
    let sidebar_width = if narrow { 218.0 } else { 274.0 };
    let docked_sidebar = matches!(state.panel, Panel::History | Panel::Mcp);
    let running = state.status() == "running";
    let paused = state.status() == "paused";
    let mut crawl_toolbar = row()
        .key("crawl-toolbar")
        .h(TOOLBAR_CONTROL_HEIGHT + CHROME_INSET * 2.0)
        .center_y()
        .gap(CONTROL_GAP)
        .child(
            input(
                "website",
                "Website URL",
                "example.com or localhost:3000",
                p,
                &state.url,
                |state| &mut state.url,
                Workspace::start_or_pause,
            )
            .h(TOOLBAR_CONTROL_HEIGHT)
            .grow(1.0),
        );
    if !paused {
        crawl_toolbar = crawl_toolbar.child(
            action_button(
                "start",
                if running { "Pause" } else { "Start crawl" },
                if running { &icons::PAUSE } else { &icons::PLAY },
                p,
                if running {
                    !state.control_pending()
                } else {
                    state.can_start()
                },
                true,
                |state, _| state.start_or_pause(),
            )
            .h(TOOLBAR_CONTROL_HEIGHT)
            .px(12.0),
        );
    } else {
        crawl_toolbar = crawl_toolbar.child(
            action_button(
                "resume",
                "Resume",
                &icons::PLAY,
                p,
                !state.control_pending(),
                true,
                |s, _| s.control("crawl.resume"),
            )
            .h(TOOLBAR_CONTROL_HEIGHT),
        );
    }
    if running || paused {
        crawl_toolbar = crawl_toolbar.child(
            action_button(
                "stop",
                "Stop",
                &icons::STOP,
                p,
                !state.control_pending(),
                false,
                |s, _| s.control("crawl.stop"),
            )
            .h(TOOLBAR_CONTROL_HEIGHT),
        );
    }
    crawl_toolbar = crawl_toolbar
        .child(
            action_button(
                "export",
                "Export CSV",
                &icons::FILE_CSV,
                p,
                state.results.len() > 0 && !state.export_open,
                false,
                Workspace::export,
            )
            .h(TOOLBAR_CONTROL_HEIGHT),
        )
        .child(
            project_view::chrome_button(
                "workspace-tools",
                &icons::DOTS_THREE,
                "Workspace tools",
                p,
                true,
                |s, tx| {
                    s.menu = !s.menu;
                    if s.menu {
                        tx.focus_when_shown("settings", true);
                    }
                },
            )
            .size(TOOLBAR_CONTROL_HEIGHT, TOOLBAR_CONTROL_HEIGHT)
            .border(1.0, p.get("line")),
        );
    let shell = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(CHROME_INSET)
        .fill(p.get("background"))
        .child(crawl_toolbar);
    let result_width = window_width
        - CHROME_INSET * 2.0
        - if docked_sidebar {
            sidebar_width + CONTROL_GAP
        } else {
            0.0
        };
    let mut crawl_area = col()
        .key("crawl-area")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .child(panel_surface(results(state, p, result_width - 2.0), p).border_layout());
    if !state.selected.is_null() {
        crawl_area = crawl_area
            .child(inspector_split::handle(state, p, window_height))
            .child(inspector(
                state,
                p,
                inspector_split::height(state, window_height),
            ));
    }
    let mut workspace = row()
        .key("workspace")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(CONTROL_GAP)
        .child(crawl_area);
    if docked_sidebar {
        workspace = workspace.child(panel_surface(sidebar(state, p, sidebar_width), p));
    }
    shell
        .child(workspace)
        .child(el().h(CHROME_INSET))
        .child(status(state, p))
}

fn results(state: &Workspace, p: &'static Palette, width: f32) -> El {
    let (group_name, tabs) = GROUPS[state.group];
    let navigation = row()
        .key("analysis-navigation")
        .h(NAV_ROW_HEIGHT)
        .center_y()
        .child(
            features::ResultsMenu::Analysis
                .trigger(state, group_name, p, true)
                .h_full(),
        )
        .child(
            row()
                .key("analysis-tabs")
                .role("tablist")
                .label("Crawl analysis tabs")
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .scroll_x()
                .scroll_fade(ScrollFade::strength(20.0).linear())
                .child(row().h(NAV_ROW_HEIGHT).children(tabs.iter().map(|&id| {
                    let group = state.group;
                    tab(
                        format!("tab-{id}"),
                        title(id),
                        p,
                        state.view == id,
                        move |s| s.choose_view(group, id),
                    )
                    .h(NAV_ROW_HEIGHT)
                    .border(0.0, Color::TRANSPARENT)
                }))),
        );
    let mut panel = col()
        .key("analysis-panel")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .child(navigation)
        .child(rule(p));
    if !state.has_view() {
        return panel.child(empty(
            p,
            "Data collection required",
            requirement(state.view).unwrap_or("This analysis is not available on desktop yet."),
        ));
    }
    let filter_title = if state.filter == "All" {
        "All URLs"
    } else {
        state.filter.as_str()
    };
    let filter_button = if state.view == "issues" {
        features::ResultsMenu::Filter.trigger(
            state,
            state.issue_filter_title(),
            p,
            !state.issue_groups.is_empty() || state.issue_rule.is_some(),
        )
    } else if state.legacy_view() {
        features::legacy_filters(state, p)
    } else {
        features::ResultsMenu::Filter.trigger(
            state,
            filter_title,
            p,
            !state.custom_view() || !state.rule_filters.is_empty(),
        )
    };
    let compact = width < 660.0;
    let search = input(
        "result-search",
        "Search results",
        "Search URLs, titles, descriptions",
        p,
        &state.search,
        |s| &mut s.search,
        Workspace::search,
    )
    .min_w(125.0);
    let search_action =
        project_view::chrome_button("search", &icons::MAGNIFY, "Search", p, true, |s, _| {
            s.search()
        })
        .w(FORM_CONTROL_HEIGHT);
    let search_controls = search_pair(search, search_action, p)
        .key("result-search-controls")
        .h(if compact {
            COMPACT_SEARCH_ROW_HEIGHT
        } else {
            NAV_ROW_HEIGHT
        })
        .px(CHROME_INSET);
    let mut controls = row()
        .key("result-navigation")
        .h(NAV_ROW_HEIGHT)
        .center_y()
        .child(filter_button.max_w(150.0).h_full());
    if !compact {
        controls = controls.child(search_controls.grow(1.0));
    } else {
        panel = panel.child(search_controls).child(rule(p));
    }
    controls = controls.child(subnav_control(
        button("view-trigger", "View", p, state.engine_available(), false, |s, _| {
            s.open_saved_views()
        }),
        p,
    ));
    if state.legacy_view() {
        controls = controls.child(subnav_control(
            action_button(
                "filters-trigger",
                "Filters",
                &icons::FUNNEL_SIMPLE,
                p,
                true,
                false,
                |s, _| s.open_filters(),
            ),
            p,
        ));
    }
    controls = controls.children(compact.then(spacer)).child(
        features::ResultsMenu::Columns
            .trigger(state, "Columns", p, !state.current().is_null())
            .h_full()
            .border_sides([0.0, 0.0, 0.0, 1.0], p.get("line")),
    );
    panel = panel.child(controls).child(rule(p));
    if state.legacy_view() && !state.features.conditions.is_empty() {
        panel = panel.child(features::filter_rules(state, p)).child(rule(p));
    }
    panel.child(grid(state, p, width))
}

fn empty(p: &Palette, heading: &str, body: &str) -> El {
    col()
        .key("empty")
        .grow(1.0)
        .min_h(100.0)
        .px(24.0)
        .py(32.0)
        .child(
            col()
                .w_full()
                .max_w(620.0)
                .h(100.0)
                .padding(18.0)
                .gap(9.0)
                .border(1.0, p.get("line"))
                .child(label(heading, TextStyle::new(16.0, 500.0), p.get("text")))
                .child(label(body, SMALL, p.get("muted")).w_full().wrap()),
        )
}

fn grid(state: &Workspace, p: &'static Palette, viewport_width: f32) -> El {
    let columns = state.visible_columns();
    let column_width: f32 = columns.iter().map(|column| column.width).sum();
    let width = column_width.max(viewport_width);
    let header = row()
        .key("table-header")
        .role("row")
        .row_index(1)
        .h(36.0)
        .w(width)
        .fill(p.get("panel-raised"))
        .children(
            columns
                .iter()
                .map(|column| table_columns::header(state, column, p)),
        );
    let mut column_hash = DefaultHasher::new();
    width.to_bits().hash(&mut column_hash);
    for column in &columns {
        column.key.hash(&mut column_hash);
        column.width.to_bits().hash(&mut column_hash);
    }
    let column_version = column_hash.finish();
    let dark = std::ptr::eq(p, Palette::load(true));
    let count = state.results.len();
    let contents = if count == 0 {
        if state.loading_results() {
            col().w_full().grow(1.0).min_h(0.0)
        } else if state.current().is_null() {
            empty(
                p,
                "Ready for your next crawl",
                "Enter a website URL and start a crawl to populate the results.",
            )
        } else if let Some(reason) = &state.rule_requirement {
            empty(p, "Data collection required", reason)
        } else {
            empty(
                p,
                "No matching results",
                "Crawled URLs that match this view will appear here.",
            )
        }
    } else {
        let scroll_y = state.results.scroll_y.clone();
        col()
            .key("table-rows")
            .w(width)
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .on_scroll_offset(move |position| scroll_y.set(position.offset[1].max(0.0)))
            .child(
                col()
                    .key("result-rows")
                    .w(width)
                    .growth(GrowthSpec::default())
                    .whole_rows()
                    .virtual_rows(
                        count,
                        ROW_HEIGHT,
                        |_: &Workspace, index| row_key(index).into(),
                        move |s: &Workspace, index| {
                            let data = s.results.get(index);
                            let selected =
                                data.is_some_and(|(result, _)| same_result(result, &s.selected));
                            let context = (s.projects.active(), s.query_epoch);
                            let version = (
                                context,
                                data.map(|(_, revision)| revision),
                                column_version,
                                dark,
                                selected,
                            );
                            rune::memo(row_key(index), version, || {
                                result_row(
                                    data.map(|(row, _)| row),
                                    index,
                                    context,
                                    selected,
                                    p,
                                    &columns,
                                    width,
                                )
                            })
                        },
                    )
                    // Keys are absolute row positions. Filling the cache does not reorder the virtual list.
                    .virtual_rows_version(0)
                    .virtual_rows_append_only()
                    .on_visible_rows(Workspace::visible_results)
                    .virtual_overscan(0.5, 0.2),
            )
    };
    if count == 0 {
        let grid = col().key("grid").grow(1.0).min_h(0.0);
        if state.current().is_null() {
            grid.child(contents)
        } else {
            grid.child(
                row()
                    .key("empty-header-scroll")
                    .w_full()
                    .scroll_x()
                    .selection_group(true)
                    .child(header),
            )
            .child(contents)
        }
    } else {
        col()
            .key("grid")
            .role("grid")
            .label("Crawl results")
            .row_count(count + 1)
            .grow(1.0)
            .min_h(0.0)
            .min_w(0.0)
            .w_full()
            .scroll_x()
            .child(
                col()
                    .key("grid-contents")
                    .w(width)
                    .h_full()
                    .min_h(0.0)
                    .selection_group(true)
                    .child(header)
                    .child(contents),
            )
    }
}

fn row_key(index: usize) -> String {
    format!("crawl-row-{index}")
}

fn same_result(result: &Value, other: &Value) -> bool {
    result["hop"] == other["hop"]
        && if result["id"].is_null() {
            other["id"].is_null() && result["url"] == other["url"]
        } else {
            result["id"] == other["id"]
        }
}

fn result_row(
    result: Option<&Value>,
    index: usize,
    context: (Option<u64>, u64),
    selected: bool,
    p: &Palette,
    columns: &[TableColumn],
    width: f32,
) -> El {
    let mut row_element = col()
        .role("row")
        .row_index(index + 2)
        .label(result.map_or("Loading result", |r| field(r, "url")))
        .focusable(true)
        .fill(p.get(if selected { "row-selected" } else { "panel" }))
        .on_key(move |s: &mut Workspace, event, tx| {
            let next = match event.key {
                Key::Up => index.checked_sub(1),
                Key::Down => index.checked_add(1),
                _ => return false,
            };
            if context != (s.projects.active(), s.query_epoch) {
                return false;
            }
            if let Some(next) = next.filter(|&i| i < s.results.len()) {
                let key = row_key(next);
                tx.scroll_into_view(&key);
                tx.focus_when_shown(key, true);
            }
            true
        });
    let Some(result) = result else {
        return row_element.w(width).h(ROW_HEIGHT);
    };
    let identity =
        serde_json::json!({"id": result["id"], "url": result["url"], "hop": result["hop"]});
    row_element = row_element
        .cursor(rune::Cursor::Pointer)
        .hover_fill(p.get(if selected {
            "row-selected-hover"
        } else {
            "row-hover"
        }))
        .hover_motion(Anim::INSTANT, Anim::INSTANT)
        .on_press(move |s: &mut Workspace| {
            if context == (s.projects.active(), s.query_epoch)
                && let Some((result, _)) = s.results.get(index)
                && same_result(result, &identity)
            {
                s.inspect(result.clone());
            }
        });
    row_element
        .child(
            row()
                .h(ROW_HEIGHT - 1.0)
                .w(width)
                .children(columns.iter().map(|column| {
                    let v = &result[&column.key];
                    let value = match v {
                        Value::String(value)
                            if matches!(column.key.as_str(), "indexability" | "Indexability") =>
                        {
                            value.replace('_', " ")
                        }
                        Value::String(value) => value.clone(),
                        Value::Number(value) => value.to_string(),
                        _ => "—".into(),
                    };
                    let color = p.get(match (column.key.as_str(), v.as_u64()) {
                        ("url" | "Address", _) => "url-text",
                        ("status" | "Status Code", Some(400..=599)) => "error",
                        ("status" | "Status Code", Some(300..=399)) => "warning-text",
                        _ => "text",
                    });
                    selectable_label(value, SMALL, color, p)
                        .w(column.width)
                        .h_full()
                        .px(10.0)
                        .align_y(Align::Center)
                        .truncate()
                })),
        )
        .child(el().w(width).h(1.0).fill(p.get("row-line")))
}

fn settings_backdrop(p: &Palette) -> El {
    el()
        .key("crawl-settings-backdrop")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(p.get("scrim"))
        .animated_changes()
        .transition(Transition::opacity())
        .transition_motion(
            Curve::tween(0.18, Easing::EASE_OUT),
            Curve::tween(0.16, Easing::EASE_IN),
        )
}

fn settings_drawer(state: &Workspace, p: &Palette, width: f32) -> El {
    sidebar(state, p, width)
        .key("crawl-settings-drawer")
        .role("dialog")
        .label("Crawl settings")
        .modal_tx(true, Workspace::close_crawl_settings)
        .pin(None, Some(0.0), Some(0.0), Some(0.0))
        .fill(p.get("panel"))
        .border_sides([0.0, 0.0, 0.0, 1.0], p.get("line-strong"))
        .animated_changes()
        .transition(Transition::offset(width, 0.0))
        .transition_motion(
            Curve::tween(0.24, Easing::EASE_OUT),
            Curve::tween(0.18, Easing::EASE_IN),
        )
}

fn sidebar(state: &Workspace, p: &Palette, width: f32) -> El {
    let settings = state.panel == Panel::Settings;
    let inset = if settings { 20.0 } else { PANEL_INSET };
    let heading = match state.panel {
        Panel::History => "Crawl history",
        Panel::Settings => "Crawl settings",
        Panel::Mcp => "MCP connection",
        Panel::None => "",
    };
    let content = match state.panel {
        Panel::History => {
            let mut content = col().gap(7.0);
            if let Some(crawl) = &state.delete_crawl {
                content = content.child(col().gap(7.0).padding(8.0).fill(p.get("panel-raised"))
                    .child(label("Delete this crawl and its results?", STRONG, p.get("text")).w_full().wrap())
                    .child(selectable_label(field(crawl, "seedUrl"), SMALL, p.get("muted"), p).w_full().wrap())
                    .child(row().gap(6.0)
                        .child(button("cancel-delete-crawl", "Cancel", p, true, false, |s, _| s.delete_crawl = None))
                        .child(button("confirm-delete-crawl", "Delete crawl", p, true, false, |s, _| s.confirm_delete_crawl()))));
            }
            if state.history.is_empty() {
                content = content.child(label("No saved crawls.", SMALL, p.get("muted")));
            }
            for crawl in &state.history {
                let saved = crawl.clone();
                let remove = crawl.clone();
                content = content.child(col().gap(3.0)
                    .child(row().gap(5.0)
                        .child(button(format!("crawl-{}", field(crawl, "crawlId")), short(field(crawl, "seedUrl"), 34), p,
                            true, crawl["crawlId"] == state.current()["crawlId"], move |s, _| s.select_crawl(saved.clone())).grow(1.0))
                        .child(project_view::chrome_button(format!("remove-crawl-{}", field(crawl, "crawlId")), &icons::TRASH,
                            "Delete saved crawl", p, !matches!(field(crawl, "state"), "running" | "stopping"),
                            move |s, _| s.delete_crawl = Some(remove.clone()))))
                    .child(label(format!("{}  ·  {} URLs", field(crawl, "state"), number(&crawl["progress"]["completed"])), SMALL, p.get("muted"))));
            }
            content.child(button("older-crawls", "Older crawls", p, state.has_older_crawls(), false, |s, _| s.history_page(true)))
                .child(button("recent-crawls", "Most recent", p, true, false, |s, _| s.history_page(false)))
        }
        Panel::Settings => {
            const ROBOTS: &[(&str, &str)] = &[
                ("respect", "Respect robots.txt"),
                ("ignore", "Ignore robots.txt"),
                ("report", "Ignore and report"),
            ];
            let mut content = col().w_full().gap(CONTROL_GAP);
            if cfg!(target_os = "macos") {
                const RENDERING: &[(&str, &str)] = &[("html", "HTML only"), ("webkit", "JavaScript (WebKit)")];
                content = content
                    .child(form_field("Rendering", features::picker(
                        "rendering-mode", "Crawl rendering", RENDERING,
                        if state.javascript_rendering { "webkit" } else { "html" }, p, true,
                        |s, choice| s.javascript_rendering = choice == "webkit",
                    ), p))
                    .child(label("JavaScript rendering follows links added by scripts. Use HTML only for crawls with custom headers or HTTP Basic authentication.", SMALL, p.get("muted")).w_full().wrap());
            } else {
                content = content.child(label("Rendering uses the original HTML. JavaScript rendering is available on macOS.", SMALL, p.get("muted")).w_full().wrap());
            }
            content
                .child(form_field("Robots.txt", features::picker(
                    "robots-mode", "Robots.txt policy", ROBOTS, state.robots, p, true,
                    |s, choice| s.robots = choice,
                ), p))
                .child(rule(p))
                .child(request_setting(("crawler-user-agent", "Crawler user agent", "Spider/0.1 (technical SEO crawler)"), &state.user_agent, |s| &mut s.user_agent, p))
                .child(request_setting(("request-headers", "Extra request headers", "Name: value"), &state.request_headers, |s| &mut s.request_headers, p))
                .child(label("One header per line. Headers and authentication are sent only to the starting URL’s origin.", SMALL, p.get("muted")).w_full().wrap())
                .child(rule(p))
                .child(label("HTTP Basic authentication", STRONG, p.get("text")))
                .child(request_setting(("http-auth-user", "Username", "Optional"), &state.auth_user, |s| &mut s.auth_user, p))
                .child(request_setting(("http-auth-password", "Password", "Optional"), &state.auth_password, |s| &mut s.auth_password, p))
                .child(label("Extra headers and authentication stay in this session and apply to the website’s origin when you enter them.", SMALL, p.get("muted")).w_full().wrap())
        }
        Panel::Mcp => {
            let connecting = state.mcp_connecting();
            col().gap(9.0)
                .child(label("Connect an MCP client", STRONG, p.get("text")))
                .child(label("Paste the URL into a local MCP client that supports Streamable HTTP. Keep this project open while connected.", SMALL, p.get("muted")).w_full().wrap())
                .child(action_button("copy-mcp", if connecting { "Starting connection…" } else { "Copy MCP URL" }, &icons::COPY, p, state.engine_available() && !connecting, true, |s, tx| {
                    s.copy_mcp_url(tx);
                }))
                .child(label("Workspace access  ·  read only", SMALL, p.get("text")))
        }
        Panel::None => el(),
    };
    let mut sidebar = col()
        .key("sidebar")
        .w(width)
        .h_full()
        .min_h(0.0)
        .child(panel_header(
            label(
                heading,
                if settings { TextStyle::new(16.0, 560.0).lh(22.0) } else { STRONG },
                p.get("text"),
            ),
            project_view::chrome_button(
                "close-sidebar",
                &icons::X,
                if settings { "Close crawl settings" } else { "Close sidebar" },
                p,
                true,
                |s, tx| {
                    if s.panel == Panel::Settings {
                        s.close_crawl_settings(tx);
                    } else {
                        s.panel = Panel::None;
                    }
                },
            ),
        )
        .h(if settings { 56.0 } else { 40.0 })
        .px(inset))
        .child(rule(p))
        .child(
            col()
                .key("sidebar-scroll")
                .grow(1.0)
                .w_full()
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(col().w_full().padding(inset).child(content)),
        );
    if settings {
        sidebar = sidebar.child(rule(p)).child(
            form_row().padding(inset).fill(p.get("panel-raised")).child(
                form_button(
                    "save-crawl-settings",
                    "Save settings",
                    p,
                    state.can_save_crawl_settings(),
                    true,
                    |s, _| s.save_crawl_settings(),
                )
                .w_full(),
            ),
        );
    }
    sidebar
}

fn short(value: &str, max: usize) -> String {
    let mut characters = value.chars();
    let mut result = characters.by_ref().take(max).collect::<String>();
    if characters.next().is_some() {
        result.push('…');
    }
    result
}

fn number(value: &Value) -> String {
    value.as_u64().unwrap_or(0).to_string()
}

fn facts(p: &Palette, lines: impl IntoIterator<Item = (&'static str, String)>) -> El {
    col()
        .w_full()
        .border(1.0, p.get("line"))
        .children(lines.into_iter().map(|(name, value)| {
            col()
                .child(
                    row()
                        .min_h(29.0)
                        .w_full()
                        .center_y()
                        .child(
                            row()
                                .w(135.0)
                                .h_full()
                                .px(10.0)
                                .center_y()
                                .fill(p.get("panel-raised"))
                                .child(selectable_label(name, SMALL, p.get("muted"), p)),
                        )
                        .child(
                            row().grow(1.0).min_w(0.0).px(10.0).py(6.0).child(
                                selectable_label(value, SMALL, p.get("text"), p)
                                    .w_full()
                                    .wrap_anywhere(),
                            ),
                        ),
                )
                .child(rule(p))
        }))
}

fn first_field<'a>(value: &'a Value, keys: &[&str]) -> &'a str {
    keys.iter()
        .find_map(|key| value[*key].as_str())
        .unwrap_or("")
}

fn inspector(state: &Workspace, p: &Palette, height: f32) -> El {
    let tabs = [
        "url-details",
        "page-metadata",
        "inlinks",
        "outlinks",
        "image-details",
        "duplicate-details",
        "resources",
        "serp-snippet",
        "http-headers",
        "cookies",
        "issues",
    ];
    let header = panel_header(
        row()
            .key("evidence-tabs")
            .role("tablist")
            .label("URL details")
            .scroll_x()
            .scroll_fade(ScrollFade::strength(20.0).linear())
            .child(row().children(tabs.into_iter().map(|id| {
                tab(
                    format!("detail-{id}"),
                    if id == "page-metadata" {
                        "Page metadata"
                    } else {
                        title(id)
                    },
                    p,
                    state.detail == id,
                    move |s| s.detail = id,
                )
            }))),
        project_view::chrome_button(
            "close-inspector",
            &icons::X,
            "Close details",
            p,
            true,
            |s, _| s.selected = Value::Null,
        ),
    );
    let evidence = &state.evidence;
    let content = if let Some(error) = evidence["inspectionError"].as_str() {
        selectable_label(error, BODY, p.get("error"), p)
            .w_full()
            .wrap()
    } else if state.detail != "url-details"
        && evidence.is_null()
        && state.selected["id"].is_string()
    {
        selectable_label("Loading URL evidence…", BODY, p.get("muted"), p)
    } else {
        match state.detail {
            "url-details" => {
                let selected = &state.selected;
                let evidence = &state.evidence;
                let mut details = col().gap(12.0);
                if let Some(error) = evidence["error"].as_object() {
                    details = details.child(
                        col()
                            .key("request-failure")
                            .gap(4.0)
                            .child(selectable_label("Request failure", BODY, p.get("text"), p))
                            .children(["code", "message"].into_iter().filter_map(|key| {
                                error
                                    .get(key)
                                    .and_then(Value::as_str)
                                    .filter(|text| !text.is_empty())
                                    .map(|text| {
                                        selectable_label(text, SMALL, p.get("muted"), p)
                                            .w_full()
                                            .wrap_anywhere()
                                    })
                            })),
                    );
                }
                if let Some(hops) = evidence["redirects"]
                    .as_array()
                    .filter(|hops| !hops.is_empty())
                {
                    details = details.child(
                        col()
                            .key("redirect-chain")
                            .gap(6.0)
                            .child(selectable_label("Redirect chain", BODY, p.get("text"), p))
                            .children(hops.iter().map(|hop| {
                                col()
                                    .key(format!("redirect-hop-{}", hop["hop"]))
                                    .gap(2.0)
                                    .child(selectable_label(
                                        hop["status"].to_string(),
                                        SMALL,
                                        p.get("text"),
                                        p,
                                    ))
                                    .child(
                                        selectable_label(
                                            field(hop, "fromUrl"),
                                            SMALL,
                                            p.get("muted"),
                                            p,
                                        )
                                        .w_full()
                                        .wrap_anywhere(),
                                    )
                                    .child(
                                        selectable_label(
                                            field(hop, "toUrl"),
                                            SMALL,
                                            p.get("muted"),
                                            p,
                                        )
                                        .w_full()
                                        .wrap_anywhere(),
                                    )
                            })),
                    );
                }
                details.child(facts(
                    p,
                    [
                        ("Address", field(selected, "url").into()),
                        (
                            "Status",
                            selected["status"]
                                .as_u64()
                                .or_else(|| selected["Status Code"].as_u64())
                                .map_or("—".into(), |value| value.to_string()),
                        ),
                        (
                            "Content type",
                            evidence["contentType"]
                                .as_str()
                                .unwrap_or_else(|| {
                                    first_field(
                                        selected,
                                        &["contentType", "Content Type", "Content"],
                                    )
                                })
                                .into(),
                        ),
                        (
                            "Indexability",
                            first_field(selected, &["indexability", "Indexability"])
                                .replace('_', " "),
                        ),
                        ("Title", first_field(&state.evidence, &["title"]).into()),
                        (
                            "Description",
                            first_field(&state.evidence, &["description"]).into(),
                        ),
                        (
                            "Canonical URL",
                            field(
                                &state.evidence["canonicals"].get(0).unwrap_or(&Value::Null),
                                "target",
                            )
                            .into(),
                        ),
                        ("Final URL", field(&state.evidence, "finalUrl").into()),
                    ],
                ))
            }
            "serp-snippet" => col()
                .gap(6.0)
                .child(
                    selectable_label(field(&state.selected, "url"), SMALL, p.get("muted"), p)
                        .w_full()
                        .wrap_anywhere(),
                )
                .child(
                    selectable_label(
                        field(&state.evidence, "title"),
                        TextStyle::new(20.0, 560.0),
                        p.get("accent"),
                        p,
                    )
                    .w_full()
                    .wrap(),
                )
                .child(
                    selectable_label(
                        field(&state.evidence, "description"),
                        BODY,
                        p.get("text"),
                        p,
                    )
                    .w_full()
                    .wrap(),
                ),
            "page-metadata" => evidence_rows(
                p,
                &evidence["metadata"],
                &[("Field", "label"), ("Value", "value")],
                "No page metadata was stored for this response.",
            ),
            "inlinks" => evidence_rows(
                p,
                &evidence["inlinks"],
                &[("Source URL", "sourceUrl"), ("Link target", "rawTarget")],
                "No inlinks were recorded.",
            ),
            "outlinks" => evidence_rows(
                p,
                &evidence["outlinks"],
                &[
                    ("Link target", "rawTarget"),
                    ("Resolved URL", "normalizedTarget"),
                ],
                "No outlinks were recorded.",
            ),
            "resources" => evidence_rows(
                p,
                &evidence["resources"],
                &[("Type", "kind"), ("Resource URL", "normalizedTarget")],
                "No resources were recorded.",
            ),
            "image-details" => evidence_rows(
                p,
                &evidence["images"],
                &[
                    ("Image URL", "address"),
                    ("HTTP status", "status"),
                    ("Content type", "contentType"),
                    ("Size in bytes", "sizeBytes"),
                ],
                "No image references were recorded.",
            ),
            "duplicate-details" => evidence_rows(
                p,
                &evidence["duplicates"],
                &[
                    ("Matching URL", "address"),
                    ("Title", "title"),
                    ("HTTP status", "status"),
                ],
                "No identical responses were found in this crawl.",
            ),
            "http-headers" => evidence_rows(
                p,
                &evidence["headers"],
                &[("Header", "name"), ("Value", "value")],
                "No response headers were recorded.",
            ),
            "cookies" => evidence_rows(
                p,
                &response_cookies(&evidence["headers"]),
                &[
                    ("Cookie", "name"),
                    ("Domain", "domain"),
                    ("Path", "path"),
                    ("Expires", "expires"),
                    ("Max-Age", "max-age"),
                    ("SameSite", "samesite"),
                    ("Secure", "secure"),
                    ("HttpOnly", "httponly"),
                ],
                "No Set-Cookie headers were recorded.",
            ),
            "issues" => evidence_rows(
                p,
                &evidence["issues"],
                &[
                    ("Issue", "title"),
                    ("Priority", "priority"),
                    ("Evidence", "evidence"),
                ],
                "No issues were recorded for this response.",
            ),
            _ => unreachable!("native inspection tab"),
        }
    };
    panel_surface(col().key("inspector"), p)
        .w_full()
        .h(height)
        .child(header)
        .child(rule(p))
        .child(
            col()
                .key(format!("inspect-scroll-{}", state.detail))
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(
                    col()
                        .w_full()
                        .padding(PANEL_INSET)
                        .gap(6.0)
                        .selection_group(true)
                        .children((evidence["preview"] == true).then(|| {
                            selectable_label(
                                "Some evidence is shortened for display.",
                                SMALL,
                                p.get("muted"),
                                p,
                            )
                        }))
                        .child(content),
                ),
        )
}

fn response_cookies(headers: &Value) -> Value {
    let cookies: Vec<_> = headers
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|header| {
            if !field(header, "name").eq_ignore_ascii_case("set-cookie") {
                return None;
            }
            let mut parts = field(header, "value").split(';');
            let (name, _) = parts.next()?.split_once('=')?;
            if name.trim().is_empty() {
                return None;
            }
            let mut cookie = json!({"name":name.trim(), "secure":"No", "httponly":"No"});
            for part in parts {
                let (attribute, value) = part.split_once('=').unwrap_or((part, ""));
                let key = attribute.trim().to_ascii_lowercase();
                match key.as_str() {
                    "secure" | "httponly" => cookie[&key] = json!("Yes"),
                    "domain" | "path" | "expires" | "max-age" | "samesite" => {
                        cookie[&key] = json!(value.trim())
                    }
                    _ => {}
                }
            }
            Some(cookie)
        })
        .collect();
    json!(cookies)
}

fn evidence_rows(p: &Palette, value: &Value, fields: &[(&str, &str)], empty: &str) -> El {
    let Some(items) = value.as_array().filter(|items| !items.is_empty()) else {
        return selectable_label(empty, SMALL, p.get("muted"), p)
            .w_full()
            .wrap();
    };
    let evidence_row = || row().w_full().gap(12.0).px(8.0).py(6.0);
    col()
        .w_full()
        .child(
            evidence_row()
                .fill(p.get("panel-raised"))
                .children(fields.iter().map(|(name, _)| {
                    selectable_label(*name, SMALL, p.get("muted"), p)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap_anywhere()
                })),
        )
        .children(items.iter().enumerate().map(|(index, item)| {
            col()
                .key(format!("evidence-{index}"))
                .w_full()
                .child(evidence_row().children(fields.iter().map(|(_, key)| {
                    let value = match &item[*key] {
                        Value::String(value) => value.clone(),
                        Value::Number(value) => value.to_string(),
                        _ => "—".into(),
                    };
                    selectable_label(value, SMALL, p.get("text"), p)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap_anywhere()
                })))
                .child(rule(p))
        }))
}

fn status(state: &Workspace, p: &Palette) -> El {
    let progress = &state.current()["progress"];
    let total = state.results.len();
    let mut bar = footer_row(p).key("statusbar");
    if state.has_view() && (total > 0 || !state.loading_results()) {
        bar = bar
            .child(label(format!("Found {total}"), SMALL, p.get("muted")).key("result-count"))
            .child(
                label("|", SMALL, p.get("muted"))
                    .key("result-count-divider")
                    .a11y_hidden(),
            );
    }
    bar = bar.child(label(
        format!("Crawled {}", number(&progress["completed"])),
        SMALL,
        p.get("muted"),
    ));
    for (name, key) in [
        ("Queue", "queued"),
        ("Active", "active"),
        ("Failed", "failed"),
        ("Excluded", "excluded"),
    ] {
        if !matches!(key, "failed" | "excluded") || progress[key].as_u64().unwrap_or(0) > 0 {
            bar = bar.child(label(
                format!("{name} {}", number(&progress[key])),
                SMALL,
                p.get("muted"),
            ));
        }
    }
    if state.status() == "running" && state.viewing.is_null() {
        bar = bar.child(label(
            format!("Requests/s {:.1}", state.rate),
            SMALL,
            p.get("muted"),
        ));
    }
    if !state.viewing.is_null() {
        bar = bar.child(
            button(
                "back-latest",
                "Back to latest crawl",
                p,
                true,
                false,
                |s, _| s.select_crawl(s.crawl.clone()),
            )
            .h(25.0),
        );
    }
    let status = state.status();
    bar.child(spacer()).child(theme_button(state, p)).child(
        row()
            .center_y()
            .gap(6.0)
            .child(
                el().size(6.0, 6.0)
                    .fill(project_view::status_color(p, status)),
            )
            .child(label(
                if state.engine_available() {
                    project_view::status_label(status)
                } else {
                    "Starting engine"
                },
                SMALL,
                p.get("text"),
            )),
    )
}

fn theme_button(state: &Workspace, p: &Palette) -> El {
    const THEMES: &[(&str, &str)] = &[("system", "System"), ("dark", "Dark"), ("light", "Light")];
    let (current, title) = match state.theme {
        None => ("system", "Theme: System"),
        Some(true) => ("dark", "Theme: Dark"),
        Some(false) => ("light", "Theme: Light"),
    };
    let menu = rune::PopupMenu::picker(THEMES.iter().copied(), current)
        .style(project_view::popup_style(p));
    row()
        .key("theme")
        .role("button")
        .label(format!("Appearance, {title}"))
        .has_popup(rune::HasPopup::Menu)
        .focusable(true)
        .focus_ring(2.0, -1.0, p.get("focus"))
        .focus_ring_radius(0.0)
        .h(26.0)
        .center_y()
        .px(4.0)
        .gap(5.0)
        .cursor(rune::Cursor::Pointer)
        .child(label(title, SMALL, p.get("muted")))
        .child(
            rune::icon(&icons::CARET_DOWN, 12.0)
                .color(p.get("muted"))
                .a11y_hidden(),
        )
        .on_press_tx(move |_: &mut Workspace, tx| {
            tx.popup_menu(menu.clone(), "theme", |s: &mut Workspace, selected, tx| {
                s.theme = match selected {
                    Some("system") => None,
                    Some("dark") => Some(true),
                    Some("light") => Some(false),
                    _ => return,
                };
                tx.instant();
            });
        })
}
