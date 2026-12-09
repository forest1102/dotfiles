#![allow(dead_code)]

use zellij_plugin_kit::testing::{panes, place, plugin, tabs, terminal, Screen};
use zellij_workspaces::core::agents::{AgentState, Observation};
use zellij_workspaces::core::cmd::Cmd;
use zellij_workspaces::core::model::{Group, SavedFolds, SessionTab};
use zellij_workspaces::core::roles::view::{split_height, View};
use zellij_workspaces::core::roles::view::{ARROW_CLOSED, ARROW_OPEN, PAD_COLS};
use zellij_workspaces::core::{Ev, Fx, Incoming};
use zellij_workspaces::infrastructure::Workspaces;
use zellij_workspaces::presentation::roles::view::{REPO_ICON, TAB_ICON, WORKTREE_ICON};

use zellij_plugin_kit::core::event::{Event, Key, SidebarCmd};
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::presentation::Draw;

/// 描かれた画面。アイコン（Nerd Font の字は、読んでも見分けがつかない）と今のタブの棒を、テストが読める字に置き換える:
/// 左端の余白は落とす（余白のある行だけ。木の行と一覧の Claude の行）。開いた矢印は `▼`、畳んだ矢印は `▶`、リポジトリのアイコンは消し、worktree のアイコンは `⎇`、タブのアイコンはアクティブなタブ（左端の棒 `▌` か foam のアイコンがある行）なら `◆`、それ以外は `◇`。
/// 色（帯やカーソル）は `raw` と `selected` に残るので、それは別のテストで見る。
pub fn screen<C, I, O>(role: &mut (impl Role<C, I, O> + Draw), rows: usize, cols: usize) -> Screen {
    let mut shown = zellij_plugin_kit::testing::screen(role, rows, cols);
    let foam_icon = format!("{}{TAB_ICON}", zellij_plugin_kit::presentation::palette::fg(zellij_plugin_kit::presentation::palette::FOAM));
    for (line, raw) in shown.lines.iter_mut().zip(&shown.raw) {
        // 今のタブは左端の棒、他のセッションのアクティブなタブは foam のアイコン
        let active = line.starts_with('\u{258c}') || raw.contains(&foam_icon);
        let tab_mark = if active { "\u{25c6} " } else { "\u{25c7} " };
        // 左端の余白（`PAD_COLS` 桁）は、テストの読みやすさのために落とす。今のタブでは、余白の桁が棒になっている。
        // 余白のない行（区切りの線）はそのまま。一覧の Claude の行にも余白があるので、落ちる（余白は `raw` の描画で確かめる）
        let padded = line.starts_with([' ', '\u{258c}']);
        let unpadded: String = line.chars().skip(if padded { PAD_COLS } else { 0 }).collect();
        *line = unpadded
            .replace(TAB_ICON, tab_mark)
            .replace(ARROW_OPEN, "\u{25bc} ")
            .replace(ARROW_CLOSED, "\u{25b6} ")
            .replace(REPO_ICON, "")
            .replace(WORKTREE_ICON, "\u{2387} ");
    }
    shown
}

/// 木の領域がちょうど `rows` 行になるペインの高さ（0 は不明のまま）。
pub fn pane_height_for_tree(rows: usize) -> usize {
    if rows == 0 {
        return 0;
    }
    (1..).find(|height| split_height(*height).is_some_and(|split| split.tree == rows)).expect("some height gives the tree this many rows")
}

