//! The branch menu of the status bar, ported from Postino: telaio's searchable menu filled with
//! the branches of `telaio_git_ui::branches`, the View history, New branch, Pull, Push and Fetch actions, a submenu
//! per branch and the "Create branch" row. The rows are rebuilt when the branches change, never in
//! render.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use telaio_ui::components::{
    MenuAction, MenuGroup, MenuHeader, MenuRow, SearchableMenuEvent, SearchableMenuState,
    SubmenuEntry, SubmenuItem,
};

use crate::actions::hints;
use crate::theme::PaletteExt;
use telaio_git_ui::branches::{BranchRow, branch_groups, header_detail, local_names};

use super::super::root::AppView;
use super::branches::CheckoutTarget;

/// The prefix of a branch row's id; the rest is the branch name.
const ROW_PREFIX: &str = "branch:";
/// The id of the "Create branch" row.
const CREATE_ROW: &str = "create";

/// What the submenu closure needs to know, shared with the menu and updated on every rebuild.
#[derive(Default)]
pub(crate) struct MenuContext {
    /// The checked out branch.
    current: String,
    /// The local branch names, so "Create branch" is not offered for one that exists.
    locals: Vec<String>,
    /// The remote branch names, whose submenu cannot rename or delete.
    remotes: Vec<String>,
}

/// The items of a branch's submenu, in order. The menu reports the index of the chosen one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SubmenuAction {
    Checkout,
    NewBranchFrom,
    Rename,
    Delete,
}

const SUBMENU: [SubmenuAction; 4] = [
    SubmenuAction::Checkout,
    SubmenuAction::NewBranchFrom,
    SubmenuAction::Rename,
    SubmenuAction::Delete,
];

/// The shortcut that creates a branch from the search text, as the menu's hint shows it.
#[cfg(target_os = "macos")]
const CREATE_SHORTCUT: &str = "\u{2318}\u{21b5}";
#[cfg(not(target_os = "macos"))]
const CREATE_SHORTCUT: &str = "Ctrl+\u{21b5}";

