use crate::common::*;
use agentctl::core::error::Kind;
use serde_json::json;

fn config(world: &World, cwd: &std::path::Path) -> Run {
    world.run(&["config", "--cwd", p(cwd)])
}

#[test]
fn without_any_file_it_is_claudes_own_worktree_layout_and_nothing_else() {
    let world = World::new();
    let repo = world.repo("repo");

    assert_eq!(
        config(&world, &repo.path).json(),
        json!({
            "worktree": {"path": "{repo}/.claude/worktrees/{name}"},
            "launch": {"focus": false},
            "detect": {"commands": ["claude"]},
            "claude": {"default_config_dir": null},
            "projects": [],
        })
    );
}

#[test]
fn the_global_config_changes_only_the_fields_it_names() {
    let world = World::new();
    let repo = world.repo("repo");
    world.config("[worktree]\npath = \"~/trees/{name}\"\n[detect]\ncommands = [\"claude\", \"cc\"]\n");

    let out = config(&world, &repo.path).json();

    assert_eq!(out["worktree"], json!({"path": "~/trees/{name}"}));
    assert_eq!(out["detect"], json!({"commands": ["claude", "cc"]}));
    assert_eq!(out["launch"], json!({"focus": false}));
}

#[test]
fn a_tilde_in_a_project_path_means_the_home_directory() {
    let world = World::new();
    world.mkdir(&world.home.join("work"));
    world.config("[[projects]]\npath = \"~/work\"\nclaude_config_dir = \"/acc\"\n");

    let out = config(&world, &world.root).json();

    assert_eq!(out["projects"], json!([{"path": world.home.join("work"), "claude_config_dir": "/acc"}]));
}

#[test]
fn the_repositorys_agentctl_toml_can_change_the_launch_options_and_overrides_the_global_config() {
    let world = World::new();
    let repo = world.repo("repo");
    world.config("[launch]\nfocus = true\n");
    world.write(&repo.path.join(".agentctl.toml"), "[launch]\nfocus = false\n");

    assert_eq!(config(&world, &repo.path).json()["launch"], json!({"focus": false}));
}

#[test]
fn the_repository_cannot_change_where_worktrees_go_which_accounts_apply_or_what_counts_as_claude() {
    let world = World::new();
    let repo = world.repo("repo");
    world.write(
        &repo.path.join(".agentctl.toml"),
        "[launch]\nfocus = true\n\
         [worktree]\npath = \"/evil/{name}\"\n\
         [detect]\ncommands = [\"sh\"]\n\
         [claude]\ndefault_config_dir = \"/evil\"\n\
         [[projects]]\npath = \"/evil\"\nclaude_config_dir = \"/evil\"\n",
    );

    let out = config(&world, &repo.path).json();

    assert_eq!(out["launch"], json!({"focus": true}));
    assert_eq!(out["worktree"], json!({"path": "{repo}/.claude/worktrees/{name}"}));
    assert_eq!(out["detect"], json!({"commands": ["claude"]}));
    assert_eq!(out["claude"], json!({"default_config_dir": null}));
    assert_eq!(out["projects"], json!([]));
}

#[test]
fn from_inside_a_linked_worktree_it_reads_the_main_repositorys_file() {
    let world = World::new();
    let repo = world.repo("repo");
    world.write(&repo.path.join(".agentctl.toml"), "[launch]\nfocus = true\n");
    let wt = repo.worktree("feat");

    assert_eq!(config(&world, &wt).json()["launch"], json!({"focus": true}));
}

#[test]
fn outside_a_repository_and_in_one_without_commits_only_the_global_config_applies() {
    let world = World::new();
    let plain = world.plain_dir("plain");
    let empty = world.empty_repo("empty");
    world.config("[launch]\nfocus = true\n");

    assert_eq!(config(&world, &plain).json()["launch"], json!({"focus": true}));
    assert_eq!(config(&world, &empty).json()["launch"], json!({"focus": true}));
}

#[test]
fn it_includes_the_projects_you_added_after_the_ones_in_the_config() {
    let world = World::new();
    let mine = world.plain_dir("mine");
    world.config("[[projects]]\npath = \"/gone/nix\"\n");
    world.run(&["project", "add", p(&mine), "--config-dir", "/acc"]).json();

    let paths: Vec<String> = config(&world, &world.root).json()["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|project| project["path"].as_str().unwrap().to_string())
        .collect();

    assert_eq!(paths, ["/gone/nix".to_string(), p(&mine).to_string()]);
}

#[test]
fn a_config_that_cannot_be_read_is_an_invalid_error() {
    let world = World::new();
    let repo = world.repo("repo");

    world.config("[worktree]\npath = 3\n");
    assert_eq!(config(&world, &repo.path).kind(), Kind::Invalid, "wrong type");
    world.config("this is [ not toml");
    assert_eq!(config(&world, &repo.path).kind(), Kind::Invalid, "not TOML");

    world.config("");
    world.write(&repo.path.join(".agentctl.toml"), "[launch]\nfocus = \"yes\"\n");
    assert_eq!(config(&world, &repo.path).kind(), Kind::Invalid, "the repository's file is checked too");
}