/// 木の領域がちょうど `rows` 行になる高さのペインを描き、木の領域の行だけを返す。行の番号は、ペインの行と同じ。
/// 区切りの線と一覧は、`screen` で見る。
pub fn tree_screen<C, I, O>(role: &mut (impl Role<C, I, O> + Draw), rows: usize, cols: usize) -> Screen {
    let mut shown = screen(role, pane_height_for_tree(rows), cols);
    if rows > 0 {
        shown.lines.truncate(rows);
        shown.raw.truncate(rows);
        shown.selected.retain(|line| *line < rows);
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

/// 走査（`RefreshSessions`）の結果の `Incoming::SessionScan`。`groups` は（名前、今のセッションか）、
/// `tabs` は他のセッションのタブ（名前、（タブ id、タブ名）の並び）。
pub fn sessions(groups: &[(&str, bool)], tabs: &[(&str, &[(u64, &str)])]) -> Ev {
    match session_update(groups, tabs) {
        Event::Ext(Incoming::Sessions { groups, tabs, .. }) => Event::Ext(Incoming::SessionScan { groups, tabs }),
        other => other,
    }
}

/// サーバーが持つ一覧の `SessionUpdate` から作る `Incoming::Sessions`。引数は `sessions` と同じ。
pub fn session_update(groups: &[(&str, bool)], tabs: &[(&str, &[(u64, &str)])]) -> Ev {
    Event::Ext(Incoming::Sessions {
        groups: groups.iter().map(|(name, current)| Group { name: name.to_string(), current: *current }).collect(),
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
        clients: None,
    })
}

/// 今のセッション `main` と、生きている `other`（タブ `remote` が 1 つ）。
pub fn standard_sessions() -> Ev {
    sessions(&[("main", true), ("other", false)], &[("other", &[(9, "remote")])])
}

/// 前の起動で畳んであった `other` を、起動時に読んだ保存内容として届ける。group は、畳んでいなければどのセッションでも開いて見える。
/// 多くのテストは `other` が畳まれた木から始める（開いた木は、それを確かめるテストが自分で作る）。
pub fn fold_other(view: &mut View) {
    view.handle(Event::Ext(Incoming::SavedFolds(SavedFolds { closed: ["other".to_string()].into() })));
}

/// `standard_sessions` が届いた、動き始めたサイドバー。`other` は畳まれている（`fold_other`）。
pub fn running(view: View, active: u64) -> View {
    let mut view = view;
    view.handle(Event::Granted);
    arrange(&mut view, active);
    fold_other(&mut view);
    view.handle(standard_sessions());
    view
}

/// `focus` の keybind でフォーカスを借りる。選択は、木の今のタブの行から始まる。
pub fn focus(view: &mut View) -> Vec<Fx> {
    view.handle(Event::Sidebar(SidebarCmd::Focus))
}

/// フォーカスを借りて、選択を木の最初の選べる行（`Groups`）まで上げる。
pub fn focus_top(view: &mut View) {
    focus(view);
    for _ in 0..60 {
        view.handle(Event::Key(Key::Up));
    }
}

/// 時計を `ms`（UNIX ミリ秒）にする。
pub fn clock(view: &mut View, ms: u64) {
    let layout = view.layout_mut();
    layout.now_ms = ms;
}

/// 一覧の Claude 1 つ。ペイン `pane_id` はタブ `tab_id` の中にあり、ディレクトリ（一覧の行の場所）はペインの番号で決まる。
pub fn agent(session: &str, tab_id: u64, pane_id: u32, state: AgentState) -> Observation {
    Observation {
        zellij_session: session.into(),
        tab_id,
        tab_name: format!("tab{tab_id}"),
        pane_id,
        cwd: format!("/work/proj{pane_id}").into(),
        state,
        title: String::new(),
    }
}

/// `zellij action list-panes --all --json` の出力。`agents` のうち `session` のものが Claude のペインで、ほかに Claude でないペインが 2 つ入る。
pub fn panes_json(session: &str, agents: &[Observation]) -> String {
    let mut panes: Vec<serde_json::Value> = agents
        .iter()
        .filter(|agent| agent.zellij_session == session)
        .map(|agent| {
            serde_json::json!({
                "id": agent.pane_id, "is_plugin": false, "title": agent.title, "pane_command": "/bin/claude --continue",
                "pane_cwd": agent.cwd, "tab_id": agent.tab_id, "tab_name": agent.tab_name, "exited": false,
            })
        })
        .collect();
    panes.push(serde_json::json!({"id": 900, "is_plugin": false, "title": "zsh", "pane_command": "zsh", "tab_id": 1, "tab_name": "shell"}));
    panes.push(serde_json::json!({"id": 901, "is_plugin": true, "title": "plugin", "tab_id": 1, "tab_name": "shell"}));
    serde_json::to_string(&panes).unwrap()
}

/// 判定の規則が `state` と読む画面。
pub fn screen_for(state: AgentState) -> &'static str {
    match state {
        AgentState::Working => "✻ Pondering… (3s · esc to interrupt)\n──────────\n❯ \n──────────\n",
        AgentState::Blocked => "Do you want to proceed?\n❯ 1. Yes\n  2. No\n",
        AgentState::Idle => "old output\n──────────\n❯ \n──────────\n  ? for shortcuts\n",
        AgentState::Unknown => "user@host ~ % ls\n",
    }
}

/// 問い合わせの問い（`Fx::Run` の `ListPanes` と `DumpScreen`）。
pub fn is_ask(fx: &Fx) -> bool {
    matches!(fx, Fx::Run(Cmd::ListPanes { .. } | Cmd::DumpScreen { .. }))
}

/// 答え待ちの問いに、Zellij の代わりに答える。`may_start` なら、待っているものがなければ問い合わせを始める。
/// 返すのは、答えを受けた view が出した効果（次の段の問いは除く）。
fn answer_with(view: &mut View, may_start: bool, mut reply: impl FnMut(&Cmd) -> Result<String, String>) -> Vec<Fx> {
    if may_start && view.outstanding_asks().is_empty() {
        view.refresh_agents();
    }
    assert!(!view.outstanding_asks().is_empty(), "no query is out, so there is nothing to answer");
    let mut effects = Vec::new();
    while let Some(cmd) = view.outstanding_asks().into_iter().next() {
        let result = reply(&cmd);
        effects.extend(view.handle(Event::CmdDone { cmd, result }));
    }
    effects.retain(|fx| !is_ask(fx));
    effects
}

fn claude_reply(agents: &[Observation]) -> impl FnMut(&Cmd) -> Result<String, String> + '_ {
    move |cmd| match cmd {
        Cmd::ListPanes { session, .. } => Ok(panes_json(session, agents)),
        Cmd::DumpScreen { session, pane_id, .. } => {
            let found = agents.iter().find(|agent| agent.zellij_session == *session && agent.pane_id == *pane_id);
            Ok(screen_for(found.map_or(AgentState::Unknown, |agent| agent.state)).to_string())
        }
        other => panic!("{other:?}"),
    }
}

