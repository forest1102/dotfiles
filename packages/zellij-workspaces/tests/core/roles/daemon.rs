use std::collections::BTreeMap;
use std::path::PathBuf;

use zellij_plugin_kit::core::event::Event;
use zellij_plugin_kit::core::layout::{PaneRef, TabRef};
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::testing::{panes, place, plugin, tab, tabs, terminal};
use zellij_workspaces::core::cmd::Cmd;
use zellij_workspaces::core::model::{Place, Repos};
use zellij_workspaces::core::roles::daemon::Daemon;
use zellij_workspaces::core::roles::REFRESH_SECS;
use zellij_workspaces::core::{pipes, Fx, Incoming, Outgoing};

const VIEW_URL: &str = "file:/x/zellij-workspaces.wasm";

fn named(names: &[&str]) -> Vec<TabRef> {
    names.iter().enumerate().map(|(i, name)| tab(i, i as u64 + 1, name, i == 0)).collect()
}

fn terminals(layout: &[&[(u32, usize, usize)]]) -> BTreeMap<usize, Vec<PaneRef>> {
    panes(
        layout
            .iter()
            .enumerate()
            .map(|(position, list)| (position, list.iter().map(|(id, x, y)| terminal(*id, *x, *y, false)).collect()))
            .collect(),
    )
}

fn renames(effects: &[Fx]) -> Vec<(u64, String)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Fx::RenameTab { tab_id, name } => Some((*tab_id, name.clone())),
            _ => None,
        })
        .collect()
}

fn asked_cwds(effects: &[Fx]) -> Vec<u32> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Fx::Ext(Outgoing::QueryCwd { pane_id }) => Some(*pane_id),
            _ => None,
        })
        .collect()
}

fn cwd(pane_id: u32, dir: &str) -> Event<Cmd, Incoming> {
    Event::Ext(Incoming::Cwd { pane_id, cwd: dir.into() })
}

/// 配る pipe の名前は、他の view（別のバージョンの wasm のこともある）と合わせる約束なので変えない。
#[test]
fn the_names_of_the_pipes_shared_with_the_other_views_stay_the_same() {
    assert_eq!(pipes::REPOS, "workspaces-repos");
    assert_eq!(pipes::FOLDS, "workspaces-folds");
    assert_eq!(pipes::SESSIONS, "workspaces-sessions");
}

/// view に配った内容（宛先と、配った全体）。
fn pushed(effects: &[Fx]) -> Vec<(Vec<u32>, Repos)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Fx::Ext(Outgoing::Push { to, name: pipes::REPOS, json }) => Some((to.clone(), serde_json::from_str(json).unwrap())),
            _ => None,
        })
        .collect()
}

/// view に配った、タブごとの git の場所。
fn pushed_repos(effects: &[Fx]) -> Vec<(Vec<u32>, BTreeMap<u64, Place>)> {
    pushed(effects).into_iter().map(|(to, repos)| (to, repos.places)).collect()
}

/// view に配った、知らされた cwd。
fn pushed_overrides(effects: &[Fx]) -> Vec<(Vec<u32>, BTreeMap<u32, PathBuf>)> {
    pushed(effects).into_iter().map(|(to, repos)| (to, repos.overrides)).collect()
}

#[test]
fn a_tab_with_zellijs_default_name_is_named_after_the_directory_of_its_first_pane() {
    let mut daemon = Daemon::default();
    let effects =
        place(&mut daemon, "main", 1, named(&["Tab #1", "Tab #2"]), terminals(&[&[(10, 5, 0), (11, 0, 0), (12, 0, 4)], &[(20, 0, 0)]]));
    assert_eq!(asked_cwds(&effects), [11, 20]);

    assert_eq!(renames(&daemon.handle(cwd(11, "/work/proj"))), [(1, "proj".to_string())]);
    assert_eq!(renames(&daemon.handle(cwd(20, "/work/docs"))), [(2, "docs".to_string())]);
    assert!(renames(&daemon.handle(cwd(12, "/work/other"))).is_empty(), "only the first pane counts");
}

