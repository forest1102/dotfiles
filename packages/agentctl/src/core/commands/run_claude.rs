use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::{config, Ctx, Output};
use crate::core::domain::{account, pane_cwd};
use crate::core::error::{Error, Result};
use crate::core::ports::claude::Invocation;
use crate::core::ports::jobs::Wait;

pub struct Input {
    pub cwd: PathBuf,
    pub args: Vec<OsString>,
    /// 終わったら `Ctx.shell` に置き換わる（Claude は、端末の前面のジョブとして動く）。
    pub then_shell: bool,
}

/// `claude` に置き換わる。戻ってくるのは失敗したときだけ。
/// 設定が読めなくても、`claude` は必ず起動する（アカウントは既定のまま）。
pub fn run(ctx: &Ctx, args: Input) -> Result<Output> {
    let then_shell = args.then_shell;
    // 設定や git の読み込み、Zellij への依頼の間の Ctrl-c で、このプロセス（ペインの子）が死なないよう、何よりも先に無視する
    if then_shell {
        ctx.jobs.ignore_job_signals();
    }
    // 実体のディレクトリは、アカウントを決めるときと、再開先を宣言するときの両方で使う
    let real = ctx.files.resolve(&args.cwd);
    let account = || -> Result<Option<PathBuf>> {
        let cwd = real.clone()?;
        let repo = ctx.git.repo(&cwd);
        let config = config::load(ctx, repo.as_ref().map(|repo| repo.main_root.as_path()))?;
        let roots = repo.as_ref().map(|repo| (repo.toplevel.as_path(), repo.main_root.as_path()));
        Ok(account::resolve(&config, &cwd, roots, ctx.home))
    };
    let resolved = account().unwrap_or_else(|error| {
        eprintln!("agentctl: warning: {error}; starting claude with the default account");
        None
    });
    // Zellij のペインの中では、Claude が今いるディレクトリを記録する hooks を足す（`new-pane` が読む）。
    let record = ctx
        .zellij_session
        .zip(ctx.zellij_pane)
        .and_then(|(session, pane)| Some((session, pane, pane_cwd::record_path(ctx.state_dir, session, pane)?)));
    let pane = record.as_ref().map(|(session, pane, _)| (*session, *pane));
    let mark = pane.map(|(session, pane)| pane_cwd::mark(session, pane));
    // `claude` の中でさらに起動した `claude`（同じペイン）は、外側の記録を上書きして消してしまうので、hooks を付けない。
    // 目印は、新しいセッションのサーバーなどにも引き継がれる。その場合は別のペインなので、値が一致しない
    let nested = mark.is_some() && ctx.hooked_pane == mark.as_deref();
    // 利用者が `--settings` を渡しているときは、重ねた場合の扱いを確かめられていないので足さない
    let own_settings = pane_cwd::has_settings_flag(&args.args);
    let hooked = mark.is_some() && !nested && !own_settings;
    if let (Some((_, _, file)), false, true) = (&record, nested, own_settings) {
        // 記録を更新する hooks が無いので、古い記録は拾わせない
        ctx.files.remove_file(file);
    }
    // 保存したセッションを再開したとき、このペインは Claude の待機ペインではなく、そのディレクトリで始まる普通のシェルになる。
    // 失敗しても、Claude の起動は止めない
    if let (Some((session, pane)), false) = (pane, nested) {
        if let (Ok(real), Ok(id)) = (&real, pane.parse::<u32>()) {
            if let Err(error) = ctx.zellij.set_resurrect_command(Some(session), id, real, ctx.shell) {
                eprintln!("agentctl: warning: {error}");
            }
        }
    }
    let mut claude_args = Vec::new();
    if hooked {
        claude_args.extend([OsString::from("--settings"), OsString::from(pane_cwd::hook_settings(ctx.self_cmd))]);
    }
    claude_args.extend(args.args);
    let invocation = Invocation {
        // シェルで明示した `CLAUDE_CONFIG_DIR=… claude` は、プロジェクトの設定より優先する
        config_dir: ctx.claude_config_dir.map(Path::to_path_buf).or(resolved),
        dir: args.cwd,
        args: claude_args,
        hooked: mark.filter(|_| hooked),
    };
    if then_shell {
        // Claude が終わったら、このペインの復元先の宣言は消す（そのあとのシェルは、実際の cwd で保存される）
        let declared = pane.filter(|_| !nested).and_then(|(session, pane)| Some((session, pane.parse::<u32>().ok()?)));
        return Err(run_then_shell(ctx, &invocation, declared));
    }
    Err(ctx.claude.exec(&invocation))
}

/// Claude を端末の前面のジョブとして動かし、終わったら自分をシェルに置き換える（シェルのジョブ制御と同じ手順）。
/// 端末のシグナルは、`run` の先頭から無視している。
/// - Zellij は前面のプロセスで Claude を見つけるので、Claude は別のプロセスグループで、前面にする。
/// - 自分の準備中（設定・git・zellij）の Ctrl-c は無視され、Claude はそのまま起動する。起動した後の Ctrl-c は前面の Claude に届き、自分は生き残って、シェルに移る。
/// - シェルがないので、止められた（Ctrl-z）Claude は、前面に戻して再開する（一時停止は効かない）。
/// - Claude が終わったら、端末の設定を起動前に戻す。シグナルで死んだときは、Claude が戻せなかった端末のモードも戻す。
/// - Claude が起動できなくても、シェルには移る。
fn run_then_shell(ctx: &Ctx, invocation: &Invocation, declared: Option<(&str, u32)>) -> Error {
    let jobs = ctx.jobs;
    jobs.save_terminal();
    let mut killed = false;
    match jobs.spawn(invocation) {
        Ok(pid) => loop {
            match jobs.wait(pid) {
                Ok(Wait::Stopped) => jobs.resume(pid),
                Ok(Wait::Exited) => break,
                Ok(Wait::Killed) => {
                    killed = true;
                    break;
                }
                Err(error) => {
                    eprintln!("agentctl: warning: {error}");
                    break;
                }
            }
        },
        Err(error) => eprintln!("agentctl: warning: {error}"),
    }
    jobs.reclaim_foreground();
    jobs.restore_terminal(killed);
    if let Some((session, pane)) = declared {
        if let Err(error) = ctx.zellij.clear_resurrect_command(Some(session), pane) {
            eprintln!("agentctl: warning: {error}");
        }
        // Claude が去ったことをサイドバーに知らせる（シグナルで死んで `SessionEnd` の hook が走らなかったときの分も）
        let left = pane_cwd::sidebar_payload(pane, None);
        if let Err(error) = ctx.zellij.pipe(Some(session), pane_cwd::SIDEBAR_PIPE, &left) {
            eprintln!("agentctl: warning: {error}");
        }
    }
    jobs.restore_job_signals();
    jobs.exec_shell(ctx.shell)
}
