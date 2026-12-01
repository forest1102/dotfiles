use std::path::PathBuf;

use agentctl::core::ports::editor::Editor;

pub trait EditorHarness {
    type E: Editor;
    fn socket(&self) -> PathBuf;
    fn editor(&self, healthy: bool) -> Self::E;
    fn delivered(&self) -> Vec<(PathBuf, String)>;
}

pub fn editor_contract<H: EditorHarness>(make: impl Fn() -> H) {
    let harness = make();
    let expr = "execute('edit ' . fnameescape('/w/it''s a file.rs')) . cursor(3,1)";
    harness.editor(true).eval(&harness.socket(), expr).expect("a healthy Neovim accepts the expression");
    assert_eq!(harness.delivered(), [(harness.socket(), expr.to_string())]);

    let harness = make();
    assert!(harness.editor(false).eval(&harness.socket(), "1").is_err());
}
