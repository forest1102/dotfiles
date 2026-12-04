use std::time::Duration;

use agentctl::core::domain::pane::PaneInfo;
use agentctl::core::ports::zellij::Zellij;

pub trait ZellijHarness {
    type Z: Zellij;
    fn zellij(&self) -> &Self::Z;
    fn session_name(&self, suffix: &str) -> String;
    fn cwd(&self) -> std::path::PathBuf;
    /// セッションの今のタブに、端末のペインを 1 つ足す（本物は、クライアントがいないと新しいタブを作れない）。
    fn add_pane(&self, session: &str);
}

/// 本物の Zellij は、依頼を非同期に処理する。
fn eventually(mut holds: impl FnMut() -> bool) -> bool {
    (0..100).any(|_| {
        holds() || {
            std::thread::sleep(Duration::from_millis(100));
            false
        }
    })
}

fn terminals(zellij: &impl Zellij, session: &str) -> Vec<PaneInfo> {
    zellij.list_panes(session).unwrap().into_iter().filter(|pane| !pane.is_plugin).collect()
}

/// Zellij の外（`ZELLIJ` が無い）で呼べるものだけ。`new_tab`・`switch_session` は、呼んだセッションに作用するので含まない。`close_tab` は、新しいタブを作れない（クライアントがいない）ので含まない。
pub fn zellij_contract<H: ZellijHarness>(make: impl Fn() -> H) {
    let h = make();
    let zellij = h.zellij();
    let name = h.session_name("contract");

    assert!(zellij.sessions().unwrap().iter().all(|session| session.name != name));
    assert!(!zellij.session_ready(&name));

    zellij.create_session(&name, &h.cwd()).unwrap();
    assert!(eventually(|| zellij.session_ready(&name)), "the new session answers");
    let sessions = zellij.sessions().unwrap();
    let listed = sessions.iter().find(|session| session.name == name).expect("listed");
    assert!(!listed.exited && !listed.current);

    let first = terminals(zellij, &name);
    assert!(!first.is_empty());
    let mut ids: Vec<u32> = first.iter().map(|pane| pane.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), first.len());
    assert!(zellij.dump_screen(&name, first[0].id).is_ok());
    assert!(zellij.list_panes("agentctl-test-no-such-session").is_err());
    zellij.focus_pane(&name, first[0].id).unwrap();
    assert!(zellij.focus_pane(&name, 9999).is_err());
    // 受け手のプラグインがいなくても、送るのは成功する（待ち続けない）
    zellij.pipe(Some(&name), "agentctl-test-pipe", r#"{"pane":0,"cwd":null}"#).unwrap();

    h.add_pane(&name);
    assert!(eventually(|| terminals(zellij, &name).len() > first.len()));
    let extra = terminals(zellij, &name).into_iter().find(|pane| first.iter().all(|before| before.id != pane.id)).expect("the new pane");
    zellij.close_pane(&name, extra.id).unwrap();
    assert!(eventually(|| terminals(zellij, &name).iter().all(|pane| pane.id != extra.id)));
    assert!(terminals(zellij, &name).iter().any(|pane| pane.id == first[0].id));

    zellij.delete_session(&name).unwrap();
    assert!(zellij.sessions().unwrap().iter().all(|session| session.name != name));
    zellij.delete_session(&name).unwrap();
}
