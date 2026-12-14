use std::collections::BTreeMap;
use std::path::PathBuf;

use zellij_plugin_kit::core::event::Event;
use zellij_plugin_kit::core::layout::{PaneRef, TabRef};
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::testing::{panes, place, plugin, tab, tabs, terminal};
use zellij_workspaces::core::cmd::Cmd;
use zellij_workspaces::core::model::{Branch, Place, Repos};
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
    assert_eq!(pipes::SIDEBAR, "workspaces-sidebar");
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
    // cwd は、木の場所のためにどのタブの最初のペインでも問う。名前で決まるのは、付け替えるかどうかだけ
    assert_eq!(asked_cwds(&effects), [10, 20, 30, 40]);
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
fn the_directory_of_a_first_pane_is_asked_at_once_and_again_on_every_timer() {
    let mut daemon = Daemon::default();
    assert_eq!(daemon.handle(Event::Granted), [Fx::SetTimeout(REFRESH_SECS), Fx::Ext(Outgoing::QuerySession)]);
    let effects = place(&mut daemon, "main", 1, named(&["Tab #1"]), terminals(&[&[(10, 0, 0)]]));
    assert_eq!(asked_cwds(&effects), [10], "a new pane is asked at once, and only once");
    assert!(asked_cwds(&daemon.handle(Event::Panes(terminals(&[&[(10, 0, 0)]])))).is_empty());
    // 答えがなくても、答えがあっても、タイマーのたびに読み直す（`cd` に追従するため）
    for answered in [false, false, true, true] {
        if answered {
            daemon.handle(cwd(10, "/work/proj"));
        }
        let effects = daemon.handle(Event::Timer);
        assert_eq!(effects.last(), Some(&Fx::SetTimeout(REFRESH_SECS)), "the timer keeps running");
        assert_eq!(asked_cwds(&effects), [10]);
    }
}

