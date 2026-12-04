use std::path::{Path, PathBuf};
use std::rc::Rc;

use agentctl::core::commands::{self, Ctx, Output};
use agentctl::core::error::{Error, Kind};
use agentctl::presentation::{cli, output};
use serde_json::Value;

use super::{FakeClaude, FakeClock, FakeEditor, FakeFiles, FakeGit, FakeJobs, FakeStdin, FakeZellij, AGENTS_WASM, WORKSPACES_WASM};

pub struct World {
    pub root: PathBuf,
    pub home: PathBuf,
    pub config_file: PathBuf,
    pub socket_dir: PathBuf,
    pub files: FakeFiles,
    pub git: Rc<FakeGit>,
    pub zellij: FakeZellij,
    pub clock: FakeClock,
    pub claude: FakeClaude,
    pub editor: FakeEditor,
    pub claude_config_dir: Option<PathBuf>,
    pub state_dir: PathBuf,
    /// `ZELLIJ_SESSION_NAME` と `ZELLIJ_PANE_ID`
    pub pane: Option<(String, String)>,
    pub stdin: FakeStdin,
    pub jobs: FakeJobs,
    /// 環境変数 `AGENTCTL_PANE_CWD_HOOKED`
    pub hooked_pane: Option<String>,
    pub shell: String,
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
            socket_dir: PathBuf::from("/run/agentctl"),
            git: Rc::new(FakeGit::new(&files)),
            files,
            home,
            root,
            zellij: FakeZellij::default(),
            clock: FakeClock::default(),
            claude: FakeClaude::default(),
            editor: FakeEditor::default(),
            claude_config_dir: None,
            state_dir: PathBuf::from("/state/agentctl"),
            pane: None,
            stdin: FakeStdin::default(),
            jobs: FakeJobs::default(),
            hooked_pane: None,
            shell: "zsh".into(),
        }
    }

    /// Zellij のペインの中（その環境変数がある）から呼ぶ。
    pub fn in_pane(&mut self, session: &str, pane: &str) {
        self.pane = Some((session.into(), pane.into()));
    }

    /// hook の入力（標準入力）。
    pub fn hook_input(&self, text: &str) {
        self.stdin.set(text);
    }

    /// Claude が書いた記録（JSON）。
    pub fn set_record(&self, session: &str, pane: &str, cwd: &str) {
        self.write(&self.record_file(session, pane), &serde_json::json!({"cwd": cwd, "session_id": "s1"}).to_string());
    }

    /// ペインの記録のファイル。
    pub fn record_file(&self, session: &str, pane: &str) -> PathBuf {
        self.state_dir.join("panes").join(session).join(pane)
    }

    fn ctx(&self) -> Ctx<'_> {
        Ctx {
            git: &*self.git,
            zellij: &self.zellij,
            clock: &self.clock,
            claude: &self.claude,
            editor: &self.editor,
            files: &self.files,
            home: &self.home,
            socket_dir: &self.socket_dir,
            config_file: &self.config_file,
            workspaces_wasm: Path::new(WORKSPACES_WASM),
            agents_wasm: Path::new(AGENTS_WASM),
            self_cmd: "agentctl",
            claude_config_dir: self.claude_config_dir.as_deref(),
            zellij_session: self.pane.as_ref().map(|(session, _)| session.as_str()),
            zellij_pane: self.pane.as_ref().map(|(_, pane)| pane.as_str()),
            state_dir: &self.state_dir,
            stdin: &self.stdin,
            jobs: &self.jobs,
            hooked_pane: self.hooked_pane.as_deref(),
            shell: &self.shell,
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
        TestRepo { path, git: self.git.clone(), files: self.files.clone() }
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
        use agentctl::core::ports::files::Files;
        self.files.exists(path)
    }

    pub fn is_dir(&self, path: &Path) -> bool {
        use agentctl::core::ports::files::Files;
        self.files.is_dir(path)
    }

    pub fn config(&self, toml: &str) {
        self.write(&self.config_file, toml);
    }

    pub fn config_dir_file(&self, name: &str) -> PathBuf {
        self.config_file.with_file_name(name)
    }

    pub fn launch(&self, repo: &TestRepo, branch: &str) -> Launched {
        let run = self.run(&["launch", "--cwd", repo.path.to_str().unwrap(), "--target", "new", "--branch", branch]);
        let out = run.json();
        Launched {
            path: PathBuf::from(out["path"].as_str().unwrap()),
            socket: PathBuf::from(out["nvim_socket"].as_str().unwrap()),
            branch: out["branch"].as_str().unwrap().to_string(),
            files: self.files.clone(),
        }
    }
}

pub struct TestRepo {
    pub path: PathBuf,
    git: Rc<FakeGit>,
    files: FakeFiles,
}

impl TestRepo {
    pub fn with_origin(self) -> Self {
        self.git.add_origin(&self.path);
        self
    }

    pub fn branch(&self, name: &str) {
        self.git.add_branch(&self.path, name);
    }

    pub fn worktree(&self, branch: &str) -> PathBuf {
        use agentctl::core::ports::git::Git;
        let path = self.path.join(".claude/worktrees").join(branch.replace('/', "-"));
        self.git.add_worktree(&self.path, &path, branch, "HEAD").unwrap();
        path
    }

    pub fn detached_worktree(&self, name: &str) -> PathBuf {
        let path = self.path.join(".claude/worktrees").join(name);
        self.git.add_detached_worktree(&self.path, &path);
        path
    }

    pub fn ignore(&self, pattern: &str) {
        self.files.put(&self.path.join(".gitignore"), &format!("{pattern}\n"));
        self.git.commit_all(&self.path);
    }

    pub fn commit_in(&self, dir: &Path) -> String {
        self.git.commit_all(dir)
    }

    pub fn commit(&self) -> String {
        self.commit_in(&self.path)
    }

    pub fn branches(&self) -> Vec<String> {
        self.git.branch_names(&self.path)
    }

    pub fn worktrees(&self) -> Vec<PathBuf> {
        use agentctl::core::ports::git::Git;
        self.git.worktrees(&self.path).unwrap().into_iter().map(|listed| listed.path).collect()
    }

    pub fn head(&self, dir: &Path) -> String {
        use agentctl::core::ports::git::Git;
        self.git.head(dir).unwrap()
    }

    pub fn origin_head(&self) -> String {
        self.git.remote_tip(&self.path, "origin/main")
    }
}

pub struct Launched {
    pub path: PathBuf,
    pub socket: PathBuf,
    pub branch: String,
    files: FakeFiles,
}

impl Launched {
    pub fn neovim_started(&self) {
        self.files.put(&self.socket, "");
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

    pub fn stdout(&self, json: bool) -> String {
        output::render(self.output(), json).unwrap()
    }

    pub fn text(&self) -> String {
        output::render(self.output(), false).unwrap()
    }
}
