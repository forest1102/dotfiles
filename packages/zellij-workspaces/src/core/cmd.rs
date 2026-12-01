use std::path::PathBuf;

use anodized::spec;
use serde::{Deserialize, Serialize};
use zellij_plugin_kit::core::event::Command;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cmd {
    ListSessions,
    SessionTabs { session: String },
    KillSession { name: String },
    DeleteSession { name: String },
    RenameTabIn { session: String, tab_id: u64, name: String },
    CloseTabIn { session: String, tab_id: u64 },
    GitRoot { cwd: PathBuf },
}

impl Command for Cmd {
    #[spec(
        ensures: |ref argv| match self {
            // 位置引数になる名前は `--` の後ろに 1 つだけ置く
            Cmd::KillSession { name } | Cmd::DeleteSession { name } => argv[argv.len() - 2..] == ["--".to_string(), name.clone()],
            // セッションを選ぶ名前は 1 語にくっつける。`-` で始まっても、別のオプションとは取り違えない
            Cmd::SessionTabs { session } | Cmd::CloseTabIn { session, .. } => argv[1] == format!("--session={session}"),
            Cmd::RenameTabIn { session, name, .. } => {
                argv[1] == format!("--session={session}") && argv[argv.len() - 2..] == ["--".to_string(), name.clone()]
            }
            Cmd::ListSessions | Cmd::GitRoot { .. } => true,
        },
    )]
    fn argv(&self) -> Vec<String> {
        let s = String::from;
        // セッション名は `--session=<名前>` の 1 語にし、`-` で始まる名前でもオプションと取り違えない
        fn in_session(session: &str, action: &str) -> Vec<String> {
            ["zellij", &format!("--session={session}"), "action", action].map(String::from).to_vec()
        }
        match self {
            Cmd::ListSessions => vec![s("zellij"), s("list-sessions"), s("--no-formatting")],
            Cmd::SessionTabs { session } => [in_session(session, "list-tabs"), vec![s("--json")]].concat(),
            // 位置引数の名前は `--` の後ろに置く
            Cmd::KillSession { name } => vec![s("zellij"), s("kill-session"), s("--"), name.clone()],
            Cmd::DeleteSession { name } => vec![s("zellij"), s("delete-session"), s("--"), name.clone()],
            Cmd::RenameTabIn { session, tab_id, name } => {
                [in_session(session, "rename-tab"), vec![s("--tab-id"), tab_id.to_string(), s("--"), name.clone()]].concat()
            }
            Cmd::CloseTabIn { session, tab_id } => [in_session(session, "close-tab"), vec![s("--tab-id"), tab_id.to_string()]].concat(),
            Cmd::GitRoot { cwd } => {
                vec![s("git"), s("-C"), cwd.display().to_string(), s("rev-parse"), s("--path-format=absolute"), s("--git-common-dir")]
            }
        }
    }
}

#[spec(ensures: |ref root| root.as_ref().is_none_or(|root| root.is_absolute() && root.file_name().is_none_or(|name| name != ".git")))]
pub fn repo_root(common_dir: &str) -> Option<PathBuf> {
    let dir = PathBuf::from(common_dir.trim());
    if !dir.is_absolute() {
        return None;
    }
    if dir.file_name().is_some_and(|n| n == ".git") {
        dir.parent().map(PathBuf::from)
    } else {
        Some(dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_looks_like_an_option_is_never_read_as_one() {
        for name in ["-x", "--force", "-", "a b", "--session=x", "日本語", ""] {
            let name = name.to_string();
            let selecting = format!("--session={name}");
            let after_separator = ["--".to_string(), name.clone()];
            let argv = |cmd: Cmd| cmd.argv();
            // 名前は、セッションを選ぶなら `--session=<名前>` の 1 語、位置引数なら `--` の後ろ
            assert_eq!(argv(Cmd::SessionTabs { session: name.clone() })[1], selecting);
            assert_eq!(argv(Cmd::CloseTabIn { session: name.clone(), tab_id: 3 })[1], selecting);
            let rename = argv(Cmd::RenameTabIn { session: name.clone(), tab_id: 3, name: name.clone() });
            assert_eq!((&rename[1], &rename[rename.len() - 2..]), (&selecting, &after_separator[..]));
            for cmd in [Cmd::KillSession { name: name.clone() }, Cmd::DeleteSession { name: name.clone() }] {
                let argv = cmd.argv();
                assert_eq!(argv[argv.len() - 2..], after_separator);
            }
        }
    }

    #[test]
    fn git_answers_the_command_with_the_root_of_the_main_repository_even_from_a_linked_worktree() {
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
        let root = |cwd: &std::path::Path| {
            let argv = Cmd::GitRoot { cwd: cwd.to_path_buf() }.argv();
            let out = std::process::Command::new(&argv[0]).args(&argv[1..]).output().unwrap();
            repo_root(&String::from_utf8(out.stdout).unwrap())
        };
        let expected = main.canonicalize().unwrap();
        assert_eq!(root(&main).map(|r| r.canonicalize().unwrap()), Some(expected.clone()));
        assert_eq!(root(&linked).map(|r| r.canonicalize().unwrap()), Some(expected));
    }

    #[test]
    fn the_main_repository_root_is_found_from_the_common_dir() {
        assert_eq!(repo_root("/work/proj/.git\n"), Some(PathBuf::from("/work/proj")));
        assert_eq!(repo_root("/srv/bare.git"), Some(PathBuf::from("/srv/bare.git")));
        assert_eq!(repo_root(".git"), None);
        assert_eq!(repo_root(""), None);
    }
}
