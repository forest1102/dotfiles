use std::path::PathBuf;

use crate::common::contract::zellij::{zellij_contract, ZellijHarness};
use crate::common::FakeZellij;

struct FakeZellijHarness(FakeZellij);

impl ZellijHarness for FakeZellijHarness {
    type Z = FakeZellij;
    fn zellij(&self) -> &FakeZellij {
        &self.0
    }
    fn session_name(&self, suffix: &str) -> String {
        format!("agentctl-test-{suffix}")
    }
    fn cwd(&self) -> PathBuf {
        PathBuf::from("/t")
    }
    fn add_pane(&self, session: &str) {
        self.0.session(session).shell(0, &PathBuf::from("/t"));
    }
}

#[test]
fn the_fake_zellij_keeps_the_zellij_contract() {
    zellij_contract(|| FakeZellijHarness(FakeZellij::default()));
}
