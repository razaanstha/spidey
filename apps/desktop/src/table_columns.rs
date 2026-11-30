use super::{Palette, SMALL, TableColumn, Workspace, icons, selectable_label};
use crate::workspace::{MAX_COLUMN_WIDTH, MIN_COLUMN_WIDTH};
use rune::{Cursor, Drag, El, Key, Phase, el, icon, row};
use std::rc::Rc;

const RESIZE_STEP: f32 = 12.0;

pub(super) fn header(state: &Workspace, column: &TableColumn, p: &Palette) -> El {
    let sorted = state.sort == column.key;
    let key = column.key.clone();
    let mut sort = row()
        .key(format!("sort-{}", column.key))
        .role("button")
        .label(format!("Sort by {}", column.name))
        .focusable(true)
        .cursor(Cursor::Pointer)
        .focus_ring(2.0, -2.0, p.get("focus"))
        .focus_ring_radius(0.0)
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .center_y()
        .gap(6.0)
        .px(10.0)
        .hover_fill(p.get("hover"))
        .on_press(move |s: &mut Workspace| s.sort(&key))
        .child(
            selectable_label(
                &column.name,
                SMALL,
                p.get(if sorted { "text" } else { "muted" }),
                p,
            )
            .grow(1.0)
            .min_w(0.0)
            .truncate(),
        );
    if sorted {
        let arrow = if state.descending {
            &icons::ARROW_DOWN
        } else {
            &icons::ARROW_UP
        };
        sort = sort.child(icon(arrow, 13.0).color(p.get("text")).a11y_hidden());
    }

    row()
        .role("columnheader")
        .sorted(sorted.then_some(!state.descending))
        .w(column.width)
        .h_full()
        .child(sort)
        .child(resize_handle(state, column, p))
}

fn resize_handle(state: &Workspace, column: &TableColumn, p: &Palette) -> El {
    let key: Rc<str> = Rc::from(column.key.as_str());
    let drag_key = key.clone();
    let keyboard_key = key.clone();
    let step_key = key.clone();
    let value_key = key.clone();
    let project = state.projects.active();
    let default = column.default_width;
    el().key(format!("resize-column-{}", column.key))
        .role("slider")
        .label(format!("{} column width", column.name))
        .description_static("Use Left or Right to resize. Home resets the width.")
        .range_value(
            column.width.into(),
            MIN_COLUMN_WIDTH.into(),
            MAX_COLUMN_WIDTH.into(),
        )
        .range_step(RESIZE_STEP.into())
        .focusable(true)
        .focus_ring(2.0, -2.0, p.get("focus"))
        .focus_ring_radius(0.0)
        .w(12.0)
        .h_full()
        .border_sides([0.0, 1.0, 0.0, 0.0], p.get("line-strong"))
        .hover_fill(p.get("selected"))
        .cursor(Cursor::ResizeColumn)
        .on_drag(move |s: &mut Workspace, drag: &mut Drag, tx| {
            if s.projects.active() != project {
                return;
            }
            match drag.phase {
                Phase::Down => drag.data = s.column_width(&drag_key, default),
                Phase::Move => s.resize_column(&drag_key, default, drag.data + drag.dx),
                Phase::Up if drag.cancelled() => s.resize_column(&drag_key, default, drag.data),
                Phase::Up => {
                    s.resize_column(&drag_key, default, drag.data + drag.dx);
                    s.persist_column_widths();
                }
            }
            tx.instant();
        })
        .on_double_press_tx(move |s: &mut Workspace, tx| {
            s.resize_column(&key, default, default);
            s.persist_column_widths();
            tx.instant();
        })
        .on_key(move |s: &mut Workspace, event, tx| {
            let current = s.column_width(&keyboard_key, default);
            let step = if event.mods.shift {
                3.0 * RESIZE_STEP
            } else {
                RESIZE_STEP
            };
            let width = match event.key {
                Key::Left => current - step,
                Key::Right => current + step,
                Key::Home => default,
                _ => return false,
            };
            s.resize_column(&keyboard_key, default, width);
            s.persist_column_widths();
            tx.instant();
            true
        })
        .on_step(move |s: &mut Workspace, step, tx| {
            let current = s.column_width(&step_key, default);
            s.resize_column(&step_key, default, current + step as f32 * RESIZE_STEP);
            s.persist_column_widths();
            tx.instant();
        })
        .on_set_value(move |s: &mut Workspace, width, tx| {
            s.resize_column(&value_key, default, width as f32);
            s.persist_column_widths();
            tx.instant();
        })
}
