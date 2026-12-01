use super::*;
use crate::workspace::projects::Project;
use rune::{Drag, Phase, PopupItem, PopupMenu, PopupMenuStyle, ScrollFade};

const TAB_EDGE_FADE: f32 = 24.0;
const PROJECT_ICON_SIZE: f32 = 36.0;
const PROJECT_ACTION_SIZE: f32 = 32.0;
const PROJECT_OPEN_WIDTH: f32 = 108.0;

fn project_columns(icon: El, name: El, status: El, actions: El) -> El {
    row()
        .w_full()
        .px(16.0)
        .gap(PANEL_INSET)
        .center_y()
        .child(icon.w(PROJECT_ICON_SIZE))
        .child(name.grow(1.0).min_w(0.0))
        .child(status.w(96.0))
        .child(actions.w(PROJECT_OPEN_WIDTH + CONTROL_GAP + PROJECT_ACTION_SIZE))
}

pub(super) fn status_color(p: &Palette, status: &str) -> Color {
    p.get(match status {
        "running" => "running",
        "completed" => "success",
        "paused" | "stopping" => "warning",
        "failed" => "error",
        _ => "tab-idle",
    })
}

pub(super) fn status_label(status: &str) -> &'static str {
    match status {
        "running" => "Crawling",
        "paused" => "Paused",
        "stopping" => "Stopping",
        "completed" => "Completed",
        "stopped" => "Stopped",
        "failed" => "Failed",
        _ => "Ready",
    }
}

