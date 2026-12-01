//! Claude の `exec` は自分のプロセスを置き換えるので、プロセスの中では当てられない（`presentation/process.rs` が本物のバイナリで確かめる）。

mod editor;
mod files;
mod git;
mod zellij;
