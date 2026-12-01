use std::path::Path;

use crate::core::domain::groups::SessionInfo;
pub use crate::core::domain::pane::PaneInfo;
use crate::core::error::Result;

pub trait Zellij: Sync {
    fn active(&self) -> bool;
    /// `layout`（KDL の文章）で新しいタブを開き、そのタブの ID を返す。
    fn new_tab(&self, name: &str, cwd: &Path, layout: &str, focus: bool) -> Result<Option<u64>>;
    /// グループ（セッション）の一覧。終わったセッションも含む。Zellij を起動できなければ `Err`、セッションが無ければ空。
    fn sessions(&self) -> Result<Vec<SessionInfo>>;
    fn list_panes(&self, session: &str) -> Result<Vec<PaneInfo>>;
    /// 端末ペインの画面（スクロールバックは含まない、ANSI なし）。
    fn dump_screen(&self, session: &str, pane_id: u32) -> Result<String>;
    fn close_pane(&self, session: &str, pane_id: u32) -> Result<()>;
    fn close_tab(&self, session: &str, tab_id: u64) -> Result<()>;
    /// 端末ペインにフォーカスする（そのセッションのタブも前に出る）。
    fn focus_pane(&self, session: &str, pane_id: u32) -> Result<()>;
    /// 画面を開かずに、新しいグループを作る。レイアウトは設定の `default_layout` になる。
    fn create_session(&self, name: &str, cwd: &Path) -> Result<()>;
    /// グループが一覧にあり、操作に応える（移る・消すなどを当てられる）か。
    fn session_ready(&self, name: &str) -> bool;
    fn switch_session(&self, name: &str, cwd: Option<&Path>) -> Result<()>;
    /// 動いていても止めて、グループを消す。
    fn delete_session(&self, name: &str) -> Result<()>;
}
