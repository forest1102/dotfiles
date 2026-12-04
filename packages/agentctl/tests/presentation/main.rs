// 共有の土台だけは `mod.rs`（`common.rs` にすると、cargo がそれ自体をテストのバイナリにする）
#[allow(clippy::mod_module_files)]
#[path = "../common/mod.rs"]
mod common;

mod cli;
mod job_control;
mod process;
