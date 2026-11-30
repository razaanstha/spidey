use crate::{scene_inspector, scene_results, view, workspace::Workspace};
use rune::{Env, Key, KeyEvent, Mods, Runtime, runtime::ElementInfo};

fn drag(runtime: &mut Runtime<Workspace>, start: (f32, f32), end: (f32, f32)) {
    runtime.pointer_down(start.0, start.1);
    runtime.pointer_move(end.0, end.1);
    runtime.pointer_up(end.0, end.1);
    runtime.frame(1.0 / 60.0);
}

fn text(runtime: &Runtime<Workspace>, scope: &str, value: &str) -> ElementInfo {
    runtime
        .elements()
        .into_iter()
        .find(|element| element.path.contains(scope) && element.text.as_deref() == Some(value))
        .unwrap_or_else(|| panic!("Missing {value:?} in {scope}"))
}

#[test]
fn result_headers_and_cells_select_without_activating_their_controls() {
    let mut state = Workspace::default();
    scene_results(&mut state);
    let mut runtime = Runtime::new(state, view::render, (1240.0, 800.0), Env::new(false, 1.0));
    runtime.frame(0.0);
    let clipboard = rune::clipboard::memory();
    runtime.use_clipboard(&clipboard);

    let [x, y, _, height] = text(&runtime, "table-header", "Address").rect;
    let [next_x, _, next_width, _] = text(&runtime, "table-header", "Content").rect;
    drag(
        &mut runtime,
        (x + 1.0, y + height / 2.0),
        (next_x + next_width - 1.0, y + height / 2.0),
    );
    assert_eq!(runtime.selected_text().as_deref(), Some("Address\tContent"));
    assert!(!runtime.state.descending);

    let url = "https://example.com/missing";
    let [x, y, width, height] = text(&runtime, "crawl-row-1", url).rect;
    let line = y + height / 2.0;
    drag(&mut runtime, (x + 10.0, line), (x + width - 18.0, line));
    assert_eq!(runtime.selected_text().as_deref(), Some(url));
    assert!(runtime.state.selected.is_null());
    runtime.key(KeyEvent {
        key: Key::Command('c'),
        mods: Mods {
            cmd: true,
            ..Mods::default()
        },
    });
    runtime.frame(1.0 / 60.0);
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some(url));

    runtime.pointer_down(x + 24.0, line);
    runtime.pointer_up(x + 24.0, line);
    runtime.frame(1.0 / 60.0);
    assert_eq!(runtime.state.selected["url"], url);
}

#[test]
fn url_details_select_labels_and_the_whole_wrapped_value() {
    let mut state = Workspace::default();
    scene_inspector(&mut state);
    let url = format!("https://example.com/{}", "long-path-segment-".repeat(8));
    state.selected["url"] = url.clone().into();
    let mut runtime = Runtime::new(state, view::render, (780.0, 570.0), Env::new(false, 1.0));
    runtime.frame(0.0);

    let scope = "inspect-scroll-url-details";
    let [x, y, width, height] = text(&runtime, scope, "Address").rect;
    drag(
        &mut runtime,
        (x, y + height / 2.0),
        (x + width - 0.1, y + height / 2.0),
    );
    assert_eq!(runtime.selected_text().as_deref(), Some("Address"));

    let [x, y, width, height] = text(&runtime, scope, &url).rect;
    assert!(height > 16.0, "Long values wrap inside URL Details");
    drag(
        &mut runtime,
        (x + 0.5, y + 8.0),
        (x + width - 1.0, y + height - 8.0),
    );
    assert_eq!(runtime.selected_text().as_deref(), Some(url.as_str()));
}