/// Zellij が `agents` を Claude のペインとして答える（1 段目と 2 段目の全部）。見ているセッションのうち、`agents` にないものは Claude なし。
/// 問い合わせが出ていなければ、始める。
pub fn listed(view: &mut View, agents: &[Observation]) -> Vec<Fx> {
    answer_with(view, true, claude_reply(agents))
}

/// `listed` と同じだが、問い合わせを自分では始めない（出ていなければ失敗する）。
pub fn listed_pending(view: &mut View, agents: &[Observation]) -> Vec<Fx> {
    answer_with(view, false, claude_reply(agents))
}

/// `cmd` の `RunCommandResult` を、ホストと同じ読み方（kit の `translate` と `Workspaces::JSON_ERROR`）に通した `CmdDone`。
pub fn command_result(cmd: &Cmd, code: Option<i32>, stdout: &[u8], stderr: &[u8]) -> Ev {
    zellij_plugin_kit::testing::command_result::<Workspaces>(cmd, code, stdout, stderr)
}

/// `command_result` の結果（失敗の理由は、ホストが実際に作る文字列）。
pub fn kit_result(cmd: &Cmd, code: Option<i32>, stdout: &[u8], stderr: &[u8]) -> Result<String, String> {
    match command_result(cmd, code, stdout, stderr) {
        Event::CmdDone { result, .. } => result,
        other => panic!("{other:?}"),
    }
}

/// `timeout` が時間切れで打ち切った問い（終了コード 124。stderr は空）。
pub fn timed_out(cmd: &Cmd) -> Result<String, String> {
    kit_result(cmd, Some(124), b"", b"")
}

/// `timeout -k` が kill した問い（終了コード 137。stderr は空）。
pub fn killed(cmd: &Cmd) -> Result<String, String> {
    kit_result(cmd, Some(137), b"", b"")
}

/// 1 段目がすべて時間切れになる。問い合わせが出ていなければ、始める。
pub fn timed_out_all(view: &mut View) -> Vec<Fx> {
    answer_with(view, true, timed_out)
}

/// 1 段目の問いのすべてに、`result` で答える。問い合わせが出ていなければ、始める。
pub fn answer_all(view: &mut View, result: fn(&Cmd) -> Result<String, String>) -> Vec<Fx> {
    answer_with(view, true, result)
}

/// `timed_out_all` と同じだが、問い合わせを自分では始めない。
pub fn timed_out_all_pending(view: &mut View) -> Vec<Fx> {
    answer_with(view, false, timed_out)
}

/// 1 段目がすべて失敗する（`zellij` を走らせられなかった、など）。問い合わせが出ていなければ、始める。
pub fn failed(view: &mut View, message: &str) -> Vec<Fx> {
    answer_with(view, true, |_| Err(message.to_string()))
}

/// 同じタブにバー（同じ wasm の別のペイン 8）と端末 10、もう 1 つのタブに端末 7・8 がある配置。
pub fn arrange_with_bar(view: &mut View, active: u64) -> Vec<Fx> {
    let mut own = plugin(9, URL);
    own.y = 1;
    place(
        view,
        "main",
        9,
        tabs(active),
        panes(vec![
            (0, vec![own, plugin(8, URL), terminal(10, 32, 0, true)]),
            (1, vec![terminal(7, 32, 0, false), terminal(8, 32, 5, false)]),
        ]),
    )
}

/// 一覧が空の、動き始めたサイドバー。木は今のセッション `main`（タブ 3 つ）と、畳んだ `other`。
pub fn sidebar() -> View {
    let mut view = View::default();
    view.handle(Event::Granted);
    arrange_with_bar(&mut view, 1);
    fold_other(&mut view);
    view.handle(standard_sessions());
    listed(&mut view, &[]);
    view
}

/// 一覧を届けて、描き直す。
pub fn show(view: &mut View, agents: &[Observation]) -> Vec<Fx> {
    let effects = listed(view, agents);
    screen(view, 20, 32);
    effects
}

/// 今のセッションを見ている人の数（`SessionUpdate`）。
pub fn watched(clients: usize) -> Ev {
    Event::Ext(Incoming::Sessions { groups: Vec::new(), tabs: Default::default(), clients: Some(clients) })
}