#[test]
fn a_tab_the_user_named_is_left_alone_and_so_is_a_tab_renamed_after_ours() {
    let mut daemon = Daemon::default();
    let effects = place(
        &mut daemon,
        "main",
        1,
        named(&["docs", "Tab #2", "Tab #x", "Tab #"]),
        terminals(&[&[(10, 0, 0)], &[(20, 0, 0)], &[(30, 0, 0)], &[(40, 0, 0)]]),
    );
    assert_eq!(asked_cwds(&effects), [20], "a named tab is not even asked about, nor one that only looks like Zellij's default name");
    assert!(renames(&daemon.handle(cwd(10, "/work/proj"))).is_empty());

    daemon.handle(cwd(20, "/work/a"));
    // Zellij が付け替えた名前を報告する。そのあと別のディレクトリに移ると、名前も付け替える
    daemon.handle(Event::Tabs(named(&["docs", "a"])));
    assert_eq!(renames(&daemon.handle(cwd(20, "/work/b"))), [(2, "b".to_string())]);
    daemon.handle(Event::Tabs(named(&["docs", "mine"])));
    assert!(renames(&daemon.handle(cwd(20, "/work/c"))).is_empty());
}

#[test]
fn a_directory_whose_name_is_only_digits_or_empty_is_not_used() {
    let mut daemon = Daemon::default();
    place(&mut daemon, "main", 1, named(&["Tab #1"]), terminals(&[&[(10, 0, 0)]]));
    assert!(renames(&daemon.handle(cwd(10, "/work/2024"))).is_empty());
    assert!(renames(&daemon.handle(cwd(10, "/"))).is_empty());
    assert_eq!(renames(&daemon.handle(cwd(10, "/work/2024-notes"))), [(1, "2024-notes".to_string())]);
}

#[test]
fn the_directory_is_asked_again_on_the_timer_up_to_five_times_in_all() {
    let mut daemon = Daemon::default();
    assert_eq!(daemon.handle(Event::Granted), [Fx::SetTimeout(REFRESH_SECS), Fx::Ext(Outgoing::QuerySession)]);
    let effects = place(&mut daemon, "main", 1, named(&["Tab #1"]), terminals(&[&[(10, 0, 0)]]));
    let mut asked = asked_cwds(&effects).len();
    for _ in 0..8 {
        let effects = daemon.handle(Event::Timer);
        assert_eq!(effects.last(), Some(&Fx::SetTimeout(REFRESH_SECS)), "the timer keeps running");
        asked += asked_cwds(&effects).len();
    }
    assert_eq!(asked, 5);
}

#[test]
fn a_tab_is_not_renamed_to_the_name_it_already_has() {
    let mut daemon = Daemon::default();
    place(&mut daemon, "main", 1, named(&["proj"]), terminals(&[&[(10, 0, 0)]]));
    assert!(renames(&daemon.handle(cwd(10, "/work/proj"))).is_empty());
}

#[test]
fn closing_the_active_tab_returns_to_the_most_recently_used_tab_even_when_zellij_landed_on_a_neighbour() {
    let mut daemon = Daemon::default();
    for active in [1, 3, 2] {
        daemon.handle(Event::Tabs(tabs(active)));
    }
    // タブ 2 が閉じ、Zellij は 1 に移った。直前に見ていたのは 3
    let landed_on_one = daemon.handle(Event::Tabs(vec![tab(0, 1, "t1", true), tab(1, 3, "t3", false)]));
    assert_eq!(landed_on_one, [Fx::FocusTab { position: 1 }]);

    // タブ 3 が閉じ、Zellij は隣の 2 に移った。直前に見ていたのは 1（2 は一度も見ていない）
    let mut daemon = Daemon::default();
    for active in [1, 3] {
        daemon.handle(Event::Tabs(tabs(active)));
    }
    let closed = daemon.handle(Event::Tabs(vec![tab(0, 1, "t1", false), tab(1, 2, "t2", true)]));
    assert_eq!(closed, [Fx::FocusTab { position: 0 }]);
}