pub(super) fn navigation(
    state: &Workspace,
    p: &Palette,
    insets: rune::ChromeInsets,
    window_width: f32,
) -> El {
    let active = state.projects.active();
    let mut tabs = row().key("project-tab-strip").gap(4.0).h(28.0);
    let count = state.projects.tabs().len();
    let available_width = window_width - insets.leading - insets.trailing - 176.0;
    let width = (available_width / count.max(1) as f32 - 4.0).clamp(104.0, 224.0);

    for &id in state.projects.tabs() {
        let Some(project) = state
            .projects
            .list()
            .iter()
            .find(|project| project.id == id)
        else {
            continue;
        };
        let (status, _) = state.project_status(id);
        let chosen = active == Some(id);
        let background = p.get(if chosen { "tab-active" } else { "background" });
        let key = format!("project-tab-{id}");
        let menu_key = key.clone();
        let menu_style = popup_style(p);
        tabs = tabs.child(
            row()
                .key(format!("project-tab-item-{id}"))
                .w(width)
                .h(28.0)
                .center_y()
                .fill(background)
                .border_sides(
                    [0.0, 0.0, 2.0, 0.0],
                    if chosen {
                        p.get("focus")
                    } else {
                        Color::TRANSPARENT
                    },
                )
                .hover_fill(p.get(if chosen { "selected-hover" } else { "hover" }))
                .hover_motion(Anim::INSTANT, Anim::INSTANT)
                .child(
                    row()
                        .key(key)
                        .role("tab")
                        .label(format!("{} · {}", project.name, status_label(status)))
                        .checked(chosen)
                        .focusable(true)
                        .cursor(rune::Cursor::Pointer)
                        .focus_ring(2.0, -2.0, p.get("focus"))
                        .focus_ring_radius(0.0)
                        .grow(1.0)
                        .min_w(0.0)
                        .h_full()
                        .center_y()
                        .gap(7.0)
                        .px(6.0)
                        .on_press_tx(move |s: &mut Workspace, tx| select_tab(s, id, tx))
                        .on_drag(move |s: &mut Workspace, drag: &mut Drag, tx| {
                            if drag.phase == Phase::Up
                                && !drag.cancelled()
                                && drag.window_point()[1] < TITLEBAR_HEIGHT
                                && drag.dy.abs() < 30.0
                            {
                                let offset = (drag.dx / (width + 4.0)).round() as isize;
                                if offset != 0 {
                                    s.reorder_project_tab(id, offset);
                                    tx.scroll_into_view(format!("project-tab-item-{id}"));
                                }
                            }
                        })
                        .on_middle_press(move |s: &mut Workspace, _| s.close_project(id))
                        .on_secondary_press(move |_: &mut Workspace, _, tx| {
                            let menu = PopupMenu::new()
                                .item(PopupItem::new("close", "Close tab"))
                                .item(PopupItem::new("others", "Close other project tabs"))
                                .item(PopupItem::new("right", "Close tabs to the right"))
                                .style(menu_style.clone());
                            tx.popup_menu(
                                menu,
                                menu_key.as_str(),
                                move |s: &mut Workspace, choice, _| match choice {
                                    Some("close") => s.close_project(id),
                                    Some("others") => s.close_project_tabs(id, false),
                                    Some("right") => s.close_project_tabs(id, true),
                                    _ => {}
                                },
                            );
                        })
                        .child(project_icon(state, project, p, 16.0, "project-tab-favicon"))
                        .child(
                            label(
                                &project.name,
                                STRONG,
                                p.get(if chosen { "text" } else { "muted" }),
                            )
                            .min_w(0.0)
                            .truncate(),
                        ),
                )
                .child(el().size(5.0, 5.0).fill(status_color(p, status)))
                .child(
                    chrome_button(
                        format!("project-close-{id}"),
                        &icons::X,
                        &format!("Close {} tab", project.name),
                        p,
                        true,
                        move |s, _| s.close_project(id),
                    )
                    .size(24.0, 24.0),
                ),
        );
    }

    let mut strip = row()
        .role("tablist")
        .label("Project tabs")
        .grow(1.0)
        .min_w(0.0)
        .gap(4.0)
        .center_y();
    if !state.projects.list().is_empty() {
        let home_selected = active.is_none() && state.projects.opening_empty_workspace().is_none();
        strip = strip.child(
            tab(
                "home-tab",
                "Home",
                p,
                home_selected,
                Workspace::show_projects,
            )
            .fill(p.get(if home_selected {
                "tab-active"
            } else {
                "background"
            })),
        );
    }
    if count > 0 {
        strip = strip.child(
            row()
                .key("project-tabs-viewport")
                .grow(1.0)
                .min_w(0.0)
                .h(28.0)
                .scroll_x()
                .scroll_fade(ScrollFade::strength(TAB_EDGE_FADE).linear())
                .scroll_margin(TAB_EDGE_FADE)
                .on_layout_tx(|s: &mut Workspace, _, tx| {
                    if let Some(id) = s.projects.active() {
                        tx.scroll_into_view(format!("project-tab-item-{id}"));
                    }
                })
                .child(tabs),
        );
    }
    let menu_style = popup_style(p);
    row()
        .key("desktop-navigation")
        .h(TITLEBAR_HEIGHT)
        .w_full()
        .center_y()
        .gap(6.0)
        .pr(insets.trailing + 10.0)
        .pl(insets.leading + 10.0)
        .fill(p.get("background"))
        .border_sides([0.0, 0.0, 1.0, 0.0], p.get("line"))
        .window_drag()
        .child(strip)
        .child(chrome_button(
            "project-tab-list",
            &icons::CARET_DOWN,
            "All project tabs",
            p,
            count > 0,
            move |s, tx| open_tab_list(s, tx, menu_style.clone()),
        ))
        .child(chrome_button(
            "new-project-tab",
            &icons::PLUS,
            "New tab",
            p,
            state.projects.can_manage(),
            |s, _| s.new_project_tab(),
        ))
}

fn select_tab(state: &mut Workspace, id: u64, tx: &mut Tx) {
    state.open_project(id);
    tx.scroll_into_view(format!("project-tab-item-{id}"));
}

pub(super) fn chrome_button(
    key: impl Into<String>,
    glyph: &'static Icon,
    name: &str,
    p: &Palette,
    enabled: bool,
    action: impl Fn(&mut Workspace, &mut Tx) + 'static,
) -> El {
    let control = row()
        .key(key.into())
        .role("button")
        .label(name)
        .size(28.0, 28.0)
        .center()
        .focusable(enabled)
        .disabled(!enabled)
        .focus_ring(2.0, -2.0, p.get("focus"))
        .focus_ring_radius(0.0)
        .child(rune::icon(glyph, 16.0).color(p.get(if enabled { "muted" } else { "tab-idle" })));
    if enabled {
        control
            .cursor(rune::Cursor::Pointer)
            .hover_fill(p.get("hover"))
            .hover_motion(Anim::INSTANT, Anim::INSTANT)
            .on_press_tx(action)
    } else {
        control
    }
}

