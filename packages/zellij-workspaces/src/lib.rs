//! Zellij のタブを group（セッション）→ リポジトリ → worktree → タブの木で見せ、その下に Zellij の中で動いている Claude の一覧
//! を、Zellij に問って（`list-panes` と `dump-screen`）出すサイドバー。タブの印は一覧から作って木の行に付ける。
//! バーの右端の文字は `workspaces-badges` で別のペイン（バー）に送り、外からも同じ pipe で受け取って表示する。

pub mod core;
pub mod infrastructure;
pub mod presentation;
