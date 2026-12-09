use std::collections::BTreeMap;
use std::path::Path;

use zellij_plugin_kit::core::badges::{self, Badges};
use zellij_plugin_kit::core::event::Event as Ev;
use zellij_plugin_kit::core::popup::popup_config;
use zellij_plugin_kit::infrastructure::host::{Pane, PluginDef};
use zellij_plugin_kit::infrastructure::translate_pipe;
use zellij_tile::prelude::*;

use crate::core::cmd::Cmd;
use crate::core::model::{attach_places, sessions_from, Fold, Group, LiveSession, Repos, SavedFolds, SavedRepos, SavedSidebar, SessionTab};
use crate::core::roles::{bar::Bar, daemon::Daemon, view::View, Mode, Popup};
use crate::core::{pipes, Incoming, Outgoing};

/// 設定の `mode` から役を作る。浮動メニューは内容と呼び出し元が要る。
pub fn build(mode: Mode, config: &BTreeMap<String, String>) -> Option<Box<dyn Pane<Cmd, Incoming, Outgoing>>> {
    Some(match mode {
        Mode::View => Box::new(View::new(config)),
        Mode::Daemon => Box::<Daemon>::default(),
        Mode::Bar => Box::<Bar>::default(),
        Mode::Popup => {
            let (spec, origin) = popup_config(config)?;
            Box::new(Popup::new(spec, origin))
        }
    })
}

fn subscriptions(mode: Mode) -> Vec<EventType> {
    let mut events = vec![EventType::PermissionRequestResult];
    match mode {
        // ModeUpdate は、git の場所を保存するセッションの名前を知るため
        Mode::Daemon => events.extend([
            EventType::ModeUpdate,
            EventType::TabUpdate,
            EventType::PaneUpdate,
            EventType::Timer,
            EventType::RunCommandResult,
            EventType::CwdChanged,
        ]),
        Mode::View => events.extend([
            EventType::TabUpdate,
            EventType::PaneUpdate,
            EventType::ModeUpdate,
            EventType::SessionUpdate,
            EventType::Timer,
            EventType::RunCommandResult,
            EventType::Key,
            EventType::Mouse,
        ]),
        Mode::Bar => events.push(EventType::ModeUpdate),
        // 浮動メニューはコマンドを走らせない（項目はコマンドを持たない）ので、キーとマウスだけを受ける
        Mode::Popup => events.extend([EventType::Key, EventType::Mouse]),
    }
    events
}

/// 開き具合の保存先。`/cache` は同じ plugin の全 view・全セッションで共有され、残る（`/data` は view ごとで消える）。
const CACHE_DIR: &str = "/cache";
const FOLDS_FILE: &str = "folds.json";
/// サイドバーの開閉（`SavedSidebar`）。keybind を受けたアクティブなタブの view が書き、全 view が起動時に読む。
const SIDEBAR_FILE: &str = "sidebar.json";
/// セッションごとの git の場所（`SavedRepos`）。各セッションの daemon が自分の分を書き、view と起動し直した daemon が読む。
const PLACES_FILE: &str = "places.json";

/// 保存した開き具合を読む。ファイルがなくても、読めなくても `None`。
fn read_saved_folds(dir: &Path) -> Option<SavedFolds> {
    serde_json::from_str(&std::fs::read_to_string(dir.join(FOLDS_FILE)).ok()?).ok()
}

/// 保存したサイドバーの開閉を読む。ファイルがなくても、読めなくても `None`（開いたまま）。
fn read_saved_sidebar(dir: &Path) -> Option<SavedSidebar> {
    serde_json::from_str(&std::fs::read_to_string(dir.join(SIDEBAR_FILE)).ok()?).ok()
}

/// 起動時に役へ渡すもの。view には、前の開き具合を番号 0 の初期値として、サイドバーの開閉も渡す。
/// セッション内で配られる新しい開き具合があれば、そちらが勝つ。
/// Zellij はセッションに入るたびに plugin を起動し直す。view と daemon には前に分かった git の場所も渡し、問い直すあいだも同じ形で描く
fn on_load_from(mode: Mode, dir: &Path) -> Vec<crate::core::Ev> {
    let mut events = Vec::new();
    if mode == Mode::View {
        events.extend(read_saved_folds(dir).map(|saved| Ev::Ext(Incoming::SavedFolds(saved))));
        events.extend(read_saved_sidebar(dir).map(|saved| Ev::Ext(Incoming::SavedSidebar(saved))));
    }
    if matches!(mode, Mode::View | Mode::Daemon) {
        events.push(Ev::Ext(Incoming::SavedPlaces(read_saved_places(dir))));
    }
    events
}