#[test]
fn nothing_moves_when_zellij_already_landed_on_the_right_tab_or_a_background_tab_closed() {
    let mut daemon = Daemon::default();
    for active in [1, 3, 2] {
        daemon.handle(Event::Tabs(tabs(active)));
    }
    assert!(daemon.handle(Event::Tabs(vec![tab(0, 1, "t1", false), tab(1, 3, "t3", true)])).is_empty());

    let mut daemon = Daemon::default();
    daemon.handle(Event::Tabs(tabs(1)));
    assert!(daemon.handle(Event::Tabs(vec![tab(0, 1, "t1", true), tab(1, 2, "t2", false)])).is_empty(), "a background tab closed");
}

fn with_view_pane(daemon: &mut Daemon) -> Vec<Fx> {
    let mut layout = terminals(&[&[(10, 0, 0)], &[(20, 0, 0)]]);
    layout.get_mut(&0).unwrap().push(plugin(8, VIEW_URL));
    place(daemon, "main", 1, named(&["a", "b"]), layout)
}

fn main_place(repo: &str) -> Place {
    Place { repo: repo.into(), worktree: None }
}

fn linked_place(repo: &str, worktree: &str) -> Place {
    Place { repo: repo.into(), worktree: Some(worktree.into()) }
}

fn git_root_done(cwd: &str, out: Result<&str, &str>) -> Event<Cmd, Incoming> {
    Event::CmdDone { cmd: Cmd::GitRoot { cwd: cwd.into() }, result: out.map(String::from).map_err(String::from) }
}

/// メインのチェックアウト `repo` での `Cmd::GitRoot` の出力。
fn in_main(repo: &str) -> String {
    format!("{repo}/.git\n{repo}/.git\n{repo}\n")
}

/// `repo` の linked worktree `worktree` での `Cmd::GitRoot` の出力。
fn in_linked(repo: &str, worktree: &str) -> String {
    let name = worktree.rsplit('/').next().unwrap_or_default();
    format!("{repo}/.git/worktrees/{name}\n{repo}/.git\n{worktree}\n")
}

fn asked_git_roots(effects: &[Fx]) -> Vec<PathBuf> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Fx::Run(Cmd::GitRoot { cwd }) => Some(cwd.clone()),
            _ => None,
        })
        .collect()
}

fn told(pane_id: u32, cwd: Option<&str>) -> Event<Cmd, Incoming> {
    Event::Ext(Incoming::CwdOverride { pane_id, cwd: cwd.map(PathBuf::from) })
}

#[test]
fn each_tab_gets_the_main_repository_of_its_first_pane_and_the_view_is_told_once_per_change() {
    let mut daemon = Daemon::default();
    with_view_pane(&mut daemon);

    let asked = daemon.handle(cwd(10, "/work/proj/wt"));
    assert_eq!(asked_git_roots(&asked), [PathBuf::from("/work/proj/wt")]);
    assert!(asked_git_roots(&daemon.handle(cwd(10, "/work/proj/wt"))).is_empty());

    let told = daemon.handle(git_root_done("/work/proj/wt", Ok(&in_main("/work/proj"))));
    assert_eq!(pushed_repos(&told), [(vec![8], [(1, main_place("/work/proj"))].into())]);

    assert!(pushed_repos(&daemon.handle(cwd(10, "/work/proj/wt"))).is_empty());

    // linked worktree の中なら、メインのリポジトリに加えて worktree の場所も持つ
    daemon.handle(cwd(20, "/t/feat/src"));
    let both = daemon.handle(git_root_done("/t/feat/src", Ok(&in_linked("/work/proj", "/t/feat"))));
    assert_eq!(pushed_repos(&both), [(vec![8], [(1, main_place("/work/proj")), (2, linked_place("/work/proj", "/t/feat"))].into())]);
}

