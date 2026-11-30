use super::*;
use crate::workspace::features::{
    ArchiveAction, FILTER_FIELDS, LEGACY_FILTERS, PRESETS, RuleEditor, RuleKind, filter_operators,
};
use rune::PopupMenu;

#[path = "view_dropdowns.rs"]
mod dropdowns;
pub(super) use dropdowns::ResultsMenu;

pub(super) fn overlays(shell: El, state: &Workspace, cx: &Cx<Workspace>, p: &Palette) -> El {
    let mut shell = ResultsMenu::overlay(shell, state, p);
    let viewport = cx.layout_size("spidey").unwrap_or([780.0, 570.0]);
    let [width, height] = viewport;
    if state.menu {
        shell = shell.child(tools(state, p).anchored_fit(
            "workspace-tools",
            rune::Side::Bottom,
            Align::End,
            4.0,
        ));
    }
    if state.features.saved_open {
        shell = shell.child(
            saved_views(state, p, (height - PANEL_INSET * 2.0).min(480.0))
                .max_w(width - PANEL_INSET * 2.0)
                .anchored_fit("view-trigger", rune::Side::Bottom, Align::End, 4.0),
        );
    }
    if state.features.filter_editor {
        shell = shell.child(
            filter_popover(state, p, (height - PANEL_INSET * 2.0).min(450.0))
                .max_w(width - PANEL_INSET * 2.0)
                .anchored_fit("filters-trigger", rune::Side::Bottom, Align::End, 4.0),
        );
    }
    if state.features.restore_path.is_some() {
        shell = shell.child(restore_dialog(state, viewport, p));
    } else if state.features.rules_open.is_some() {
        shell = shell.child(rules_dialog(state, viewport, p));
    }
    shell
}

fn menu_item(
    key: &'static str,
    title: &'static str,
    p: &Palette,
    enabled: bool,
    action: impl Fn(&mut Workspace, &mut Tx) + 'static,
) -> El {
    let icon = match key {
        "settings" => &icons::GEAR,
        "custom-extraction" => &icons::FLASK,
        "custom-search" => &icons::MAGNIFY,
        "workspace-backup" => &icons::DOWNLOAD,
        "workspace-restore" => &icons::UPLOAD,
        "history" => &icons::CLOCK,
        _ => &icons::LINK,
    };
    action_button(key, title, icon, p, enabled, false, action)
        .role("menuitem")
        .w_full()
        .justify_start()
        .h(MENU_ITEM_HEIGHT)
        .fill(p.get("panel-raised"))
        .border(0.0, p.get("line"))
}

fn tools(state: &Workspace, p: &Palette) -> El {
    popover_surface(col(), p)
        .key("tools-menu")
        .role("menu")
        .label("Workspace tools")
        .focus_group()
        .w(238.0)
        .padding(MENU_INSET)
        .modal_tx(true, |s: &mut Workspace, tx| {
            s.menu = false;
            tx.return_focus("workspace-tools", true);
        })
        .child(menu_item("settings", "Crawl settings", p, true, |s, tx| {
            s.show_panel(Panel::Settings);
            tx.animated();
            tx.focus_when_shown("close-sidebar", true);
        }))
        .child(menu_item(
            "custom-extraction",
            "Custom extraction",
            p,
            state.engine_available(),
            |s, _| s.open_rules(RuleKind::Extraction),
        ))
        .child(menu_item(
            "custom-search",
            "Custom search",
            p,
            state.engine_available(),
            |s, _| s.open_rules(RuleKind::Search),
        ))
        .child(menu_item(
            "workspace-backup",
            "Back up workspace",
            p,
            state.archive_ready(),
            |s, tx| s.choose_archive(ArchiveAction::Backup, tx),
        ))
        .child(menu_item(
            "workspace-restore",
            "Restore workspace",
            p,
            state.archive_ready(),
            |s, tx| s.choose_archive(ArchiveAction::Restore, tx),
        ))
        .child(menu_item(
            "test",
            "Test connection",
            p,
            state.engine_available()
                && !state.connection_pending()
                && !state.url.text.trim().is_empty(),
            |s, _| s.test_connection(),
        ))
        .child(rule(p))
        .child(menu_item(
            "history",
            "Crawl history",
            p,
            state.engine_available(),
            |s, _| s.show_panel(Panel::History),
        ))
        .child(menu_item("mcp", "MCP connection", p, true, |s, _| {
            s.show_panel(Panel::Mcp)
        }))
}

fn field_input(
    key: &'static str,
    name: &'static str,
    placeholder: &'static str,
    p: &Palette,
    edit: &TextEdit,
    bind: fn(&mut Workspace) -> &mut TextEdit,
    submit: fn(&mut Workspace),
) -> El {
    form_field(
        name,
        input(key, name, placeholder, p, edit, bind, submit),
        p,
    )
}

