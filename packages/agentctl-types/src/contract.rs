//! 部品どうしの約束の性質テスト用（dev 用）。`Call` の Strategy。
//! 使い方: agentctl が、ランダムな `Call` の `argv()` を CLI の解析に通し、元の `Call` に戻ることを確かめる。

use std::path::PathBuf;

use proptest::prelude::*;

use crate::{Call, Split};

/// 枝名と `open` の path は、`-` 始まりの値も CLI が受ける（`allow_hyphen_values`）。`--` 単体だけは、オプションの終わりになる。
fn value() -> impl Strategy<Value = String> {
    "[a-zA-Z0-9_./:-][a-zA-Z0-9 _./:-]{0,11}".prop_filter("a bare `--` ends the options", |value| value != "--")
}

pub fn calls() -> impl Strategy<Value = Call> {
    // agents が送るパスは絶対パスだけ（`-` 始まりの相対パスは、`--cwd` などが旗と取り違える）
    let path = || "(/[a-zA-Z0-9_.][a-zA-Z0-9 _.-]{0,7}){1,3}".prop_map(PathBuf::from);
    prop_oneof![
        Just(Call::List),
        Just(Call::Projects),
        path().prop_map(|repo| Call::Workspace { repo }),
        path().prop_map(|path| Call::StatusCheck { path }),
        (path(), any::<bool>(), any::<bool>()).prop_map(|(path, delete_branch, force)| Call::Remove { path, delete_branch, force }),
        (value(), path()).prop_map(|(path, cwd)| Call::Open { path, cwd }),
        (path(), value()).prop_map(|(cwd, branch)| Call::Launch { cwd, branch }),
        (
            prop_oneof![Just(Split::Right), Just(Split::Down)],
            proptest::option::of(any::<u32>()),
            proptest::option::of(value()),
            proptest::option::of(path()),
        )
            .prop_map(|(split, pane_id, session, fallback_cwd)| Call::NewPane { split, pane_id, session, fallback_cwd }),
    ]
}