#[test]
fn a_directory_that_is_not_a_repository_has_no_repo_and_a_new_view_pane_gets_the_current_repos() {
    let mut daemon = Daemon::default();
    with_view_pane(&mut daemon);
    daemon.handle(cwd(10, "/tmp/x"));
    let told = daemon.handle(git_root_done("/tmp/x", Err("exit 128: not a git repository")));
    assert!(pushed_repos(&told).iter().all(|(_, repos)| repos.is_empty()));

    // bare リポジトリでは `--show-toplevel` が失敗する。場所なしとして扱う
    daemon.handle(cwd(10, "/srv/bare.git"));
    let told = daemon.handle(git_root_done("/srv/bare.git", Err("exit 128: fatal: this operation must be run in a work tree")));
    assert!(pushed_repos(&told).iter().all(|(_, repos)| repos.is_empty()));

    daemon.handle(cwd(20, "/work/proj"));
    daemon.handle(git_root_done("/work/proj", Ok(&in_main("/work/proj"))));
    let mut layout = terminals(&[&[(10, 0, 0)], &[(20, 0, 0)]]);
    layout.get_mut(&0).unwrap().extend([plugin(8, VIEW_URL), plugin(12, VIEW_URL)]);
    let told = daemon.handle(Event::Panes(layout));
    assert_eq!(pushed_repos(&told), [(vec![12], [(2, main_place("/work/proj"))].into())]);
}

#[test]
fn a_told_cwd_wins_over_the_process_cwd_until_it_is_withdrawn() {
    let mut daemon = Daemon::default();
    let mut layout = terminals(&[&[(10, 0, 0)]]);
    layout.get_mut(&0).unwrap().push(plugin(8, VIEW_URL));
    place(&mut daemon, "main", 1, named(&["Tab #1"]), layout);
    assert_eq!(renames(&daemon.handle(cwd(10, "/r/a"))), [(1, "a".to_string())]);
    let told_main = daemon.handle(git_root_done("/r/a", Ok(&in_main("/r/a"))));
    assert_eq!(pushed_repos(&told_main), [(vec![8], [(1, main_place("/r/a"))].into())]);
    daemon.handle(Event::Tabs(named(&["a"])));

    // 知らされた cwd の場所を git に問い合わせる。タブ名は、そこが linked worktree と分かってから、worktree の名前にする
    let effects = daemon.handle(told(10, Some("/t/feat")));
    assert!(renames(&effects).is_empty(), "the place is not known yet");
    assert_eq!(asked_git_roots(&effects), [PathBuf::from("/t/feat")]);
    assert!(asked_cwds(&effects).is_empty());
    let told_linked = daemon.handle(git_root_done("/t/feat", Ok(&in_linked("/r/a", "/t/feat"))));
    assert_eq!(renames(&told_linked), [(1, "feat".to_string())]);
    assert_eq!(pushed_repos(&told_linked), [(vec![8], [(1, linked_place("/r/a", "/t/feat"))].into())]);
    daemon.handle(Event::Tabs(named(&["feat"])));

    // 取り消されたら、プロセスの cwd に戻る。プロセスの cwd の場所は覚えているので、聞き直さない
    let withdrawn = daemon.handle(told(10, None));
    assert_eq!(renames(&withdrawn), [(1, "a".to_string())]);
    assert!(asked_git_roots(&withdrawn).is_empty());
    assert_eq!(pushed_repos(&withdrawn), [(vec![8], [(1, main_place("/r/a"))].into())]);
    daemon.handle(Event::Tabs(named(&["a"])));

    // どのタブも使わなくなった場所は忘れたので、もう一度知らされたら問い直す
    let again = daemon.handle(told(10, Some("/t/feat")));
    assert_eq!(asked_git_roots(&again), [PathBuf::from("/t/feat")]);
    daemon.handle(git_root_done("/t/feat", Ok(&in_linked("/r/a", "/t/feat"))));
    daemon.handle(Event::Tabs(named(&["feat"])));

    // プロセスの cwd が変わっても、知らされた cwd のほうを使う
    let moved = daemon.handle(cwd(10, "/r/a/sub"));
    assert!(renames(&moved).is_empty() && pushed_repos(&moved).is_empty() && asked_git_roots(&moved).is_empty());
}