#[test]
fn a_tab_the_user_named_still_gets_the_place_of_its_first_pane_and_follows_a_cd_without_being_renamed() {
    let mut daemon = Daemon::default();
    let mut layout = terminals(&[&[(10, 0, 0)]]);
    layout.get_mut(&0).unwrap().push(plugin(8, VIEW_URL));
    place(&mut daemon, "main", 1, named(&["mine"]), layout);
    assert!(renames(&daemon.handle(cwd(10, "/r/a"))).is_empty());
    let told = daemon.handle(git_root_done("/r/a", Ok(&in_main("/r/a"))));
    assert_eq!(pushed_repos(&told), [(vec![8], [(1, main_place("/r/a"))].into())]);
    assert_eq!(asked_cwds(&daemon.handle(Event::Timer)), [10]);
    let moved = daemon.handle(cwd(10, "/r/b"));
    assert!(renames(&moved).is_empty(), "the name the user gave stays");
    let told = daemon.handle(git_root_done("/r/b", Ok(&in_main("/r/b"))));
    assert_eq!(pushed_repos(&told), [(vec![8], [(1, main_place("/r/b"))].into())]);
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
fn the_place_of_a_tab_follows_the_process_cwd_of_its_first_pane_and_only_that() {
    let mut daemon = Daemon::default();
    let mut layout = terminals(&[&[(10, 0, 0)]]);
    layout.get_mut(&0).unwrap().push(plugin(8, VIEW_URL));
    place(&mut daemon, "main", 1, named(&["Tab #1"]), layout);
    assert_eq!(renames(&daemon.handle(cwd(10, "/r/a"))), [(1, "a".to_string())]);
    let in_main_checkout = daemon.handle(git_root_done("/r/a", Ok(&in_main("/r/a"))));
    assert_eq!(pushed_repos(&in_main_checkout), [(vec![8], [(1, main_place("/r/a"))].into())]);
    daemon.handle(Event::Tabs(named(&["a"])));

    // 別の worktree へ移ったら、その cwd の場所を git に問う。タブ名は、cwd の名前になる
    let moved = daemon.handle(cwd(10, "/t/feat"));
    assert_eq!(asked_git_roots(&moved), [PathBuf::from("/t/feat")]);
    assert_eq!(renames(&moved), [(1, "feat".to_string())]);
    let linked = daemon.handle(git_root_done("/t/feat", Ok(&in_linked("/r/a", "/t/feat"))));
    assert_eq!(pushed_repos(&linked), [(vec![8], [(1, linked_place("/r/a", "/t/feat"))].into())]);
    daemon.handle(Event::Tabs(named(&["feat"])));

    // どのタブも使わなくなった場所は忘れるので、戻ったら問い直す
    let back = daemon.handle(cwd(10, "/r/a"));
    assert_eq!(asked_git_roots(&back), [PathBuf::from("/r/a")]);
    assert_eq!(renames(&back), [(1, "a".to_string())]);
}

#[test]
fn the_known_cwd_of_each_first_pane_is_read_again_on_every_timer_so_a_cd_in_it_moves_the_tab() {
    let mut daemon = Daemon::default();
    let mut layout = terminals(&[&[(10, 0, 0), (11, 0, 5)], &[(20, 0, 0)]]);
    layout.get_mut(&0).unwrap().push(plugin(8, VIEW_URL));
    place(&mut daemon, "main", 1, named(&["a", "b"]), layout);
    daemon.handle(cwd(10, "/r/a"));
    daemon.handle(git_root_done("/r/a", Ok(&in_main("/r/a"))));
    // タブ 2 の cwd はまだ分からないが、それも読み直す。2 つ目のペイン（11）は問わない
    let tick = daemon.handle(Event::Timer);
    assert_eq!(asked_cwds(&tick), [10, 20], "the first pane of every tab, known or not");
    assert_eq!(tick.last(), Some(&Fx::SetTimeout(REFRESH_SECS)));

    // ペインの中で別のリポジトリへ `cd` した。読み直した cwd でその場所を git に問い、答えでタブを移す
    let moved = daemon.handle(cwd(10, "/r/b/src"));
    assert_eq!(asked_git_roots(&moved), [PathBuf::from("/r/b/src")]);
    let told = daemon.handle(git_root_done("/r/b/src", Ok(&in_main("/r/b"))));
    assert_eq!(pushed_repos(&told), [(vec![8], [(1, main_place("/r/b"))].into())]);
    assert_eq!(asked_cwds(&daemon.handle(Event::Timer)), [10, 20], "and it keeps being read on every timer");
}

#[test]
fn reading_back_the_same_cwd_does_nothing() {
    let mut daemon = Daemon::default();
    with_view_pane(&mut daemon);
    daemon.handle(cwd(10, "/r/a"));
    daemon.handle(git_root_done("/r/a", Ok(&in_main("/r/a"))));
    assert!(daemon.handle(cwd(10, "/r/a")).is_empty(), "no git question, no rename, no push");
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
    assert_eq!(asked_git_roots(&daemon.handle(cwd(20, feat))), [PathBuf::from(feat)]);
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
    assert_eq!(asked_git_roots(&daemon.handle(cwd(30, feat))), [PathBuf::from(feat)]);
    let again = daemon.handle(git_root_done(feat, Ok(&in_linked("/b/app", feat))));
    assert_eq!(pushed_repos(&again), [(vec![8], [(1, main_place("/r/a")), (2, linked_place("/b/app", feat))].into())]);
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
    daemon.handle(saved_main(&[(1, main_place("/r/a")), (2, linked_place("/r/a", "/t/x"))]));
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

/// 保存済みの `main` の場所（と、別のセッション `other` の場所）。
fn saved_main(places: &[(u64, Place)]) -> Event<Cmd, Incoming> {
    let main = Repos { places: places.iter().cloned().collect(), ..Default::default() };
    let other = Repos { places: [(1, main_place("/r/zzz"))].into(), ..Default::default() };
    Event::Ext(Incoming::SavedPlaces(BTreeMap::from([("main".to_string(), main), ("other".to_string(), other)])))
}

#[test]
fn a_background_daemon_learns_its_session_from_a_scan_and_tells_nothing_before_that_until_its_first_timer() {
    // 画面なしの plugin には、モードが変わるまで `ModeUpdate` が届かない
    let mut daemon = Daemon::default();
    daemon.handle(saved_main(&[(1, main_place("/r/a"))]));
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
fn a_restarted_daemon_starts_from_the_saved_places_of_its_session_and_does_not_move_a_tab_while_git_is_asked() {
    let mut daemon = Daemon::default();
    // 古い形で保存した内容（知らされた cwd の `overrides` がある）でも、場所は読める
    let old = r#"{"main":{"places":{"1":{"repo":"/r/a","worktree":"/t/x"}},"overrides":{"10":"/t/x"}}}"#;
    daemon.handle(Event::Ext(Incoming::SavedPlaces(serde_json::from_str(old).unwrap())));
    let started = with_view_pane(&mut daemon);
    let (_, pushed_now) = pushed(&started).pop().unwrap();
    assert_eq!(pushed_now.places, BTreeMap::from([(1, linked_place("/r/a", "/t/x"))]));
    assert!(asked_git_roots(&started).is_empty(), "no pane cwd is known yet");
    let asked = daemon.handle(cwd(10, "/r/a"));
    assert_eq!(asked_git_roots(&asked), [PathBuf::from("/r/a")]);
    assert!(pushed_repos(&asked).is_empty(), "the saved place stays while git is asked");
    assert_eq!(pushed_repos(&daemon.handle(git_root_done("/r/a", Ok(&in_main("/r/a"))))), [(vec![8], [(1, main_place("/r/a"))].into())]);
}

#[test]
fn once_git_has_answered_for_a_tab_its_saved_place_is_not_used_again() {
    let mut daemon = Daemon::default();
    daemon.handle(saved_main(&[(1, main_place("/r/a"))]));
    with_view_pane(&mut daemon);
    daemon.handle(cwd(10, "/tmp/scratch"));
    let outside = daemon.handle(git_root_done("/tmp/scratch", Err("not a git repository")));
    assert_eq!(pushed_repos(&outside), [(vec![8], BTreeMap::new())]);
    // 次の cwd を問っているあいだも、保存済みの場所には戻らない（場所は空のまま）
    let asked = daemon.handle(cwd(10, "/r/new"));
    assert_eq!(asked_git_roots(&asked), [PathBuf::from("/r/new")]);
    assert!(pushed_repos(&asked).is_empty(), "nothing to tell: the places stay empty");
}

fn asked_branches(effects: &[Fx]) -> Vec<PathBuf> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Fx::Run(Cmd::BranchStatus { root }) => Some(root.clone()),
            _ => None,
        })
        .collect()
}

