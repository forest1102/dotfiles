//! Zellij のタブを group（セッション）→ リポジトリ → タブの木で見せるサイドバー。
//! 外から「タブの印」と「バーの右端の文字」を `workspaces-badges` で受け取って表示する。

pub mod core;
pub mod infrastructure;
pub mod presentation;