#[test]
fn a_told_cwd_in_a_worktree_names_a_tab_without_asking_zellij_for_the_process_cwd() {
    let mut daemon = Daemon::default();
    daemon.handle(told(10, Some("/t/feat")));
    let effects = place(&mut daemon, "main", 1, named(&["Tab #1"]), terminals(&[&[(10, 0, 0)]]));
    assert!(asked_cwds(&effects).is_empty());
    assert!(renames(&effects).is_empty(), "the place is not known yet");
    let effects = daemon.handle(git_root_done("/t/feat", Ok(&in_linked("/r/a", "/t/feat"))));
    assert!(asked_cwds(&effects).is_empty());
    assert_eq!(renames(&effects), [(1, "feat".to_string())]);

    // メインのチェックアウトの中なら、知らされる前と同じく、プロセスの cwd で名前を付ける
    let mut daemon = Daemon::default();
    daemon.handle(told(10, Some("/r/a/docs")));
    place(&mut daemon, "main", 1, named(&["Tab #1"]), terminals(&[&[(10, 0, 0)]]));
    let effects = daemon.handle(git_root_done("/r/a/docs", Ok(&in_main("/r/a"))));
    assert!(renames(&effects).is_empty());
    assert_eq!(asked_cwds(&effects), [10]);
    assert_eq!(renames(&daemon.handle(cwd(10, "/r/a"))), [(1, "a".to_string())]);
}

#[test]
fn moving_inside_the_same_checkout_does_not_rename_the_tab() {
    let mut daemon = Daemon::default();
    place(&mut daemon, "main", 1, named(&["Tab #1"]), terminals(&[&[(10, 0, 0)]]));
    daemon.handle(cwd(10, "/r/a"));
    daemon.handle(git_root_done("/r/a", Ok(&in_main("/r/a"))));
    daemon.handle(Event::Tabs(named(&["a"])));

    // Claude が worktree に入ると、その worktree の名前になる。worktree の中で移っても、名前は変わらない
    daemon.handle(told(10, Some("/t/feat")));
    assert_eq!(renames(&daemon.handle(git_root_done("/t/feat", Ok(&in_linked("/r/a", "/t/feat"))))), [(1, "feat".to_string())]);
    daemon.handle(Event::Tabs(named(&["feat"])));
    for dir in ["/t/feat/packages/foo", "/t/feat/docs"] {
        let effects = daemon.handle(told(10, Some(dir)));
        assert!(renames(&effects).is_empty(), "{dir}");
        assert!(renames(&daemon.handle(git_root_done(dir, Ok(&in_linked("/r/a", "/t/feat"))))).is_empty(), "{dir}");
    }

    // メインのチェックアウトに戻ると、プロセスの cwd の名前に戻る。その中で移っても、名前は変わらない
    daemon.handle(told(10, Some("/r/a/packages/foo")));
    assert_eq!(renames(&daemon.handle(git_root_done("/r/a/packages/foo", Ok(&in_main("/r/a"))))), [(1, "a".to_string())]);
    daemon.handle(Event::Tabs(named(&["a"])));
    daemon.handle(told(10, Some("/r/a/docs")));
    assert!(renames(&daemon.handle(git_root_done("/r/a/docs", Ok(&in_main("/r/a"))))).is_empty());
}

