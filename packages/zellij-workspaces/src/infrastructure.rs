use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use zellij_plugin_kit::core::badges::{self, Badges};
use zellij_plugin_kit::core::event::Event as Ev;
use zellij_plugin_kit::core::popup::popup_config;
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::infrastructure::{apply, granted_once, popup_denied, translate, translate_pipe, unix_now_ms};
use zellij_plugin_kit::presentation::Draw;
use zellij_tile::prelude::*;

use crate::core::cmd::Cmd;
use crate::core::model::{attach_places, sessions_from, Fold, Group, LiveSession, Repos, SavedFolds, SavedRepos, SessionTab};
use crate::core::roles::{bar::Bar, daemon::Daemon, popup::Popup, view::View, Mode};
use crate::core::{pipes, Incoming, Outgoing};

/// API を足すときは、Zellij の `zellij-server/src/plugins/zellij_exports.rs`（`required_permission`）の対応表で要る権限を確かめる。
const PERMISSIONS: [PermissionType; 4] = [
    PermissionType::ReadApplicationState,
    PermissionType::ChangeApplicationState,
    PermissionType::RunCommands,
    // plugin id を指定した送信（浮動メニューの結果、daemon が配るリポジトリ）に要る
    PermissionType::MessageAndLaunchOtherPlugins,
];

/// 役と、その描画。
pub trait Pane: Role<Cmd, Incoming, Outgoing> + Draw {}
impl<T: Role<Cmd, Incoming, Outgoing> + Draw> Pane for T {}

/// 設定の `mode` から役を作る。浮動メニューは内容と呼び出し元が要る。
pub fn build(mode: Mode, config: &BTreeMap<String, String>) -> Option<Box<dyn Pane>> {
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

#[derive(Default)]
pub struct Plugin {
    role: Option<Box<dyn Pane>>,
    mode: Option<Mode>,
    origin: Option<u32>,
    started: bool,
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
        // 浮動メニューはコマンドを走らせない（問い合わせの項目を持たない）ので、キーとマウスだけを受ける
        Mode::Popup => events.extend([EventType::Key, EventType::Mouse]),
    }
    events
}

/// 開き具合の保存先。`/cache` は同じ plugin の全 view・全セッションで共有され、残る（`/data` は view ごとで消える）。
const CACHE_DIR: &str = "/cache";
const FOLDS_FILE: &str = "folds.json";
/// セッションごとの git の場所と知らされた cwd（`SavedRepos`）。各セッションの daemon が自分の分を書き、view と起動し直した daemon が読む。
const PLACES_FILE: &str = "places.json";

