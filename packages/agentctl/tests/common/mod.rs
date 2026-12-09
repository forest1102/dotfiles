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
pub use fakes::{FakeClaude, FakeFiles, FakeGit};
#[allow(unused_imports)]
pub use real::RealWorld;
#[allow(unused_imports)]
pub use world::{Run, TestRepo, World};

pub fn p(path: &Path) -> &str {
    path.to_str().expect("a UTF-8 path")
}