/// 一時ファイルに書いてから改名して、読む側が書きかけを見ないようにする。失敗は無視する。
/// 一時ファイル名は `tag`（zellij の pid、client id、plugin id）ごとに分け、同時に書く view が互いの一時ファイルを壊さないようにする。
/// plugin id はサーバー内で、client どうしで共有されるので、plugin id だけでは足りない。
fn write_file(dir: &Path, file: &str, json: &str, tag: &str) {
    let tmp = dir.join(format!("{file}.tmp.{tag}"));
    if std::fs::write(&tmp, json).is_ok() {
        let _ = std::fs::rename(&tmp, dir.join(file));
    }
}

fn write_saved_folds(dir: &Path, json: &str, tag: &str) {
    write_file(dir, FOLDS_FILE, json, tag);
}

fn write_saved_sidebar(dir: &Path, saved: SavedSidebar, tag: &str) {
    write_file(dir, SIDEBAR_FILE, &serde_json::to_string(&saved).unwrap_or_default(), tag);
}

/// 保存したセッションごとの git の場所を読む。ファイルがなくても、読めなくても空。
fn read_saved_places(dir: &Path) -> SavedRepos {
    std::fs::read_to_string(dir.join(PLACES_FILE)).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

/// 保存済みの場所を読み直して、`change` で変えて書く。ほかのセッションの daemon が書いた分は残す。変わらなければ書かない。
/// 開き具合と違い、git の場所は問い直せば分かるものなので、読めない内容は空として上書きする。
fn merge_places(dir: &Path, tag: &str, change: impl FnOnce(&mut SavedRepos) -> bool) {
    let mut saved = read_saved_places(dir);
    if change(&mut saved) {
        write_file(dir, PLACES_FILE, &serde_json::to_string(&saved).unwrap_or_default(), tag);
    }
}

/// `session` の内容を置き換える。場所も知らされた cwd もなければ、そのセッションの分を消す。
fn save_places(dir: &Path, session: &str, repos: Repos, tag: &str) {
    merge_places(dir, tag, |saved| {
        let before = saved.get(session).cloned();
        if repos == Repos::default() {
            saved.remove(session);
        } else {
            saved.insert(session.to_string(), repos);
        }
        saved.get(session) != before.as_ref()
    });
}

/// セッションの場所を忘れる。
fn forget_places(dir: &Path, names: &[String], tag: &str) {
    merge_places(dir, tag, |saved| {
        let before = saved.len();
        for name in names {
            saved.remove(name);
        }
        saved.len() != before
    });
}

/// 書き足すために読む。ファイルがなければ空の内容、あるのに読めなければ `None`（壊れた内容を空として上書きしない）。
fn load_for_merge(dir: &Path) -> Option<SavedFolds> {
    match std::fs::read_to_string(dir.join(FOLDS_FILE)) {
        Ok(text) => serde_json::from_str(&text).ok(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(SavedFolds::default()),
        Err(_) => None,
    }
}

/// 保存済みの内容を読み直して、`change` で 1 件だけ変えて書く。ほかの view が書いた内容を、古い内容で上書きしない。
/// 変わらなければ書かない。読めない内容のときも書かない。
fn merge_into_file(dir: &Path, tag: &str, change: impl FnOnce(&mut SavedFolds) -> bool) {
    let Some(mut saved) = load_for_merge(dir) else { return };
    if change(&mut saved) {
        write_saved_folds(dir, &serde_json::to_string(&saved).unwrap_or_default(), tag);
    }
}

/// 自分の操作で `name` の開き具合を変えたことを足す。
fn set_fold_in_file(dir: &Path, name: &str, fold: Fold, tag: &str) {
    merge_into_file(dir, tag, |saved| saved.set_fold(name, fold));
}

/// 消えたセッションの名前を忘れる。
fn forget_in_file(dir: &Path, names: &[String], tag: &str) {
    merge_into_file(dir, tag, |saved| saved.forget(names));
}

/// 一時ファイル名に付ける印。plugin id はサーバー内の番号で client どうしで共有されるので、pid と client id も入れる。
fn writer_tag() -> String {
    let ids = get_plugin_ids();
    format!("{}-{}-{}", ids.zellij_pid, ids.client_id, ids.plugin_id)
}

/// Zellij のセッションの一覧を、グループと他のセッションのタブにする。
fn sessions_of(sessions: &[SessionInfo]) -> (Vec<Group>, BTreeMap<String, Vec<SessionTab>>) {
    let live: Vec<LiveSession> = sessions
        .iter()
        .map(|session| LiveSession {
            name: session.name.clone(),
            current: session.is_current_session,
            tabs: session
                .tabs
                .iter()
                .map(|tab| SessionTab {
                    position: tab.position,
                    tab_id: tab.tab_id as u64,
                    name: tab.name.clone(),
                    active: tab.active,
                    place: None,
                })
                .collect(),
        })
        .collect();
    sessions_from(&live)
}

fn translate_own(event: &Event) -> Option<Ev<crate::core::cmd::Cmd, Incoming>> {
    match event {
        // 終わったセッション（第 2 引数）は読まない。復活は使わない
        Event::SessionUpdate(sessions, _) => {
            let (groups, tabs) = sessions_of(sessions);
            let clients = sessions.iter().find(|session| session.is_current_session).map(|session| session.connected_clients);
            Some(Ev::Ext(Incoming::Sessions { groups, tabs, clients }))
        }
        Event::CwdChanged(PaneId::Terminal(pane_id), cwd, _) => Some(Ev::Ext(Incoming::Cwd { pane_id: *pane_id, cwd: cwd.clone() })),
        _ => None,
    }
}

fn translate_pipe_own(name: &str, payload: Option<&str>) -> Option<crate::core::Ev> {
    match name {
        badges::PIPE => payload.and_then(|p| serde_json::from_str::<Badges>(p).ok()).map(|b| Ev::Ext(Incoming::Badges(b))),
        pipes::REPOS => payload.and_then(|p| serde_json::from_str::<Repos>(p).ok()).map(|repos| Ev::Ext(Incoming::Repos(repos))),
        pipes::SIDEBAR => payload.and_then(|p| serde_json::from_str(p).ok()).map(|saved| Ev::Ext(Incoming::Sidebar(saved))),
        pipes::FOLDS => payload.and_then(|p| serde_json::from_str(p).ok()).map(|folds| Ev::Ext(Incoming::Folds(folds))),
        pipes::SESSIONS => payload
            .and_then(|p| serde_json::from_str::<(Vec<Group>, BTreeMap<String, Vec<SessionTab>>)>(p).ok())
            .map(|(groups, tabs)| Ev::Ext(Incoming::SessionPush { groups, tabs })),
        name => translate_pipe(name, payload),
    }
}

/// kit が実行しない、このプラグインの効果を実行する。答えがあれば、役に渡すイベントで返す。
fn run(out: Outgoing) -> Option<crate::core::Ev> {
    match out {
        Outgoing::QueryCwd { pane_id } => get_pane_cwd(PaneId::Terminal(pane_id)).ok().map(|cwd| Ev::Ext(Incoming::Cwd { pane_id, cwd })),
        Outgoing::Push { to, name, json } => {
            to.into_iter().for_each(|id| zellij_plugin_kit::infrastructure::send(id, name, Some(json.clone())));
            None
        }
        Outgoing::SetFold { name, fold } => {
            set_fold_in_file(Path::new(CACHE_DIR), &name, fold, &writer_tag());
            None
        }
        Outgoing::SaveSidebar { collapsed } => {
            write_saved_sidebar(Path::new(CACHE_DIR), SavedSidebar { collapsed }, &writer_tag());
            None
        }
        Outgoing::ForgetFolds { names } => {
            forget_in_file(Path::new(CACHE_DIR), &names, &writer_tag());
            None
        }
        Outgoing::SavePlaces { session, repos } => {
            save_places(Path::new(CACHE_DIR), &session, repos, &writer_tag());
            None
        }
        Outgoing::QuerySession => {
            let current = get_session_list().ok().and_then(|snapshot| snapshot.live_sessions.into_iter().find(|s| s.is_current_session));
            current.map(|session| Ev::Ext(Incoming::CurrentSession(session.name)))
        }
        Outgoing::ForgetPlaces { names } => {
            forget_places(Path::new(CACHE_DIR), &names, &writer_tag());
            None
        }
        // 他のセッションのタブには、そのセッションの daemon が保存した git の場所を付ける。
        // 走査のたびに保存内容（`SavedPlaces`）も view に渡したいが、`run` が返せるイベントは 1 つなので、今は渡していない
        Outgoing::RefreshSessions => Some(Ev::Ext(match get_session_list() {
            Ok(snapshot) => {
                let places = read_saved_places(Path::new(CACHE_DIR));
                let (groups, mut tabs) = sessions_of(&snapshot.live_sessions);
                attach_places(&mut tabs, &places);
                Incoming::SessionScan { groups, tabs }
            }
            Err(_) => Incoming::SessionScanFailed,
        })),
        Outgoing::SwitchSessionWithLayout { name, cwd, layout } => {
            switch_session_with_layout(Some(&name), LayoutInfo::File(layout, LayoutMetadata::default()), cwd);
            None
        }
        // 答えられなかったペインは入れない（知らされた cwd があれば、view がそちらで判断する）
        Outgoing::QueryPaneCwds { root, pane_ids, force } => {
            let cwds = pane_ids.into_iter().filter_map(|id| get_pane_cwd(PaneId::Terminal(id)).ok().map(|cwd| (id, cwd))).collect();
            Some(Ev::Ext(Incoming::PaneCwds { root, cwds, force }))
        }
        Outgoing::ClosePanes { pane_ids } => {
            for id in pane_ids {
                close_terminal_pane(id);
            }
            None
        }
    }
}

/// zellij-workspaces のホストでの違い。ホストそのものは kit の `Host<Workspaces>`。
pub struct Workspaces;

impl PluginDef for Workspaces {
    type Cmd = Cmd;
    type In = Incoming;
    type Out = Outgoing;
    type Mode = Mode;

    fn mode(value: Option<&str>) -> Mode {
        Mode::from_config(value)
    }

    fn build(mode: Mode, config: &BTreeMap<String, String>) -> Option<Box<dyn Pane<Cmd, Incoming, Outgoing>>> {
        build(mode, config)
    }

    fn subscriptions(mode: Mode) -> Vec<EventType> {
        subscriptions(mode)
    }

    fn is_popup(mode: Mode) -> bool {
        mode == Mode::Popup
    }

    fn on_load(mode: Mode) -> Vec<crate::core::Ev> {
        on_load_from(mode, Path::new(CACHE_DIR))
    }

    fn translate_own(event: &Event) -> Option<crate::core::Ev> {
        translate_own(event)
    }

    fn translate_pipe_own(name: &str, payload: Option<&str>) -> Option<crate::core::Ev> {
        translate_pipe_own(name, payload)
    }

    fn run(out: Outgoing) -> Option<crate::core::Ev> {
        run(out)
    }
}

#[cfg(test)]
mod tests {
    use zellij_plugin_kit::core::event::SidebarCmd;

    use super::*;
    use crate::core::model::Place;

    #[test]
    fn the_view_listens_to_the_panes_the_sessions_the_timer_the_command_results_and_the_input() {
        assert_eq!(
            subscriptions(Mode::View),
            [
                EventType::PermissionRequestResult,
                EventType::TabUpdate,
                EventType::PaneUpdate,
                EventType::ModeUpdate,
                EventType::SessionUpdate,
                EventType::Timer,
                EventType::RunCommandResult,
                EventType::Key,
                EventType::Mouse,
            ]
        );
    }

    #[test]
    fn the_popup_listens_only_to_the_keys_and_the_mouse() {
        assert_eq!(subscriptions(Mode::Popup), [EventType::PermissionRequestResult, EventType::Key, EventType::Mouse]);
    }

    #[test]
    fn every_mode_asks_for_the_permission_and_only_the_popup_closes_when_it_is_denied() {
        let modes = [Mode::View, Mode::Daemon, Mode::Bar, Mode::Popup];
        assert_eq!(modes.map(Workspaces::inert), [false; 4]);
        assert_eq!(modes.map(Workspaces::is_popup), [false, false, false, true]);
        // git や zellij の失敗の理由は stderr から読む（stdout から読む理由はない）
        assert!(Workspaces::JSON_ERROR.is_none());
    }

    #[test]
    fn only_the_view_starts_from_the_saved_folds_and_sidebar_and_the_view_and_the_daemon_from_the_saved_places() {
        let dir = tempfile::tempdir().unwrap();
        let no_places = Ev::Ext(Incoming::SavedPlaces(SavedRepos::default()));
        assert_eq!(on_load_from(Mode::View, dir.path()), std::slice::from_ref(&no_places), "no file yet");
        let saved = SavedFolds { closed: ["a".to_string()].into() };
        write_saved_folds(dir.path(), &serde_json::to_string(&saved).unwrap(), "7");
        assert_eq!(on_load_from(Mode::View, dir.path()), [Ev::Ext(Incoming::SavedFolds(saved.clone())), no_places.clone()]);
        write_saved_sidebar(dir.path(), SavedSidebar { collapsed: true }, "7");
        assert_eq!(
            on_load_from(Mode::View, dir.path()),
            [Ev::Ext(Incoming::SavedFolds(saved)), Ev::Ext(Incoming::SavedSidebar(SavedSidebar { collapsed: true })), no_places.clone()]
        );
        assert_eq!(on_load_from(Mode::Daemon, dir.path()), [no_places]);
        for mode in [Mode::Bar, Mode::Popup] {
            assert!(on_load_from(mode, dir.path()).is_empty(), "{mode:?}");
        }
        let repos = Repos { places: BTreeMap::from([(1, Place { repo: "/r/a".into(), worktree: None })]) };
        save_places(dir.path(), "s", repos.clone(), "7");
        assert_eq!(on_load_from(Mode::Daemon, dir.path()), [Ev::Ext(Incoming::SavedPlaces(BTreeMap::from([("s".to_string(), repos)])))]);
    }

    #[test]
    fn badges_and_repos_sent_through_pipes_are_read_and_a_message_without_a_body_is_ignored() {
        let badges = Badges { source: "agents".into(), tabs: BTreeMap::from([(2, "●".to_string())]), bar: "1●".into() };
        let json = serde_json::to_string(&badges).unwrap();
        assert_eq!(translate_pipe_own(badges::PIPE, Some(&json)), Some(Ev::Ext(Incoming::Badges(badges))));
        assert_eq!(translate_pipe_own(badges::PIPE, None), None, "a message without a body is ignored");
        assert_eq!(translate_pipe_own(badges::PIPE, Some("nonsense")), None);
        let places = BTreeMap::from([
            (3, Place { repo: "/r/a".into(), worktree: None }),
            (4, Place { repo: "/r/a".into(), worktree: Some("/t/feat".into()) }),
        ]);
        let repos = Repos { places: places.clone() };
        let json = serde_json::to_string(&repos).unwrap();
        assert_eq!(translate_pipe_own(pipes::REPOS, Some(&json)), Some(Ev::Ext(Incoming::Repos(repos.clone()))));
        assert_eq!(translate_pipe_own(pipes::REPOS, Some(r#"{"3":"/r/a"}"#)), None, "the old shape is not read");
        let only_places = serde_json::to_string(&places).unwrap();
        assert_eq!(translate_pipe_own(pipes::REPOS, Some(&only_places)), None, "nor the places without their key");
        let with_told = r#"{"places":{},"overrides":{"10":"/t/feat"}}"#;
        assert_eq!(translate_pipe_own(pipes::REPOS, Some(with_told)), Some(Ev::Ext(Incoming::Repos(Repos::default()))), "an old daemon's told cwds are dropped");
        assert_eq!(translate_pipe_own("keybind", Some("collapse")), Some(Ev::Sidebar(SidebarCmd::Collapse)));
        let folds = crate::core::model::Folds { seq: 2, closed: std::collections::BTreeSet::from(["main".to_string()]), ..Default::default() };
        let json = serde_json::to_string(&folds).unwrap();
        assert_eq!(translate_pipe_own(pipes::FOLDS, Some(&json)), Some(Ev::Ext(Incoming::Folds(folds))));
        assert_eq!(translate_pipe_own(pipes::FOLDS, Some("nonsense")), None);
        let sidebar = |body: &str| translate_pipe_own(pipes::SIDEBAR, Some(body));
        assert_eq!(sidebar(r#"{"collapsed":true}"#), Some(Ev::Ext(Incoming::Sidebar(SavedSidebar { collapsed: true }))));
        assert_eq!(sidebar(r#"{"collapsed":false}"#), Some(Ev::Ext(Incoming::Sidebar(SavedSidebar { collapsed: false }))));
        for broken in ["nonsense", "{}", r#"{"collapsed":"yes"}"#] {
            assert_eq!(sidebar(broken), None, "{broken}");
        }
        assert_eq!(translate_pipe_own(pipes::SIDEBAR, None), None);
        let listing = (vec![Group { name: "a".into(), current: true }], BTreeMap::new());
        let json = serde_json::to_string(&listing).unwrap();
        assert_eq!(
            translate_pipe_own(pipes::SESSIONS, Some(&json)),
            Some(Ev::Ext(Incoming::SessionPush { groups: listing.0, tabs: listing.1 }))
        );
        assert_eq!(translate_pipe_own(pipes::SESSIONS, Some("nonsense")), None);
    }

    #[test]
    fn a_message_on_the_retired_cwd_pipe_is_ignored() {
        for body in [r#"{"pane":4,"cwd":"/w/a"}"#, r#"{"pane":4,"cwd":null}"#] {
            assert_eq!(translate_pipe_own("workspaces-cwd", Some(body)), None, "{body}");
        }
    }

    #[test]
    fn a_changed_directory_of_a_terminal_is_reported_and_other_panes_are_not() {
        let changed = Event::CwdChanged(PaneId::Terminal(4), "/w/a".into(), vec![]);
        assert_eq!(translate_own(&changed), Some(Ev::Ext(Incoming::Cwd { pane_id: 4, cwd: "/w/a".into() })));
        assert_eq!(translate_own(&Event::CwdChanged(PaneId::Plugin(4), "/w/a".into(), vec![])), None);
    }

    #[test]
    fn a_session_update_becomes_the_groups_and_the_tabs_of_the_other_live_sessions_and_the_exited_ones_are_not_read() {
        let tab = |position, tab_id, name: &str, active| TabInfo { position, tab_id, name: name.into(), active, ..Default::default() };
        let session = |name: &str, current, secs, tabs| SessionInfo {
            name: name.into(),
            is_current_session: current,
            creation_time: std::time::Duration::from_secs(secs),
            tabs,
            ..Default::default()
        };
        let update = Event::SessionUpdate(
            vec![session("b", false, 9, vec![tab(0, 4, "x", true)]), session("a", true, 3, vec![tab(0, 1, "t", true)])],
            // 終わったセッション（復活できるもの）は、木に出さない
            vec![("old".into(), std::time::Duration::from_secs(1)), ("b".into(), std::time::Duration::from_secs(1))],
        );
        let Some(Ev::Ext(Incoming::Sessions { groups, tabs, clients })) = translate_own(&update) else { panic!("not translated") };
        assert_eq!(clients, Some(0), "the audience of the current session is carried along");
        let marks: Vec<_> = groups.iter().map(|g| (g.name.as_str(), g.current)).collect();
        assert_eq!(marks, [("a", true), ("b", false)]);
        assert_eq!(tabs.keys().collect::<Vec<_>>(), ["b"]);
        assert_eq!(tabs["b"], [SessionTab { position: 0, tab_id: 4, name: "x".into(), active: true, place: None }]);
    }

    #[test]
    fn the_saved_folds_are_written_whole_read_back_and_a_missing_or_broken_file_is_nothing() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_saved_folds(dir.path()), None, "no file yet");
        let saved = SavedFolds { closed: ["b".to_string()].into() };
        write_saved_folds(dir.path(), &serde_json::to_string(&saved).unwrap(), "7");
        assert_eq!(read_saved_folds(dir.path()), Some(saved));
        // 古い形（`open` と `visited` がある）は、`closed` だけを読む
        write_saved_folds(dir.path(), r#"{"open":["a"],"closed":["b"],"visited":["c"]}"#, "7");
        assert_eq!(read_saved_folds(dir.path()), Some(SavedFolds { closed: ["b".to_string()].into() }));
        assert!(!dir.path().join("folds.json.tmp.7").exists(), "the temporary file is renamed away");
        write_saved_folds(dir.path(), "nonsense", "7");
        assert_eq!(read_saved_folds(dir.path()), None, "a broken file is ignored");
        write_saved_folds(&dir.path().join("missing"), "{}", "7");
    }

    #[test]
    fn forgetting_names_merges_into_what_is_in_the_file() {
        let dir = tempfile::tempdir().unwrap();
        // 別の view が書いた内容から、消すだけ
        let other = SavedFolds { closed: ["a".to_string(), "y".to_string()].into() };
        write_saved_folds(dir.path(), &serde_json::to_string(&other).unwrap(), "2");
        forget_in_file(dir.path(), &["a".to_string(), "x".to_string()], "1");
        assert_eq!(read_saved_folds(dir.path()), Some(SavedFolds { closed: ["y".to_string()].into() }));
    }

    #[test]
    fn the_sidebar_state_is_written_whole_read_back_and_a_missing_or_broken_file_is_nothing() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_saved_sidebar(dir.path()), None, "no file yet");
        write_saved_sidebar(dir.path(), SavedSidebar { collapsed: true }, "7");
        assert_eq!(std::fs::read_to_string(dir.path().join("sidebar.json")).unwrap(), r#"{"collapsed":true}"#);
        assert_eq!(read_saved_sidebar(dir.path()), Some(SavedSidebar { collapsed: true }));
        assert!(!dir.path().join("sidebar.json.tmp.7").exists(), "the temporary file is renamed away");
        write_saved_sidebar(dir.path(), SavedSidebar { collapsed: false }, "8");
        assert_eq!(read_saved_sidebar(dir.path()), Some(SavedSidebar { collapsed: false }));
        for broken in ["nonsense", "{}"] {
            std::fs::write(dir.path().join(SIDEBAR_FILE), broken).unwrap();
            assert_eq!(read_saved_sidebar(dir.path()), None, "{broken}");
        }
    }

    #[test]
    fn each_session_replaces_only_its_own_places_and_a_session_without_any_or_forgotten_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let place = |repo: &str| Place { repo: repo.into(), worktree: None };
        let repos = |id, repo: &str| Repos { places: BTreeMap::from([(id, place(repo))]) };
        assert!(read_saved_places(dir.path()).is_empty(), "no file yet");
        save_places(dir.path(), "a", repos(1, "/r/a"), "t");
        save_places(dir.path(), "b", repos(1, "/r/b"), "t");
        let replaced = repos(2, "/r/x");
        save_places(dir.path(), "a", replaced.clone(), "t");
        let saved = read_saved_places(dir.path());
        assert_eq!(saved["a"], replaced, "the session's own places are replaced");
        assert_eq!(saved["b"], repos(1, "/r/b"), "the other session's are kept");
        assert!(!dir.path().join("places.json.tmp.t").exists(), "the temporary file is renamed away");
        save_places(dir.path(), "b", Repos::default(), "t");
        assert_eq!(read_saved_places(dir.path()).keys().collect::<Vec<_>>(), ["a"]);
        forget_places(dir.path(), &["a".to_string(), "zzz".to_string()], "t");
        assert!(read_saved_places(dir.path()).is_empty());

        // 壊れた内容は空として読み、上書きする（git に問い直せば分かる）
        std::fs::write(dir.path().join(PLACES_FILE), "nonsense").unwrap();
        assert!(read_saved_places(dir.path()).is_empty());
        save_places(dir.path(), "a", repos(1, "/r/a"), "t");
        assert_eq!(read_saved_places(dir.path()).len(), 1);

        // 古い形（知らされた cwd の `overrides` がある）は、`places` だけを読む
        let old = r#"{"a":{"places":{"1":{"repo":"/r/a","worktree":null}},"overrides":{"7":"/t/x"}}}"#;
        std::fs::write(dir.path().join(PLACES_FILE), old).unwrap();
        assert_eq!(read_saved_places(dir.path()), BTreeMap::from([("a".to_string(), repos(1, "/r/a"))]));
    }

    #[test]
    fn a_fold_is_merged_into_the_file_and_a_file_that_cannot_be_read_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        set_fold_in_file(dir.path(), "a", Fold::Closed, "t");
        assert_eq!(read_saved_folds(dir.path()), Some(SavedFolds { closed: ["a".to_string()].into() }));
        set_fold_in_file(dir.path(), "b", Fold::Closed, "t");
        set_fold_in_file(dir.path(), "a", Fold::Open, "t");
        assert_eq!(read_saved_folds(dir.path()), Some(SavedFolds { closed: ["b".to_string()].into() }));

        // 壊れた内容は空として読んで上書きしない
        std::fs::write(dir.path().join(FOLDS_FILE), "nonsense").unwrap();
        set_fold_in_file(dir.path(), "a", Fold::Closed, "t");
        forget_in_file(dir.path(), &["a".to_string()], "t");
        assert_eq!(std::fs::read_to_string(dir.path().join(FOLDS_FILE)).unwrap(), "nonsense");
    }
}