/// Builds the menu's state, once per window.
pub(crate) fn new_branch_menu(
    context: Rc<RefCell<MenuContext>>,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> Entity<SearchableMenuState> {
    let submenu_context = context.clone();
    let create_context = context;
    let menu = cx.new(|cx| {
        SearchableMenuState::new(window, cx)
            .placeholder(t!("git.menu.search"))
            .empty_message(t!("git.menu.empty"))
            // The 1.3.0 design (#159): the UI font, rows of one line, the actions as rows and the
            // current branch in a header.
            .ui_font(true)
            .compact_rows(true)
            .action_rows(true)
            .hints([
                (
                    "\u{21b5}".to_string(),
                    t!("git.menu.hint_checkout").into_owned(),
                ),
                (
                    "\u{2192}".to_string(),
                    t!("git.menu.hint_more").into_owned(),
                ),
                (
                    CREATE_SHORTCUT.to_string(),
                    t!("git.menu.hint_create").into_owned(),
                ),
            ])
            .submenu(move |row| submenu(&submenu_context.borrow(), row))
            .create_row(move |query| create_row(&create_context.borrow(), query))
    });
    cx.subscribe_in(
        &menu,
        window,
        |view, _, event: &SearchableMenuEvent, window, cx| {
            view.on_branch_menu_event(event, window, cx);
        },
    )
    .detach();
    menu
}

/// The submenu of `row`.
fn submenu(context: &MenuContext, row: &MenuRow) -> Vec<SubmenuEntry> {
    let Some(name) = row.id.strip_prefix(ROW_PREFIX) else {
        return Vec::new();
    };
    let remote = context.remotes.iter().any(|remote| remote == name);
    let current = name == context.current;
    let item = |action: SubmenuAction| {
        let (label, icon) = match action {
            SubmenuAction::Checkout => (t!("git.menu.checkout").into_owned(), IconName::GitBranch),
            SubmenuAction::NewBranchFrom => (
                t!("git.menu.new_from", name = name).into_owned(),
                IconName::Plus,
            ),
            SubmenuAction::Rename => (t!("git.menu.rename").into_owned(), IconName::Pencil),
            SubmenuAction::Delete => (t!("common.delete").into_owned(), IconName::Trash),
        };
        let disabled = match action {
            SubmenuAction::Checkout => current,
            SubmenuAction::Rename => remote,
            SubmenuAction::Delete => remote || current,
            SubmenuAction::NewBranchFrom => false,
        };
        SubmenuEntry::item(
            SubmenuItem::new(label)
                .icon(icon)
                .danger(action == SubmenuAction::Delete)
                .disabled(disabled),
        )
    };
    vec![
        item(SubmenuAction::Checkout),
        item(SubmenuAction::NewBranchFrom),
        SubmenuEntry::Separator,
        item(SubmenuAction::Rename),
        item(SubmenuAction::Delete),
    ]
}

/// "Create branch <query>", unless a local branch has that name.
fn create_row(context: &MenuContext, query: &str) -> Option<MenuRow> {
    let name = query.trim();
    if name.is_empty() || context.locals.iter().any(|local| local == name) {
        return None;
    }
    Some(
        MenuRow::new(
            CREATE_ROW,
            t!(
                "git.menu.create",
                name = name,
                from = context.current.as_str()
            )
            .into_owned(),
            IconName::Plus,
        )
        .search_text("")
        .meta(CREATE_SHORTCUT.to_string()),
    )
}

impl AppView {
    /// Rebuilds the menu's rows and actions from the branches read last.
    pub(crate) fn rebuild_branch_menu(&mut self, cx: &mut Context<Self>) {
        let (list, current, upstream_status) = {
            let git = &self.git.read(cx).state;
            (
                git.branches.clone(),
                git.branch_label(),
                git.status()
                    .map(|(_, status)| (status.upstream.clone(), status.ahead, status.behind)),
            )
        };
        let Some(list) = list else {
            return;
        };
        let palette = cx.palette();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs() as i64);
        let groups = branch_groups(&list.branches, &list.recent, now);
        {
            let mut context = self.branch_menu_context.borrow_mut();
            context.current = current.clone().unwrap_or_default();
            context.locals = local_names(&list.branches)
                .into_iter()
                .map(str::to_string)
                .collect();
            context.remotes = groups
                .iter()
                .flat_map(|group| group.rows.iter())
                .filter(|row| row.remote)
                .map(|row| row.name.clone())
                .collect();
        }
        let row = |branch: &BranchRow| {
            let icon = if branch.current {
                IconName::Check
            } else if branch.remote {
                IconName::Cloud
            } else {
                IconName::GitBranch
            };
            let mut row = MenuRow::new(
                format!("{ROW_PREFIX}{}", branch.name),
                branch.name.clone(),
                icon,
            )
            // Hidden in the menu's rows of one line, still searched.
            .subtitle(branch.subtitle.clone())
            .meta(branch.age.clone());
            if branch.current {
                row = row
                    .icon_color(palette.accent_text)
                    .title_color(palette.accent_text);
            }
            if !branch.sync.is_empty() {
                row = row.badge(branch.sync.clone());
            }
            row
        };
        let groups: Vec<MenuGroup> = groups
            .iter()
            .map(|group| MenuGroup::new(group.kind.label(), group.rows.iter().map(row)))
            .collect();
        let (ahead, behind) = upstream_status
            .as_ref()
            .map_or((0, 0), |(_, ahead, behind)| (*ahead, *behind));
        let mut push =
            MenuAction::new("push", t!("git.menu.push"), IconName::ArrowUp).shortcut(hints::PUSH);
        if ahead > 0 {
            push = push.badge(ahead.to_string());
        }
        // The commits to pull, as Push shows the ones to push (Postino #274).
        let mut pull =
            MenuAction::new("pull", t!("git.menu.pull"), IconName::ArrowDown).shortcut(hints::PULL);
        if behind > 0 {
            pull = pull.badge(behind.to_string());
        }
        let actions = [
            pull,
            push,
            MenuAction::new("fetch", t!("git.menu.fetch"), IconName::RefreshCw),
            MenuAction::new(
                "new",
                format!("{}\u{2026}", t!("git.menu.new_branch")),
                IconName::Plus,
            )
            .shortcut(hints::NEW_BRANCH),
            MenuAction::new("history", t!("git.menu.history"), IconName::GitGraph),
        ];
        // The current branch heads the menu: what there is to push and pull, its upstream and
        // its last commit.
        let header = current.map(|name| {
            let upstream = upstream_status
                .as_ref()
                .and_then(|(upstream, _, _)| upstream.clone());
            let head = list.branches.iter().find(|branch| branch.is_head);
            let mut header = MenuHeader::new(IconName::GitBranch, name);
            if upstream.is_some() {
                header = header
                    .stat(
                        IconName::ArrowUp,
                        t!("git.menu.to_push", count = ahead).into_owned(),
                    )
                    .stat(IconName::ArrowDown, behind.to_string());
            }
            let detail = header_detail(upstream.as_deref(), head, now);
            if !detail.is_empty() {
                header = header.detail(detail);
            }
            header
        });
        self.branch_menu.update(cx, |menu, cx| {
            menu.set_groups(groups, cx);
            menu.set_actions(actions.into(), cx);
            menu.set_header(header, cx);
        });
    }

    /// What the menu reports.
    fn on_branch_menu_event(
        &mut self,
        event: &SearchableMenuEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.git.read(cx).state.branch_label();
        match event {
            SearchableMenuEvent::Activate(id) if id.as_ref() == CREATE_ROW => {
                let query = self.branch_menu.read(cx).query().trim().to_string();
                self.git
                    .update(cx, |git, cx| git.create_branch(query, None, window, cx));
            }
            SearchableMenuEvent::Activate(id) => {
                if let Some(name) = id.strip_prefix(ROW_PREFIX)
                    && Some(name) != current.as_deref()
                {
                    self.git.update(cx, |git, cx| {
                        git.request_checkout(CheckoutTarget::Branch(name.to_string()), window, cx)
                    });
                }
            }
            SearchableMenuEvent::Secondary(query) => {
                let name = query.trim().to_string();
                let exists = self.branch_menu_context.borrow().locals.contains(&name);
                if exists {
                    // The branch is already there: go to it instead of failing to create it.
                    if Some(name.as_str()) != current.as_deref() {
                        self.git.update(cx, |git, cx| {
                            git.request_checkout(CheckoutTarget::Branch(name), window, cx)
                        });
                    }
                } else if !name.is_empty() {
                    self.git
                        .update(cx, |git, cx| git.create_branch(name, None, window, cx));
                }
            }
            SearchableMenuEvent::Action(id) => match id.as_ref() {
                "history" => self.open_git_history(window, cx),
                "new" => self.git.update(cx, |git, cx| {
                    git.new_branch_dialog(None, String::new(), window, cx)
                }),
                "pull" => self.git.update(cx, |git, cx| git.pull(false, window, cx)),
                "push" => self.git.update(cx, |git, cx| {
                    let confirm = git.config().confirm_push;
                    git.start_push(confirm, window, cx)
                }),
                "fetch" => self.git.update(cx, |git, cx| git.fetch(false, window, cx)),
                _ => {}
            },
            SearchableMenuEvent::SubmenuItem(id, index) => {
                let (Some(name), Some(action)) = (id.strip_prefix(ROW_PREFIX), SUBMENU.get(*index))
                else {
                    return;
                };
                let name = name.to_string();
                match action {
                    SubmenuAction::Checkout => {
                        self.git.update(cx, |git, cx| {
                            git.request_checkout(CheckoutTarget::Branch(name), window, cx)
                        });
                    }
                    SubmenuAction::NewBranchFrom => {
                        self.git.update(cx, |git, cx| {
                            git.new_branch_dialog(Some(name), String::new(), window, cx)
                        });
                    }
                    SubmenuAction::Rename => self
                        .git
                        .update(cx, |git, cx| git.rename_branch_dialog(name, window, cx)),
                    SubmenuAction::Delete => self
                        .git
                        .update(cx, |git, cx| git.delete_branch_dialog(name, window, cx)),
                }
            }
            SearchableMenuEvent::Toggle(_) | SearchableMenuEvent::Dismiss => {}
        }
    }
}
