#![allow(dead_code)]

use zellij_plugin_kit::testing::{panes, place, plugin, tabs, terminal, Screen};
use zellij_workspaces::core::model::{Group, SessionTab};
use zellij_workspaces::core::roles::view::View;
use zellij_workspaces::core::roles::view::{ARROW_CLOSED, ARROW_OPEN, PAD_COLS};
use zellij_workspaces::core::{Ev, Fx, Incoming};
use zellij_workspaces::presentation::roles::view::{REPO_ICON, TAB_ICON, WORKTREE_ICON};

use zellij_plugin_kit::core::event::Event;
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::presentation::Draw;

/// 描かれた画面。アイコン（Nerd Font の字は、読んでも見分けがつかない）と今のタブの棒を、テストが読める字に置き換える:
/// 左端の余白は落とす。開いた矢印は `▼`、畳んだ矢印は `▶`、リポジトリのアイコンは消し、worktree のアイコンは `⎇`、タブのアイコンはアクティブなタブ（左端の棒 `▌` か foam のアイコンがある行）なら `◆`、それ以外は `◇`。
/// 色（帯やカーソル）は `raw` と `selected` に残るので、それは別のテストで見る。
pub fn screen<C, I, O>(role: &mut (impl Role<C, I, O> + Draw), rows: usize, cols: usize) -> Screen {
    let mut shown = zellij_plugin_kit::testing::screen(role, rows, cols);
    let foam_icon = format!("{}{TAB_ICON}", zellij_plugin_kit::presentation::palette::fg(zellij_plugin_kit::presentation::palette::FOAM));
    for (line, raw) in shown.lines.iter_mut().zip(&shown.raw) {
        // 今のタブは左端の棒、他のセッションのアクティブなタブは foam のアイコン
        let active = line.starts_with('\u{258c}') || raw.contains(&foam_icon);
        let tab_mark = if active { "\u{25c6} " } else { "\u{25c7} " };
        // 左端の余白（`PAD_COLS` 桁）は、テストの読みやすさのために落とす。今のタブでは、余白の桁が棒になっている
        let unpadded: String = line.chars().skip(PAD_COLS).collect();
        *line = unpadded
            .replace(TAB_ICON, tab_mark)
            .replace(ARROW_OPEN, "\u{25bc} ")
            .replace(ARROW_CLOSED, "\u{25b6} ")
            .replace(REPO_ICON, "")
            .replace(WORKTREE_ICON, "\u{2387} ");
    }
    shown
}

pub const URL: &str = "file:/x/zellij-workspaces.wasm";

pub fn arrange(view: &mut View, active: u64) -> Vec<Fx> {
    let mut own = plugin(9, URL);
    own.y = 1;
    place(
        view,
        "main",
        9,
        tabs(active),
        panes(vec![
            (0, vec![own, terminal(10, 32, 0, true)]),
            (1, vec![terminal(11, 32, 0, false)]),
            (2, vec![terminal(12, 32, 0, false)]),
        ]),
    )
}

/// 走査（`RefreshSessions`）の結果の `Incoming::SessionScan`。`groups` は（名前、今のセッションか、終わったか）、
/// `tabs` は他のセッションのタブ（名前、（タブ id、タブ名）の並び）。
pub fn sessions(groups: &[(&str, bool, bool)], tabs: &[(&str, &[(u64, &str)])]) -> Ev {
    match session_update(groups, tabs) {
        Event::Ext(Incoming::Sessions { groups, tabs }) => Event::Ext(Incoming::SessionScan { groups, tabs }),
        other => other,
    }
}

/// サーバーが持つ一覧の `SessionUpdate` から作る `Incoming::Sessions`。引数は `sessions` と同じ。
pub fn session_update(groups: &[(&str, bool, bool)], tabs: &[(&str, &[(u64, &str)])]) -> Ev {
    Event::Ext(Incoming::Sessions {
        groups: groups.iter().map(|(name, current, exited)| Group { name: name.to_string(), current: *current, exited: *exited }).collect(),
        tabs: tabs
            .iter()
            .map(|(session, tabs)| {
                let tabs = tabs
                    .iter()
                    .enumerate()
                    .map(|(position, (tab_id, name))| SessionTab {
                        position,
                        tab_id: *tab_id,
                        name: name.to_string(),
                        active: position == 0,
                        place: None,
                    })
                    .collect();
                (session.to_string(), tabs)
            })
            .collect(),
    })
}

/// 今のセッション `main` と、生きている `other`（タブ `remote` が 1 つ）。
pub fn standard_sessions() -> Ev {
    sessions(&[("main", true, false), ("other", false, false)], &[("other", &[(9, "remote")])])
}

/// 今のセッション `main` と、終わった `other`。
pub fn exited_other() -> Ev {
    sessions(&[("main", true, false), ("other", false, true)], &[])
}

pub fn running(view: View, active: u64) -> View {
    let mut view = view;
    view.handle(Event::Granted);
    arrange(&mut view, active);
    view.handle(standard_sessions());
    view
}