/// 保存した開き具合を読む。ファイルがなくても、読めなくても `None`。
fn read_saved_folds(dir: &Path) -> Option<SavedFolds> {
    serde_json::from_str(&std::fs::read_to_string(dir.join(FOLDS_FILE)).ok()?).ok()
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

/// 保存したセッションごとの git の場所と知らされた cwd を読む。ファイルがなくても、読めなくても空。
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

/// `name` を、今のグループだったことのあるものとして足す。
fn mark_visited_in_file(dir: &Path, name: &str, tag: &str) {
    merge_into_file(dir, tag, |saved| saved.mark_visited(name));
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
fn sessions_of(sessions: &[SessionInfo], resurrectable: &[(String, std::time::Duration)]) -> (Vec<crate::core::model::Group>, BTreeMap<String, Vec<SessionTab>>) {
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
    let exited: Vec<String> = resurrectable.iter().map(|(name, _)| name.clone()).collect();
    sessions_from(&live, &exited)
}

fn translate_own(event: &Event) -> Option<Ev<crate::core::cmd::Cmd, Incoming>> {
    match event {
        Event::SessionUpdate(sessions, resurrectable) => {
            let (groups, tabs) = sessions_of(sessions, resurrectable);
            Some(Ev::Ext(Incoming::Sessions { groups, tabs }))
        }
        Event::CwdChanged(PaneId::Terminal(pane_id), cwd, _) => Some(Ev::Ext(Incoming::Cwd { pane_id: *pane_id, cwd: cwd.clone() })),
        _ => None,
    }
}

/// pipe `workspaces-cwd` の本文。`cwd` は、キーがあって `null` のときだけ取り消しとして読む（キーがないのは壊れた本文）。
#[derive(serde::Deserialize)]
struct CwdMessage {
    pane: u32,
    #[serde(deserialize_with = "present")]
    cwd: Option<PathBuf>,
}

/// `Option` のキーを省けなくする（`#[serde(default)]` を付けない `deserialize_with` のフィールドは、ないとエラーになる）。
fn present<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<PathBuf>, D::Error> {
    serde::Deserialize::deserialize(deserializer)
}

/// 知らされた cwd を読む。壊れた本文、相対パスは無視する。
fn told_cwd(payload: &str) -> Option<Incoming> {
    let message: CwdMessage = serde_json::from_str(payload).ok()?;
    if message.cwd.as_ref().is_some_and(|cwd| !cwd.is_absolute()) {
        return None;
    }
    Some(Incoming::CwdOverride { pane_id: message.pane, cwd: message.cwd })
}

fn translate_pipe_own(name: &str, payload: Option<&str>) -> Option<crate::core::Ev> {
    match name {
        badges::PIPE => payload.and_then(|p| serde_json::from_str::<Badges>(p).ok()).map(|b| Ev::Ext(Incoming::Badges(b))),
        pipes::REPOS => payload.and_then(|p| serde_json::from_str::<Repos>(p).ok()).map(|repos| Ev::Ext(Incoming::Repos(repos))),
        // CLI から plugin を指定せずに送られる（全 plugin に届く）。daemon も view も読む
        pipes::CWD => payload.and_then(told_cwd).map(Ev::Ext),
        pipes::FOLDS => payload.and_then(|p| serde_json::from_str(p).ok()).map(|folds| Ev::Ext(Incoming::Folds(folds))),
        pipes::SESSIONS => payload
            .and_then(|p| serde_json::from_str::<(Vec<Group>, BTreeMap<String, Vec<SessionTab>>)>(p).ok())
            .map(|(groups, tabs)| Ev::Ext(Incoming::SessionPush { groups, tabs })),
        name => translate_pipe(name, payload),
    }
}

impl Plugin {
    fn run(&mut self, effects: Vec<crate::core::Fx>) -> Vec<crate::core::Ev> {
        let mut follow_up = Vec::new();
        for effect in effects {
            match apply(effect) {
                Some(Outgoing::QueryCwd { pane_id }) => {
                    if let Ok(cwd) = get_pane_cwd(PaneId::Terminal(pane_id)) {
                        follow_up.push(Ev::Ext(Incoming::Cwd { pane_id, cwd }));
                    }
                }
                Some(Outgoing::PushRepos { to, json }) => {
                    for id in to {
                        zellij_plugin_kit::infrastructure::send(id, pipes::REPOS, Some(json.clone()));
                    }
                }
                Some(Outgoing::PushFolds { to, json }) => {
                    for id in to {
                        zellij_plugin_kit::infrastructure::send(id, pipes::FOLDS, Some(json.clone()));
                    }
                }
                Some(Outgoing::SetFold { name, fold }) => set_fold_in_file(Path::new(CACHE_DIR), &name, fold, &writer_tag()),
                Some(Outgoing::MarkVisited { name }) => mark_visited_in_file(Path::new(CACHE_DIR), &name, &writer_tag()),
                Some(Outgoing::ForgetFolds { names }) => forget_in_file(Path::new(CACHE_DIR), &names, &writer_tag()),
                Some(Outgoing::SavePlaces { session, repos }) => save_places(Path::new(CACHE_DIR), &session, repos, &writer_tag()),
                Some(Outgoing::QuerySession) => {
                    let current =
                        get_session_list().ok().and_then(|snapshot| snapshot.live_sessions.into_iter().find(|s| s.is_current_session));
                    follow_up.extend(current.map(|session| Ev::Ext(Incoming::CurrentSession(session.name))));
                }
                Some(Outgoing::ForgetPlaces { names }) => forget_places(Path::new(CACHE_DIR), &names, &writer_tag()),
                Some(Outgoing::PushSessions { to, json }) => {
                    for id in to {
                        zellij_plugin_kit::infrastructure::send(id, pipes::SESSIONS, Some(json.clone()));
                    }
                }
                // 他のセッションのタブには、そのセッションの daemon が保存した git の場所を付ける。view が忘れる名前を決められるよう、保存内容も渡す
                Some(Outgoing::RefreshSessions) => {
                    let places = read_saved_places(Path::new(CACHE_DIR));
                    follow_up.push(Ev::Ext(match get_session_list() {
                        Ok(snapshot) => {
                            let (groups, mut tabs) = sessions_of(&snapshot.live_sessions, &snapshot.resurrectable_sessions);
                            attach_places(&mut tabs, &places);
                            Incoming::SessionScan { groups, tabs }
                        }
                        Err(_) => Incoming::SessionScanFailed,
                    }));
                    follow_up.push(Ev::Ext(Incoming::SavedPlaces(places)));
                }
                Some(Outgoing::SwitchSessionWithLayout { name, cwd, layout }) => {
                    switch_session_with_layout(Some(&name), LayoutInfo::File(layout, LayoutMetadata::default()), cwd);
                }
                // 答えられなかったペインは入れない（知らされた cwd があれば、view がそちらで判断する）
                Some(Outgoing::QueryPaneCwds { root, pane_ids, force }) => {
                    let cwds = pane_ids.into_iter().filter_map(|id| get_pane_cwd(PaneId::Terminal(id)).ok().map(|cwd| (id, cwd))).collect();
                    follow_up.push(Ev::Ext(Incoming::PaneCwds { root, cwds, force }));
                }
                Some(Outgoing::ClosePanes { pane_ids }) => {
                    for id in pane_ids {
                        close_terminal_pane(id);
                    }
                }
                None => {}
            }
        }
        follow_up
    }

    fn dispatch(&mut self, event: crate::core::Ev) -> bool {
        let mut queue = vec![event];
        let mut dirty = false;
        while let Some(event) = queue.pop() {
            let Some(mut role) = self.role.take() else { return dirty };
            role.layout_mut().now = unix_now_ms() / 1000;
            let effects = role.handle(event);
            dirty |= role.take_dirty();
            self.role = Some(role);
            queue.extend(self.run(effects));
        }
        dirty
    }
}

impl ZellijPlugin for Plugin {
    fn load(&mut self, configuration: BTreeMap<String, String>) {
        let mode = Mode::from_config(configuration.get("mode").map(String::as_str));
        self.mode = Some(mode);
        self.origin = configuration.get("origin").and_then(|o| o.parse().ok());
        self.role = build(mode, &configuration);
        let Some(role) = &mut self.role else {
            close_self();
            return;
        };
        role.layout_mut().own_id = Some(get_plugin_ids().plugin_id);
        // 前の開き具合を、番号 0 の初期値として渡す。セッション内で配られる新しい内容があれば、そちらが勝つ
        if mode == Mode::View {
            if let Some(saved) = read_saved_folds(Path::new(CACHE_DIR)) {
                self.dispatch(Ev::Ext(Incoming::SavedFolds(saved)));
            }
        }
        // Zellij はセッションに入るたびに plugin を起動し直す。前に分かった git の場所を初期値にして、問い直すあいだも同じ形で描く
        if matches!(mode, Mode::View | Mode::Daemon) {
            self.dispatch(Ev::Ext(Incoming::SavedPlaces(read_saved_places(Path::new(CACHE_DIR)))));
        }
        request_permission(&PERMISSIONS);
        subscribe(&subscriptions(mode));
    }

    fn update(&mut self, event: Event) -> bool {
        if granted_once(&event, &mut self.started) {
            self.dispatch(Ev::Granted);
            return true;
        }
        if self.mode == Some(Mode::Popup) && popup_denied(&event, self.origin) {
            return false;
        }
        match translate(&event, None).or_else(|| translate_own(&event)) {
            Some(event) => self.dispatch(event),
            None => false,
        }
    }

    fn pipe(&mut self, message: PipeMessage) -> bool {
        let event = translate_pipe_own(&message.name, message.payload.as_deref());
        event.is_some_and(|event| self.dispatch(event))
    }

    fn render(&mut self, rows: usize, cols: usize) {
        // クリックの当たり判定が描画と同じ行の並びを使えるよう、描く前に大きさを役に伝える
        self.dispatch(crate::core::Ev::Resize { rows, cols });
        if let Some(role) = &self.role {
            print!("{}", role.draw(rows, cols).join("\n"));
        }
    }
}

#[cfg(test)]
mod tests {
    use zellij_plugin_kit::core::event::SidebarCmd;

    use super::*;
    use crate::core::model::Place;

    #[test]
    fn the_popup_listens_only_to_the_keys_and_the_mouse() {
        assert_eq!(subscriptions(Mode::Popup), [EventType::PermissionRequestResult, EventType::Key, EventType::Mouse]);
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
        let repos = Repos { places: places.clone(), overrides: BTreeMap::from([(10, PathBuf::from("/t/feat"))]) };
        let json = serde_json::to_string(&repos).unwrap();
        assert_eq!(translate_pipe_own(pipes::REPOS, Some(&json)), Some(Ev::Ext(Incoming::Repos(repos))));
        assert_eq!(translate_pipe_own(pipes::REPOS, Some(r#"{"3":"/r/a"}"#)), None, "the old shape is not read");
        let only_places = serde_json::to_string(&places).unwrap();
        assert_eq!(translate_pipe_own(pipes::REPOS, Some(&only_places)), None, "nor the places without the told cwds");
        assert_eq!(translate_pipe_own("keybind", Some("collapse")), Some(Ev::Sidebar(SidebarCmd::Collapse)));
        let folds = crate::core::model::Folds { seq: 2, closed: std::collections::BTreeSet::from(["main".to_string()]), ..Default::default() };
        let json = serde_json::to_string(&folds).unwrap();
        assert_eq!(translate_pipe_own(pipes::FOLDS, Some(&json)), Some(Ev::Ext(Incoming::Folds(folds))));
        assert_eq!(translate_pipe_own(pipes::FOLDS, Some("nonsense")), None);
        let listing = (vec![Group { name: "a".into(), current: true, exited: false }], BTreeMap::new());
        let json = serde_json::to_string(&listing).unwrap();
        assert_eq!(
            translate_pipe_own(pipes::SESSIONS, Some(&json)),
            Some(Ev::Ext(Incoming::SessionPush { groups: listing.0, tabs: listing.1 }))
        );
        assert_eq!(translate_pipe_own(pipes::SESSIONS, Some("nonsense")), None);
    }

    #[test]
    fn a_told_cwd_is_read_from_its_pipe_and_a_broken_body_is_ignored() {
        let told = |pane_id, cwd: Option<&str>| Some(Ev::Ext(Incoming::CwdOverride { pane_id, cwd: cwd.map(PathBuf::from) }));
        assert_eq!(translate_pipe_own(pipes::CWD, Some(r#"{"pane":4,"cwd":"/w/a"}"#)), told(4, Some("/w/a")));
        assert_eq!(translate_pipe_own(pipes::CWD, Some(r#"{"pane":4,"cwd":null}"#)), told(4, None));
        for broken in ["nonsense", r#"{"pane":4}"#, r#"{"cwd":"/w/a"}"#, r#"{"pane":-1,"cwd":"/w/a"}"#, r#"{"pane":4,"cwd":"w/a"}"#, r#"{"pane":4,"cwd":3}"#] {
            assert_eq!(translate_pipe_own(pipes::CWD, Some(broken)), None, "{broken}");
        }
        assert_eq!(translate_pipe_own(pipes::CWD, None), None, "a message without a body is ignored");
    }

    #[test]
    fn a_changed_directory_of_a_terminal_is_reported_and_other_panes_are_not() {
        let changed = Event::CwdChanged(PaneId::Terminal(4), "/w/a".into(), vec![]);
        assert_eq!(translate_own(&changed), Some(Ev::Ext(Incoming::Cwd { pane_id: 4, cwd: "/w/a".into() })));
        assert_eq!(translate_own(&Event::CwdChanged(PaneId::Plugin(4), "/w/a".into(), vec![])), None);
    }

    #[test]
    fn a_session_update_becomes_the_groups_and_the_tabs_of_the_other_live_sessions() {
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
            vec![("old".into(), std::time::Duration::from_secs(1)), ("b".into(), std::time::Duration::from_secs(1))],
        );
        let Some(Ev::Ext(Incoming::Sessions { groups, tabs })) = translate_own(&update) else { panic!("not translated") };
        let marks: Vec<_> = groups.iter().map(|g| (g.name.as_str(), g.current, g.exited)).collect();
        assert_eq!(marks, [("a", true, false), ("b", false, false), ("old", false, true)]);
        assert_eq!(tabs.keys().collect::<Vec<_>>(), ["b"]);
        assert_eq!(tabs["b"], [SessionTab { position: 0, tab_id: 4, name: "x".into(), active: true, place: None }]);
    }

    #[test]
    fn the_saved_folds_are_written_whole_read_back_and_a_missing_or_broken_file_is_nothing() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_saved_folds(dir.path()), None, "no file yet");
        let saved = SavedFolds { open: ["a".to_string()].into(), closed: ["b".to_string()].into(), visited: ["c".to_string()].into() };
        write_saved_folds(dir.path(), &serde_json::to_string(&saved).unwrap(), "7");
        assert_eq!(read_saved_folds(dir.path()), Some(saved));
        assert!(!dir.path().join("folds.json.tmp.7").exists(), "the temporary file is renamed away");
        write_saved_folds(dir.path(), "nonsense", "7");
        assert_eq!(read_saved_folds(dir.path()), None, "a broken file is ignored");
        write_saved_folds(&dir.path().join("missing"), "{}", "7");
    }

    #[test]
    fn marking_a_group_visited_and_forgetting_names_merge_into_what_is_in_the_file() {
        let dir = tempfile::tempdir().unwrap();
        mark_visited_in_file(dir.path(), "a", "1");
        assert_eq!(read_saved_folds(dir.path()), Some(SavedFolds { visited: ["a".to_string()].into(), ..Default::default() }));
        // 別の view が書いた内容に、足すだけ
        let other = SavedFolds { open: ["x".to_string()].into(), closed: ["a".to_string(), "y".to_string()].into(), visited: ["a".to_string()].into() };
        write_saved_folds(dir.path(), &serde_json::to_string(&other).unwrap(), "2");
        mark_visited_in_file(dir.path(), "b", "1");
        assert_eq!(read_saved_folds(dir.path()), Some(SavedFolds { visited: ["a".to_string(), "b".to_string()].into(), ..other.clone() }));
        forget_in_file(dir.path(), &["a".to_string(), "x".to_string()], "1");
        let kept = read_saved_folds(dir.path()).unwrap();
        assert_eq!((kept.open.len(), kept.closed.iter().map(String::as_str).collect::<Vec<_>>(), kept.visited.iter().map(String::as_str).collect::<Vec<_>>()), (0, vec!["y"], vec!["b"]));
    }

    #[test]
    fn each_session_replaces_only_its_own_places_and_a_session_without_any_or_forgotten_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let place = |repo: &str| Place { repo: repo.into(), worktree: None };
        let repos = |id, repo: &str| Repos { places: BTreeMap::from([(id, place(repo))]), overrides: BTreeMap::new() };
        assert!(read_saved_places(dir.path()).is_empty(), "no file yet");
        save_places(dir.path(), "a", repos(1, "/r/a"), "t");
        save_places(dir.path(), "b", repos(1, "/r/b"), "t");
        let told = Repos { overrides: BTreeMap::from([(7, PathBuf::from("/t/x"))]), ..repos(2, "/r/x") };
        save_places(dir.path(), "a", told.clone(), "t");
        let saved = read_saved_places(dir.path());
        assert_eq!(saved["a"], told, "the places and the told cwds");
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
    }

    #[test]
    fn a_fold_is_merged_into_the_file_and_a_file_that_cannot_be_read_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        set_fold_in_file(dir.path(), "a", Fold::Closed, "t");
        assert_eq!(read_saved_folds(dir.path()), Some(SavedFolds { closed: ["a".to_string()].into(), ..Default::default() }));
        set_fold_in_file(dir.path(), "b", Fold::Open, "t");
        set_fold_in_file(dir.path(), "a", Fold::Open, "t");
        assert_eq!(read_saved_folds(dir.path()), Some(SavedFolds { open: ["a".to_string(), "b".to_string()].into(), ..Default::default() }));
        set_fold_in_file(dir.path(), "a", Fold::Default, "t");
        assert_eq!(read_saved_folds(dir.path()).unwrap().open.len(), 1, "Default leaves both sets");

        // 壊れた内容は空として読んで上書きしない
        std::fs::write(dir.path().join(FOLDS_FILE), "nonsense").unwrap();
        set_fold_in_file(dir.path(), "a", Fold::Closed, "t");
        mark_visited_in_file(dir.path(), "c", "t");
        forget_in_file(dir.path(), &["a".to_string()], "t");
        assert_eq!(std::fs::read_to_string(dir.path().join(FOLDS_FILE)).unwrap(), "nonsense");
    }
}
