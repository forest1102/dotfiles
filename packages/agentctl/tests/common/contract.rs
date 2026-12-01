//! 準備（コミットを作る、ディレクトリを消すなど）は trait の外なので、実装ごとの `*Harness` が受け持つ。

pub mod editor;
pub mod files;
pub mod git;
pub mod zellij;
