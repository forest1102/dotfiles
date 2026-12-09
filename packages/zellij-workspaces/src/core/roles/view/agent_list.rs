//! view の下半分、Claude の一覧。Zellij に 2 秒ごとに 2 段で問い（`core::survey`）、選択・メニュー・タブの印を扱う。
//! 状態は `View` が持つ（木と同じ 1 本の選択、同じ浮動メニューの流れ）。

use std::collections::BTreeSet;

use zellij_plugin_kit::core::popup::MenuSpec;

use super::{Action, AgentScreen, View, BADGES_PIPE};
use crate::core::agents::{self, Observation};
use crate::core::cmd::Cmd;
use crate::core::keys::RowKey;
use crate::core::roles::{IN_FLIGHT_SECS, SCAN_SECS};
use crate::core::survey::{Answer, Started, Survey};
use crate::core::{Fx, Outgoing};

impl View {
    /// 一覧の領域の描画に要る中身。
    pub fn agent_screen(&self) -> AgentScreen<'_> {
        let cursor = match &self.list.selected {
            Some(key @ RowKey::Agent { .. }) => self.model.agents.iter().position(|agent| RowKey::of_agent(agent) == *key),
            _ => None,
        };
        let session = self.model.layout.session.as_deref();
        AgentScreen {
            hint: self.agent_hint.as_deref(),
            agents: self.model.agents.iter().map(|agent| (agent, agents::in_group(agent, session))).collect(),
            // 選択の帯は、フォーカスを借りているあいだだけ
            selected: cursor.filter(|_| self.lease.is_some()),
            anchor: cursor,
        }
    }

    /// 選べる一覧の行。
    pub(super) fn agent_keys(&self) -> Vec<RowKey> {
        self.model.agents.iter().map(RowKey::of_agent).collect()
    }

    pub(super) fn set_agent_hint(&mut self, hint: Option<String>) {
        if self.agent_hint != hint {
            self.agent_hint = hint;
            self.dirty = true;
        }
    }

    /// メニューを開けないことを、押した領域のヒントに出す。
    pub(super) fn menu_hint(&mut self, in_list: bool) {
        let hint = Some("menu unavailable".to_string());
        if in_list {
            self.set_agent_hint(hint);
        } else {
            self.set_hint(hint);
        }
    }

    /// 追加の走査の予定時刻（今から `RESCAN_DELAY_SECS` 後、UNIX ミリ秒）。
    pub(super) fn rescan_at(&self) -> u64 {
        self.model.layout.now_ms + (super::RESCAN_DELAY_SECS * 1000.0) as u64
    }

    /// 追加の走査を `RESCAN_DELAY_SECS` 後に予約する（鳴らす `SetTimeout` は呼び出し側が出す）。
    pub(super) fn schedule_extra(&mut self) {
        self.extra_due.push(self.rescan_at());
    }

    /// 前の走査から `SCAN_SECS` 以上たったか。
    pub(super) fn scan_due(&self) -> bool {
        self.last_scan.is_none_or(|last| self.model.layout.now_ms.saturating_sub(last) >= SCAN_SECS * 1000)
    }

    /// セッションを走査する効果。走査した時刻を覚える（追加の走査も数える）。
    pub(super) fn scan(&mut self) -> Fx {
        self.last_scan = Some(self.model.layout.now_ms);
        Fx::Ext(Outgoing::RefreshSessions)
    }

    /// 生きているセッションの名前。view が走査で知っているものと、今のセッション。
    fn live_sessions(&self) -> BTreeSet<String> {
        let known = self.model.groups.iter().map(|group| group.name.clone());
        known.chain(self.model.layout.session.clone()).collect()
    }

    /// Claude の一覧を問う（2 段の 1 段目）。誰も見ていないセッションと、答え待ちのあいだ（今の段を始めてから `IN_FLIGHT_SECS` まで。段ごとの上限）は問わない。
    /// 1 つの問いの時間切れは、問いのプロセスが持つ（`Cmd` の argv の `timeout`）。それでも上限を過ぎた問い合わせは、最後の保険として、
    /// 答えのない問いを失敗とみなして締める（1 段目なら答えのあったセッションで 2 段目へ、2 段目ならそろった分の一覧で終える）。
    pub fn refresh_agents(&mut self) -> Vec<Fx> {
        if self.unwatched {
            return Vec::new();
        }
        let now_ms = self.model.layout.now_ms;
        let mut effects = Vec::new();
        if let Some(survey) = self.survey.as_mut() {
            if now_ms.saturating_sub(survey.started_ms()) < IN_FLIGHT_SECS * 1000 {
                return effects;
            }
            match survey.expire(now_ms) {
                // 2 段目へ進んだ。その上限が来るまで、新しい問い合わせは始めない
                Answer::Ask(asks) => return asks.into_iter().map(Fx::Run).collect(),
                Answer::Done(result) => effects.extend(self.listed(result)),
                Answer::Waiting => {}
            }
            self.survey = None;
        }
        let live = self.live_sessions();
        // 生きているセッションがまだ分からない。分かったときに、次の周期を待たずに問う
        self.ask_when_known = live.is_empty();
        if live.is_empty() {
            return effects;
        }
        self.survey_generation += 1;
        match Survey::start(self.survey_generation, now_ms, live) {
            Started::Asking(survey, asks) => {
                self.survey = Some(survey);
                effects.extend(asks.into_iter().map(Fx::Run));
            }
            Started::Done(list) => effects.extend(self.listed(Ok(list))),
        }
        effects
    }

    /// 問いの答え 1 つ。今の問い合わせのものでなければ（遅れて届いた古い世代の答え）捨てる。
    /// 2 段目の問いが出るか、答えがそろえば一覧にする。
    pub(super) fn survey_answer(&mut self, cmd: &Cmd, result: Result<String, String>) -> Vec<Fx> {
        let Some(survey) = self.survey.as_mut() else { return Vec::new() };
        match survey.answer(cmd, result, self.model.layout.now_ms) {
            Answer::Waiting => Vec::new(),
            Answer::Ask(asks) => asks.into_iter().map(Fx::Run).collect(),
            Answer::Done(result) => {
                self.survey = None;
                self.listed(result)
            }
        }
    }

    /// 次の周期を待たずに、生きているセッションが分かった時点で問い始める（`handle` の最後で呼ぶ）。自分のタブがアクティブか分かってから。
    pub(super) fn ask_if_waiting_for_sessions(&mut self) -> Vec<Fx> {
        if self.ask_when_known && self.tabs_known && self.model.layout.panes_seen && self.model.layout.is_active_tab() {
            self.refresh_agents()
        } else {
            Vec::new()
        }
    }

    /// まだ答えのない問い（テストが、Zellij の代わりに答えるのに使う）。
    pub fn outstanding_asks(&self) -> Vec<Cmd> {
        self.survey.as_ref().map(Survey::outstanding).unwrap_or_default()
    }

    /// 一覧から作った印を、この view の木のタブの行に付け、バーなどの別のペインに送る。
    /// `distribute` でなければ、自分の木に付けるだけで、他のペインへは配らない。
    pub(super) fn push_badges(&mut self, distribute: bool) -> Vec<Fx> {
        let badges = agents::badges(&self.model.agents, self.model.layout.session.as_deref());
        self.dirty |= self.model.badges.apply(badges.clone());
        let json = serde_json::to_string(&badges).unwrap_or_default();
        if !distribute {
            return Vec::new();
        }
        let to = self.badges_pushed.plan(&json, self.model.layout.siblings(crate::core::WASM));
        if to.is_empty() {
            Vec::new()
        } else {
            vec![Fx::Ext(Outgoing::Push { to, name: BADGES_PIPE, json })]
        }
    }

    /// 問い合わせの結果（`core::survey`）。一覧かヒントが変わったときだけ描き直す。
    fn listed(&mut self, result: Result<Vec<Observation>, String>) -> Vec<Fx> {
        match result {
            Ok(agents) => {
                self.loaded = true;
                self.set_agent_hint(None);
                self.dirty |= self.model.agents != agents;
                self.model.agents = agents;
                // 一覧から消えた Claude は、選択したままにしない
                let gone = match &self.list.selected {
                    Some(key @ RowKey::Agent { .. }) => !self.model.agents.iter().any(|agent| RowKey::of_agent(agent) == *key),
                    _ => false,
                };
                if gone {
                    self.list.selected = None;
                }
                // 印を配るのはアクティブなタブの view だけ（背景の view は、自分の木に付けるだけ）
                self.push_badges(self.model.layout.is_active_tab())
            }
            Err(error) => {
                self.set_agent_hint(Some(error));
                Vec::new()
            }
        }
    }

    /// Claude のペインへ移る。別のセッションなら、そのセッションへ切り替える。
    pub(super) fn go_to(&mut self, session: &str, pane_id: u32) -> Vec<Fx> {
        let layout = &self.model.layout;
        match (layout.session.as_deref() == Some(session), layout.terminal_pane(pane_id)) {
            (true, Some((position, _))) => vec![Fx::FocusTab { position }, Fx::FocusPane { pane_id }],
            (true, None) => {
                self.set_agent_hint(Some("agent pane not found".into()));
                Vec::new()
            }
            (false, _) => vec![Fx::SwitchSessionPane { name: session.to_string(), pane_id }],
        }
    }

    /// Claude の行のメニュー（Focus / Close pane）。対象は行と同じ `RowKey::Agent` で、別のプラグインのペインを通って戻る。
    pub(super) fn agent_menu(&self, session: &str, pane_id: u32) -> Option<MenuSpec> {
        let agent = self.model.agents.iter().find(|agent| agent.zellij_session == session && agent.pane_id == pane_id)?;
        let target = RowKey::Agent { session: session.to_string(), pane_id };
        Some(MenuSpec {
            target: serde_json::to_string(&target).unwrap_or_default(),
            title: agent.tab_name.clone(),
            notes: Vec::new(),
            items: [Action::Focus, Action::ClosePane].map(|action| action.item("")).to_vec(),
            dialog: false,
        })
    }

    /// Claude の行のメニューで選んだもの。
    pub(super) fn agent_action(&mut self, action: Action, session: String, pane_id: u32) -> Vec<Fx> {
        match action {
            Action::Focus => self.go_to(&session, pane_id),
            Action::ClosePane => vec![Fx::Run(Cmd::ClosePane { session, pane_id })],
            _ => Vec::new(),
        }
    }
}
