use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::common::contract::editor::{editor_contract, EditorHarness};
use crate::common::FakeEditor;

struct FakeEditorWorld {
    editor: std::cell::RefCell<Option<Rc<FakeEditor>>>,
}

struct SharedFakeEditor(Rc<FakeEditor>);

impl agentctl::core::ports::editor::Editor for SharedFakeEditor {
    fn eval(&self, socket: &Path, expr: &str) -> agentctl::core::error::Result<()> {
        self.0.eval(socket, expr)
    }
}

impl EditorHarness for FakeEditorWorld {
    type E = SharedFakeEditor;
    fn socket(&self) -> PathBuf {
        PathBuf::from("/run/nvim.sock")
    }
    fn editor(&self, healthy: bool) -> SharedFakeEditor {
        let editor = Rc::new(if healthy { FakeEditor::default() } else { FakeEditor::default().failing() });
        *self.editor.borrow_mut() = Some(editor.clone());
        SharedFakeEditor(editor)
    }
    fn delivered(&self) -> Vec<(PathBuf, String)> {
        self.editor.borrow().as_ref().map(|editor| editor.delivered()).unwrap_or_default()
    }
}

#[test]
fn the_fake_editor_keeps_the_editor_contract() {
    editor_contract(|| FakeEditorWorld { editor: Default::default() });
}