fn asked_fetches(effects: &[Fx]) -> Vec<PathBuf> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Fx::Run(Cmd::Fetch { repo }) => Some(repo.clone()),
            _ => None,
        })
        .collect()
}

fn branch_done(root: &str, out: Result<&str, &str>) -> Event<Cmd, Incoming> {
    Event::CmdDone { cmd: Cmd::BranchStatus { root: root.into() }, result: out.map(String::from).map_err(String::from) }
}

fn branch(name: &str, ahead: usize, behind: usize) -> Branch {
    Branch { name: name.into(), ahead, behind }
}

/// タブ 1 がメインのチェックアウト `/r/a`、タブ 2 がその linked worktree `/t/x` にいる daemon（view のペインは 8）。
fn in_two_checkouts(daemon: &mut Daemon) -> Vec<Fx> {
    let mut layout = terminals(&[&[(10, 0, 0)], &[(20, 0, 0)]]);
    layout.get_mut(&0).unwrap().push(plugin(8, VIEW_URL));
    let mut effects = place(daemon, "main", 1, named(&["a", "x"]), layout);
    effects.extend(daemon.handle(cwd(10, "/r/a")));
    effects.extend(daemon.handle(cwd(20, "/t/x")));
    effects.extend(daemon.handle(git_root_done("/r/a", Ok(&in_main("/r/a")))));
    effects.extend(daemon.handle(git_root_done("/t/x", Ok(&in_linked("/r/a", "/t/x")))));
    effects
}

