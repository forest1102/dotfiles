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

/// Neovim が `socket` で待ち受けているか（起動時の `--listen <path>` か `--listen=<path>`）。`pane_command` は argv を空白でつないだもの。
/// つないだ文字列からはパスの切れ目が分からないので、ソケットを取り出さずに、求めたいソケットが引数の切れ目に収まっているかを見る。
/// こうすると、置き場（`$HOME/.cache` など）に空白があっても見つけられる。
#[spec(
    ensures: |out| !out || (
        // 見つけたなら、その Neovim の引数にソケットがある
        pane_command.split_whitespace().next().is_some_and(|program| program.rsplit('/').next() == Some("nvim")) && pane_command.contains(socket)
    ),
)]
pub fn listens_on(pane_command: &str, socket: &str) -> bool {
    let command = pane_command.trim_start();
    let Some((program, args)) = command.split_once(char::is_whitespace) else {
        return false;
    };
    if socket.is_empty() || program.rsplit('/').next() != Some("nvim") {
        return false;
    }
    let args = format!(" {args}");
    [" --listen ", " --listen="].iter().any(|flag| {
        args.match_indices(flag).any(|(at, _)| {
            args[at + flag.len()..].strip_prefix(socket).is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
        })
    })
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
        assert!(listens_on("nvim --listen /s/a.sock .", "/s/a.sock"));
        assert!(listens_on("/nix/bin/nvim --listen=/s/a.sock .", "/s/a.sock"));
        assert!(listens_on("/nix/bin/nvim -u NONE --listen /s/a.sock a.rs b.rs", "/s/a.sock"));
        assert!(listens_on("nvim --listen /s/a.sock", "/s/a.sock"));
        assert!(!listens_on("vim --listen /s/a.sock", "/s/a.sock"), "only nvim");
        assert!(!listens_on("nvim a.rs", "/s/a.sock"));
        assert!(!listens_on("", "/s/a.sock"));
    }

    #[test]
    fn a_socket_under_a_directory_with_a_space_is_found() {
        let socket = "/Users/a b/.cache/agentctl/sockets/nvim-0.sock";

        assert!(listens_on(&format!("nvim --listen {socket} ."), socket));
        assert!(listens_on(&format!("/nix/bin/nvim --listen={socket}"), socket));
    }

    #[test]
    fn only_the_whole_socket_path_matches() {
        assert!(!listens_on("nvim --listen /s/a.sock.old .", "/s/a.sock"), "a longer path is another socket");
        assert!(!listens_on("nvim --listen /s/a.sock .", "/s/a"), "a prefix of the path is another socket");
        assert!(!listens_on("nvim a.rs /s/a.sock", "/s/a.sock"), "a file argument is not a listen address");
        assert!(!listens_on("nvim --listen /s/a.sock .", ""));
    }

    #[test]
    fn the_socket_directory_is_under_the_runtime_dir_else_under_the_cache_never_the_temporary_dir() {
        assert_eq!(socket_dir(Some(Path::new("/run/user/1")), Path::new("/home/u")), Path::new("/run/user/1/agentctl"));
        assert_eq!(socket_dir(None, Path::new("/home/u")), Path::new("/home/u/.cache/agentctl/sockets"));
    }
}
