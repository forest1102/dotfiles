use std::path::PathBuf;

use anodized::spec;
use serde::{Deserialize, Serialize};
use zellij_plugin_kit::core::event::Command;

use crate::core::model::{Branch, Place};
use crate::core::worktree::Job;

/// Claude の一覧の問い 1 つの時間切れ（秒）。固まったセッションが一覧を止めないよう、問いのプロセスを `timeout` で打ち切る。
/// 前の `agentctl list` の `SESSION_TIMEOUT` と同じ値。
pub const QUERY_TIMEOUT_SECS: u64 = 5;
/// `timeout` が TERM のあと、まだ終わらない問いのプロセスを kill するまでの秒（`-k`）。TERM を無視する子も止める。
pub const QUERY_KILL_SECS: u64 = 1;

/// origin からの fetch の時間切れ（秒）と、そのあと kill するまでの秒。ネットワークが遅くても、daemon の問いを止めたままにしない。
pub const FETCH_TIMEOUT_SECS: u64 = 60;
pub const FETCH_KILL_SECS: u64 = 5;

/// チェックアウト（`$1`）のブランチと、比べる先との差を出す。1 行目はブランチ名（detached HEAD なら何も出さない）、
/// 2 行目は `<ahead>\t<behind>`（比べる先がなければ出さない）。比べる先は upstream、なければ `origin/<ブランチ>`。
/// 参照を読むだけで、作業ツリーは見ない（`GIT_OPTIONAL_LOCKS=0` で、Claude などが同時に走らせる git の邪魔もしない）。
const BRANCH_STATUS_SCRIPT: &str = r#"cd -- "$1" || exit 1
b=$(git symbolic-ref -q --short HEAD) || exit 0
printf '%s\n' "$b"
u=$(git rev-parse -q --verify --symbolic-full-name '@{upstream}' 2>/dev/null) || u="refs/remotes/origin/$b"
git rev-parse -q --verify "$u^{commit}" >/dev/null 2>&1 || exit 0
git rev-list --left-right --count "HEAD...$u""#;

