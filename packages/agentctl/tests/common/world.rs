use std::path::{Path, PathBuf};
use std::rc::Rc;

use agentctl::core::commands::{self, Ctx, Output};
use agentctl::core::error::{Error, Kind};
use agentctl::presentation::{cli, output};
use serde_json::Value;

use super::{FakeClaude, FakeFiles, FakeGit};

pub struct World {
    pub root: PathBuf,
    pub home: PathBuf,
    pub config_file: PathBuf,
    pub files: FakeFiles,
    pub git: Rc<FakeGit>,
    pub claude: FakeClaude,
    pub claude_config_dir: Option<PathBuf>,
}

impl World {
    pub fn new() -> Self {
        let files = FakeFiles::default();
        let root = PathBuf::from("/world");
        let home = root.join("home");
        files.mkdir_p(&home).unwrap();
        files.set_cwd(&root);
        Self {
            config_file: root.join("config.toml"),
            git: Rc::new(FakeGit::new(&files)),
            files,
            home,
            root,
            claude: FakeClaude::default(),
            claude_config_dir: None,
        }
    }

    fn ctx(&self) -> Ctx<'_> {
        Ctx {
            git: &*self.git,
            claude: &self.claude,
            files: &self.files,
            home: &self.home,
            config_file: &self.config_file,
            claude_config_dir: self.claude_config_dir.as_deref(),
        }
    }

    pub fn run(&self, args: &[&str]) -> Run {
        let argv = std::iter::once("agentctl").chain(args.iter().copied());
        match cli::parse(argv) {
            Ok(parsed) => Run { json: parsed.json, result: commands::run(&self.ctx(), parsed.command.into()) },
            Err(error) => Run { json: false, result: Err(error) },
        }
    }

    pub fn repo(&self, name: &str) -> TestRepo {
        let path = self.root.join(name);
        self.git.init(&path, true);
        TestRepo { path, git: self.git.clone() }
    }

    pub fn empty_repo(&self, name: &str) -> PathBuf {
        let path = self.root.join(name);
        self.git.init(&path, false);
        path
    }

    pub fn plain_dir(&self, name: &str) -> PathBuf {
        let path = self.root.join(name);
        self.files.mkdir_p(&path).unwrap();
        path
    }

    pub fn write(&self, path: &Path, text: &str) {
        self.files.put(path, text);
    }

    pub fn mkdir(&self, path: &Path) {
        self.files.mkdir_p(path).unwrap();
    }

    pub fn exists(&self, path: &Path) -> bool {
        self.files.exists(path)
    }

    pub fn config(&self, toml: &str) {
        self.write(&self.config_file, toml);
    }

    pub fn config_dir_file(&self, name: &str) -> PathBuf {
        self.config_file.with_file_name(name)
    }
}

pub struct TestRepo {
    pub path: PathBuf,
    git: Rc<FakeGit>,
}

impl TestRepo {
    /// このリポジトリの中（`.claude/worktrees`）に worktree を作る。
    pub fn worktree(&self, branch: &str) -> PathBuf {
        self.worktree_at(&self.path.join(".claude/worktrees").join(branch.replace('/', "-")), branch)
    }

    /// リポジトリの外などの、決まった場所に worktree を作る。
    pub fn worktree_at(&self, path: &Path, branch: &str) -> PathBuf {
        self.git.add_worktree(&self.path, path, branch);
        path.to_path_buf()
    }
}

pub struct Run {
    result: Result<Output, Error>,
    json: bool,
}

impl Run {
    pub fn is_ok(&self) -> bool {
        self.result.is_ok()
    }

    pub fn error(&self) -> &Error {
        match &self.result {
            Err(error) => error,
            Ok(result) => panic!("expected an error, but it succeeded: {}", output::render(result, self.json).unwrap()),
        }
    }

    pub fn kind(&self) -> Kind {
        self.error().kind
    }

    fn output(&self) -> &Output {
        match &self.result {
            Ok(output) => output,
            Err(error) => panic!("expected success, but got {:?}: {}", error.kind, error.message),
        }
    }

    pub fn json(&self) -> Value {
        let text = output::render(self.output(), true).unwrap();
        serde_json::from_str(&text).unwrap_or_else(|error| panic!("stdout is not JSON ({error}): {text}"))
    }
}