#[test]
fn a_worktree_made_again_at_the_same_place_from_another_repository_is_asked_about_again() {
    let mut daemon = Daemon::default();
    let feat = "/h/.worktrees/app/feat";
    let mut layout = terminals(&[&[(10, 0, 0)], &[(20, 0, 0)]]);
    layout.get_mut(&0).unwrap().push(plugin(8, VIEW_URL));
    place(&mut daemon, "main", 1, named(&["a", "b"]), layout);
    daemon.handle(cwd(10, "/r/a"));
    daemon.handle(git_root_done("/r/a", Ok(&in_main("/r/a"))));
    // `/a/app` から作った worktree にタブ 2 がある
    assert_eq!(asked_git_roots(&daemon.handle(told(20, Some(feat)))), [PathBuf::from(feat)]);
    let first = daemon.handle(git_root_done(feat, Ok(&in_linked("/a/app", feat))));
    assert_eq!(pushed_repos(&first), [(vec![8], [(1, main_place("/r/a")), (2, linked_place("/a/app", feat))].into())]);

    // worktree を消して、そのタブも閉じた
    daemon.handle(Event::Tabs(named(&["a"])));
    let mut layout = terminals(&[&[(10, 0, 0)]]);
    layout.get_mut(&0).unwrap().push(plugin(8, VIEW_URL));
    daemon.handle(Event::Panes(layout));

    // 同じ場所に `/b/app` から作り直したタブは、もう一度問い、新しいリポジトリの下に出る
    daemon.handle(Event::Tabs(named(&["a", "b"])));
    let mut layout = terminals(&[&[(10, 0, 0)], &[(30, 0, 0)]]);
    layout.get_mut(&0).unwrap().push(plugin(8, VIEW_URL));
    daemon.handle(Event::Panes(layout));
    assert_eq!(asked_git_roots(&daemon.handle(told(30, Some(feat)))), [PathBuf::from(feat)]);
    let again = daemon.handle(git_root_done(feat, Ok(&in_linked("/b/app", feat))));
    assert_eq!(pushed_repos(&again), [(vec![8], [(1, main_place("/r/a")), (2, linked_place("/b/app", feat))].into())]);
}

#[test]
fn the_told_cwds_go_to_the_views_with_the_places_and_a_view_that_appears_later_gets_them_too() {
    let mut daemon = Daemon::default();
    with_view_pane(&mut daemon);
    let effects = daemon.handle(told(20, Some("/t/feat")));
    assert_eq!(pushed_overrides(&effects), [(vec![8], [(20, PathBuf::from("/t/feat"))].into())]);

    // 知らせを受けたあとに開いた view にも、配る内容の一部として届く（pipe は 1 回しか来ない）
    let mut layout = terminals(&[&[(10, 0, 0)], &[(20, 0, 0)]]);
    layout.get_mut(&0).unwrap().extend([plugin(8, VIEW_URL), plugin(12, VIEW_URL)]);
    let effects = daemon.handle(Event::Panes(layout));
    assert_eq!(pushed_overrides(&effects), [(vec![12], [(20, PathBuf::from("/t/feat"))].into())]);

    let withdrawn = daemon.handle(told(20, None));
    assert_eq!(pushed_overrides(&withdrawn), [(vec![8, 12], BTreeMap::new())]);
}

#[test]
fn the_told_cwd_of_a_pane_that_closed_is_dropped_even_when_a_plugin_has_the_same_id() {
    let mut daemon = Daemon::default();
    with_view_pane(&mut daemon);
    daemon.handle(told(10, Some("/t/a")));
    daemon.handle(told(20, Some("/t/b")));
    // 端末 20 が閉じた。plugin の id は端末とは別の数え方なので、同じ 20 の plugin があっても残さない
    let mut layout = terminals(&[&[(10, 0, 0)], &[]]);
    layout.get_mut(&0).unwrap().push(plugin(8, VIEW_URL));
    layout.get_mut(&1).unwrap().push(plugin(20, "file:/x/other.wasm"));
    let effects = daemon.handle(Event::Panes(layout));
    assert_eq!(pushed_overrides(&effects), [(vec![8], [(10, PathBuf::from("/t/a"))].into())]);
}

/// `/cache` に保存するよう頼んだ、（セッション、タブごとの場所）。
fn saved_places(effects: &[Fx]) -> Vec<(String, BTreeMap<u64, Place>)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Fx::Ext(Outgoing::SavePlaces { session, repos }) => Some((session.clone(), repos.places.clone())),
            _ => None,
        })
        .collect()
}

fn forgotten_places(effects: &[Fx]) -> Vec<String> {
    effects
        .iter()
        .flat_map(|effect| match effect {
            Fx::Ext(Outgoing::ForgetPlaces { names }) => names.clone(),
            _ => Vec::new(),
        })
        .collect()
}

