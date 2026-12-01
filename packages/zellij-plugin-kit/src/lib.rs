//! Zellij プラグイン共通の部品。個々のプラグインの事情（記録、タブの意味）は知らない。
//! - `core`: 判断（イベント → 効果、浮動メニューの状態機械、一覧の選択、フォーカスの貸し借り、送り先の重複除去）
//! - `presentation`: 描画（文字幅、ANSI、行の組み立て）
//! - `infrastructure`: Zellij とのつなぎ（zellij-tile の呼び出し、イベントの変換、効果の実行）

pub mod core;
pub mod infrastructure;
pub mod presentation;

#[cfg(any(test, feature = "testing"))]
pub mod testing;
