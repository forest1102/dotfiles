use std::path::{Path, PathBuf};

use anodized::spec;

/// Unix ソケットのパスの上限（終端の NUL を含めて macOS は 104 バイト）。
const MAX_SOCKET_PATH: usize = 103;

/// ソケットを置くディレクトリ。`$XDG_RUNTIME_DIR` があればその下、なければ `$HOME/.cache`。
/// `TMPDIR` は使わない（シェルとプラグインで環境が違っても、同じ場所になるように）。
pub fn socket_dir(runtime_dir: Option<&Path>, home: &Path) -> PathBuf {
    match runtime_dir {
        Some(dir) => dir.join("agentctl"),
        None => home.join(".cache/agentctl/sockets"),
    }
}

/// worktree の Neovim が待ち受けるソケット。記録を持たずに、worktree のパスだけから決まる。
/// パスの長さの上限があるので、パスそのものではなくハッシュ（FNV-1a）を名前にする。長すぎる置き場はエラー。
#[spec(
    ensures: |ref out| match out {
        // 収まるなら、置き場の下の 104 バイト未満のパス。収まらないなら、理由を添えて断る
        Ok(socket) => socket.as_os_str().len() <= MAX_SOCKET_PATH && socket.starts_with(dir),
        Err(message) => message.contains("Unix socket"),
    },
)]
pub fn nvim_socket(dir: &Path, worktree: &Path) -> Result<PathBuf, String> {
    let hash = worktree
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3));
    let socket = dir.join(format!("nvim-{hash:016x}.sock"));
    match socket.as_os_str().len() {
        len if len > MAX_SOCKET_PATH => Err(format!(
            "the Neovim socket path is {len} bytes, over the {MAX_SOCKET_PATH} a Unix socket allows: {} (set XDG_RUNTIME_DIR to a shorter directory)",
            socket.display()
        )),
        _ => Ok(socket),
    }
}

/// Neovim が待ち受けているソケット（起動時の `--listen <path>`）。`pane_command` は argv を空白でつないだもの。
#[spec(
    ensures: |ref out| match out {
        // 見つけたソケットは、その Neovim の引数にある
        Some(socket) => pane_command.split_whitespace().next().is_some_and(|program| program.rsplit('/').next() == Some("nvim")) && pane_command.contains(*socket),
        None => true,
    },
)]
pub fn listen_socket(pane_command: &str) -> Option<&str> {
    let mut words = pane_command.split_whitespace();
    let program = words.next()?;
    if program.rsplit('/').next() != Some("nvim") {
        return None;
    }
    words.clone().find_map(|word| word.strip_prefix("--listen=")).or_else(|| words.skip_while(|word| *word != "--listen").nth(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worktrees_socket_is_stable_distinct_per_path_and_under_the_directory() {
        let dir = Path::new("/run/user/1/agentctl");

        let a = nvim_socket(dir, Path::new("/w/a")).unwrap();

        assert_eq!(a, nvim_socket(dir, Path::new("/w/a")).unwrap());
        assert_ne!(a, nvim_socket(dir, Path::new("/w/b")).unwrap());
        assert!(a.starts_with(dir));
    }

    #[test]
    fn a_socket_directory_is_accepted_up_to_the_unix_socket_limit_and_refused_beyond_it() {
        // ソケットのファイル名は `/nvim-` + 16 桁 + `.sock` の 27 バイト。パス全体は 103 バイトまで
        let fits = PathBuf::from(format!("/{}", "d".repeat(103 - 28)));
        let too_long = PathBuf::from(format!("/{}", "d".repeat(103 - 27)));

        assert!(nvim_socket(&fits, Path::new("/w")).is_ok());
        let error = nvim_socket(&too_long, Path::new("/w")).unwrap_err();
        assert!(error.contains("XDG_RUNTIME_DIR"), "{error}");
    }

    #[test]
    fn the_socket_a_neovim_listens_on_is_found_wherever_the_flag_sits() {
        assert_eq!(listen_socket("nvim --listen /s/a.sock ."), Some("/s/a.sock"));
        assert_eq!(listen_socket("/nix/bin/nvim --listen=/s/a.sock ."), Some("/s/a.sock"));
        assert_eq!(listen_socket("/nix/bin/nvim -u NONE --listen /s/a.sock a.rs b.rs"), Some("/s/a.sock"));
        assert_eq!(listen_socket("vim --listen /s/a.sock"), None, "only nvim");
        assert_eq!(listen_socket("nvim a.rs"), None);
        assert_eq!(listen_socket(""), None);
    }

    #[test]
    fn the_socket_directory_is_under_the_runtime_dir_else_under_the_cache_never_the_temporary_dir() {
        assert_eq!(socket_dir(Some(Path::new("/run/user/1")), Path::new("/home/u")), Path::new("/run/user/1/agentctl"));
        assert_eq!(socket_dir(None, Path::new("/home/u")), Path::new("/home/u/.cache/agentctl/sockets"));
    }
}
