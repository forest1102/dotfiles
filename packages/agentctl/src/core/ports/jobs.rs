use crate::core::error::{Error, Result};
use crate::core::ports::claude::Invocation;

/// 子の状態の変わり方。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    Exited,
    /// シグナルで死んだ（SIGKILL など。端末のモードを戻す機会がなかった）。
    Killed,
    /// 止められた（Ctrl-Z など）。
    Stopped,
}

/// Claude を端末の前面のジョブとして動かし、終わったらシェルに置き換わるための操作（シェルのジョブ制御と同じ手順）。
/// 制御端末が無いときは、前面の操作は何もしない。
pub trait Jobs {
    /// 前面を切り替える間、端末のシグナル（SIGINT / SIGQUIT / SIGTSTP / SIGTTOU / SIGTTIN）を自分は無視する。
    fn ignore_job_signals(&self);
    fn restore_job_signals(&self);
    /// Claude（`invocation`、arg0 は `claude`）を新しいプロセスグループで起動し、端末の前面にする。子のシグナルは既定のまま。
    fn spawn(&self, invocation: &Invocation) -> Result<u32>;
    /// 端末の設定（termios）を覚える。Claude は raw モードなどにして、終わるときに戻す。
    fn save_terminal(&self);
    /// 覚えた端末の設定に戻す。`killed` のときは、Claude が戻さなかった端末のモード（代替画面など）も戻す。
    fn restore_terminal(&self, killed: bool);
    /// 子が終わるか止まるまで待つ。
    fn wait(&self, pid: u32) -> Result<Wait>;
    /// 止まった子を前面に戻して、再開する。
    fn resume(&self, pid: u32);
    /// 前面を自分のプロセスグループに戻す。
    fn reclaim_foreground(&self);
    /// 自分を `shell` に置き換える。戻るのは失敗したときだけ。
    fn exec_shell(&self, shell: &str) -> Error;
}
