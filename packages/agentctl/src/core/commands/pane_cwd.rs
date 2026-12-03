use std::path::PathBuf;

use super::{Ctx, Output};
use crate::core::domain::pane_cwd;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// hook の入力の `cwd` を、このペインの記録にする。
    Record,
    /// このペインの記録を消す。
    Forget,
}

pub struct Input {
    pub action: Action,
}

fn record_file(ctx: &Ctx) -> Option<PathBuf> {
    let (session, pane) = ctx.zellij_session.zip(ctx.zellij_pane)?;
    pane_cwd::record_path(ctx.state_dir, session, pane)
}

/// Claude Code の hook から呼ばれる。記録できなくても、Claude の動作を止めないよう、いつも成功で終わる（理由は標準エラー出力へ）。
pub fn run(ctx: &Ctx, input: Input) -> Output {
    // Zellij の外（ペインの記録の対象がない）は何もしない
    let Some(file) = record_file(ctx) else { return Output::Text(String::new()) };
    match input.action {
        // 同じペインで新しい Claude が起動したのなら、別のセッションの記録は上書きしてよい（入れ子の `claude` には、hooks が付かない）
        Action::Record => {
            let stdin = ctx.stdin.read_all();
            match pane_cwd::cwd_of_hook(&stdin) {
                Some(cwd) => {
                    let record = pane_cwd::Record { cwd, session_id: pane_cwd::session_id_of_hook(&stdin) };
                    if let Err(error) = ctx.files.write(&file, &record.to_text()) {
                        eprintln!("agentctl: warning: cannot record the directory: {error}");
                    }
                    // 保存したセッションの再開先も、今いるディレクトリ（worktree）にする
                    let pane = ctx.zellij_pane.and_then(|pane| pane.parse::<u32>().ok());
                    if let Some(pane) = pane {
                        if let Err(error) = ctx.zellij.set_resurrect_command(ctx.zellij_session, pane, &record.cwd, ctx.shell) {
                            eprintln!("agentctl: warning: {error}");
                        }
                    }
                }
                None => eprintln!("agentctl: warning: the hook input has no usable cwd"),
            }
        }
        // 自分のセッションの記録だけ消す。読めない記録は、だれの終わりでも消す
        Action::Forget => {
            let mine = pane_cwd::session_id_of_hook(&ctx.stdin.read_all());
            let theirs = ctx.files.read(&file).ok().flatten().and_then(|text| pane_cwd::Record::parse(&text));
            if theirs.is_none_or(|record| record.session_id.is_none() || record.session_id == mine) {
                ctx.files.remove_file(&file);
            }
        }
    }
    Output::Text(String::new())
}
