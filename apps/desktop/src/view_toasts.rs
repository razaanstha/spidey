use super::*;

pub(super) fn stack(state: &Workspace, p: &Palette, right: f32) -> Option<El> {
    let mut stack = col()
        .key("notifications")
        .label("Notifications")
        .w(342.0)
        .gap(CONTROL_GAP)
        .pin(None, None, Some(right), Some(40.0));
    let mut visible = false;
    if let Some(message) = &state.projects.storage_error {
        stack = stack.child(
            card("storage-toast", message, Some(true), p).child(
                project_view::chrome_button(
                    "dismiss-storage-toast",
                    &icons::X,
                    "Dismiss notification",
                    p,
                    true,
                    |s, _| s.projects.storage_error = None,
                )
                .size(22.0, 22.0),
            ),
        );
        visible = true;
    }
    for toast in &state.notifications {
        let id = toast.id;
        stack = stack.child(
            card(format!("toast-{id}"), &toast.text, Some(toast.error), p).child(
                project_view::chrome_button(
                    format!("dismiss-toast-{id}"),
                    &icons::X,
                    "Dismiss notification",
                    p,
                    true,
                    move |s, _| s.dismiss_toast(id),
                )
                .size(22.0, 22.0),
            ),
        );
        visible = true;
    }
    if state.projects.active().is_none()
        && let Some(message) = state.projects.home_cleanup_message()
    {
        stack = stack.child(card("home-cleanup-toast", message, None, p));
        visible = true;
    }
    if state.projects.deleting_workspace() {
        stack = stack.child(card(
            "delete-workspace-toast",
            "Deleting workspace…",
            None,
            p,
        ));
        visible = true;
    }
    if state.projects.active().is_some() {
        if let Some(action) = state.features.archive {
            use crate::workspace::features::ArchiveAction;
            let message = match action {
                ArchiveAction::Backup => "Backing up workspace…",
                ArchiveAction::Restore => "Restoring workspace…",
            };
            stack = stack.child(card("archive-toast", message, None, p));
            visible = true;
        }
        if state.connection_pending() {
            stack = stack.child(card("connection-toast", "Testing connection…", None, p));
            visible = true;
        }
    }
    visible.then_some(stack)
}

fn card(key: impl Into<String>, message: &str, result: Option<bool>, p: &Palette) -> El {
    let (glyph, ink) = match result {
        Some(true) => (&icons::WARNING, p.get("error")),
        Some(false) => (&icons::CHECK, p.get("success")),
        None => (&icons::CLOCK, p.get("muted")),
    };
    popover_surface(row(), p)
        .key(key)
        .role(if result == Some(true) {
            "alert"
        } else {
            "status"
        })
        .live_region(if result == Some(true) {
            rune::LiveRegion::Assertive
        } else {
            rune::LiveRegion::Polite
        })
        .w_full()
        .min_h(48.0)
        .center_y()
        .gap(CONTROL_GAP)
        .padding(PANEL_INSET)
        .child(rune::icon(glyph, 16.0).color(ink).a11y_hidden())
        .child(
            label(message, BODY, p.get("text"))
                .min_w(0.0)
                .grow(1.0)
                .wrap(),
        )
}