#[test]
fn the_places_are_saved_for_the_session_each_time_they_change_and_only_once_its_name_and_tabs_are_known() {
    let mut daemon = Daemon::default();
    let named_only = daemon.handle(Event::Mode { session: Some("main".into()), keymap: Default::default() });
    assert!(saved_places(&named_only).is_empty(), "no tabs yet");
    let mut layout = terminals(&[&[(10, 0, 0)], &[(20, 0, 0)]]);
    layout.get_mut(&0).unwrap().push(plugin(8, VIEW_URL));
    daemon.handle(Event::Tabs(named(&["a", "b"])));
    daemon.handle(Event::Panes(layout));
    daemon.handle(cwd(10, "/r/a"));
    let answered = daemon.handle(git_root_done("/r/a", Ok(&in_main("/r/a"))));
    assert_eq!(saved_places(&answered), [("main".to_string(), [(1, main_place("/r/a"))].into())]);
    assert!(saved_places(&daemon.handle(cwd(20, "/elsewhere"))).is_empty(), "nothing changed while git is asked");
    let outside = daemon.handle(git_root_done("/elsewhere", Err("not a git repository")));
    assert!(saved_places(&outside).is_empty(), "still nothing in a repository");
}

#[test]
fn a_restarted_daemon_tells_the_saved_places_at_once_and_keeps_them_until_git_answers() {
    // Zellij はセッションに入るたびに plugin を起動し直す。保存済みの場所を、git に問い直すあいだも配る
    let mut daemon = Daemon::default();
    daemon.handle(saved_main(&[(1, main_place("/r/a")), (2, linked_place("/r/a", "/t/x"))], &[]));
    let started = with_view_pane(&mut daemon);
    let seeded: BTreeMap<u64, Place> = [(1, main_place("/r/a")), (2, linked_place("/r/a", "/t/x"))].into();
    assert_eq!(pushed_repos(&started).last(), Some(&(vec![8], seeded.clone())), "the saved places of this session, not of another one");
    assert!(saved_places(&started).is_empty(), "what was saved is not written back");

    assert!(pushed_repos(&daemon.handle(cwd(10, "/r/a"))).is_empty(), "the place stays while git is asked");
    assert!(pushed_repos(&daemon.handle(git_root_done("/r/a", Ok(&in_main("/r/a"))))).is_empty(), "git agrees");
    daemon.handle(cwd(20, "/r/b"));
    let moved = daemon.handle(git_root_done("/r/b", Ok(&in_main("/r/b"))));
    let now: BTreeMap<u64, Place> = [(1, main_place("/r/a")), (2, main_place("/r/b"))].into();
    assert_eq!(pushed_repos(&moved), [(vec![8], now.clone())], "git's answer replaces the saved place");
    assert_eq!(saved_places(&moved), [("main".to_string(), now)]);
}

#[test]
fn a_renamed_session_saves_its_places_under_the_new_name_and_forgets_the_old_one() {
    let mut daemon = Daemon::default();
    with_view_pane(&mut daemon);
    daemon.handle(cwd(10, "/r/a"));
    daemon.handle(git_root_done("/r/a", Ok(&in_main("/r/a"))));
    let renamed = daemon.handle(Event::Mode { session: Some("work".into()), keymap: Default::default() });
    assert_eq!(forgotten_places(&renamed), ["main"]);
    assert_eq!(saved_places(&renamed), [("work".to_string(), [(1, main_place("/r/a"))].into())]);
    let same = daemon.handle(Event::Mode { session: Some("work".into()), keymap: Default::default() });
    assert!(same.is_empty());
}

/// 保存済みの `main` の場所と知らされた cwd（と、別のセッション `other` の場所）。
fn saved_main(places: &[(u64, Place)], told: &[(u32, &str)]) -> Event<Cmd, Incoming> {
    let main =
        Repos { places: places.iter().cloned().collect(), overrides: told.iter().map(|(pane, cwd)| (*pane, PathBuf::from(cwd))).collect() };
    let other = Repos { places: [(1, main_place("/r/zzz"))].into(), overrides: BTreeMap::new() };
    Event::Ext(Incoming::SavedPlaces(BTreeMap::from([("main".to_string(), main), ("other".to_string(), other)])))
}

