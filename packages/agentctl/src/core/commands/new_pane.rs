use std::path::PathBuf;

use agentctl_types::Split;
use serde::Serialize;

use super::{Ctx, Output};
use crate::core::domain::detect::is_running_claude;
use crate::core::domain::pane_cwd;
use crate::core::error::Result;

#[derive(Serialize)]
struct NewPaneOutput {
    cwd: Option<PathBuf>,
    source: &'static str,
}

pub struct Input {
    pub split: Split,
    /// 分けるペイン（フォーカス中の端末）。Claude の記録はこのペインのもの。無ければ、記録は使わない。
    pub pane: Option<u32>,
    /// 省略したときは、環境変数 `ZELLIJ_SESSION_NAME`。
    pub session: Option<String>,
    pub fallback_cwd: Option<PathBuf>,
}

/// ペインが今 Claude を動かしているか。記録は Claude が終わっても残るので、これを確かめてから使う。
/// 記録を書くのは `run-claude`（`claude` の名前で起動する）だけなので、設定の `detect.commands` には頼らない。
/// 一覧を取れなかったときは、安全側（記録は使わない）。
fn runs_claude(ctx: &Ctx, session: &str, pane: u32) -> bool {
    let names = [String::from("claude")];
    ctx.zellij.list_panes(session).is_ok_and(|panes| panes.iter().any(|found| found.id == pane && is_running_claude(found, &names)))
}

/// Claude が記録した worktree（あれば）か、無ければ `fallback_cwd` で、新しい端末ペインを開く。
/// 記録が古い（ディレクトリが無い）ときも、`fallback_cwd`、それも無ければ Zellij の既定。
pub fn run(ctx: &Ctx, input: &Input) -> Result<Output> {
    let session = input.session.as_deref().or(ctx.zellij_session);
    // 記録とそのディレクトリを先に確かめ、あるときだけ Zellij に尋ねる（キーを押すたびに走る）
    let recorded = session
        .zip(input.pane)
        .and_then(|(session, pane)| Some((session, pane, pane_cwd::record_path(ctx.state_dir, session, &pane.to_string())?)))
        .and_then(|(session, pane, file)| Some((session, pane, pane_cwd::Record::parse(&ctx.files.read(&file).ok().flatten()?)?.cwd)))
        .filter(|(_, _, dir)| ctx.files.is_dir(dir))
        .filter(|(session, pane, _)| runs_claude(ctx, session, *pane))
        .map(|(_, _, dir)| dir);
    let fallback = input.fallback_cwd.clone().filter(|dir| ctx.files.is_dir(dir));
    let (cwd, source) = match (recorded, fallback) {
        (Some(dir), _) => (Some(dir), "recorded"),
        (None, Some(dir)) => (Some(dir), "fallback"),
        (None, None) => (None, "none"),
    };
    ctx.zellij.new_pane(session, input.split, cwd.as_deref())?;
    Output::of(&NewPaneOutput { cwd, source })
}
