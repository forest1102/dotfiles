//! テストの土台。`src` と `tests` の対応:
//! - `src/core/commands/<x>.rs` ↔ `tests/core/commands/<x>.rs`（仕様。ポートは偽物）、`src/core/ports/<x>.rs` ↔ `tests/core/ports/<x>.rs`（偽物が contract を満たす）
//! - `src/infrastructure/<x>.rs` ↔ `tests/infrastructure/<x>.rs`（本物が同じ contract と、本物だけの振る舞い）
//! - `src/presentation/<x>.rs` ↔ `tests/presentation/<x>.rs`（clap の定義、本物のバイナリ）。土台は `fakes/<port>.rs`（偽物）と `contract/<port>.rs`（contract）

// 3 つのバイナリが同じ土台を読み込み、それぞれ一部しか使わない
#![allow(dead_code)]

pub mod contract;
mod fakes;
pub mod real;
mod world;

use std::path::Path;

#[allow(unused_imports)]
pub use fakes::{
    FakeClaude, FakeClock, FakeEditor, FakeFiles, FakeGit, FakeJobs, FakeStdin, FakeZellij, Layout, Opened, OpenedPane, OpenedTab, Pipe,
    Resurrect,
};
#[allow(unused_imports)]
pub use real::RealWorld;
#[allow(unused_imports)]
pub use world::{Launched, Run, TestRepo, World};

pub const WORKSPACES_WASM: &str = "/workspaces.wasm";
pub const AGENTS_WASM: &str = "/agents.wasm";

pub const IDLE_SCREEN: &str = include_str!("../fixtures/screens/idle.txt");
/// 規則から作った画面（実物ではない）。状態を数える仕様で、作業中と確認待ちが要るときだけ使う。
pub const WORKING_SCREEN: &str = "✻ Pondering… (3s · esc to interrupt)\n──────────\n❯ \n──────────\n";
pub const BLOCKED_SCREEN: &str = "Do you want to proceed?\n❯ 1. Yes\n  2. No\n";

pub fn sidebar_frame() -> Vec<(String, String)> {
    vec![
        (WORKSPACES_WASM.to_string(), "view".to_string()),
        (AGENTS_WASM.to_string(), "view".to_string()),
        (WORKSPACES_WASM.to_string(), "bar".to_string()),
    ]
}

pub fn p(path: &Path) -> &str {
    path.to_str().expect("a UTF-8 path")
}
