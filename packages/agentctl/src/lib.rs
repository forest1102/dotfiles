//! 層は 3 つ。依存の向きは presentation → core ← infrastructure で、core は外（clap、git、Zellij、ファイル）を知らない。

pub mod core;
pub mod infrastructure;
pub mod presentation;
