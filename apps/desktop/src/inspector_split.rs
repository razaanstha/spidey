use super::{Palette, Workspace};
use rune::{Anim, Cursor, Drag, El, Key, Phase, el, row};

const MIN_HEIGHT: f32 = 132.0;
const MIN_WORKSPACE_HEIGHT: f32 = 336.0;
const STEP: f32 = 16.0;

fn max_height(window_height: f32) -> f32 {
    // Keep the analysis controls, headers, and at least one result row above the inspector.
    (window_height - MIN_WORKSPACE_HEIGHT).max(MIN_HEIGHT)
}

pub(super) fn height(state: &Workspace, window_height: f32) -> f32 {
    state
        .inspector_height
        .unwrap_or((window_height * 0.28).clamp(MIN_HEIGHT, 240.0))
        .clamp(MIN_HEIGHT, max_height(window_height))
}

pub(super) fn handle(state: &Workspace, p: &Palette, window_height: f32) -> El {
    let project = state.projects.active();
    row()
        .key("resize-inspector")
        .role("slider")
        .label("URL details height")
        .description_static("Use Up or Down to resize. Home resets the height.")
        .range_value(
            height(state, window_height).into(),
            MIN_HEIGHT.into(),
            max_height(window_height).into(),
        )
        .range_step(STEP.into())
        .w_full()
        .h(9.0)
        .center()
        .fill(p.get("panel-raised"))
        .border_sides([1.0, 0.0, 0.0, 0.0], p.get("line"))
        .cursor(Cursor::ResizeRow)
        .focusable(true)
        .focus_ring(2.0, -1.0, p.get("focus"))
        .focus_ring_radius(0.0)
        .hover_fill(p.get("selected"))
        .hover_motion(Anim::INSTANT, Anim::INSTANT)
        .child(el().size(32.0, 2.0).fill(p.get("line-strong")))
        .on_drag(move |s: &mut Workspace, drag: &mut Drag, tx| {
            if s.projects.active() != project {
                return;
            }
            match drag.phase {
                Phase::Down => {
                    drag.data = s
                        .inspector_height
                        .unwrap_or_else(|| -height(s, window_height));
                }
                Phase::Up if drag.cancelled() => {
                    s.inspector_height = (drag.data >= 0.0).then_some(drag.data);
                }
                _ => {
                    let start = drag.data.abs().clamp(MIN_HEIGHT, max_height(window_height));
                    resize(s, window_height, start - drag.dy);
                }
            }
            tx.instant();
        })
        .on_double_press_tx(|s: &mut Workspace, tx| {
            s.inspector_height = None;
            tx.instant();
        })
        .on_key(move |s: &mut Workspace, event, tx| {
            match event.key {
                Key::Up => resize(s, window_height, height(s, window_height) + STEP),
                Key::Down => resize(s, window_height, height(s, window_height) - STEP),
                Key::Home => s.inspector_height = None,
                _ => return false,
            }
            tx.instant();
            true
        })
        .on_step(move |s: &mut Workspace, step, tx| {
            resize(
                s,
                window_height,
                height(s, window_height) + step as f32 * STEP,
            );
            tx.instant();
        })
        .on_set_value(move |s: &mut Workspace, value, tx| {
            resize(s, window_height, value as f32);
            tx.instant();
        })
}

fn resize(s: &mut Workspace, window_height: f32, height: f32) {
    if height.is_finite() {
        s.inspector_height = Some(height.clamp(MIN_HEIGHT, max_height(window_height)).round());
    }
}