pub(super) fn picker(
    key: impl Into<String>,
    name: &str,
    choices: &'static [(&'static str, &'static str)],
    selected: &str,
    p: &Palette,
    enabled: bool,
    change: impl Fn(&mut Workspace, &'static str) + 'static,
) -> El {
    let key = key.into();
    let current = choices
        .iter()
        .find(|(value, _)| *value == selected)
        .map_or(name, |(_, label)| *label);
    let change = std::rc::Rc::new(change);
    let menu =
        PopupMenu::picker(choices.iter().copied(), selected).style(project_view::popup_style(p));
    form_select(dropdown_button(
        key.clone(),
        current,
        p,
        enabled,
        move |_, tx| {
            let menu = menu.clone();
            let change = std::rc::Rc::clone(&change);
            tx.popup_menu(menu, &key, move |s: &mut Workspace, picked, _| {
                if let Some((value, _)) = choices.iter().find(|(value, _)| Some(*value) == picked) {
                    change(s, *value);
                }
            });
        },
    ))
    .label(name)
}

fn saved_views(state: &Workspace, p: &Palette, height: f32) -> El {
    let mut content = col().w_full().gap(CONTROL_GAP).child(label(
        "Table view",
        TextStyle::new(14.0, 570.0),
        p.get("text"),
    ));
    if state.legacy_view() {
        const CHOICES: &[(&str, &str)] = &[
            ("overview", "Overview"),
            ("seo", "SEO"),
            ("performance", "Performance"),
            ("all", "All columns"),
        ];
        content = content.child(
            row()
                .gap(8.0)
                .center_y()
                .child(label("Columns", BODY, p.get("muted")))
                .child(spacer())
                .child(picker(
                    "column-preset",
                    "Column preset",
                    CHOICES,
                    state.features.preset,
                    p,
                    true,
                    |s, id| {
                        if let Some((_, _, fields)) =
                            PRESETS.iter().find(|(value, _, _)| *value == id)
                        {
                            s.set_preset(id, fields);
                        }
                    },
                )),
        );
    }
    content = content.child(rule(p)).child(
        action_button(
            "saved-disclosure",
            "Saved views",
            if state.features.saved_expanded {
                &icons::CARET_DOWN
            } else {
                &icons::ARROW_RIGHT
            },
            p,
            true,
            false,
            |s, tx| {
                s.features.saved_expanded = !s.features.saved_expanded;
                if s.features.saved_expanded {
                    tx.focus("saved-view-name", false);
                }
            },
        )
        .justify_start()
        .w_full()
        .h(FORM_CONTROL_HEIGHT)
        .border(0.0, p.get("line"))
        .fill(p.get("panel-raised")),
    );
    if state.features.saved_expanded {
        if state.features.saved.is_empty() {
            content = content.child(
                label(
                    "Save your current filters, sort, and columns for later.",
                    SMALL,
                    p.get("muted"),
                )
                .w_full(),
            );
        }
        for entry in &state.features.saved {
            let view = entry["view"].clone();
            let id = field(entry, "id").to_owned();
            let name = field(entry, "name");
            let delete_key = format!("delete-view-{id}");
            content = content.child(
                form_row()
                    .child(
                        form_button(
                            format!("apply-view-{id}"),
                            name,
                            p,
                            true,
                            false,
                            move |s, _| s.apply_view(&view),
                        )
                        .justify_start()
                        .grow(1.0)
                        .min_w(0.0),
                    )
                    .child(
                        project_view::chrome_button(
                            delete_key,
                            &icons::TRASH,
                            &format!("Delete saved view {name}"),
                            p,
                            true,
                            move |s, _| s.delete_view(&id),
                        )
                        .size(FORM_CONTROL_HEIGHT, FORM_CONTROL_HEIGHT),
                    ),
            );
        }
        content = content
            .child(field_input(
                "saved-view-name",
                "View name",
                "For example, Blog redirects",
                p,
                &state.features.view_name,
                |s| &mut s.features.view_name,
                Workspace::save_view,
            ))
            .child(
                form_button(
                    "save-current-view",
                    "Save current view",
                    p,
                    state.can_save_view(),
                    false,
                    |s, _| s.save_view(),
                )
                .w_full(),
            );
        if state.features.saved.len() >= 20 {
            content = content.child(label(
                "20 views saved. Remove a view to make room.",
                SMALL,
                p.get("muted"),
            ));
        }
    }
    if let Some(message) = &state.features.view_message {
        content = content.child(label(message, SMALL, p.get("accent")).w_full().wrap());
    }
    if state.sort
        != if state.legacy_view() {
            "rowid"
        } else {
            "Address"
        }
        || state.descending
    {
        content = content.child(
            form_button("clear-sorting", "Clear sorting", p, true, false, |s, _| {
                s.clear_sort()
            })
            .w_full(),
        );
    }
    popover_surface(col(), p)
        .key("saved-views")
        .role("dialog")
        .label("Saved views")
        .modal(true, |s: &mut Workspace| s.features.saved_open = false)
        .w(360.0)
        .max_h(height)
        .scroll(ScrollSpec::default())
        .child(col().padding(PANEL_INSET).w_full().child(content))
}

pub(super) fn legacy_filters(state: &Workspace, p: &Palette) -> El {
    subnav_control(
        picker(
            "legacy-filter",
            "Result filter",
            LEGACY_FILTERS,
            state.features.legacy_filter,
            p,
            true,
            Workspace::legacy_filter,
        ),
        p,
    )
}

pub(super) fn filter_rules(state: &Workspace, p: &Palette) -> El {
    let mut container = col().key("filter-rules").w_full();
    if !state.features.conditions.is_empty() {
        container = container.child(
            row().flex_wrap().gap(5.0).padding(8.0).children(
                state
                    .features
                    .conditions
                    .iter()
                    .enumerate()
                    .map(|(index, value)| {
                        let field_name = FILTER_FIELDS
                            .iter()
                            .find(|(id, _)| *id == field(value, "field"))
                            .map_or("", |(_, name)| *name);
                        let operator = filter_operators(field(value, "field"))
                            .iter()
                            .find(|(id, _)| *id == field(value, "operator"))
                            .map_or("", |(_, name)| *name);
                        action_button(
                            format!("remove-condition-{index}"),
                            format!(
                                "{field_name} {operator} {}",
                                short(field(value, "value"), 40)
                            ),
                            &icons::X,
                            p,
                            true,
                            false,
                            move |s, _| s.remove_condition(index),
                        )
                        .h(26.0)
                    }),
            ),
        );
    }
    container
}

const QUICK_FILTERS: &[(&str, &[(&str, &str, &str)])] = &[
    (
        "Redirects",
        &[
            ("status", "greaterThan", "299"),
            ("status", "lessThan", "400"),
        ],
    ),
    ("Broken links", &[("status", "greaterThan", "399")]),
    (
        "Not indexable",
        &[("indexability", "equals", "non_indexable")],
    ),
];

fn filter_popover(state: &Workspace, p: &Palette, height: f32) -> El {
    let features = &state.features;
    let mut title = row()
        .w_full()
        .center_y()
        .child(label("Filters", STRONG, p.get("text")))
        .child(spacer());
    if !features.conditions.is_empty() {
        title = title.child(form_button(
            "clear-filters",
            "Clear",
            p,
            true,
            false,
            |s, _| s.set_conditions(Vec::new()),
        ));
    }
    let mut body = col()
        .w_full()
        .padding(PANEL_INSET)
        .gap(CONTROL_GAP)
        .child(title)
        .child(
            row()
                .gap(6.0)
                .children(QUICK_FILTERS.iter().map(|&(name, filters)| {
                    form_button(
                        format!("quick-{name}"),
                        name,
                        p,
                        true,
                        false,
                        move |s, _| s.quick_filter(filters),
                    )
                    .h(28.0)
                })),
        )
        .child(rule(p))
        .child(
            action_button(
                "conditions-disclosure",
                "Custom conditions",
                if features.conditions_expanded {
                    &icons::CARET_DOWN
                } else {
                    &icons::ARROW_RIGHT
                },
                p,
                true,
                false,
                |s, _| s.features.conditions_expanded = !s.features.conditions_expanded,
            )
            .justify_start()
            .h(FORM_CONTROL_HEIGHT)
            .border(0.0, p.get("line"))
            .fill(p.get("panel-raised")),
        );
    if features.conditions_expanded {
        body = body
            .child(label("Match all conditions.", SMALL, p.get("muted")))
            .children(
                features
                    .draft_conditions
                    .iter()
                    .enumerate()
                    .map(|(index, draft)| {
                        let key = draft.id;
                        let operators = filter_operators(draft.field);
                        let mut line = form_row()
                            .key(format!("draft-{key}"))
                            .child(
                                picker(
                                    format!("draft-field-{key}"),
                                    &format!("Filter {} field", index + 1),
                                    FILTER_FIELDS,
                                    draft.field,
                                    p,
                                    true,
                                    move |s, selected| {
                                        if let Some(draft) = s
                                            .features
                                            .draft_conditions
                                            .iter_mut()
                                            .find(|draft| draft.id == key)
                                        {
                                            draft.field = selected;
                                            draft.operator = filter_operators(selected)[0].0;
                                            draft.value = TextEdit::new("");
                                        }
                                    },
                                )
                                .w(0.0)
                                .grow(1.0),
                            )
                            .child(
                                picker(
                                    format!("draft-operator-{key}"),
                                    &format!("Filter {} operator", index + 1),
                                    operators,
                                    draft.operator,
                                    p,
                                    true,
                                    move |s, selected| {
                                        if let Some(draft) = s
                                            .features
                                            .draft_conditions
                                            .iter_mut()
                                            .find(|draft| draft.id == key)
                                        {
                                            draft.operator = selected;
                                        }
                                    },
                                )
                                .w(0.0)
                                .grow(1.0),
                            );
                        if !draft.needs_value() {
                            line = line.child(row().w(0.0).grow(1.0).min_w(0.0).child(label(
                                "No value needed",
                                SMALL,
                                p.get("muted"),
                            )));
                        } else if draft.field == "indexability" {
                            line = line.child(
                                picker(
                                    format!("draft-choice-{key}"),
                                    "Indexability",
                                    &[
                                        ("indexable", "Indexable"),
                                        ("non_indexable", "Not indexable"),
                                        ("unknown", "Unknown"),
                                    ],
                                    &draft.value.text,
                                    p,
                                    true,
                                    move |s, selected| {
                                        if let Some(draft) = s
                                            .features
                                            .draft_conditions
                                            .iter_mut()
                                            .find(|draft| draft.id == key)
                                        {
                                            draft.value = TextEdit::new(selected);
                                        }
                                    },
                                )
                                .w(0.0)
                                .grow(1.0),
                            );
                        } else {
                            line = line.child(
                                single_line_input(&draft.value, p)
                                    .key(format!("draft-value-{key}"))
                                    .label(format!("Filter {} value", index + 1))
                                    .grow(1.0)
                                    .w(0.0)
                                    .placeholder("Filter value", p.get("placeholder"))
                                    .on_edit(move |s: &mut Workspace| {
                                        &mut s.features.draft_conditions[index].value
                                    })
                                    .on_submit(|s: &mut Workspace, _| s.apply_filters()),
                            );
                        }
                        line.child(
                            project_view::chrome_button(
                                format!("remove-draft-{key}"),
                                &icons::X,
                                &format!("Remove filter {}", index + 1),
                                p,
                                true,
                                move |s, _| {
                                    s.features.draft_conditions.retain(|draft| draft.id != key)
                                },
                            )
                            .size(FORM_CONTROL_HEIGHT, FORM_CONTROL_HEIGHT),
                        )
                    }),
            );
    }
    body = body.child(
        form_row()
            .child(form_button(
                "add-filter",
                "Add filter",
                p,
                features.draft_conditions.len() < 8,
                false,
                |s, _| {
                    s.features.conditions_expanded = true;
                    s.add_condition();
                },
            ))
            .child(spacer())
            .child(form_button(
                "cancel-filters",
                "Cancel",
                p,
                true,
                false,
                |s, _| s.close_filters(),
            ))
            .child(form_button(
                "apply-filters",
                "Apply filters",
                p,
                state.can_apply_filters(),
                true,
                |s, _| s.apply_filters(),
            )),
    );
    popover_surface(col(), p)
        .key("filter-popover")
        .role("dialog")
        .label("Custom filters")
        .modal(true, Workspace::close_filters)
        .w(510.0)
        .max_h(height)
        .scroll(ScrollSpec::default())
        .child(body)
}

fn frame(
    title: &str,
    width: f32,
    viewport: [f32; 2],
    p: &Palette,
    close: impl Fn(&mut Workspace) + 'static,
    close_button: El,
    body: El,
    actions: Option<El>,
) -> El {
    let mut dialog = popover_surface(col(), p)
        .key("workspace-dialog")
        .role("dialog")
        .label(title)
        .modal(true, close)
        .w(width.min(viewport[0] - 2.0 * PANEL_INSET))
        .max_h(520.0_f32.min(viewport[1] - 2.0 * PANEL_INSET))
        .min_h(0.0)
        .child(
            panel_header(
                label(title, TextStyle::new(16.0, 560.0), p.get("text")),
                close_button,
            )
            .key("workspace-dialog-header"),
        )
        .child(rule(p))
        .child(
            col()
                .key("workspace-dialog-body")
                .w_full()
                .min_h(0.0)
                .shrink()
                .scroll(ScrollSpec::default())
                .child(col().w_full().padding(PANEL_INSET).child(body)),
        );
    if let Some(actions) = actions {
        dialog = dialog
            .child(rule(p))
            .child(actions.key("workspace-dialog-actions").padding(PANEL_INSET));
    }
    dialog
}

fn backdrop(child: El, p: &Palette) -> El {
    col()
        .key("workspace-backdrop")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(p.get("scrim"))
        .child(child)
}

pub(super) fn home_cleanup_dialog(
    state: &Workspace,
    viewport: [f32; 2],
    p: &Palette,
) -> Option<El> {
    let deleting = state.projects.delete_project.is_some();
    let id = state
        .projects
        .delete_project
        .or(state.projects.cleanup_project)?;
    let project = state
        .projects
        .list()
        .iter()
        .find(|project| project.id == id)?;
    let (title, description, confirm_label) = if deleting {
        (
            "Delete workspace?",
            "This permanently deletes the workspace, its saved crawls, views, rules, and cache. Any running crawl will stop.",
            "Delete workspace",
        )
    } else {
        (
            "Clear crawl data?",
            "This deletes saved crawls and cached results for this project. Saved views and custom rules stay in the workspace.",
            "Clear crawl data",
        )
    };
    let dismiss: fn(&mut Workspace) = if deleting {
        Workspace::dismiss_workspace_deletion
    } else {
        Workspace::dismiss_home_cleanup
    };
    let confirm: fn(&mut Workspace) = if deleting {
        Workspace::confirm_workspace_deletion
    } else {
        Workspace::confirm_home_cleanup
    };
    let body = col()
        .w_full()
        .gap(CONTROL_GAP)
        .child(
            label(&project.name, STRONG, p.get("text"))
                .w_full()
                .wrap_anywhere(),
        )
        .child(label(description, BODY, p.get("muted")).w_full().wrap());
    let mut confirm_button = form_button(
        if deleting {
            "confirm-delete-workspace"
        } else {
            "confirm-home-cleanup"
        },
        confirm_label,
        p,
        true,
        !deleting,
        move |s, _| confirm(s),
    );
    if deleting {
        confirm_button = confirm_button.border(1.0, p.get("error"));
    }
    let actions = form_row()
        .justify_end()
        .child(form_button(
            if deleting {
                "cancel-delete-workspace"
            } else {
                "cancel-home-cleanup"
            },
            "Cancel",
            p,
            true,
            false,
            move |s, _| dismiss(s),
        ))
        .child(confirm_button);
    let close = project_view::chrome_button(
        "close-home-cleanup",
        &icons::X,
        "Close dialog",
        p,
        true,
        move |s, _| dismiss(s),
    );
    Some(backdrop(
        frame(
            title,
            460.0,
            viewport,
            p,
            dismiss,
            close,
            body,
            Some(actions),
        ),
        p,
    ))
}

fn restore_dialog(state: &Workspace, viewport: [f32; 2], p: &Palette) -> El {
    let file = state
        .features
        .restore_path
        .as_deref()
        .and_then(std::path::Path::file_name)
        .unwrap_or_default()
        .to_string_lossy();
    let busy = state.features.archive.is_some();
    let mut body = col().w_full().gap(CONTROL_GAP)
        .child(label(format!("Replace current crawl data and extraction definitions with {file}. Invalid or incomplete backups leave current data intact."), BODY, p.get("muted"))
            .w_full().wrap_anywhere());
    if let Some(message) = &state.features.restore_error {
        body = body.child(label(message, BODY, p.get("error")).w_full().wrap());
    }
    let actions = form_row()
        .justify_end()
        .child(form_button(
            "restore-cancel",
            "Cancel",
            p,
            !busy,
            false,
            |s, _| s.dismiss_restore(),
        ))
        .child(form_button(
            "restore-confirm",
            if busy {
                "Restoring…"
            } else {
                "Replace workspace"
            },
            p,
            !busy && state.archive_ready(),
            true,
            |s, _| s.confirm_restore(),
        ));
    let close = project_view::chrome_button(
        "restore-close",
        &icons::X,
        "Close restore",
        p,
        !busy,
        |s, _| s.dismiss_restore(),
    );
    backdrop(
        frame(
            "Restore workspace",
            460.0,
            viewport,
            p,
            Workspace::dismiss_restore,
            close,
            body,
            Some(actions),
        ),
        p,
    )
}

const METHODS: &[(&str, &str)] = &[
    ("css", "CSS selector"),
    ("xpath", "XPath"),
    ("regex", "Regex"),
];
const SEARCH_METHODS: &[(&str, &str)] = &[("text", "Text"), ("regex", "Regex")];
const OUTPUTS: &[(&str, &str)] = &[
    ("text", "Text"),
    ("html", "Inner HTML"),
    ("all", "Outer HTML"),
    ("attribute", "Attribute"),
];
const SCOPES: &[(&str, &str)] = &[("html", "HTML source"), ("text", "Page text")];
const EXPECTATIONS: &[(&str, &str)] = &[
    ("contains", "Contains"),
    ("does_not_contain", "Does not contain"),
];
const EXAMPLES: &[(&str, &str)] = &[
    ("author", "Author"),
    ("price", "Product price"),
    ("heading", "Main heading"),
];
const PREVIEW_SOURCES: &[(&str, &str)] =
    &[("sample", "Sample HTML"), ("crawl", "Page from a crawl")];

fn preview_picker(
    key: &'static str,
    name: &'static str,
    placeholder: &'static str,
    choices: &[Value],
    selected: &str,
    p: &Palette,
    enabled: bool,
    change: fn(&mut Workspace, &str),
) -> El {
    let options = choices
        .iter()
        .map(|choice| {
            let mut label = field(choice, "url").to_owned();
            if let Some(destination) = choice["finalUrl"]
                .as_str()
                .filter(|destination| *destination != label)
            {
                label = format!("{label} → {destination}");
            }
            if let Some(date) = choice["startedAt"].as_str().and_then(|date| date.get(..16)) {
                label = format!("{label} · {}", date.replace('T', " "));
            }
            (field(choice, "id").to_owned(), label)
        })
        .collect::<Vec<_>>();
    let current = options
        .iter()
        .find(|(id, _)| id == selected)
        .map_or(placeholder, |(_, label)| label);
    let menu = PopupMenu::picker(
        options
            .iter()
            .map(|(id, label)| (id.as_str(), label.as_str())),
        selected,
    )
    .style(project_view::popup_style(p));
    let short: String = current.chars().take(52).collect();
    let suffix = if current.chars().count() > 52 {
        "…"
    } else {
        ""
    };
    form_field(
        name,
        form_select(dropdown_button(
            key,
            format!("{short}{suffix}"),
            p,
            enabled && !choices.is_empty(),
            move |_, tx| {
                tx.popup_menu(menu.clone(), key, move |s: &mut Workspace, selected, tx| {
                    if let Some(id) = selected {
                        change(s, id);
                        tx.scroll_into_view("rule-preview");
                    }
                });
            },
        ))
        .label(name),
        p,
    )
}

fn live_preview_fields(editor: &RuleEditor, p: &Palette, busy: bool) -> El {
    let choices = &editor.page_preview;
    let mut fields = col()
        .w_full()
        .gap(CONTROL_GAP)
        .child(
            label(
                "The preview fetches the page’s current HTML.",
                SMALL,
                p.get("muted"),
            )
            .w_full(),
        )
        .child(preview_picker(
            "rule-preview-crawl",
            "Crawl",
            "Choose a crawl",
            &choices.crawls.rows,
            &choices.crawl,
            p,
            !busy,
            Workspace::choose_preview_crawl,
        ));
    if let Some(offset) = choices.crawls.next {
        fields = fields.child(
            form_button(
                "rule-more-crawls",
                "More crawls",
                p,
                !busy,
                false,
                move |s, _| s.load_preview_crawls(offset),
            )
            .justify_start(),
        );
    }
    if choices.crawls.loaded && choices.crawls.rows.is_empty() {
        fields = fields.child(label("No crawls yet.", SMALL, p.get("muted")));
    }
    if !choices.crawl.is_empty() {
        fields = fields
            .child(
                search_pair(
                    input(
                        "rule-page-search",
                        "Find page by URL",
                        "Find page by URL",
                        p,
                        &choices.search,
                        |s| &mut s.features.rule_editor.as_mut().unwrap().page_preview.search,
                        Workspace::search_preview_pages,
                    ),
                    button(
                        "rule-find-pages",
                        "Search pages",
                        p,
                        !busy,
                        false,
                        |s, _| s.search_preview_pages(),
                    ),
                    p,
                )
                .w_full(),
            )
            .child(preview_picker(
                "rule-preview-page",
                "Page",
                "Choose an HTML page",
                &choices.pages.rows,
                &choices.page,
                p,
                !busy,
                |s, id| {
                    let editor = s.features.rule_editor.as_mut().unwrap();
                    editor.page_preview.page = id.to_owned();
                    editor.preview = Value::Null;
                },
            ));
        if let Some(offset) = choices.pages.next {
            fields = fields.child(
                form_button(
                    "rule-more-pages",
                    "More pages",
                    p,
                    !busy,
                    false,
                    move |s, _| s.load_preview_pages(offset),
                )
                .justify_start(),
            );
        }
        if choices.pages.loaded && choices.pages.rows.is_empty() {
            fields = fields.child(label(
                "No matching HTML pages in this crawl.",
                SMALL,
                p.get("muted"),
            ));
        }
    }
    fields
}

fn rules_dialog(state: &Workspace, viewport: [f32; 2], p: &Palette) -> El {
    let extraction = state.features.rules_open == Some(RuleKind::Extraction);
    let editor = state.features.rule_editor.as_ref();
    let deleting = state.features.rule_deleting.as_ref();
    let editing = editor.is_some_and(|editor| editor.id.is_some());
    let title = if deleting.is_some() {
        "Delete rule"
    } else {
        match (extraction, editor.is_some(), editing) {
            (true, true, true) => "Edit extraction",
            (true, true, false) => "New extraction",
            (true, false, _) => "Extractions",
            (false, true, true) => "Edit search rule",
            (false, true, false) => "New search rule",
            (false, false, _) => "Search rules",
        }
    };
    let busy = state.rules_busy();
    let close = project_view::chrome_button(
        "rules-close",
        &icons::X,
        "Close custom rules",
        p,
        !busy,
        |s, _| s.close_rules(),
    );
    let mut actions = None;
    let mut body = col().w_full().gap(CONTROL_GAP).child(
        label(
            if let Some(rule) = deleting {
                format!(
                    "Delete “{}”? Existing crawl results are kept.",
                    field(rule, "name")
                )
            } else if editor.is_some() {
                "Name the rule and choose what to find in the page.".into()
            } else {
                "Rules run on HTML pages in new crawls.".into()
            },
            BODY,
            p.get("muted"),
        )
        .w_full()
        .wrap(),
    );
    if let Some(message) = &state.features.rules_message {
        body = body.child(label(message, SMALL, p.get("accent")).w_full().wrap());
    }
    if deleting.is_some() {
        actions = Some(
            form_row()
                .justify_end()
                .child(form_button(
                    "rule-delete-cancel",
                    "Cancel",
                    p,
                    !busy,
                    false,
                    |s, _| s.close_rules(),
                ))
                .child(form_button(
                    "rule-delete-confirm",
                    if busy { "Deleting…" } else { "Delete rule" },
                    p,
                    !busy,
                    true,
                    |s, _| s.delete_rule(),
                )),
        );
    } else if let Some(editor) = editor {
        let (expr, placeholder) = match editor.method {
            "css" => ("CSS selector", "[itemprop=\"price\"]"),
            "xpath" => ("XPath expression", "//h1"),
            "regex" => ("Pattern", "Your regular expression"),
            _ => ("Search text", "For example, In stock"),
        };
        body = body
            .child(field_input(
                "rule-name",
                "Name",
                if extraction {
                    "For example, Product price"
                } else {
                    "For example, Product availability"
                },
                p,
                &editor.name,
                |s| &mut s.features.rule_editor.as_mut().unwrap().name,
                Workspace::save_rule,
            ))
            .child(field_input(
                "rule-expression",
                expr,
                placeholder,
                p,
                &editor.expression,
                |s| {
                    let editor = s.features.rule_editor.as_mut().unwrap();
                    editor.preview = Value::Null;
                    &mut editor.expression
                },
                Workspace::save_rule,
            ))
            .child(label(
                if extraction {
                    "Choose a selector that matches your site’s markup."
                } else {
                    "Choose the text or pattern to find."
                },
                SMALL,
                p.get("muted"),
            ));
        if extraction {
            body = body.child(rule(p)).child(
                form_button("rule-examples", "Use example", p, !busy, false, |s, _| {
                    let e = s.features.rule_editor.as_mut().unwrap();
                    e.examples = !e.examples;
                })
                .justify_start(),
            );
            if editor.examples {
                body = body.child(picker(
                    "rule-template",
                    "Extraction template",
                    EXAMPLES,
                    "",
                    p,
                    !busy,
                    |s, choice| {
                        let (name, expression) = match choice {
                            "author" => ("Author", "[rel=\"author\"]"),
                            "price" => ("Product price", "[itemprop=\"price\"]"),
                            _ => ("Main heading", "h1"),
                        };
                        let e = s.features.rule_editor.as_mut().unwrap();
                        e.name = TextEdit::new(name);
                        e.expression = TextEdit::new(expression);
                        e.method = "css";
                        e.output = "text";
                        e.preview = Value::Null;
                    },
                ));
            }
            body = body.child(
                form_button(
                    "rule-advanced",
                    "Advanced settings",
                    p,
                    !busy,
                    false,
                    |s, _| {
                        let e = s.features.rule_editor.as_mut().unwrap();
                        e.advanced = !e.advanced;
                    },
                )
                .justify_start(),
            );
        }
        if editor.advanced || !extraction {
            body = body.child(form_field(
                "Method",
                picker(
                    "rule-method",
                    "Method",
                    if extraction { METHODS } else { SEARCH_METHODS },
                    editor.method,
                    p,
                    !busy,
                    |s, id| {
                        let e = s.features.rule_editor.as_mut().unwrap();
                        if e.method != id {
                            e.method = id;
                            e.expression = TextEdit::new("");
                            e.output = "text";
                            e.preview = Value::Null;
                        }
                    },
                ),
                p,
            ));
        }
        if extraction && editor.advanced && editor.method == "css" {
            body = body.child(form_field(
                "Extract",
                picker(
                    "rule-output",
                    "Extract",
                    OUTPUTS,
                    editor.output,
                    p,
                    !busy,
                    |s, id| {
                        let editor = s.features.rule_editor.as_mut().unwrap();
                        editor.output = id;
                        editor.preview = Value::Null;
                    },
                ),
                p,
            ));
            if editor.output == "attribute" {
                body = body.child(field_input(
                    "rule-attribute",
                    "Attribute name",
                    "For example, href",
                    p,
                    &editor.attribute,
                    |s| {
                        let editor = s.features.rule_editor.as_mut().unwrap();
                        editor.preview = Value::Null;
                        &mut editor.attribute
                    },
                    Workspace::save_rule,
                ));
            }
        }
        if !extraction {
            body = body.child(
                form_row()
                    .child(
                        form_field(
                            "Expectation",
                            picker(
                                "rule-expectation",
                                "Expectation",
                                EXPECTATIONS,
                                editor.expectation,
                                p,
                                !busy,
                                |s, id| {
                                    let editor = s.features.rule_editor.as_mut().unwrap();
                                    editor.expectation = id;
                                    editor.preview = Value::Null;
                                },
                            ),
                            p,
                        )
                        .w(0.0)
                        .grow(1.0),
                    )
                    .child(
                        form_field(
                            "Scope",
                            picker(
                                "rule-scope",
                                "Scope",
                                SCOPES,
                                editor.scope,
                                p,
                                !busy,
                                |s, id| {
                                    let editor = s.features.rule_editor.as_mut().unwrap();
                                    editor.scope = id;
                                    editor.preview = Value::Null;
                                },
                            ),
                            p,
                        )
                        .w(0.0)
                        .grow(1.0),
                    ),
            );
        }
        body = body.child(rule(p)).child(
            form_button(
                "rule-preview-toggle",
                "Sample preview",
                p,
                !busy,
                false,
                |s, tx| {
                    let editor = s.features.rule_editor.as_mut().unwrap();
                    editor.preview_open = !editor.preview_open;
                    if editor.preview_open {
                        tx.scroll_into_view("rule-preview");
                    }
                },
            )
            .justify_start(),
        );
        if editor.preview_open {
            body = body.child(form_field(
                "Preview source",
                picker(
                    "rule-preview-source",
                    "Preview source",
                    PREVIEW_SOURCES,
                    if editor.page_preview.live {
                        "crawl"
                    } else {
                        "sample"
                    },
                    p,
                    !busy,
                    |s, id| s.choose_preview_source(id == "crawl"),
                ),
                p,
            ));
            if editor.page_preview.live {
                body = body.child(live_preview_fields(editor, p, busy));
            } else {
                body = body.child(form_field(
                    "Sample HTML",
                    input_frame(col(), p)
                        .w_full()
                        .h(106.0)
                        .px(0.0)
                        .focus_within_ring(2.0, -2.0, p.get("focus"))
                        .scroll_xy()
                        .child(
                            text_input(&editor.sample, SMALL.mono())
                                .key("rule-sample")
                                .label("Sample HTML")
                                .nowrap()
                                .min_h(104.0)
                                .px(INPUT_INSET)
                                .py(6.0)
                                .color(p.get("text"))
                                .on_edit(|s: &mut Workspace| {
                                    let editor = s.features.rule_editor.as_mut().unwrap();
                                    editor.preview = Value::Null;
                                    &mut editor.sample
                                })
                                .on_submit(|s: &mut Workspace, _| {
                                    let editor = s.features.rule_editor.as_mut().unwrap();
                                    let _ = editor.sample.insert("\n");
                                    editor.preview = Value::Null;
                                }),
                        ),
                    p,
                ));
            }
            body = body.child(
                form_button(
                    "rule-preview",
                    if state.rule_preview_pending() {
                        "Running preview…"
                    } else {
                        "Run preview"
                    },
                    p,
                    state.rule_preview_valid(),
                    false,
                    |s, _| s.preview_rule(),
                )
                .justify_start(),
            );
            if !editor.page_preview.live && editor.sample.text.len() > 64 * 1024 {
                body = body.child(label(
                    "Sample HTML is limited to 64 KiB.",
                    SMALL,
                    p.get("accent"),
                ));
            }
            if !editor.preview.is_null() {
                let count = editor.preview["matchCount"].as_u64().unwrap_or_default();
                let unit = if count == 1 { "match" } else { "matches" };
                let limit = if editor.preview["truncated"] == true {
                    " · truncated"
                } else {
                    ""
                };
                let expectation = if extraction {
                    ""
                } else if editor.preview["matched"] == true {
                    " · expectation met"
                } else {
                    " · expectation not met"
                };
                let summary = editor.preview["error"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("{count} {unit}{limit}{expectation}"));
                let mut result = col()
                    .w_full()
                    .padding(8.0)
                    .gap(6.0)
                    .border(1.0, p.get("line"))
                    .child(label(summary, SMALL, p.get("text")).w_full());
                if let Some(value) = editor.preview["value"].as_str() {
                    result = result.child(
                        col()
                            .w_full()
                            .max_h(140.0)
                            .scroll(ScrollSpec::default())
                            .child(
                                label(value, SMALL.mono(), p.get("muted"))
                                    .w_full()
                                    .wrap_anywhere(),
                            ),
                    );
                }
                body = body.child(result);
            }
        }
        actions = Some(
            form_row()
                .justify_end()
                .child(form_button(
                    "rule-cancel",
                    "Cancel",
                    p,
                    !busy,
                    false,
                    |s, _| s.features.rule_editor = None,
                ))
                .child(form_button(
                    "rule-save",
                    if state.rule_saving() {
                        "Saving…"
                    } else if editing {
                        "Save changes"
                    } else {
                        "Save definition"
                    },
                    p,
                    state.rule_valid(),
                    true,
                    |s, _| s.save_rule(),
                )),
        );
    } else {
        let count = state.features.rules.len();
        body = body.child(
            row()
                .w_full()
                .center_y()
                .child(label(
                    format!(
                        "{count} saved {}",
                        if count == 1 { "rule" } else { "rules" }
                    ),
                    STRONG,
                    p.get("text"),
                ))
                .child(spacer())
                .child(form_button(
                    "rule-add",
                    if extraction {
                        "Add extraction"
                    } else {
                        "Add search rule"
                    },
                    p,
                    !busy,
                    false,
                    |s, tx| s.edit_rule(None, false, tx),
                )),
        );
        if count == 0 {
            body = body.child(
                col()
                    .w_full()
                    .padding(12.0)
                    .border(1.0, p.get("line"))
                    .child(
                        label(
                            if busy {
                                "Loading rules…"
                            } else if extraction {
                                "No rules yet. Add your first extraction to get started."
                            } else {
                                "No rules yet. Add your first search rule to get started."
                            },
                            SMALL,
                            p.get("muted"),
                        )
                        .w_full(),
                    ),
            );
        }
        for rule in &state.features.rules {
            let (edit, copy, delete) = (rule.clone(), rule.clone(), rule.clone());
            body = body.child(
                row()
                    .w_full()
                    .center_y()
                    .gap(10.0)
                    .padding(8.0)
                    .border(1.0, p.get("line"))
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(3.0)
                            .child(
                                label(field(rule, "name"), STRONG, p.get("text"))
                                    .w_full()
                                    .truncate(),
                            )
                            .child(label(field(rule, "method"), SMALL, p.get("muted")))
                            .child(
                                label(field(rule, "expression"), SMALL, p.get("accent"))
                                    .w_full()
                                    .truncate(),
                            ),
                    )
                    .child(
                        form_button(
                            format!("edit-rule-{}", field(rule, "id")),
                            "Edit",
                            p,
                            !busy,
                            false,
                            move |s, tx| s.edit_rule(Some(&edit), false, tx),
                        )
                        .label(format!("Edit {}", field(rule, "name"))),
                    )
                    .child(
                        form_button(
                            format!("duplicate-rule-{}", field(rule, "id")),
                            "Duplicate",
                            p,
                            !busy,
                            false,
                            move |s, tx| s.edit_rule(Some(&copy), true, tx),
                        )
                        .label(format!("Duplicate {}", field(rule, "name"))),
                    )
                    .child(
                        form_button(
                            format!("delete-rule-{}", field(rule, "id")),
                            "Delete",
                            p,
                            !busy,
                            false,
                            move |s, _| {
                                s.features.rules_message = None;
                                s.features.rule_deleting = Some(delete.clone());
                            },
                        )
                        .label(format!("Delete {}", field(rule, "name"))),
                    ),
            );
        }
    }
    backdrop(
        frame(
            title,
            520.0,
            viewport,
            p,
            Workspace::close_rules,
            close,
            body,
            actions,
        ),
        p,
    )
}