#[test]
fn the_branch_of_each_checkout_is_asked_for_once_it_is_known_and_again_on_every_timer_but_not_while_asking() {
    let mut daemon = Daemon::default();
    let effects = in_two_checkouts(&mut daemon);
    assert_eq!(asked_branches(&effects), [PathBuf::from("/r/a"), PathBuf::from("/t/x")]);
    assert!(asked_branches(&daemon.handle(Event::Timer)).is_empty(), "both are still being asked");

    let told = daemon.handle(branch_done("/r/a", Ok("main\n0\t3\n")));
    let (to, repos) = pushed(&told).pop().expect("the views are told");
    assert_eq!((to, repos.branches), (vec![8], BTreeMap::from([(PathBuf::from("/r/a"), branch("main", 0, 3))])));
    let told = daemon.handle(branch_done("/t/x", Ok("feat/x\n2\t0\n")));
    assert_eq!(pushed(&told).pop().unwrap().1.branches[&PathBuf::from("/t/x")], branch("feat/x", 2, 0));

    // `git switch` は Zellij のイベントにならないので、タイマーのたびに問い直す。変わったときだけ配る
    assert_eq!(asked_branches(&daemon.handle(Event::Timer)), [PathBuf::from("/r/a"), PathBuf::from("/t/x")]);
    assert!(pushed(&daemon.handle(branch_done("/r/a", Ok("main\n0\t3\n")))).is_empty(), "nothing changed");
    let switched = daemon.handle(branch_done("/t/x", Ok("")));
    assert!(!pushed(&switched).pop().unwrap().1.branches.contains_key(&PathBuf::from("/t/x")), "a detached HEAD has no branch");
}

#[test]
fn a_failed_answer_keeps_the_branch_it_had_and_a_checkout_no_tab_uses_is_forgotten() {
    let mut daemon = Daemon::default();
    in_two_checkouts(&mut daemon);
    daemon.handle(branch_done("/r/a", Ok("main\n0\t0\n")));
    daemon.handle(branch_done("/t/x", Ok("feat/x\n0\t0\n")));
    daemon.handle(Event::Timer);
    assert!(pushed(&daemon.handle(branch_done("/r/a", Err("timed out")))).is_empty());

    // タブ 2 を閉じたら、その worktree のブランチは配らない
    let mut told = daemon.handle(Event::Tabs(named(&["a"])));
    let mut layout = terminals(&[&[(10, 0, 0)]]);
    layout.get_mut(&0).unwrap().push(plugin(8, VIEW_URL));
    told.extend(daemon.handle(Event::Panes(layout)));
    assert_eq!(pushed(&told).pop().unwrap().1.branches.keys().collect::<Vec<_>>(), [&PathBuf::from("/r/a")]);
}

#[test]
fn origin_is_fetched_once_per_repository_every_interval_and_the_branches_of_that_repository_are_asked_again() {
    let mut daemon = Daemon::new(&BTreeMap::from([("fetch_secs".to_string(), "300".to_string())]));
    in_two_checkouts(&mut daemon);
    daemon.layout_mut().now_ms = 1_000_000;
    // 2 つのチェックアウトは同じリポジトリ。fetch はメインのリポジトリで 1 回
    assert_eq!(asked_fetches(&daemon.handle(Event::Timer)), [PathBuf::from("/r/a")]);
    daemon.layout_mut().now_ms += 5_000;
    assert!(asked_fetches(&daemon.handle(Event::Timer)).is_empty(), "not again before the interval, nor while fetching");

    daemon.handle(branch_done("/r/a", Ok("main\n0\t0\n")));
    daemon.handle(branch_done("/t/x", Ok("feat/x\n0\t0\n")));
    let fetched = daemon.handle(Event::CmdDone { cmd: Cmd::Fetch { repo: "/r/a".into() }, result: Ok(String::new()) });
    assert_eq!(asked_branches(&fetched), [PathBuf::from("/r/a"), PathBuf::from("/t/x")], "what was fetched shows at once");

    daemon.layout_mut().now_ms = 1_000_000 + 299_000;
    assert!(asked_fetches(&daemon.handle(Event::Timer)).is_empty());
    daemon.layout_mut().now_ms = 1_000_000 + 300_000;
    assert_eq!(asked_fetches(&daemon.handle(Event::Timer)), [PathBuf::from("/r/a")]);
    // 失敗（オフライン、origin がない）も、次の間隔まで待つだけで、何も出さない
    let failed = daemon.handle(Event::CmdDone { cmd: Cmd::Fetch { repo: "/r/a".into() }, result: Err("exit 128: fatal".into()) });
    assert!(failed.iter().all(|fx| matches!(fx, Fx::Run(Cmd::BranchStatus { .. }))), "{failed:?}");
}

