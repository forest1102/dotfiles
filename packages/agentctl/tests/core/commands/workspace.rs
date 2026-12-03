use crate::common::*;
use agentctl::core::error::Kind;
use serde_json::json;

#[test]
fn it_opens_a_tab_named_after_the_directory_running_claude_in_it() {
    let world = World::new();
    let repo = world.repo("my proj");

    let run = world.run(&["workspace", "--repo", p(&repo.path)]);

    assert_eq!(run.json(), json!({"tab_id": 1, "name": "my proj", "path": repo.path}));
    let tabs = world.zellij.tabs();
    assert_eq!(tabs.len(), 1);
    assert_eq!((tabs[0].name.as_str(), &tabs[0].cwd, tabs[0].focus), ("my proj", &repo.path, false));
    // Neovim は付けない（worktree のタブだけが持つ）
    // Claude は agentctl が端末の前面のジョブとして動かし、終わればそのペインは普通のシェルになる。シェルは、そのディレクトリで始まる
    assert_eq!(tabs[0].layout.commands(), [vec!["agentctl", "run-claude", "--cwd", p(&repo.path), "--then-shell"]]);
    assert_eq!(tabs[0].layout.pane_property("agentctl", "cwd").as_deref(), Some(p(&repo.path)));
    assert_eq!(tabs[0].layout.pane_property("agentctl", "close_on_exit").as_deref(), Some("true"), "leaving the shell closes the pane");
    assert_eq!(tabs[0].layout.plugins(), sidebar_frame());
}

#[test]
fn it_passes_a_directory_name_to_claude_intact_whatever_characters_it_has() {
    let world = World::new();

    for name in ["quote\"d", "back\\slash", "tab\there", "line\nbreak", "日本語 ✻", "brace{}", "sp ace", "$(x)"] {
        let dir = world.plain_dir(name);
        world.run(&["workspace", "--repo", p(&dir)]).json();
        let layout = world.zellij.tabs().last().unwrap().layout.clone();
        assert_eq!(layout.commands(), [vec!["agentctl", "run-claude", "--cwd", p(&dir), "--then-shell"]], "{name:?}");
        assert_eq!(layout.pane_property("agentctl", "cwd").as_deref(), Some(p(&dir)), "{name:?}");
    }
}

#[test]
fn a_tilde_means_the_home_directory_and_a_plain_directory_works() {
    let world = World::new();
    world.mkdir(&world.home.join("notes"));

    let run = world.run(&["workspace", "--repo", "~/notes"]);

    assert_eq!((run.json()["name"].clone(), run.json()["path"].clone()), (json!("notes"), json!(world.home.join("notes"))));
}

#[test]
fn the_tab_is_focused_with_the_flag_or_when_the_config_or_the_repository_asks() {
    let world = World::new();
    let repo = world.repo("repo");
    let focused = |world: &World| world.zellij.tabs().last().unwrap().focus;

    world.run(&["workspace", "--repo", p(&repo.path), "--focus"]).json();
    assert!(focused(&world));

    world.config("[launch]\nfocus = true\n");
    world.run(&["workspace", "--repo", p(&repo.path)]).json();
    assert!(focused(&world), "the global config");

    world.config("");
    world.write(&repo.path.join(".agentctl.toml"), "[launch]\nfocus = true\n");
    world.run(&["workspace", "--repo", p(&repo.path)]).json();
    assert!(focused(&world), "the repository's own config");
}

#[test]
fn it_refuses_outside_zellij_and_for_something_that_is_not_a_directory() {
    let world = World::new();
    let repo = world.repo("repo");
    let file = repo.path.join("README.md");

    assert_eq!(world.run(&["workspace", "--repo", p(&file)]).kind(), Kind::Invalid);
    assert_eq!(world.run(&["workspace", "--repo", p(&world.root.join("nowhere"))]).kind(), Kind::Io);

    world.zellij.outside();
    assert_eq!(world.run(&["workspace", "--repo", p(&repo.path)]).kind(), Kind::NotInZellij);
    assert!(world.zellij.tabs().is_empty());
}

#[test]
fn it_reports_an_io_error_when_the_tab_cannot_open() {
    let world = World::new();
    let repo = world.repo("repo");
    world.zellij.cannot_open_tabs();

    assert_eq!(world.run(&["workspace", "--repo", p(&repo.path)]).kind(), Kind::Io);
}