#[test]
fn a_background_daemon_learns_its_session_from_a_scan_and_tells_nothing_before_that_until_its_first_timer() {
    // 画面なしの plugin には、モードが変わるまで `ModeUpdate` が届かない
    let mut daemon = Daemon::default();
    daemon.handle(saved_main(&[(1, main_place("/r/a"))], &[]));
    let mut layout = terminals(&[&[(10, 0, 0)], &[(20, 0, 0)]]);
    layout.get_mut(&0).unwrap().push(plugin(8, VIEW_URL));
    daemon.layout_mut().own_id = Some(1);
    daemon.handle(Event::Tabs(named(&["a", "b"])));
    assert!(pushed_repos(&daemon.handle(Event::Panes(layout))).is_empty(), "not without the session's saved places");
    let named_now = daemon.handle(Event::Ext(Incoming::CurrentSession("main".into())));
    assert_eq!(pushed_repos(&named_now), [(vec![8], [(1, main_place("/r/a"))].into())]);
    assert!(daemon.handle(Event::Ext(Incoming::CurrentSession("other".into()))).is_empty(), "a later scan does not rename it");

    // 走査で名前が分からなくても、最初のタイマーのあとは配る（保存はしない）
    let mut nameless = Daemon::default();
    let mut layout = terminals(&[&[(10, 0, 0)]]);
    layout.get_mut(&0).unwrap().push(plugin(8, VIEW_URL));
    nameless.layout_mut().own_id = Some(1);
    nameless.handle(Event::Tabs(named(&["a"])));
    nameless.handle(Event::Panes(layout));
    let ticked = nameless.handle(Event::Timer);
    assert!(ticked.contains(&Fx::Ext(Outgoing::QuerySession)), "it asks again");
    assert_eq!(pushed_repos(&ticked), [(vec![8], BTreeMap::new())]);
    assert!(saved_places(&ticked).is_empty());
}

#[test]
fn a_restarted_daemon_gets_back_the_told_cwds_and_keeps_a_worktree_tab_in_its_worktree() {
    // 知らされた cwd は 1 回しか送られない。保存しておかないと、プロセスの cwd（メインのチェックアウト）でまとめ直してしまう
    let mut daemon = Daemon::default();
    daemon.handle(saved_main(&[(1, linked_place("/r/a", "/t/x"))], &[(10, "/t/x"), (99, "/closed")]));
    let started = with_view_pane(&mut daemon);
    let (_, told) = pushed(&started).pop().unwrap();
    assert_eq!(told.overrides, BTreeMap::from([(10, PathBuf::from("/t/x"))]), "the closed pane's is dropped");
    assert_eq!(told.places, BTreeMap::from([(1, linked_place("/r/a", "/t/x"))]));
    assert_eq!(asked_git_roots(&started), [PathBuf::from("/t/x")]);
    assert!(pushed_repos(&daemon.handle(cwd(10, "/r/a"))).is_empty(), "the process cwd does not move it");
    assert!(pushed_repos(&daemon.handle(git_root_done("/t/x", Ok(&in_linked("/r/a", "/t/x"))))).is_empty());
}

#[test]
fn once_git_has_answered_for_a_tab_its_saved_place_is_not_used_again() {
    let mut daemon = Daemon::default();
    daemon.handle(saved_main(&[(1, main_place("/r/a"))], &[]));
    with_view_pane(&mut daemon);
    daemon.handle(cwd(10, "/tmp/scratch"));
    let outside = daemon.handle(git_root_done("/tmp/scratch", Err("not a git repository")));
    assert_eq!(pushed_repos(&outside), [(vec![8], BTreeMap::new())]);
    // 次の cwd を問っているあいだも、保存済みの場所には戻らない（知らされた cwd が変わったので配るが、場所は空のまま）
    assert_eq!(pushed_repos(&daemon.handle(told(10, Some("/r/new")))), [(vec![8], BTreeMap::new())]);
}
