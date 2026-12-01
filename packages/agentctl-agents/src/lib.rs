//! Zellij の中で動いている Claude（`agentctl list --json`）をサイドバーに見せ、操作するプラグイン。
//! 一覧は定期的に agentctl に尋ねるだけで、記録は持たない。タブの印は zellij-workspaces に `workspaces-badges` で送る。

pub mod core;
pub mod infrastructure;
pub mod presentation;

#[cfg(any(test, feature = "testing"))]
pub mod testing;