#[test]
fn moving_away_from_a_repository_and_back_within_the_interval_does_not_fetch_it_again() {
    let mut daemon = Daemon::new(&BTreeMap::from([("fetch_secs".to_string(), "300".to_string())]));
    let mut layout = terminals(&[&[(10, 0, 0)]]);
    layout.get_mut(&0).unwrap().push(plugin(8, VIEW_URL));
    place(&mut daemon, "main", 1, named(&["a"]), layout);
    daemon.handle(cwd(10, "/r/a"));
    daemon.handle(git_root_done("/r/a", Ok(&in_main("/r/a"))));
    daemon.layout_mut().now_ms = 1_000_000;
    assert_eq!(asked_fetches(&daemon.handle(Event::Timer)), [PathBuf::from("/r/a")]);
    daemon.handle(Event::CmdDone { cmd: Cmd::Fetch { repo: "/r/a".into() }, result: Ok(String::new()) });

    // ペインの中で `/r/b` へ `cd` して、タイマーのあとで `/r/a` へ戻る。`/r/b` は初めてなので fetch するが、`/r/a` は間隔がたつまでしない
    daemon.handle(cwd(10, "/r/b"));
    daemon.handle(git_root_done("/r/b", Ok(&in_main("/r/b"))));
    daemon.layout_mut().now_ms += 10_000;
    assert_eq!(asked_fetches(&daemon.handle(Event::Timer)), [PathBuf::from("/r/b")]);
    daemon.handle(cwd(10, "/r/a"));
    daemon.handle(git_root_done("/r/a", Ok(&in_main("/r/a"))));
    daemon.layout_mut().now_ms += 10_000;
    assert!(asked_fetches(&daemon.handle(Event::Timer)).is_empty(), "back to /r/a within the interval: no fetch");
    daemon.layout_mut().now_ms = 1_000_000 + 300_000;
    assert_eq!(asked_fetches(&daemon.handle(Event::Timer)), [PathBuf::from("/r/a")], "once the interval is over, it is fetched again");
}

#[test]
fn with_the_interval_at_zero_or_unset_in_the_default_daemon_nothing_is_fetched() {
    for mut daemon in [Daemon::new(&BTreeMap::from([("fetch_secs".to_string(), "0".to_string())])), Daemon::default()] {
        in_two_checkouts(&mut daemon);
        for _ in 0..3 {
            assert!(asked_fetches(&daemon.handle(Event::Timer)).is_empty());
        }
    }
    // 設定がなければ、5 分ごと
    let mut daemon = Daemon::new(&BTreeMap::new());
    in_two_checkouts(&mut daemon);
    assert_eq!(asked_fetches(&daemon.handle(Event::Timer)), [PathBuf::from("/r/a")]);
}

#[test]
fn the_saved_branches_are_told_before_git_answers_even_when_the_name_comes_before_the_tabs() {
    let mut daemon = Daemon::default();
    let saved = Repos {
        places: [(1, main_place("/r/a")), (2, linked_place("/r/a", "/t/x"))].into(),
        branches: [(PathBuf::from("/r/a"), branch("main", 0, 2)), (PathBuf::from("/t/x"), branch("feat/x", 1, 0))].into(),
    };
    daemon.handle(Event::Ext(Incoming::SavedPlaces(BTreeMap::from([("main".to_string(), saved.clone())]))));
    // 名前が先、タブとペインがあと（Zellij はこの順で届けることがある）
    daemon.layout_mut().own_id = Some(1);
    let mut told = daemon.handle(Event::Mode { session: Some("main".into()), keymap: Default::default() });
    told.extend(daemon.handle(Event::Tabs(named(&["a", "x"]))));
    let mut layout = terminals(&[&[(10, 0, 0)], &[(20, 0, 0)]]);
    layout.get_mut(&0).unwrap().push(plugin(8, VIEW_URL));
    told.extend(daemon.handle(Event::Panes(layout)));
    let (_, first) = pushed(&told).into_iter().next().expect("the views are told");
    assert_eq!(first.branches, saved.branches, "the saved branches, not an empty list");
}
