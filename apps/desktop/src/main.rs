#![forbid(unsafe_code)]
#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

mod engine;
mod icons;
mod view;
mod workspace;

#[cfg(test)]
mod selection_tests;

use rune::{App, AppSpec, Key, KeyEvent, TextEdit, Tx};
use serde_json::{Value, json};
use workspace::{Panel, Workspace};

fn main() {
    if std::env::args_os().nth(1).is_some_and(|argument| argument == "--version") {
        let version = option_env!("SPIDEY_RELEASE_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"));
        println!("Spidey {version}");
        return;
    }
    App::new(AppSpec {
        setup: Some(Workspace::setup),
        poll: Some(Workspace::poll),
        on_key: Some(key),
        fonts: &[
            include_bytes!("../assets/fonts/InterVariable.ttf"),
            include_bytes!("../assets/fonts/OpenMono-Regular.ttf"),
            include_bytes!("../assets/fonts/OpenMono-Bold.ttf"),
        ],
        families: ("Inter", "OpenMono"),
        min_size: Some((780.0, 570.0)),
        scenes: &[
            ("results", scene_results),
            ("inspector", scene_inspector),
            ("crawl-settings", scene_crawl_settings),
        ],
        ..AppSpec::new("Spidey", (1240.0, 800.0), Workspace::default, view::render)
    })
    .titlebar(rune::Titlebar::new(view::TITLEBAR_HEIGHT))
    .tab_visits_controls(true)
    .standard_menus()
    .run();
}

fn key(state: &mut Workspace, event: &KeyEvent, tx: &mut Tx) -> bool {
    let settings_open = state.panel == Panel::Settings;
    let project_navigation = !settings_open
        && state.features.rules_open.is_none()
        && state.features.restore_path.is_none()
        && !state.features.filter_editor
        && state.projects.cleanup_project.is_none()
        && state.projects.delete_project.is_none();
    match event.key {
        Key::Command('t') if project_navigation => state.new_project_tab(),
        Key::Command('1') if project_navigation => state.show_projects(),
        Key::Command(key @ '2'..='9') if project_navigation => {
            if let Some(&id) = state.projects.tabs().get(key as usize - '2' as usize) {
                state.open_project(id);
                tx.scroll_into_view(format!("project-tab-item-{id}"));
            }
        }
        Key::Tab if project_navigation && event.mods.ctrl => {
            state.cycle_projects(event.mods.shift);
            if let Some(id) = state.projects.active() {
                tx.scroll_into_view(format!("project-tab-item-{id}"));
            }
        }
        Key::Command('w') if project_navigation && state.projects.active().is_some() => {
            state.close_project(state.projects.active().unwrap());
        }
        Key::Command('l') if !settings_open && state.projects.active().is_some() => {
            tx.focus("website", false)
        }
        Key::Command('f') if !settings_open && state.projects.active().is_some() => {
            tx.focus("result-search", false)
        }
        Key::Escape if settings_open => state.close_crawl_settings(tx),
        Key::Escape if state.features.restore_path.is_some() => state.dismiss_restore(),
        Key::Escape if state.features.rules_open.is_some() => state.close_rules(),
        Key::Escape if state.features.filter_editor => state.close_filters(),
        Key::Escape if state.features.saved_open => state.features.saved_open = false,
        Key::Escape if state.delete_crawl.is_some() => state.delete_crawl = None,
        Key::Escape if state.projects.delete_project.is_some() => {
            state.dismiss_workspace_deletion()
        }
        Key::Escape if state.projects.cleanup_project.is_some() => state.dismiss_home_cleanup(),
        Key::Escape => {
            state.menu = false;
            state.group_menu = false;
            state.column_menu = false;
            state.filter_menu = false;
            state.panel = Panel::None;
            state.selected = Value::Null;
        }
        _ => return false,
    }
    true
}

fn scene_results(state: &mut Workspace) {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../packages/workspace/visual-fixture.json"
    ))
    .unwrap();
    state.fixture_project();
    state.ready = true;
    state.url = TextEdit::new("https://example.com/");
    state.crawl = json!({"crawlId":"fixture","state":"completed","progress":fixture["progress"]});
    let mut rows = fixture["rows"].as_array().cloned().unwrap_or_default();
    for row in &mut rows {
        for (label, property) in [
            ("Address", "url"),
            ("Content Type", "contentType"),
            ("Content", "contentType"),
            ("Status Code", "status"),
            ("Indexability", "indexability"),
            ("Title 1", "title"),
            ("Meta Description 1", "description"),
            ("h1-1", "h1"),
            ("Word Count", "wordCount"),
        ] {
            row[label] = row[property].clone();
        }
        row["hop"] = json!(11);
    }
    state.results.set_fixture(rows);
    state.issue_groups = fixture["groups"].as_array().cloned().unwrap_or_default();
}

fn scene_inspector(state: &mut Workspace) {
    scene_results(state);
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../packages/workspace/visual-fixture.json"
    ))
    .unwrap();
    state.selected = state.results.get(0).unwrap().0.clone();
    state.evidence = fixture["inspection"].clone();
    for field in ["title", "description"] {
        state.evidence[field] = state.selected[field].clone();
    }
    state.evidence["canonicals"] = json!([{"target":state.selected["canonical"]}]);
}

fn scene_crawl_settings(state: &mut Workspace) {
    scene_inspector(state);
    state.panel = Panel::Settings;
}
