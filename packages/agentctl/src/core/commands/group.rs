use std::path::PathBuf;
use std::time::Duration;

use serde::Serialize;

use super::config;
use super::list::observe;
use super::{Ctx, Output};
use crate::core::domain::config::Detect;
use crate::core::domain::detect::may_be_claude;
use crate::core::domain::groups::{summarize, validate_name, SessionInfo};
use crate::core::error::{Error, Kind, Result};

const READY_POLLS: u32 = 100;
const READY_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Serialize)]
struct Created {
    name: String,
    switched: bool,
}

#[derive(Serialize)]
struct Removed {
    removed: String,
    agents: usize,
}

pub struct NewInput {
    pub name: String,
    pub cwd: PathBuf,
    pub switch: bool,
}

pub struct RemoveInput {
    pub name: String,
    pub force: bool,
}

pub fn list(ctx: &Ctx) -> Result<Output> {
    let sessions = ctx.zellij.sessions()?;
    let alive: Vec<SessionInfo> = sessions.iter().filter(|session| !session.exited).cloned().collect();
    Output::of(&summarize(&sessions, &observe(ctx, &alive)?))
}

/// 作ったグループが応えるまで、間を置いて確かめる。応える前に移る・消すなどを当てると、
/// 「見つからない」になり、グループも失われることがある。
fn wait_until_ready(ctx: &Ctx, name: &str) -> Result<()> {
    for _ in 0..READY_POLLS {
        if ctx.zellij.session_ready(name) {
            return Ok(());
        }
        ctx.clock.sleep(READY_INTERVAL);
    }
    Err(Error::process(format!("group {name} was created but did not respond within {} seconds", (READY_INTERVAL * READY_POLLS).as_secs())))
}

pub fn new(ctx: &Ctx, args: &NewInput) -> Result<Output> {
    // 作ってから失敗しないよう、移れないとわかっているなら先に断る
    if args.switch && !ctx.zellij.active() {
        return Err(Error::new(Kind::NotInZellij, "--switch needs a Zellij session to move (ZELLIJ is not set)"));
    }
    validate_name(&args.name, &ctx.zellij.sessions()?).map_err(Error::invalid)?;
    ctx.zellij.create_session(&args.name, &args.cwd)?;
    wait_until_ready(ctx, &args.name)?;
    if args.switch {
        ctx.zellij.switch_session(&args.name, Some(&args.cwd))?;
    }
    Output::of(&Created { name: args.name.clone(), switched: args.switch })
}

pub fn remove(ctx: &Ctx, args: &RemoveInput) -> Result<Output> {
    let sessions = ctx.zellij.sessions()?;
    let session = sessions
        .iter()
        .find(|session| session.name == args.name)
        .ok_or_else(|| Error::new(Kind::NotFound, format!("no group named {}", args.name)))?;
    // 画面は読まず、`list-panes` だけで数える。分からないときは、あるものとして断る。
    // --force では確認を飛ばすので、設定が読めなくても既定の名前で数えて消す
    let names = match config::load(ctx, None) {
        Ok(config) => config.detect.commands,
        Err(_) if args.force => Detect::default().commands,
        Err(error) => return Err(error),
    };
    // 終わったセッションには動いているものが無く、`list-panes` も失敗する
    let panes = if session.exited { Ok(Vec::new()) } else { ctx.zellij.list_panes(&args.name) };
    let running: Vec<String> = panes
        .as_ref()
        .map(|panes| {
            panes.iter().filter(|pane| may_be_claude(pane, &names)).map(|pane| format!("{} (pane {})", pane.tab_name, pane.id)).collect()
        })
        .unwrap_or_default();
    if !args.force {
        if session.current {
            return Err(Error::new(Kind::Refused, "this is the current group; switch to another one first (or use --force)"));
        }
        if let Err(error) = &panes {
            return Err(Error::new(
                Kind::Refused,
                format!("cannot tell whether group {} has running agents ({error}); use --force to remove it anyway", args.name),
            ));
        }
        if !running.is_empty() {
            let mut error = Error::new(
                Kind::Refused,
                format!("group {} has {} running agents; use --force to remove it anyway", args.name, running.len()),
            );
            error.files = running;
            return Err(error);
        }
    }
    ctx.zellij.delete_session(&args.name)?;
    Output::of(&Removed { removed: args.name.clone(), agents: running.len() })
}
