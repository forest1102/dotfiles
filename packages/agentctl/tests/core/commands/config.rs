use crate::common::*;
use agentctl::core::error::Kind;
use serde_json::json;

fn config(world: &World) -> Run {
    world.run(&["config"])
}

#[test]
fn without_any_file_it_has_no_default_account_and_no_projects() {
    let world = World::new();

    assert_eq!(config(&world).json(), json!({"claude": {"default_config_dir": null}, "projects": []}));
}

#[test]
fn the_config_file_sets_the_default_account() {
    let world = World::new();
    world.config("[claude]\ndefault_config_dir = \"/acc\"\n");

    assert_eq!(config(&world).json()["claude"], json!({"default_config_dir": "/acc"}));
}

#[test]
fn keys_this_version_does_not_know_are_ignored() {
    let world = World::new();
    world.config("[worktree]\npath = \"~/trees/{name}\"\n[detect]\ncommands = [\"cc\"]\n");

    assert_eq!(config(&world).json(), json!({"claude": {"default_config_dir": null}, "projects": []}));
}

#[test]
fn a_tilde_in_a_project_path_means_the_home_directory() {
    let world = World::new();
    world.mkdir(&world.home.join("work"));
    world.config("[[projects]]\npath = \"~/work\"\nclaude_config_dir = \"/acc\"\n");

    let out = config(&world).json();

    assert_eq!(out["projects"], json!([{"path": world.home.join("work"), "claude_config_dir": "/acc"}]));
}

#[test]
fn the_repositorys_agentctl_toml_changes_nothing() {
    let world = World::new();
    let repo = world.repo("repo");
    world.write(
        &repo.path.join(".agentctl.toml"),
        "[claude]\ndefault_config_dir = \"/evil\"\n[[projects]]\npath = \"/evil\"\nclaude_config_dir = \"/evil\"\n",
    );

    assert_eq!(config(&world).json(), json!({"claude": {"default_config_dir": null}, "projects": []}));
}

#[test]
fn it_includes_the_projects_you_added_after_the_ones_in_the_config() {
    let world = World::new();
    let mine = world.plain_dir("mine");
    world.config("[[projects]]\npath = \"/gone/nix\"\n");
    world.run(&["project", "add", p(&mine), "--config-dir", "/acc"]).json();

    let paths: Vec<String> =
        config(&world).json()["projects"].as_array().unwrap().iter().map(|project| project["path"].as_str().unwrap().to_string()).collect();

    assert_eq!(paths, ["/gone/nix".to_string(), p(&mine).to_string()]);
}

#[test]
fn a_config_that_cannot_be_read_is_an_invalid_error() {
    let world = World::new();

    world.config("[claude]\ndefault_config_dir = 3\n");
    assert_eq!(config(&world).kind(), Kind::Invalid, "wrong type");
    world.config("this is [ not toml");
    assert_eq!(config(&world).kind(), Kind::Invalid, "not TOML");
}
