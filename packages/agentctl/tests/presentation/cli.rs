//! `src/presentation/cli.rs`: clap の定義の整合と、部品どうしの約束（agentctl-agents が `agentctl_types::Call` で組み立てる引数を、agentctl が同じ `Call` に読み戻せる）。

use agentctl::core::commands::Request;
use agentctl::presentation::cli::{self, Cli, Command, Target};
use agentctl_types::contract::calls;
use agentctl_types::{Call, Split};
use clap::CommandFactory;

#[test]
fn the_clap_definition_is_consistent() {
    Cli::command().debug_assert();
}

/// clap が表示する文章（ヘルプか、使い方の誤り）。`agentctl` が端末に出すものと同じ。
/// workspace をまとめてビルドすると、zellij-utils が clap の `wrap_help` を有効にして長い行を折り返すので、
/// 折り返さない幅を指定して、ビルドの組み合わせに左右されないようにする。
fn clap_text(args: &[&str]) -> String {
    let mut argv = vec!["agentctl"];
    argv.extend_from_slice(args);
    Cli::command().term_width(usize::MAX).try_get_matches_from(argv).expect_err("clap prints help or an error").to_string()
}

/// `layout` は `--default` だけを受け付け、それが無ければ断る（ヘルプも引数の受け付け方も変えない）。
#[test]
fn layout_requires_the_default_flag_and_keeps_its_help() {
    assert_eq!(
        clap_text(&["layout", "--help"]),
        "Print a Zellij layout\n\nUsage: agentctl layout [OPTIONS] --default\n\nOptions:\n      --default  The session's default layout (frame for every tab)\n      --json     Print results (and errors) as JSON\n  -h, --help     Print help\n",
    );
    assert_eq!(
        clap_text(&["layout"]),
        "error: the following required arguments were not provided:\n  --default\n\nUsage: agentctl layout --default\n\nFor more information, try '--help'.\n",
    );
    assert_eq!(
        clap_text(&["layout", "--default", "--default"]),
        "error: the argument '--default' cannot be used multiple times\n\nUsage: agentctl layout [OPTIONS] --default\n\nFor more information, try '--help'.\n",
    );
    assert!(matches!(cli::parse(["agentctl", "layout", "--default"]).map(|cli| cli.command), Ok(Command::Layout(_))));
}

/// `new-pane --direction` の値は `right` と `down` だけ。
#[test]
fn new_pane_takes_right_or_down_as_the_direction_and_keeps_its_help() {
    assert_eq!(
        clap_text(&["new-pane", "--help"]),
        "Open a terminal pane (a split of --pane) in the directory Claude is working in\n\nUsage: agentctl new-pane [OPTIONS] --direction <DIRECTION>\n\nOptions:\n      --direction <DIRECTION>        [possible values: right, down]\n      --json                         Print results (and errors) as JSON\n      --pane <PANE>                  The terminal pane to split; its recorded directory is used (none: no record)\n      --session <SESSION>            The Zellij session; defaults to `$ZELLIJ_SESSION_NAME`\n      --fallback-cwd <FALLBACK_CWD>  The directory to use when Claude's is unknown\n  -h, --help                         Print help\n",
    );
    assert_eq!(
        clap_text(&["new-pane", "--direction", "up"]),
        "error: invalid value 'up' for '--direction <DIRECTION>'\n  [possible values: right, down]\n\nFor more information, try '--help'.\n",
    );
    for (value, split) in [("right", Split::Right), ("down", Split::Down)] {
        let parsed = cli::parse(["agentctl", "new-pane", "--direction", value]).map(|cli| Request::from(cli.command));
        assert!(matches!(parsed, Ok(Request::NewPane(ref input)) if input.split == split), "{value}");
    }
}

/// `launch` は手で打つ手順として README に載っている。ヘルプと引数の受け付け方を変えない。
#[test]
fn launch_keeps_its_arguments_and_help() {
    assert_eq!(
        clap_text(&["launch", "--help"]),
        "Create a worktree and open a Zellij tab running Claude in it\n\nUsage: agentctl launch [OPTIONS] --target <TARGET> --branch <BRANCH>\n\nOptions:\n      --cwd <CWD>\n          [default: .]\n\n      --json\n          Print results (and errors) as JSON\n\n      --target <TARGET>\n          Possible values:\n          - new:   Branch off the default branch\n          - child: Branch off the current HEAD of `--cwd`\n\n      --branch <BRANCH>\n          \n\n      --base <BASE>\n          Base ref; overrides the default of `new` and `child`\n\n      --focus\n          \n\n  -h, --help\n          Print help (see a summary with '-h')\n",
    );
    let parsed = cli::parse(["agentctl", "launch", "--cwd", "/r", "--target", "child", "--branch", "-b", "--base", "main", "--focus"])
        .map(|cli| Request::from(cli.command));
    let Ok(Request::Launch(input)) = parsed else { panic!("not a launch request") };
    assert_eq!(input.cwd, std::path::PathBuf::from("/r"));
    assert_eq!(input.target, agentctl::core::commands::launch::Target::Child);
    assert_eq!((input.branch.as_str(), input.base.as_deref(), input.focus), ("-b", Some("main"), true));
}

fn read_call(argv: &[String]) -> Result<Call, String> {
    let parsed = cli::parse(argv).map_err(|error| error.message)?;
    let json = parsed.json;
    let require = |holds: bool, what: &str| if holds { Ok(()) } else { Err(format!("{what} is not as promised")) };
    Ok(match parsed.command {
        Command::List => {
            require(json, "--json")?;
            Call::List
        }
        Command::Projects => {
            require(json, "--json")?;
            Call::Projects
        }
        Command::Workspace(a) => {
            require(json && a.focus, "--json and --focus")?;
            Call::Workspace { repo: a.repo }
        }
        Command::StatusCheck(a) => {
            require(json, "--json")?;
            Call::StatusCheck { path: a.path }
        }
        Command::Remove(a) => {
            require(json, "--json")?;
            Call::Remove { path: a.path, delete_branch: a.delete_branch, force: a.force }
        }
        Command::Open(a) => {
            require(!json, "no --json")?;
            Call::Open { path: a.path, cwd: a.cwd }
        }
        Command::Launch(a) => {
            require(json && a.target == Target::Child && a.base.is_none() && !a.focus, "--json, --target child, no base, no focus")?;
            Call::Launch { cwd: a.cwd, branch: a.branch }
        }
        Command::NewPane(a) => {
            require(json, "--json")?;
            Call::NewPane { split: a.direction.into(), pane_id: a.pane, session: a.session, fallback_cwd: a.fallback_cwd }
        }
        other => return Err(format!("{other:?} is not something agentctl-agents asks for")),
    })
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig { failure_persistence: None, ..proptest::prelude::ProptestConfig::default() })]
    #[test]
    fn the_arguments_of_any_call_are_read_back_by_agentctl_as_the_same_call(call in calls()) {
        proptest::prop_assert_eq!(read_call(&call.argv()), Ok(call));
    }
}