/// `argv` を `timeout -k <kill> <秒>` で包む。時間切れは終了コード 124（kill したときは 137）で返る。`timeout` は PATH から引く。
fn with_timeout(argv: Vec<String>) -> Vec<String> {
    ["timeout".to_string(), "-k".to_string(), QUERY_KILL_SECS.to_string(), QUERY_TIMEOUT_SECS.to_string()].into_iter().chain(argv).collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cmd {
    /// `cwd` の git の場所（メインのリポジトリと、linked worktree ならその worktree）を問う。答えは `git_place` で読む。
    GitRoot { cwd: PathBuf },
    /// worktree を作る手順。どれも `job` を持ち、結果で次の手順に進む（view は途中の状態を持たない）。
    /// 1. 置き場所（`worktree::DEFAULT_PATH`）の `~` に要るホーム（`printenv HOME`）。一度分かれば、次からは飛ばす。
    Home { job: Job },
    /// 2. ブランチがもうどこかの worktree にあるか（`git worktree list --porcelain`）。あれば、そこにタブを開いて終わる。
    WorktreeList { job: Job, path: PathBuf },
    /// 3. ブランチがローカルか origin にあるか（`git for-each-ref`）。
    BranchKnown { job: Job, path: PathBuf },
    /// 4. worktree を作る。`existing` ならそのブランチを、でなければ新しいブランチを作って、取り出す。
    WorktreeAdd { job: Job, path: PathBuf, existing: bool },
    /// linked worktree を消す（メインのリポジトリ `repo` で、`git worktree remove`）。`force` は、変更があっても消す。ブランチは残る。
    /// `close` は、消せたら閉じるペイン（消すと cwd を答えられなくなるので、消す前に求めておく）。argv には入らない。
    WorktreeRemove { repo: PathBuf, path: PathBuf, force: bool, close: Vec<u32> },
    /// Claude の一覧の 1 段目。`session` の全ペインを問う（`zellij --session=S action list-panes --all --json`）。
    /// `generation` は問い合わせの世代で、答えを今の問い合わせのものと突き合わせるのに使う（`core::survey`）。
    ListPanes { session: String, generation: u64 },
    /// Claude の一覧の 2 段目。Claude のペインの画面を問う（`zellij --session=S action dump-screen --pane-id terminal_N`）。
    DumpScreen { session: String, pane_id: u32, generation: u64 },
    /// 別のセッションのペインも閉じられるよう、CLI で閉じる（一覧のメニューの Close pane）。
    ClosePane { session: String, pane_id: u32 },
    /// チェックアウト `root` のブランチと origin との差（`BRANCH_STATUS_SCRIPT`）。答えは `branch_status` で読む。
    BranchStatus { root: PathBuf },
    /// メインのリポジトリ `repo` で、origin から fetch する。尋ねず（`GIT_TERMINAL_PROMPT=0`）、`FETCH_TIMEOUT_SECS` で打ち切る。
    Fetch { repo: PathBuf },
    /// `repo` の worktree の一覧（`git worktree list --porcelain`）。Open worktree の選択肢にする。
    ListWorktrees { repo: PathBuf },
}

impl Command for Cmd {
    #[spec(
        ensures: |ref argv| match self {
            Cmd::GitRoot { .. } | Cmd::Home { .. } => true,
            // セッション名は 1 語にくっつけ、`-` で始まってもオプションと取り違えない
            Cmd::ClosePane { session, .. } => argv[0] == "zellij" && argv[1] == format!("--session={session}"),
            // 一覧の問いは `timeout -k <kill> <秒>` で包み、そのあとに zellij
            Cmd::ListPanes { session, .. } | Cmd::DumpScreen { session, .. } => {
                argv[..4] == ["timeout".to_string(), "-k".to_string(), QUERY_KILL_SECS.to_string(), QUERY_TIMEOUT_SECS.to_string()]
                    && argv[4] == "zellij"
                    && argv[5] == format!("--session={session}")
            }
            // 作る worktree のパスは `--` の後ろに置く（既にあるブランチは、その後ろの位置引数）
            Cmd::WorktreeAdd { job, path, existing: true } => {
                argv[argv.len() - 3..] == ["--".to_string(), path.display().to_string(), job.branch.clone()]
            }
            Cmd::WorktreeAdd { path, existing: false, .. } => argv[argv.len() - 2..] == ["--".to_string(), path.display().to_string()],
            // ブランチは `refs/…` の 1 語の中にだけ置く
            Cmd::BranchKnown { job, .. } => {
                argv[argv.len() - 2..] == [format!("refs/heads/{}", job.branch), format!("refs/remotes/origin/{}", job.branch)]
            }
            Cmd::WorktreeList { .. } | Cmd::ListWorktrees { .. } => argv[argv.len() - 3..] == ["worktree", "list", "--porcelain"],
            Cmd::BranchStatus { root } => argv.last() == Some(&root.display().to_string()),
            Cmd::Fetch { .. } => argv[0] == "timeout" && argv.iter().any(|arg| arg == "GIT_TERMINAL_PROMPT=0"),
            // 消すパスは `--` の後ろ。`--force` は、頼んだときだけ `--` の前に出る
            Cmd::WorktreeRemove { path, force, .. } => {
                argv[argv.len() - 2..] == ["--".to_string(), path.display().to_string()]
                    && argv[..argv.len() - 2].iter().any(|arg| arg == "--force") == *force
            }
        },
    )]
    fn argv(&self) -> Vec<String> {
        let s = String::from;
        // セッション名は `--session=<名前>` の 1 語にし、`-` で始まる名前でもオプションと取り違えない
        fn in_session(session: &str, action: &str) -> Vec<String> {
            ["zellij", &format!("--session={session}"), "action", action].map(String::from).to_vec()
        }
        // 断った理由を英語の固定の文で読むため、git は C ロケールで走らせる
        fn git_in(dir: &std::path::Path) -> Vec<String> {
            vec![String::from("env"), String::from("LC_ALL=C"), String::from("git"), String::from("-C"), dir.display().to_string()]
        }
        match self {
            // 位置引数の名前は `--` の後ろに置く
            Cmd::ListPanes { session, .. } => with_timeout([in_session(session, "list-panes"), vec![s("--all"), s("--json")]].concat()),
            Cmd::DumpScreen { session, pane_id, .. } => {
                with_timeout([in_session(session, "dump-screen"), vec![s("--pane-id"), format!("terminal_{pane_id}")]].concat())
            }
            Cmd::ClosePane { session, pane_id } => {
                [in_session(session, "close-pane"), vec![s("--pane-id"), format!("terminal_{pane_id}")]].concat()
            }
            Cmd::GitRoot { cwd } => {
                // 今の worktree の git ディレクトリ、共通の git ディレクトリ、今の worktree のルートを 1 行ずつ出す
                vec![
                    s("git"),
                    s("-C"),
                    cwd.display().to_string(),
                    s("rev-parse"),
                    s("--path-format=absolute"),
                    s("--git-dir"),
                    s("--git-common-dir"),
                    s("--show-toplevel"),
                ]
            }
            Cmd::Home { .. } => vec![s("printenv"), s("HOME")],
            Cmd::WorktreeList { job, .. } => [git_in(&job.src), vec![s("worktree"), s("list"), s("--porcelain")]].concat(),
            Cmd::ListWorktrees { repo } => [git_in(repo), vec![s("worktree"), s("list"), s("--porcelain")]].concat(),
            Cmd::BranchStatus { root } => with_timeout(vec![
                s("env"),
                s("LC_ALL=C"),
                s("GIT_OPTIONAL_LOCKS=0"),
                s("sh"),
                s("-c"),
                s(BRANCH_STATUS_SCRIPT),
                s("sh"),
                root.display().to_string(),
            ]),
            // 認証を尋ねるプロンプトは出さない（出せる端末がない）。ssh の設定はユーザーのものを使う
            Cmd::Fetch { repo } => [
                vec![s("timeout"), s("-k"), FETCH_KILL_SECS.to_string(), FETCH_TIMEOUT_SECS.to_string()],
                vec![s("env"), s("GIT_TERMINAL_PROMPT=0"), s("GIT_ASKPASS="), s("SSH_ASKPASS=")],
                vec![s("git"), s("-C"), repo.display().to_string()],
                vec![s("fetch"), s("--quiet"), s("--no-write-fetch-head"), s("origin")],
            ]
            .concat(),
            Cmd::BranchKnown { job, .. } => {
                let branch = &job.branch;
                [
                    git_in(&job.src),
                    vec![
                        s("for-each-ref"),
                        s("--format=%(refname)"),
                        format!("refs/heads/{branch}"),
                        format!("refs/remotes/origin/{branch}"),
                    ],
                ]
                .concat()
            }
            // `--quiet` で「Preparing worktree」の行を出させず、断った理由（`fatal:`）を stderr の最初の行にする
            Cmd::WorktreeAdd { job, path, existing } => {
                let path = path.display().to_string();
                let tail = if *existing {
                    vec![s("--"), path, job.branch.clone()]
                } else {
                    vec![s("-b"), job.branch.clone(), s("--"), path]
                };
                [git_in(&job.src), vec![s("worktree"), s("add"), s("--quiet")], tail].concat()
            }
            Cmd::WorktreeRemove { repo, path, force, .. } => {
                let force = if *force { vec![s("--force")] } else { Vec::new() };
                [git_in(repo), vec![s("worktree"), s("remove")], force, vec![s("--"), path.display().to_string()]].concat()
            }
        }
    }
}