pub(super) fn popup_style(p: &Palette) -> PopupMenuStyle {
    PopupMenuStyle::new()
        .font_family("Inter")
        .font_size(13.0)
        .padding(MENU_INSET)
        .corner_radius(0.0)
        .item_corner_radius(0.0)
        .background(p.get("panel-raised"))
        .text(p.get("text"))
        .muted(p.get("muted"))
        .separator(p.get("line-strong"))
        .highlight(p.get("menu-hover"))
}

fn open_tab_list(state: &mut Workspace, tx: &mut Tx, menu_style: PopupMenuStyle) {
    let menu = PopupMenu::picker(
        state.projects.tabs().iter().filter_map(|id| {
            state
                .projects
                .list()
                .iter()
                .find(|project| project.id == *id)
                .map(|project| (id.to_string(), project.name.clone()))
        }),
        &state
            .projects
            .active()
            .map(|id| id.to_string())
            .unwrap_or_default(),
    )
    .style(menu_style);
    tx.popup_menu(
        menu,
        "project-tab-list",
        |s: &mut Workspace, selected, tx| {
            if let Some(id) = selected.and_then(|id| id.parse().ok()) {
                select_tab(s, id, tx);
            }
        },
    );
}

fn project_icon(state: &Workspace, project: &Project, p: &Palette, size: f32, key: &str) -> El {
    if let Some(pixels) = state.projects.favicon(project.id) {
        el().key(format!("{key}-{}", project.id))
            .size(size, size)
            .pixels_fit(pixels, rune::SurfaceFit::Fit)
    } else {
        rune::icon(
            if project.website.is_empty() {
                &icons::DESKTOP
            } else {
                &icons::GLOBE
            },
            size,
        )
        .color(p.get("project-text"))
    }
}

pub(super) fn home(state: &Workspace, p: &Palette) -> El {
    let page = col()
        .w_full()
        .max_w(820.0)
        .gap(16.0)
        .px(24.0)
        .py(40.0)
        .child(label(
            "Projects",
            TextStyle::new(26.0, 560.0).lh(32.0),
            p.get("text"),
        ))
        .child(
            row()
                .key("open-website")
                .w_full()
                .center_y()
                .gap(CONTROL_GAP)
                .child(
                    input(
                        "project-website",
                        "Website URL",
                        "example.com or localhost:3000",
                        p,
                        &state.projects.website,
                        |s| &mut s.projects.website,
                        Workspace::open_website,
                    )
                    .h(TOOLBAR_CONTROL_HEIGHT)
                    .grow(1.0),
                )
                .child(
                    button(
                        "open-website-submit",
                        if state.projects.opening_site() {
                            "Opening…"
                        } else {
                            "Open workspace"
                        },
                        p,
                        state.projects.can_manage()
                            && !state.projects.website.text.trim().is_empty(),
                        true,
                        |s, tx| {
                            s.open_website();
                            if let Some(id) = s.projects.active() {
                                tx.scroll_into_view(format!("project-tab-item-{id}"));
                            }
                        },
                    )
                    .h(TOOLBAR_CONTROL_HEIGHT),
                ),
        );
    let mut projects = panel_surface(col(), p)
        .key("home-projects")
        .role("group")
        .label("Projects")
        .w_full()
        .child(
            project_columns(
                el(),
                label("Workspace", SMALL, p.get("muted")).key("home-workspace-heading"),
                label("Crawl status", SMALL, p.get("muted")).key("home-status-heading"),
                hidden_workspaces(state, p),
            )
            .h(36.0)
            .fill(p.get("panel-raised")),
        )
        .child(rule(p));
    for project in state
        .projects
        .list()
        .iter()
        .rev()
        .filter(|project| state.projects.home_visible(project.id))
    {
        projects = projects.child(project_row(state, project, p));
    }
    let page = page.child(projects);
    col()
        .key("projects-home")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .child(
            col()
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .scroll(ScrollSpec::default())
                .child(row().w_full().justify_center().child(page)),
        )
        .child(
            footer_row(p)
                .key("home-footer")
                .child(spacer())
                .child(theme_button(state, p)),
        )
}

