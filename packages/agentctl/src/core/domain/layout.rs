//! Zellij のレイアウト（KDL）を作る唯一の場所。

pub fn kdl_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch.is_control() => out.push_str(&format!("\\u{{{:x}}}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

// kdl 4（Zellij が使う構文解析）は、子を持つノードの `}` のあとに改行か `;` がないと読めない。
// そのため、ノードは 1 行ずつ書き、字下げで入れ子を表す。
fn indent(text: &str, depth: usize) -> String {
    let pad = "    ".repeat(depth);
    text.lines().map(|line| format!("{pad}{line}\n")).collect()
}

/// サイドバーを作る 2 つのプラグイン（`zellij-workspaces` と `agentctl-agents`）の wasm のパス。
pub struct Plugins<'a> {
    pub workspaces: &'a str,
    pub agents: &'a str,
}

fn plugin_pane(wasm: &str, size: &str, mode: &str) -> String {
    format!(
        "pane size={} borderless=true {{\n    plugin location={} {{\n        mode {}\n    }}\n}}",
        kdl_string(size),
        kdl_string(&format!("file:{wasm}")),
        kdl_string(mode)
    )
}

fn sidebar(plugins: &Plugins) -> String {
    let panes = format!("{}\n{}", plugin_pane(plugins.workspaces, "60%", "view"), plugin_pane(plugins.agents, "40%", "view"));
    format!("pane size=32 split_direction=\"horizontal\" {{\n{}}}", indent(&panes, 1))
}

fn bar(plugins: &Plugins) -> String {
    format!(
        "pane size=1 borderless=true {{\n    plugin location={} {{\n        mode \"bar\"\n    }}\n}}",
        kdl_string(&format!("file:{}", plugins.workspaces))
    )
}

fn command_pane(command: &str, args: &[&str], size: Option<&str>) -> String {
    let size = size.map(|size| format!(" size={}", kdl_string(size))).unwrap_or_default();
    let args: Vec<String> = args.iter().map(|arg| kdl_string(arg)).collect();
    format!("pane command={}{size} {{\n    args {}\n}}", kdl_string(command), args.join(" "))
}

/// Claude のペイン。`agentctl run-claude --then-shell` を、`cwd` で始まるコマンドのペインとして動かす。
/// agentctl が Claude を端末の前面のジョブとして動かし（Zellij は前面のプロセスで Claude を見つける）、終わったら自分をシェルに置き換える。
/// そのため Ctrl-c などで Claude を終えても最後の画面は残らず、同じペインが普通のシェルになる。
/// セッションの保存でも、Claude ではなくシェルとして復元される（`run-claude` が `set-resurrect-command` で宣言する）。
/// そのシェルを抜けたら、ペインを閉じる。
fn claude_pane(agentctl: &str, args: &[&str], cwd: &str, size: Option<&str>) -> String {
    let size = size.map(|size| format!(" size={}", kdl_string(size))).unwrap_or_default();
    let args: Vec<String> = args.iter().map(|arg| kdl_string(arg)).collect();
    format!("pane command={}{size} cwd={} close_on_exit=true {{\n    args {}\n}}", kdl_string(agentctl), kdl_string(cwd), args.join(" "))
}

fn frame(plugins: &Plugins, body: &str) -> String {
    let columns = format!("{}\n{body}", sidebar(plugins));
    format!("pane split_direction=\"vertical\" {{\n{}}}\n{}", indent(&columns, 1), bar(plugins))
}

/// タブのレイアウト。枠の本体は、`agentctl` を `args` で実行する Claude のペイン（`claude_pane`）。
/// `nvim_socket` があれば、その右にそのソケットで待ち受ける Neovim を置く。
pub fn tab(plugins: &Plugins, agentctl: &str, args: &[&str], cwd: &str, nvim_socket: Option<&str>) -> String {
    let body = match nvim_socket {
        Some(socket) => {
            format!("{}\n{}", claude_pane(agentctl, args, cwd, Some("50%")), command_pane("nvim", &["--listen", socket, "."], None))
        }
        None => claude_pane(agentctl, args, cwd, None),
    };
    format!("layout {{\n{}}}\n", indent(&frame(plugins, &body), 1))
}

/// セッションの既定のレイアウト。最初のタブと、あとから開くタブにも枠を付ける。
pub fn session_default(plugins: &Plugins) -> String {
    let template = |name: &str, inner: &str| indent(&format!("{name} {{\n{}}}", indent(&frame(plugins, inner), 1)), 1);
    format!(
        "layout {{\n{}{}    tab {{\n        pane\n    }}\n}}\n",
        template("default_tab_template", "children"),
        template("new_tab_template", "pane"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLUGINS: Plugins = Plugins { workspaces: "/w.wasm", agents: "/a.wasm" };

    /// Zellij が読む kdl 4 は、子を持つノードの `}` のあとに改行が要る。書式を固定する。
    #[test]
    fn the_claude_pane_is_agentctl_started_in_the_directory_and_closed_when_it_ends() {
        let text = tab(&PLUGINS, "agentctl", &["run-claude", "--cwd", "/my dir/it's", "--then-shell"], "/my dir/it's", None);

        let pane = "        pane command=\"agentctl\" cwd=\"/my dir/it's\" close_on_exit=true {\n            args \"run-claude\" \"--cwd\" \"/my dir/it's\" \"--then-shell\"\n        }\n";
        assert!(text.contains(pane), "{text}");
        assert!(text.starts_with("layout {\n") && text.ends_with("}\n"));
    }

    #[test]
    fn with_a_neovim_the_claude_pane_takes_half_and_neovim_stays_a_command_pane() {
        let text = tab(&PLUGINS, "agentctl", &["run-claude", "--cwd", "/w", "--then-shell"], "/w", Some("/s.sock"));

        let claude = "        pane command=\"agentctl\" size=\"50%\" cwd=\"/w\" close_on_exit=true {\n            args \"run-claude\" \"--cwd\" \"/w\" \"--then-shell\"\n        }\n";
        assert!(text.contains(claude), "{text}");
        assert!(text.contains("        pane command=\"nvim\" {\n            args \"--listen\" \"/s.sock\" \".\"\n        }\n"), "{text}");
    }
}