/// `Cmd::BranchStatus` の出力。1 行目がブランチ名（空なら detached HEAD で `None`）、2 行目が `<ahead>\t<behind>`（読めなければ 0 と 0）。
#[spec(ensures: |ref branch| branch.as_ref().is_none_or(|branch| !branch.name.is_empty()))]
pub fn branch_status(out: &str) -> Option<Branch> {
    let mut lines = out.lines();
    let name = lines.next().map(str::trim).filter(|name| !name.is_empty())?.to_string();
    let counts: Vec<usize> = lines.next().map(|line| line.split_whitespace().filter_map(|n| n.parse().ok()).collect()).unwrap_or_default();
    let (ahead, behind) = match counts.as_slice() {
        [ahead, behind] => (*ahead, *behind),
        _ => (0, 0),
    };
    Some(Branch { name, ahead, behind })
}

/// `Cmd::GitRoot` の出力（今の worktree の git ディレクトリ、共通の git ディレクトリ、worktree のルートの 3 行）を、git の場所にする。
/// linked worktree は、git ディレクトリが共通の git ディレクトリと違うときだけ。そのときのメインのリポジトリは、
/// 共通の git ディレクトリが `.git` ならその親、そうでなければそのもの。
/// それ以外（メインのチェックアウト、サブモジュール、`--separate-git-dir` のリポジトリ）は、worktree のルートがリポジトリ。
/// 3 行でないとき、相対パスのときは `None`。
#[spec(
    ensures: |ref place| place.as_ref().is_none_or(|place| {
        place.repo.is_absolute()
            && place.repo.file_name().is_none_or(|name| name != ".git")
            && place.worktree.as_ref().is_none_or(|worktree| worktree.is_absolute() && *worktree != place.repo)
    }),
)]
pub fn git_place(out: &str) -> Option<Place> {
    let mut lines = out.lines();
    let (Some(git_dir), Some(common_dir), Some(toplevel), None) = (lines.next(), lines.next(), lines.next(), lines.next()) else {
        return None;
    };
    let [git_dir, common_dir, toplevel] = [git_dir, common_dir, toplevel].map(|line| PathBuf::from(line.trim()));
    if !git_dir.is_absolute() || !common_dir.is_absolute() || !toplevel.is_absolute() {
        return None;
    }
    if git_dir == common_dir {
        return Some(Place { repo: toplevel, worktree: None });
    }
    let repo = if common_dir.file_name().is_some_and(|n| n == ".git") { common_dir.parent()?.to_path_buf() } else { common_dir };
    let worktree = (toplevel != repo).then_some(toplevel);
    Some(Place { repo, worktree })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pane_is_closed_in_its_own_session_even_when_the_name_starts_with_a_dash() {
        let close = Cmd::ClosePane { session: "-odd".into(), pane_id: 4 };
        assert_eq!(close.argv().join(" "), "zellij --session=-odd action close-pane --pane-id terminal_4");
    }

    #[test]
    fn the_two_queries_of_the_agent_list_ask_zellij_in_the_session_they_name_under_a_timeout() {
        let panes = Cmd::ListPanes { session: "-odd".into(), generation: 3 };
        assert_eq!(panes.argv().join(" "), "timeout -k 1 5 zellij --session=-odd action list-panes --all --json");
        let screen = Cmd::DumpScreen { session: "w".into(), pane_id: 7, generation: 3 };
        assert_eq!(screen.argv().join(" "), "timeout -k 1 5 zellij --session=w action dump-screen --pane-id terminal_7");
    }

    #[test]
    fn a_name_that_looks_like_an_option_is_never_read_as_one() {
        for name in ["-x", "--force", "-", "a b", "--session=x", "日本語", ""] {
            let name = name.to_string();
            let selecting = format!("--session={name}");
            let after_separator = ["--".to_string(), name.clone()];
            let argv = |cmd: Cmd| cmd.argv();
            // 名前は、セッションを選ぶなら `--session=<名前>` の 1 語、位置引数なら `--` の後ろ
            assert_eq!(argv(Cmd::ClosePane { session: name.clone(), pane_id: 3 })[1], selecting);
            assert_eq!(argv(Cmd::ListPanes { session: name.clone(), generation: 1 })[5], selecting);
            assert_eq!(argv(Cmd::DumpScreen { session: name.clone(), pane_id: 1, generation: 1 })[5], selecting);
            // worktree の手順: パスは `--` の後ろ。ブランチは `--` の後ろか、`-b` の値（`-` 始まりは `validate_branch` が断る）か、`refs/…` の 1 語の中
            let job = Job { src: "/w/src".into(), repo: "/w/repo".into(), branch: name.clone() };
            let path = PathBuf::from(format!("/t/{name}"));
            for cmd in [
                Cmd::WorktreeList { job: job.clone(), path: path.clone() },
                Cmd::BranchKnown { job: job.clone(), path: path.clone() },
                Cmd::WorktreeAdd { job: job.clone(), path: path.clone(), existing: true },
                Cmd::WorktreeAdd { job: job.clone(), path: path.clone(), existing: false },
            ] {
                let argv = cmd.argv();
                assert_eq!(argv[..3], ["env", "LC_ALL=C", "git"], "{cmd:?}");
                let separator = argv.iter().position(|a| a == "--");
                for (at, arg) in argv.iter().enumerate() {
                    let after_separator = separator.is_some_and(|sep| at > sep);
                    if *arg == path.display().to_string() {
                        assert!(after_separator, "the path is after `--`: {argv:?}");
                    }
                    if *arg == name && !after_separator {
                        assert_eq!(argv[at - 1], "-b", "a branch before `--` is the value of `-b`: {argv:?}");
                    }
                }
            }
            let refs = Cmd::BranchKnown { job: job.clone(), path: path.clone() }.argv();
            assert_eq!(refs[refs.len() - 2..], [format!("refs/heads/{name}"), format!("refs/remotes/origin/{name}")]);
            // 消す worktree のパスは、`-` で始まっても `--` の後ろ。`--force` は、頼んだときだけ `--` の前に出る
            for force in [false, true] {
                let argv = Cmd::WorktreeRemove { repo: "/w/repo".into(), path: PathBuf::from(&name), force, close: vec![3] }.argv();
                assert_eq!(argv[..3], ["env", "LC_ALL=C", "git"]);
                assert_eq!(argv[argv.len() - 2..], after_separator, "{argv:?}");
                let before = &argv[..argv.len() - 2];
                assert_eq!(before.iter().any(|a| a == "--force"), force, "{argv:?}");
            }
        }
    }

    #[test]
    fn a_worktree_is_removed_from_the_main_repository_with_force_only_when_asked() {
        let line = |force| Cmd::WorktreeRemove { repo: "/w/repo".into(), path: "/t/feat".into(), force, close: vec![10, 12] }.argv().join(" ");
        assert_eq!(line(false), "env LC_ALL=C git -C /w/repo worktree remove -- /t/feat");
        assert_eq!(line(true), "env LC_ALL=C git -C /w/repo worktree remove --force -- /t/feat");
    }

    #[test]
    fn git_refuses_to_remove_a_worktree_with_changes_until_forced_and_keeps_the_branch() {
        use crate::core::worktree::{known_branch, refused_for_changes};
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("main");
        let linked = dir.path().join("linked");
        let init = |args: &[&str]| {
            let status = std::process::Command::new("git").args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").status().unwrap();
            assert!(status.success(), "git {args:?}");
        };
        init(&["init", "-q", main.to_str().unwrap()]);
        init(&["-C", main.to_str().unwrap(), "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "init"]);
        init(&["-C", main.to_str().unwrap(), "worktree", "add", "-q", "-b", "feat", linked.to_str().unwrap()]);
        let run = |cmd: Cmd| {
            let argv = cmd.argv();
            let out = std::process::Command::new(&argv[0]).args(&argv[1..]).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
            (out.status.success(), String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap())
        };
        let remove = |force| Cmd::WorktreeRemove { repo: main.clone(), path: linked.clone(), force, close: Vec::new() };
        // kit は失敗を `exit <code>: <stderr の最初の行>` の形で渡すので、最初の行だけで見分けられること
        let reported = |stderr: &str| format!("exit 128: {}", stderr.lines().next().unwrap_or_default());

        std::fs::write(linked.join("new.txt"), "x").unwrap();
        let (ok, _, stderr) = run(remove(false));
        assert!(!ok && refused_for_changes(&reported(&stderr)), "{stderr}");
        assert!(linked.exists(), "nothing is removed");

        let (ok, _, stderr) = run(remove(true));
        assert!(ok, "{stderr}");
        assert!(!linked.exists());
        let job = Job { src: main.clone(), repo: main.clone(), branch: "feat".into() };
        let (_, refs, _) = run(Cmd::BranchKnown { job, path: linked.clone() });
        assert!(known_branch(&refs, "feat"), "the branch stays: {refs:?}");

        // メインのチェックアウトは消せず、その理由は変更のせいではない（`--force` を勧めない）
        let (ok, _, stderr) = run(Cmd::WorktreeRemove { repo: main.clone(), path: main.clone(), force: false, close: Vec::new() });
        assert!(!ok && !refused_for_changes(&reported(&stderr)), "{stderr}");
        assert!(main.exists());
    }

    #[test]
    fn the_steps_of_a_new_worktree_run_git_in_the_source_checkout() {
        let job = Job { src: "/w/src".into(), repo: "/w/repo".into(), branch: "feat/x".into() };
        let path = PathBuf::from("/h/.worktrees/repo/feat-x");
        let line = |cmd: Cmd| cmd.argv().join(" ");
        assert_eq!(line(Cmd::Home { job: job.clone() }), "printenv HOME");
        assert_eq!(line(Cmd::WorktreeList { job: job.clone(), path: path.clone() }), "env LC_ALL=C git -C /w/src worktree list --porcelain");
        assert_eq!(
            line(Cmd::BranchKnown { job: job.clone(), path: path.clone() }),
            "env LC_ALL=C git -C /w/src for-each-ref --format=%(refname) refs/heads/feat/x refs/remotes/origin/feat/x"
        );
        // `--quiet` で「Preparing worktree」の行を出させず、断った理由（`fatal:`）を stderr の最初の行にする
        assert_eq!(
            line(Cmd::WorktreeAdd { job: job.clone(), path: path.clone(), existing: true }),
            "env LC_ALL=C git -C /w/src worktree add --quiet -- /h/.worktrees/repo/feat-x feat/x"
        );
        assert_eq!(
            line(Cmd::WorktreeAdd { job, path, existing: false }),
            "env LC_ALL=C git -C /w/src worktree add --quiet -b feat/x -- /h/.worktrees/repo/feat-x"
        );
    }

    #[test]
    fn git_answers_with_the_main_repository_and_the_worktree_only_from_a_linked_worktree() {
        let dir = tempfile::tempdir().unwrap();
        let git = |dir: &std::path::Path, args: &[&str]| {
            let status =
                std::process::Command::new("git").arg("-C").arg(dir).args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").status().unwrap();
            assert!(status.success(), "git {args:?}");
        };
        let main = dir.path().join("main");
        let linked = dir.path().join("linked");
        git(dir.path(), &["init", "-q", "main"]);
        git(&main, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "init"]);
        git(&main, &["worktree", "add", "-q", linked.to_str().unwrap()]);
        std::fs::create_dir(main.join("sub")).unwrap();
        let place = |cwd: &std::path::Path| {
            let argv = Cmd::GitRoot { cwd: cwd.to_path_buf() }.argv();
            let out = std::process::Command::new(&argv[0]).args(&argv[1..]).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
            git_place(&String::from_utf8(out.stdout).unwrap())
        };
        let canonical = |path: &PathBuf| path.canonicalize().unwrap();
        let expected = main.canonicalize().unwrap();
        // シンボリックリンク越しに入っても、2 行の解決のしかたがそろっていて、メインのチェックアウトを worktree と取り違えない
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&main, &link).unwrap();
        for cwd in [main.clone(), main.join("sub"), link.clone(), link.join("sub")] {
            let found = place(&cwd).expect("a place in the main checkout");
            assert_eq!((canonical(&found.repo), found.worktree), (expected.clone(), None), "{cwd:?}");
        }
        let found = place(&linked).expect("a place in the linked worktree");
        assert_eq!(canonical(&found.repo), expected);
        assert_eq!(found.worktree.as_ref().map(canonical), Some(linked.canonicalize().unwrap()));
        // メインのチェックアウトのリポジトリ（worktree のルート）と linked worktree のリポジトリ（共通の git ディレクトリの親）は、
        // 同じ文字列になる（違うと、木で 1 つのリポジトリが 2 行に分かれる）
        for cwd in [main.clone(), link.clone()] {
            assert_eq!(place(&cwd).map(|found| found.repo), Some(found.repo.clone()), "{cwd:?}");
        }

        // サブモジュールと `--separate-git-dir` のリポジトリは、git ディレクトリが `.git` でなくても、メインのチェックアウト
        let lib = dir.path().join("lib");
        git(dir.path(), &["init", "-q", "lib"]);
        git(&lib, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "init"]);
        git(&main, &["-c", "protocol.file.allow=always", "submodule", "add", "-q", lib.to_str().unwrap(), "vendored"]);
        let separate = dir.path().join("separate");
        git(dir.path(), &["init", "-q", "--separate-git-dir", dir.path().join("separate.git").to_str().unwrap(), "separate"]);
        for checkout in [main.join("vendored"), separate] {
            let found = place(&checkout).expect("a place in the checkout");
            assert_eq!((canonical(&found.repo), found.worktree), (checkout.canonicalize().unwrap(), None), "{checkout:?}");
        }
    }

    #[test]
    fn git_creates_the_worktree_lists_it_and_refuses_an_existing_place_with_a_fatal_first_line() {
        use crate::core::worktree::{checked_out_at, known_branch};
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("main");
        let init = |args: &[&str]| {
            let status = std::process::Command::new("git").args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").status().unwrap();
            assert!(status.success(), "git {args:?}");
        };
        init(&["init", "-q", main.to_str().unwrap()]);
        init(&["-C", main.to_str().unwrap(), "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "init"]);
        init(&["-C", main.to_str().unwrap(), "branch", "zz/login"]);
        let run = |cmd: Cmd| {
            let argv = cmd.argv();
            let out = std::process::Command::new(&argv[0]).args(&argv[1..]).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
            (out.status.success(), String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap())
        };
        let job = Job { src: main.clone(), repo: main.clone(), branch: "feat".into() };
        let path = dir.path().join("trees").join("feat");

        // `zz/login` があっても、`zz` は知らないブランチ（`for-each-ref` は `zz/login` も並べる）
        let zz = Job { branch: "zz".into(), ..job.clone() };
        let (ok, refs, _) = run(Cmd::BranchKnown { job: zz, path: path.clone() });
        assert!(ok && refs.contains("refs/heads/zz/login") && !known_branch(&refs, "zz"), "{refs:?}");
        let (ok, refs, _) = run(Cmd::BranchKnown { job: job.clone(), path: path.clone() });
        assert!(ok && !known_branch(&refs, "feat"), "{refs:?}");
        let (ok, _, stderr) = run(Cmd::WorktreeAdd { job: job.clone(), path: path.clone(), existing: false });
        assert!(ok, "{stderr}");
        let (ok, listing, _) = run(Cmd::WorktreeList { job: job.clone(), path: path.clone() });
        assert!(ok);
        let found = checked_out_at(&listing, "feat").expect("the new worktree is listed");
        assert_eq!(found.canonicalize().unwrap(), path.canonicalize().unwrap());
        let (ok, refs, _) = run(Cmd::BranchKnown { job: job.clone(), path: path.clone() });
        assert!(ok && known_branch(&refs, "feat"), "{refs:?}");

        // 既にあるローカルのブランチは、`-b` なしで取り出す
        let login = Job { branch: "zz/login".into(), ..job.clone() };
        let login_path = dir.path().join("trees").join("zz-login");
        let (ok, _, stderr) = run(Cmd::WorktreeAdd { job: login, path: login_path.clone(), existing: true });
        assert!(ok, "{stderr}");
        let (_, listing, _) = run(Cmd::WorktreeList { job: job.clone(), path: path.clone() });
        assert!(checked_out_at(&listing, "zz/login").is_some(), "{listing}");

        // 同じ場所にもう一度作ろうとすると断られ、stderr の最初の行が理由になる（kit はそれをヒントに渡す）
        let other = Job { branch: "other".into(), ..job };
        let (ok, _, stderr) = run(Cmd::WorktreeAdd { job: other, path, existing: false });
        assert!(!ok);
        assert!(stderr.lines().next().is_some_and(|line| line.starts_with("fatal:") && line.contains("already exists")), "{stderr}");
    }

    #[test]
    fn the_branch_status_is_read_from_the_name_line_and_the_counts_line() {
        let branch = |name: &str, ahead, behind| Some(Branch { name: name.into(), ahead, behind });
        assert_eq!(branch_status("feat/x\n2\t1\n"), branch("feat/x", 2, 1));
        assert_eq!(branch_status("main\n"), branch("main", 0, 0), "nothing to compare with");
        assert_eq!(branch_status("main"), branch("main", 0, 0));
        assert_eq!(branch_status(""), None, "a detached HEAD");
        assert_eq!(branch_status("main\nnonsense\n"), branch("main", 0, 0));
    }

    #[test]
    fn the_branch_and_how_far_it_is_from_origin_come_from_git_and_a_fetch_brings_in_what_was_pushed() {
        let dir = tempfile::tempdir().unwrap();
        let git = |cwd: &std::path::Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(cwd)
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "init.defaultBranch=main"])
                .args(args)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        let run = |cmd: Cmd| {
            let argv = cmd.argv();
            let out = std::process::Command::new(&argv[0]).args(&argv[1..]).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
            (out.status.success(), String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap())
        };
        let origin = dir.path().join("origin.git");
        let mine = dir.path().join("mine");
        let theirs = dir.path().join("theirs");
        git(dir.path(), &["init", "-q", "--bare", origin.to_str().unwrap()]);
        git(dir.path(), &["clone", "-q", origin.to_str().unwrap(), mine.to_str().unwrap()]);
        git(&mine, &["commit", "-q", "--allow-empty", "-m", "one"]);
        git(&mine, &["push", "-q", "-u", "origin", "main"]);
        git(dir.path(), &["clone", "-q", origin.to_str().unwrap(), theirs.to_str().unwrap()]);
        let status = |root: &std::path::Path| {
            let (ok, out, err) = run(Cmd::BranchStatus { root: root.to_path_buf() });
            assert!(ok, "{err}");
            branch_status(&out)
        };
        let branch = |name: &str, ahead, behind| Some(Branch { name: name.into(), ahead, behind });

        assert_eq!(status(&mine), branch("main", 0, 0));
        git(&mine, &["commit", "-q", "--allow-empty", "-m", "two"]);
        assert_eq!(status(&mine), branch("main", 1, 0), "a commit not pushed yet");

        // 誰かが push しても、fetch するまでは数に出ない
        git(&theirs, &["commit", "-q", "--allow-empty", "-m", "theirs"]);
        git(&theirs, &["push", "-q", "origin", "main"]);
        assert_eq!(status(&mine), branch("main", 1, 0));
        let (ok, _, err) = run(Cmd::Fetch { repo: mine.clone() });
        assert!(ok, "{err}");
        assert_eq!(status(&mine), branch("main", 1, 1), "after the fetch, one to pull");

        // upstream のないブランチ（このプラグインの New worktree が作るもの）は、origin の同じ名前のブランチと比べる
        git(&theirs, &["switch", "-q", "-c", "feat/x"]);
        git(&theirs, &["push", "-q", "origin", "feat/x"]);
        run(Cmd::Fetch { repo: mine.clone() });
        git(&mine, &["branch", "-q", "--no-track", "feat/x", "main~1"]);
        let linked = dir.path().join("linked");
        git(&mine, &["worktree", "add", "-q", linked.to_str().unwrap(), "feat/x"]);
        assert_eq!(status(&linked), branch("feat/x", 0, 1), "compared with origin/feat/x");
        // origin にもないブランチは、比べる先がない
        git(&linked, &["switch", "-q", "-c", "local-only"]);
        assert_eq!(status(&linked), branch("local-only", 0, 0));
        git(&linked, &["switch", "-q", "--detach"]);
        assert_eq!(status(&linked), None, "a detached HEAD has no branch");

        // origin のないリポジトリの fetch は失敗するだけ（尋ねない）
        let (ok, _, _) = run(Cmd::Fetch { repo: origin.clone() });
        assert!(!ok);
    }

    #[test]
    fn a_fetch_never_prompts_and_is_cut_off_and_the_status_reads_refs_without_taking_locks() {
        let fetch = Cmd::Fetch { repo: "/w/-odd".into() }.argv();
        assert_eq!(fetch[..4], ["timeout", "-k", &FETCH_KILL_SECS.to_string(), &FETCH_TIMEOUT_SECS.to_string()]);
        assert!(fetch.contains(&"GIT_TERMINAL_PROMPT=0".to_string()));
        assert_eq!(fetch[fetch.len() - 4..], ["fetch", "--quiet", "--no-write-fetch-head", "origin"]);
        assert!(fetch.windows(2).any(|w| w == ["-C", "/w/-odd"]));
        let status = Cmd::BranchStatus { root: "/w/-odd".into() }.argv();
        assert!(status.contains(&"GIT_OPTIONAL_LOCKS=0".to_string()));
        assert_eq!(status.last().map(String::as_str), Some("/w/-odd"), "the checkout is a positional argument of the script");
    }

    #[test]
    fn the_worktree_listing_names_each_checkout_by_the_same_path_the_place_of_a_tab_in_it_has() {
        // Open worktree は、一覧のパスとタブの場所（`git_place` の checkout）を文字列で比べて、タブのあるチェックアウトを見つける
        use crate::core::worktree::checkouts;
        let dir = tempfile::tempdir().unwrap();
        let git = |cwd: &std::path::Path, args: &[&str]| {
            let status = std::process::Command::new("git")
                .arg("-C")
                .arg(cwd)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?}");
        };
        let run = |cmd: Cmd| {
            let argv = cmd.argv();
            let out = std::process::Command::new(&argv[0]).args(&argv[1..]).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
            String::from_utf8(out.stdout).unwrap()
        };
        // macOS の一時ディレクトリはシンボリックリンク越し（/var → /private/var）。作ったときの道筋のまま渡す
        let main = dir.path().join("main");
        let linked = dir.path().join("linked");
        git(dir.path(), &["init", "-q", "main"]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "init"]);
        git(&main, &["worktree", "add", "-q", "-b", "feat", linked.to_str().unwrap()]);
        let listed: Vec<PathBuf> = checkouts(&run(Cmd::ListWorktrees { repo: main.clone() })).into_iter().map(|c| c.path).collect();
        for cwd in [&main, &linked] {
            let place = git_place(&run(Cmd::GitRoot { cwd: cwd.clone() })).expect("a place");
            assert!(listed.iter().any(|path| path == place.checkout()), "{:?} is listed as {listed:?}", place.checkout());
        }
    }

    #[test]
    fn the_place_is_read_from_the_git_dirs_and_the_top_level() {
        let place = |repo: &str, worktree: Option<&str>| Some(Place { repo: repo.into(), worktree: worktree.map(PathBuf::from) });
        assert_eq!(git_place("/w/p/.git\n/w/p/.git\n/w/p\n"), place("/w/p", None));
        assert_eq!(git_place("/w/p/.git/worktrees/feat\n/w/p/.git\n/t/feat\n"), place("/w/p", Some("/t/feat")));
        assert_eq!(git_place("/w/p/.git\n/w/p/.git\n/w/p"), place("/w/p", None), "without the last newline");
        // git ディレクトリが共通のものと同じなら、`.git` がどこにあっても worktree のルートがリポジトリ（linked worktree ではない）
        assert_eq!(git_place("/s/.git/modules/x\n/s/.git/modules/x\n/s/x\n"), place("/s/x", None), "a submodule");
        assert_eq!(git_place("/g/p.git\n/g/p.git\n/w/p\n"), place("/w/p", None), "a separate git dir");
        assert_eq!(git_place("/w/p/.git\n/w/p\n"), None, "only two lines");
        assert_eq!(git_place("/w/p/.git"), None);
        assert_eq!(git_place(".git\n.git\n/w/p\n"), None, "a relative git dir");
        assert_eq!(git_place("/w/p/.git\n/w/p/.git\nfeat\n"), None, "a relative top level");
        assert_eq!(git_place("/w/p/.git\n/w/p/.git\n/w/p\n/x\n"), None, "more lines than asked for");
        assert_eq!(git_place(""), None);
    }
}
