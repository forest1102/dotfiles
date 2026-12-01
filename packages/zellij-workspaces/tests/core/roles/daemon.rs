use std::collections::BTreeMap;
use std::path::PathBuf;

use zellij_plugin_kit::core::event::Event;
use zellij_plugin_kit::core::layout::{PaneRef, TabRef};
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::testing::{panes, place, plugin, tab, tabs, terminal};
use zellij_workspaces::core::cmd::Cmd;
use zellij_workspaces::core::roles::daemon::Daemon;
use zellij_workspaces::core::roles::REFRESH_SECS;
use zellij_workspaces::core::{Fx, Incoming, Outgoing};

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

fn pushed_repos(effects: &[Fx]) -> Vec<(Vec<u32>, BTreeMap<u64, PathBuf>)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Fx::Ext(Outgoing::PushRepos { to, json }) => Some((to.clone(), serde_json::from_str(json).unwrap())),
            _ => None,
        })
        .collect()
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
    assert_eq!(daemon.handle(Event::Granted), [Fx::SetTimeout(REFRESH_SECS)]);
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

#[test]
fn each_tab_gets_the_main_repository_of_its_first_pane_and_the_view_is_told_once_per_change() {
    let mut daemon = Daemon::default();
    with_view_pane(&mut daemon);

    let asked = daemon.handle(cwd(10, "/work/proj/wt"));
    assert!(asked.contains(&Fx::Run(Cmd::GitRoot { cwd: "/work/proj/wt".into() })));
    assert!(!daemon.handle(cwd(10, "/work/proj/wt")).iter().any(|e| matches!(e, Fx::Run(Cmd::GitRoot { .. }))));

    let told = daemon.handle(Event::CmdDone { cmd: Cmd::GitRoot { cwd: "/work/proj/wt".into() }, result: Ok("/work/proj/.git\n".into()) });
    assert_eq!(pushed_repos(&told), [(vec![8], [(1, PathBuf::from("/work/proj"))].into())]);

    assert!(pushed_repos(&daemon.handle(cwd(10, "/work/proj/wt"))).is_empty());

    daemon.handle(cwd(20, "/srv/bare"));
    let both = daemon.handle(Event::CmdDone { cmd: Cmd::GitRoot { cwd: "/srv/bare".into() }, result: Ok("/srv/bare.git".into()) });
    assert_eq!(pushed_repos(&both), [(vec![8], [(1, PathBuf::from("/work/proj")), (2, PathBuf::from("/srv/bare.git"))].into())]);
}

#[test]
fn a_directory_that_is_not_a_repository_has_no_repo_and_a_new_view_pane_gets_the_current_repos() {
    let mut daemon = Daemon::default();
    with_view_pane(&mut daemon);
    daemon.handle(cwd(10, "/tmp/x"));
    let told =
        daemon.handle(Event::CmdDone { cmd: Cmd::GitRoot { cwd: "/tmp/x".into() }, result: Err("exit 128: not a git repository".into()) });
    assert!(pushed_repos(&told).iter().all(|(_, repos)| repos.is_empty()));

    daemon.handle(cwd(20, "/work/proj"));
    daemon.handle(Event::CmdDone { cmd: Cmd::GitRoot { cwd: "/work/proj".into() }, result: Ok("/work/proj/.git".into()) });
    let mut layout = terminals(&[&[(10, 0, 0)], &[(20, 0, 0)]]);
    layout.get_mut(&0).unwrap().extend([plugin(8, VIEW_URL), plugin(12, VIEW_URL)]);
    let told = daemon.handle(Event::Panes(layout));
    assert_eq!(pushed_repos(&told), [(vec![12], [(2, PathBuf::from("/work/proj"))].into())]);
}
