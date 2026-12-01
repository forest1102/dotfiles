use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use agentctl::core::error::{Error, Result};
use agentctl::core::ports::editor::Editor;

#[derive(Debug, PartialEq, Eq)]
pub struct Opened {
    pub socket: PathBuf,
    pub path: PathBuf,
    pub cursor: Option<(u32, u32)>,
}

#[derive(Default)]
pub struct FakeEditor {
    opened: RefCell<Vec<Opened>>,
    delivered: RefCell<Vec<(PathBuf, String)>>,
    failing: Cell<bool>,
}

impl FakeEditor {
    pub fn failing(self) -> Self {
        self.failing.set(true);
        self
    }

    pub fn delivered(&self) -> Vec<(PathBuf, String)> {
        self.delivered.borrow().clone()
    }

    pub fn opened(&self) -> Vec<Opened> {
        std::mem::take(&mut *self.opened.borrow_mut())
    }
}

fn quoted_path(expr: &str) -> String {
    let start = expr.find("fnameescape('").expect("the expression edits a file") + "fnameescape('".len();
    let mut chars = expr[start..].chars().peekable();
    let mut path = String::new();
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('\'', Some('\'')) => {
                path.push('\'');
                chars.next();
            }
            ('\'', _) => break,
            (c, _) => path.push(c),
        }
    }
    path
}

fn cursor(expr: &str) -> Option<(u32, u32)> {
    let rest = &expr[expr.find(" cursor(")? + " cursor(".len()..];
    let (line, rest) = rest.split_once(',')?;
    let (column, _) = rest.split_once(')')?;
    Some((line.parse().ok()?, column.parse().ok()?))
}

impl Editor for FakeEditor {
    fn eval(&self, socket: &Path, expr: &str) -> Result<()> {
        if self.failing.get() {
            return Err(Error::process("nvim failed"));
        }
        self.delivered.borrow_mut().push((socket.to_path_buf(), expr.to_string()));
        if expr.contains("fnameescape('") {
            self.opened.borrow_mut().push(Opened { socket: socket.to_path_buf(), path: quoted_path(expr).into(), cursor: cursor(expr) });
        }
        Ok(())
    }
}
