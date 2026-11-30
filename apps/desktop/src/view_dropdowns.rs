use crate::view::{
    BODY, GROUPS, MENU_INSET, MENU_ITEM_HEIGHT, Palette, dropdown_button, filters, icons, label,
    popover_surface, rule, subnav_control,
};
use crate::workspace::{Workspace, field};
use rune::{Align, El, HasPopup, Key, ScrollSpec, Side, Tx, col, el, row};

#[derive(Clone, Copy)]
pub(in crate::view) enum ResultsMenu {
    Analysis,
    Filter,
    Columns,
}

impl ResultsMenu {
    const ALL: [Self; 3] = [Self::Analysis, Self::Filter, Self::Columns];

    fn anchor(self) -> &'static str {
        match self {
            Self::Analysis => "analysis-group",
            Self::Filter => "result-filter",
            Self::Columns => "columns",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Analysis => "group-menu",
            Self::Filter => "filter-choices",
            Self::Columns => "column-picker",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Analysis => "Analysis group",
            Self::Filter => "Result filter",
            Self::Columns => "Visible columns",
        }
    }

    fn open(self, state: &Workspace) -> bool {
        match self {
            Self::Analysis => state.group_menu,
            Self::Filter => state.filter_menu,
            Self::Columns => state.column_menu,
        }
    }

    fn dismiss(self, state: &mut Workspace, tx: &mut Tx) {
        match self {
            Self::Analysis => state.group_menu = false,
            Self::Filter => state.filter_menu = false,
            Self::Columns => state.column_menu = false,
        }
        tx.return_focus(self.anchor(), true);
        tx.instant();
    }

    fn toggle(self, state: &mut Workspace, tx: &mut Tx) {
        if self.open(state) {
            self.dismiss(state, tx);
            return;
        }

        state.group_menu = matches!(self, Self::Analysis);
        state.filter_menu = matches!(self, Self::Filter);
        state.column_menu = matches!(self, Self::Columns);
        tx.instant();
        let initial = match self {
            Self::Analysis => format!("group-{}", state.group),
            Self::Filter if state.view == "issues" => state
                .issue_rule
                .as_deref()
                .filter(|rule| {
                    state
                        .issue_groups
                        .iter()
                        .any(|group| field(group, "ruleId") == *rule)
                })
                .map_or_else(
                    || "issue-filter-all".into(),
                    |rule| format!("issue-filter-{rule}"),
                ),
            Self::Filter => format!("filter-{}", state.filter),
            Self::Columns => {
                let visible_count = state.visible_columns().len();
                state
                    .table_columns()
                    .into_iter()
                    .find(|column| visible_count > 1 || state.hidden_columns.contains(&column.key))
                    .map_or_else(
                        || "close-columns".into(),
                        |column| format!("column-{}", column.key),
                    )
            }
        };
        tx.focus(initial.clone(), true);
        tx.scroll_into_view_in(self.key(), initial);
    }

    pub(in crate::view) fn trigger(
        self,
        state: &Workspace,
        title: &str,
        p: &Palette,
        enabled: bool,
    ) -> El {
        let trigger = dropdown_button(self.anchor(), title, p, enabled, move |s, tx| {
            self.toggle(s, tx)
        });
        if matches!(self, Self::Analysis | Self::Filter) {
            subnav_control(trigger, p)
        } else {
            trigger
        }
        .has_popup(HasPopup::Menu)
        .expanded(self.open(state))
        .controls(self.key())
        .on_key(move |s: &mut Workspace, ev, tx| {
            if enabled && !tx.key_repeat() && matches!(ev.key, Key::Down | Key::Up | Key::Enter) {
                self.toggle(s, tx);
                return true;
            }
            false
        })
    }

    fn rows(self, state: &Workspace, p: &Palette) -> Vec<El> {
        match self {
            Self::Analysis => GROUPS
                .iter()
                .enumerate()
                .map(|(index, &(name, tabs))| {
                    menu_row(
                        format!("group-{index}"),
                        name,
                        state.group == index,
                        true,
                        p,
                        move |s, tx| {
                            if s.group != index {
                                s.choose_view(index, tabs[0]);
                            }
                            self.dismiss(s, tx);
                        },
                    )
                })
                .collect(),
            Self::Filter if state.view == "issues" => {
                let all = menu_row(
                    "issue-filter-all".into(),
                    "All issues",
                    state.issue_rule.is_none(),
                    true,
                    p,
                    move |s, tx| {
                        s.filter_issue(None);
                        self.dismiss(s, tx);
                    },
                );
                let mut rules: Vec<(&str, &str, u64)> = Vec::new();
                for group in &state.issue_groups {
                    let rule = field(group, "ruleId");
                    let count = group["count"].as_u64().unwrap_or(0);
                    if let Some((_, _, total)) = rules.iter_mut().find(|(id, _, _)| *id == rule) {
                        *total += count;
                    } else {
                        rules.push((rule, field(group, "title"), count));
                    }
                }
                rules.sort_by_key(|(_, _, count)| std::cmp::Reverse(*count));
                std::iter::once(all)
                    .chain(rules.into_iter().map(|(rule, title, count)| {
                        let selected = state.issue_rule.as_deref() == Some(rule);
                        let rule = rule.to_owned();
                        menu_row(
                            format!("issue-filter-{rule}"),
                            &format!("{title} ({count})"),
                            selected,
                            true,
                            p,
                            move |s, tx| {
                                s.filter_issue(Some(rule.clone()));
                                self.dismiss(s, tx);
                            },
                        )
                    }))
                    .collect()
            }
            Self::Filter => {
                let choices = if state.custom_view() {
                    state
                        .rule_filters
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                } else {
                    filters(state.view).collect()
                };
                choices
                    .into_iter()
                    .map(|filter| {
                        let value = filter.to_owned();
                        menu_row(
                            format!("filter-{filter}"),
                            filter,
                            state.filter == filter,
                            true,
                            p,
                            move |s, tx| {
                                if s.filter != value {
                                    s.set_filter(&value);
                                }
                                self.dismiss(s, tx);
                            },
                        )
                    })
                    .collect()
            }
            Self::Columns => {
                let visible_count = state.visible_columns().len();
                state
                    .table_columns()
                    .into_iter()
                    .map(|column| {
                        let checked = !state.hidden_columns.contains(&column.key);
                        menu_row(
                            format!("column-{}", column.key),
                            &column.name,
                            checked,
                            !checked || visible_count > 1,
                            p,
                            move |s, tx| {
                                s.toggle_column(&column.key);
                                tx.instant();
                            },
                        )
                        .role("menuitemcheckbox")
                    })
                    .collect()
            }
        }
    }

    pub(super) fn overlay(shell: El, state: &Workspace, p: &Palette) -> El {
        let Some(menu) = Self::ALL.into_iter().find(|menu| menu.open(state)) else {
            return shell;
        };
        let width = match menu {
            Self::Analysis => 214.0,
            Self::Filter => 276.0,
            Self::Columns => 272.0,
        };
        let items = menu.rows(state, p);
        let columns = matches!(menu, Self::Columns);
        let list_height = (items.len() as f32 * MENU_ITEM_HEIGHT).min(320.0);
        let align = if columns { Align::End } else { Align::Start };
        let mut popup = popover_surface(col(), p)
            .key(menu.key())
            .role("menu")
            .label(menu.label())
            .focus_group()
            .modal_tx(true, move |s: &mut Workspace, tx| menu.dismiss(s, tx))
            .modal_wheel_outside(true)
            .instant_changes()
            .anchored_fit(menu.anchor(), Side::Bottom, align, 4.0)
            .w(width)
            .min_h(0.0)
            .border_layout()
            .padding(MENU_INSET)
            .child(
                col()
                    .w_full()
                    .h(list_height)
                    .min_h(0.0)
                    .shrink()
                    .scroll(ScrollSpec::default())
                    .child(col().w_full().children(items)),
            );
        if columns {
            popup = popup.child(rule(p)).child(
                menu_row(
                    "close-columns".into(),
                    "Done",
                    false,
                    true,
                    p,
                    move |s, tx| menu.dismiss(s, tx),
                )
                .role("menuitem"),
            );
        }

        shell.child(popup)
    }
}

fn menu_row(
    key: String,
    name: &str,
    checked: bool,
    enabled: bool,
    p: &Palette,
    action: impl Fn(&mut Workspace, &mut Tx) + 'static,
) -> El {
    let mut item = row()
        .key(key)
        .role("menuitemradio")
        .label(name)
        .checked(checked)
        .disabled(!enabled)
        .focusable(enabled)
        .h(MENU_ITEM_HEIGHT)
        .w_full()
        .center_y()
        .gap(8.0)
        .px(7.0)
        .child(if checked {
            rune::icon(&icons::CHECK, 14.0).color(p.get(if enabled { "accent" } else { "muted" }))
        } else {
            el().size(14.0, 14.0)
        })
        .child(
            label(name, BODY, p.get(if enabled { "text" } else { "muted" }))
                .min_w(0.0)
                .truncate(),
        );
    if enabled {
        item = item
            .cursor(rune::Cursor::Pointer)
            .focus_highlight(p.get("menu-hover"))
            .on_press_tx(action);
    }
    item
}
