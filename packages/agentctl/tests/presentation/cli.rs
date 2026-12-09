//! `src/presentation/cli.rs`: clap の定義の整合と、残したコマンドの引数の読み方。

use agentctl::core::commands::Request;
use agentctl::presentation::cli::{self, Cli};
use clap::CommandFactory;

#[test]
fn the_clap_definition_is_consistent() {
    Cli::command().debug_assert();
}

fn request(args: &[&str]) -> Request {
    let argv = std::iter::once("agentctl").chain(args.iter().copied());
    cli::parse(argv).map(|cli| Request::from(cli.command)).unwrap_or_else(|error| panic!("{args:?}: {}", error.message))
}

#[test]
fn run_claude_takes_the_directory_and_passes_everything_after_the_double_dash_to_claude() {
    let Request::RunClaude(input) = request(&["run-claude", "--cwd", "/r", "--", "--model", "-x", "--json"]) else {
        panic!("not a run-claude request")
    };

    assert_eq!(input.cwd, std::path::PathBuf::from("/r"));
    assert_eq!(input.args, ["--model", "-x", "--json"]);
}

#[test]
fn run_claude_defaults_to_the_current_directory_and_no_arguments() {
    let Request::RunClaude(input) = request(&["run-claude"]) else { panic!("not a run-claude request") };

    assert_eq!(input.cwd, std::path::PathBuf::from("."));
    assert!(input.args.is_empty());
}

#[test]
fn the_remaining_commands_are_projects_config_and_project_add_remove_list() {
    assert!(matches!(request(&["projects"]), Request::Projects));
    assert!(matches!(request(&["config"]), Request::Config));
    assert!(cli::parse(["agentctl", "config", "--cwd", "/r"]).is_err());
    assert!(matches!(request(&["project", "list"]), Request::ProjectList));
    assert!(matches!(request(&["project", "add", "/p", "--config-dir", "/a"]), Request::ProjectAdd(_)));
    assert!(matches!(request(&["project", "remove", "/p"]), Request::ProjectRemove(_)));
}

#[test]
fn the_commands_that_belonged_to_zellij_and_worktrees_are_gone() {
    for command in ["launch", "workspace", "open", "remove", "status-check", "new-pane", "pane-cwd", "list", "layout", "group"] {
        assert!(cli::parse(["agentctl", command]).is_err(), "{command}");
    }
    assert!(cli::parse(["agentctl", "run-claude", "--then-shell"]).is_err());
}