fn hidden_workspaces(state: &Workspace, p: &Palette) -> El {
    let mut hidden = state
        .projects
        .list()
        .iter()
        .rev()
        .filter(|project| state.projects.is_hidden(project.id))
        .peekable();
    if hidden.peek().is_none() {
        return el();
    }
    let menu = PopupMenu::picker(
        hidden.map(|project| (project.id.to_string(), project.name.clone())),
        "",
    )
    .style(popup_style(p));
    row().justify_end().child(
        form_select(dropdown_button(
            "home-hidden-workspaces",
            "Hidden workspaces",
            p,
            state.projects.can_manage(),
            move |_, tx| {
                tx.popup_menu(
                    menu.clone(),
                    "home-hidden-workspaces",
                    |s: &mut Workspace, picked, _| {
                        if let Some(id) = picked.and_then(|id| id.parse().ok()) {
                            s.restore_hidden_workspace(id);
                        }
                    },
                )
            },
        ))
        .label("Restore a hidden workspace")
        .has_popup(rune::HasPopup::Menu),
    )
}

fn project_row(state: &Workspace, project: &Project, p: &Palette) -> El {
    let id = project.id;
    let (status, completed) = state.project_status(id);
    let opened = state.projects.tabs().contains(&id);
    let cleaning = state.projects.cleanup_pending(id);
    let actions_key = format!("home-project-actions-{id}");
    let actions = PopupMenu::new()
        .item(PopupItem::new("clear-cache", "Clear cache"))
        .item(PopupItem::new("clear-crawls", "Clear crawl data…"))
        .item(PopupItem::new("delete-workspace", "Delete workspace…"))
        .style(popup_style(p));
    let mut caption = if project.website.is_empty() {
        "Local workspace".to_owned()
    } else {
        project.website.clone()
    };
    if completed > 0 {
        caption = format!("{caption} · {completed} crawled");
    }
    let icon = row()
        .h(PROJECT_ICON_SIZE)
        .center()
        .fill(p.get("selected"))
        .child(project_icon(
            state,
            project,
            p,
            20.0,
            "project-home-favicon",
        ));
    let name = col()
        .key(format!("home-workspace-name-{id}"))
        .gap(4.0)
        .child(label(&project.name, TextStyle::new(14.0, 560.0), p.get("text")).truncate())
        .child(label(caption, SMALL, p.get("muted")).truncate());
    let status = row()
        .key(format!("home-crawl-status-{id}"))
        .gap(6.0)
        .center_y()
        .child(el().size(6.0, 6.0).fill(status_color(p, status)))
        .child(label(status_label(status), SMALL, p.get("muted")));
    let enabled = state.projects.can_manage() && !cleaning;
    let actions_row = row()
        .gap(CONTROL_GAP)
        .center_y()
        .child(
            button(
                format!("home-project-{id}"),
                if opened { "Switch to tab" } else { "Open" },
                p,
                enabled,
                false,
                move |s, tx| {
                    s.open_project(id);
                    tx.scroll_into_view(format!("project-tab-item-{id}"));
                },
            )
            .label(format!("Open {}", project.name))
            .w(PROJECT_OPEN_WIDTH)
            .h(PROJECT_ACTION_SIZE),
        )
        .child(
            chrome_button(
                actions_key.clone(),
                &icons::DOTS_THREE,
                "Workspace actions",
                p,
                enabled,
                move |_, tx| {
                    tx.popup_menu(
                        actions.clone(),
                        &actions_key,
                        move |s: &mut Workspace, picked, _| match picked {
                            Some("clear-cache") => s.clear_home_cache(id),
                            Some("clear-crawls") => s.projects.cleanup_project = Some(id),
                            Some("delete-workspace") => s.projects.delete_project = Some(id),
                            _ => {}
                        },
                    );
                },
            )
            .size(PROJECT_ACTION_SIZE, PROJECT_ACTION_SIZE)
            .has_popup(rune::HasPopup::Menu),
        );
    col()
        .w_full()
        .child(project_columns(icon, name, status, actions_row).h(56.0))
        .child(rule(p))
}
