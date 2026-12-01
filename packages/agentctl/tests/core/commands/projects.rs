use crate::common::*;
use serde_json::json;

fn config_with_projects(world: &World, projects: &[(&std::path::Path, Option<&str>)]) {
    let text: String = projects
        .iter()
        .map(|(path, dir)| {
            let account = dir.map(|dir| format!("claude_config_dir = \"{dir}\"\n")).unwrap_or_default();
            format!("[[projects]]\npath = \"{}\"\n{account}", path.display())
        })
        .collect();
    world.config(&text);
}

#[test]
fn it_lists_the_configured_projects_by_name_with_their_account_and_whether_they_exist() {
    let world = World::new();
    let repo = world.repo("zeta");
    config_with_projects(&world, &[(&repo.path, Some("/accounts/a")), (std::path::Path::new("/gone/alpha"), None)]);

    let run = world.run(&["projects"]);

    assert_eq!(
        run.json(),
        json!([
            {"path": "/gone/alpha", "name": "alpha", "config_dir": null, "exists": false, "source": "nix"},
            {"path": repo.path, "name": "zeta", "config_dir": "/accounts/a", "exists": true, "source": "nix"},
        ])
    );
}

#[test]
fn projects_with_the_same_directory_name_are_told_apart_by_their_parent() {
    let world = World::new();
    config_with_projects(
        &world,
        &[(std::path::Path::new("/y/two/app"), None), (std::path::Path::new("/x/one/app"), None), (std::path::Path::new("/z/solo"), None)],
    );

    let names: Vec<String> =
        world.run(&["projects"]).json().as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_string()).collect();

    assert_eq!(names, ["one/app", "solo", "two/app"]);
}

#[test]
fn a_tilde_in_the_account_means_the_home_directory() {
    let world = World::new();
    config_with_projects(&world, &[(std::path::Path::new("/gone/app"), Some("~/.claude-app"))]);

    assert_eq!(world.run(&["projects"]).json()[0]["config_dir"], json!(world.home.join(".claude-app")));
}

#[test]
fn a_project_without_its_own_account_shows_the_default_account() {
    let world = World::new();
    world.config("[claude]\ndefault_config_dir = \"~/.claude-work\"\n[[projects]]\npath = \"/gone/app\"\n");

    assert_eq!(world.run(&["projects"]).json()[0]["config_dir"], json!(world.home.join(".claude-work")));
}

#[test]
fn the_standard_account_is_never_set_because_setting_it_changes_where_claude_code_keeps_its_login() {
    let world = World::new();
    world.config("[claude]\ndefault_config_dir = \"~/.claude\"\n[[projects]]\npath = \"/gone/app\"\n");

    assert_eq!(world.run(&["projects"]).json()[0]["config_dir"], json!(null));
}

#[test]
fn it_lists_the_projects_you_added_yourself_too_and_project_list_says_the_same() {
    let world = World::new();
    let mine = world.plain_dir("mine");
    config_with_projects(&world, &[(std::path::Path::new("/gone/nix"), None)]);
    world.run(&["project", "add", p(&mine)]).json();

    let projects = world.run(&["projects"]).json();

    let sources: Vec<(&str, &str)> =
        projects.as_array().unwrap().iter().map(|p| (p["name"].as_str().unwrap(), p["source"].as_str().unwrap())).collect();
    assert_eq!(sources, [("mine", "user"), ("nix", "nix")]);
    assert_eq!(world.run(&["project", "list"]).json(), projects);
}

#[test]
fn a_directory_without_an_account_shows_the_account_of_the_directory_it_is_under() {
    let world = World::new();
    let parent = world.plain_dir("w");
    let child = world.plain_dir("w/app");
    config_with_projects(&world, &[(&parent, Some("/a")), (&child, None)]);

    let listed = world.run(&["projects"]).json();

    assert_eq!(
        listed.as_array().unwrap().iter().map(|project| project["config_dir"].clone()).collect::<Vec<_>>(),
        [json!("/a"), json!("/a")]
    );
}

#[test]
fn a_worktree_placed_outside_the_repository_shows_the_account_of_the_main_repository_not_of_the_outer_directory() {
    let world = World::new();
    let repo = world.repo("repo");
    world.config("[worktree]\npath = \"/trees/{name}\"\n");
    let wt = world.launch(&repo, "feat");
    config_with_projects(&world, &[(&repo.path, Some("/a")), (&wt.path, None), (std::path::Path::new("/trees"), Some("/outer"))]);

    let listed = world.run(&["projects"]).json();

    let account_of = |path: &std::path::Path| {
        listed.as_array().unwrap().iter().find(|project| project["path"] == json!(path)).unwrap()["config_dir"].clone()
    };
    assert_eq!(account_of(&wt.path), json!("/a"));
}
