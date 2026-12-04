use crate::common::*;
use agentctl::core::error::Kind;
use serde_json::json;

fn nix_project(world: &World, path: &std::path::Path) {
    world.config(&format!("[[projects]]\npath = \"{}\"\nclaude_config_dir = \"/nix-account\"\n", path.display()));
}

fn user_projects(world: &World) -> Vec<(String, Option<String>)> {
    let list = world.run(&["project", "list"]).json();
    list.as_array()
        .unwrap()
        .iter()
        .filter(|p| p["source"] == "user")
        .map(|p| (p["path"].as_str().unwrap().to_string(), p["config_dir"].as_str().map(str::to_string)))
        .collect()
}

#[test]
fn add_records_a_directory_with_an_optional_account_and_returns_the_list() {
    let world = World::new();
    let mine = world.plain_dir("mine");

    let run = world.run(&["project", "add", p(&mine), "--config-dir", "~/.claude-mine"]);

    assert_eq!(
        run.json(),
        json!([{"path": mine, "name": "mine", "config_dir": world.home.join(".claude-mine"), "exists": true, "source": "user"}])
    );
    assert_eq!(user_projects(&world), [(p(&mine).to_string(), Some(p(&world.home.join(".claude-mine")).to_string()))]);
}

#[test]
fn add_without_an_account_records_a_project_that_only_shows_in_the_list() {
    let world = World::new();
    let mine = world.plain_dir("mine");

    world.run(&["project", "add", p(&mine)]).json();

    assert_eq!(user_projects(&world), [(p(&mine).to_string(), None)]);
}

#[test]
fn adding_the_same_directory_again_keeps_one_entry_and_keeps_its_account_unless_given_a_new_one() {
    let world = World::new();
    let mine = world.plain_dir("mine");
    world.run(&["project", "add", p(&mine), "--config-dir", "/acc/one"]).json();

    world.run(&["project", "add", p(&mine)]).json();
    assert_eq!(user_projects(&world), [(p(&mine).to_string(), Some("/acc/one".to_string()))]);

    world.run(&["project", "add", p(&mine), "--config-dir", "/acc/two"]).json();
    assert_eq!(user_projects(&world), [(p(&mine).to_string(), Some("/acc/two".to_string()))]);
}

#[test]
fn the_projects_you_add_are_kept_in_projects_toml_next_to_the_config() {
    let world = World::new();
    let mine = world.plain_dir("mine");

    world.run(&["project", "add", p(&mine)]).json();

    let saved = world.files.text(&world.config_dir_file("projects.toml")).expect("projects.toml is written next to the config");
    assert!(saved.contains(p(&mine)), "{saved}");
}

/// `CLAUDE_CONFIG_DIR` に渡す値なので、`~` を残したり、実行した場所によって意味が変わる相対パスのまま保存したりしない。
#[test]
fn add_saves_the_account_directory_with_the_tilde_expanded_and_relative_to_where_it_ran() {
    let world = World::new();
    let mine = world.plain_dir("mine");
    let theirs = world.plain_dir("theirs");
    let saved = || world.files.text(&world.config_dir_file("projects.toml")).unwrap();

    world.run(&["project", "add", p(&mine), "--config-dir", "~/.claude-mine"]).json();
    world.run(&["project", "add", p(&theirs), "--config-dir", "accounts/theirs"]).json();

    assert!(saved().contains(&format!("\"{}\"", p(&world.home.join(".claude-mine")))), "{}", saved());
    assert!(saved().contains(&format!("\"{}\"", p(&world.root.join("accounts/theirs")))), "{}", saved());
    assert!(!saved().contains('~'), "{}", saved());
}

#[test]
fn add_expands_a_tilde_in_the_path() {
    let world = World::new();
    world.mkdir(&world.home.join("code/app"));

    world.run(&["project", "add", "~/code/app"]).json();

    assert_eq!(user_projects(&world), [(p(&world.home.join("code/app")).to_string(), None)]);
}

#[test]
fn add_refuses_a_directory_nix_manages_and_writes_nothing() {
    let world = World::new();
    let managed = world.plain_dir("managed");
    nix_project(&world, &managed);

    let run = world.run(&["project", "add", p(&managed), "--config-dir", "/other"]);

    assert_eq!(run.kind(), Kind::Refused);
    assert!(!world.exists(&world.config_dir_file("projects.toml")));
}

#[test]
fn add_refuses_something_that_is_not_a_directory() {
    let world = World::new();
    let repo = world.repo("repo");

    assert_eq!(world.run(&["project", "add", p(&repo.path.join("README.md"))]).kind(), Kind::Invalid);
    assert_eq!(world.run(&["project", "add", p(&world.root.join("nowhere"))]).kind(), Kind::Io);
    assert!(!world.exists(&world.config_dir_file("projects.toml")));
}

#[test]
fn remove_forgets_a_project_you_added_even_after_its_directory_is_gone() {
    let world = World::new();
    let mine = world.plain_dir("mine");
    let other = world.plain_dir("other");
    world.run(&["project", "add", p(&mine)]).json();
    world.run(&["project", "add", p(&other)]).json();
    world.files.remove_all(&mine);

    let run = world.run(&["project", "remove", p(&mine)]);

    let listed = run.json();
    let remaining: Vec<&str> = listed.as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert_eq!(remaining, ["other"]);
    assert_eq!(user_projects(&world), [(p(&other).to_string(), None)]);
}

#[test]
fn remove_refuses_a_directory_nix_manages() {
    let world = World::new();
    let managed = world.plain_dir("managed");
    nix_project(&world, &managed);

    assert_eq!(world.run(&["project", "remove", p(&managed)]).kind(), Kind::Refused);
    assert!(!world.exists(&world.config_dir_file("projects.toml")));
}

#[test]
fn remove_says_when_the_directory_is_not_one_of_your_projects() {
    let world = World::new();
    let mine = world.plain_dir("mine");

    assert_eq!(world.run(&["project", "remove", p(&mine)]).kind(), Kind::NotFound);
}

#[test]
fn list_shows_the_nix_projects_and_yours() {
    let world = World::new();
    let managed = world.plain_dir("managed");
    let mine = world.plain_dir("mine");
    nix_project(&world, &managed);
    world.run(&["project", "add", p(&mine)]).json();

    let list = world.run(&["project", "list"]).json();

    let sources: Vec<(&str, &str)> =
        list.as_array().unwrap().iter().map(|p| (p["name"].as_str().unwrap(), p["source"].as_str().unwrap())).collect();
    assert_eq!(sources, [("managed", "nix"), ("mine", "user")]);
}

/// add と remove は、設定（config.toml と projects.toml）をそれぞれ 1 回だけ読み、保存したあとの一覧は読み直さずに作る。
#[test]
fn add_and_remove_read_the_config_and_your_projects_once() {
    let world = World::new();
    let managed = world.plain_dir("managed");
    nix_project(&world, &managed);
    let mine = world.plain_dir("mine");
    let projects = world.config_dir_file("projects.toml");

    for args in [["project", "add", p(&mine)], ["project", "remove", p(&mine)]] {
        let (config_before, projects_before) = (world.files.reads_of(&world.config_file), world.files.reads_of(&projects));

        world.run(&args).json();

        assert_eq!(world.files.reads_of(&world.config_file) - config_before, 1, "{args:?}: config.toml");
        assert_eq!(world.files.reads_of(&projects) - projects_before, 1, "{args:?}: projects.toml");
    }
}
