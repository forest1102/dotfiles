use std::path::PathBuf;

use agentctl::infrastructure::RealEditor;

use crate::common::contract::editor::{editor_contract, EditorHarness};
use crate::common::real::RealWorld;

struct RealEditorHarness(RealWorld);

impl EditorHarness for RealEditorHarness {
    type E = RealEditor;
    fn socket(&self) -> PathBuf {
        self.0.root.join("nvim.sock")
    }
    /// `--server <socket> --remote-expr <式>` で呼ばれ、受け取った 2 つを書き出す `nvim`。
    fn editor(&self, healthy: bool) -> RealEditor {
        let out = self.0.root.join("nvim.out");
        let body = format!(
            "printf '%s\\n%s\\n' \"$2\" \"$4\" >> '{}'\n{}",
            out.display(),
            if healthy { "exit 0" } else { "echo broken >&2; exit 1" }
        );
        RealEditor::new(self.0.script("nvim", &body))
    }
    fn delivered(&self) -> Vec<(PathBuf, String)> {
        let text = std::fs::read_to_string(self.0.root.join("nvim.out")).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        lines.chunks(2).map(|pair| (PathBuf::from(pair[0]), pair[1].to_string())).collect()
    }
}

#[test]
fn the_real_editor_keeps_the_editor_contract() {
    editor_contract(|| RealEditorHarness(RealWorld::new()));
}

#[test]
fn a_neovim_that_does_not_answer_in_time_is_an_error_not_a_hang() {
    use agentctl::core::ports::editor::Editor;
    use std::time::{Duration, Instant};
    let world = RealWorld::new();
    let editor = RealEditor { timeout: Duration::from_millis(100), ..RealEditor::new(world.script("nvim", "exec sleep 10")) };
    let start = Instant::now();

    let error = editor.eval(&world.root.join("nvim.sock"), "1").unwrap_err();

    assert!(error.message.contains("timed out") && error.message.contains("--remote-expr"), "{}", error.message);
    assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
}
