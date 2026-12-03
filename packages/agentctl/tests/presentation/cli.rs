//! `src/presentation/cli.rs`: clap の定義の整合と、部品どうしの約束（agentctl-agents が `agentctl_types::Call` で組み立てる引数を、agentctl が同じ `Call` に読み戻せる）。

use agentctl::presentation::cli::{self, Cli, Command, Target};
use agentctl_types::contract::calls;
use agentctl_types::Call;
use clap::CommandFactory;

#[test]
fn the_clap_definition_is_consistent() {
    Cli::command().debug_assert();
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
