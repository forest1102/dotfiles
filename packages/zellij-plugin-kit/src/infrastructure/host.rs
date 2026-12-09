//! プラグインのホスト（`ZellijPlugin` の実装）。権限、購読、イベントの変換、役への受け渡し、効果の実行、描画の流れは
//! どのプラグインでも同じなので、ここに 1 つだけ置く。プラグインごとに違う所（役の種類、自分だけのイベントと pipe、
//! 自分の効果の実行）は `PluginDef` で受ける。各プラグインの main.rs は `register_plugin!(Host<…>)` で型を渡す。

use std::collections::BTreeMap;
use std::marker::PhantomData;

use zellij_tile::prelude::*;

use super::{apply, granted_once, popup_denied, translate, translate_pipe, unix_now_ms, StdoutReason};
use crate::core::event::{self as ev, Command};
use crate::core::role::Role;
use crate::presentation::Draw;

/// API を足すときは、Zellij の `zellij-server/src/plugins/zellij_exports.rs`（`required_permission`）の対応表で要る権限を確かめる。
pub const PERMISSIONS: [PermissionType; 4] = [
    PermissionType::ReadApplicationState,
    PermissionType::ChangeApplicationState,
    PermissionType::RunCommands,
    // plugin id を指定した送信（浮動メニューの結果、daemon が配るリポジトリ、タブの印）に要る
    PermissionType::MessageAndLaunchOtherPlugins,
];

/// 役と、その描画。
pub trait Pane<C, I, O>: Role<C, I, O> + Draw {}
impl<C, I, O, T: Role<C, I, O> + Draw> Pane<C, I, O> for T {}

pub type Ev<D> = ev::Event<<D as PluginDef>::Cmd, <D as PluginDef>::In>;
pub type BoxedPane<D> = Box<dyn Pane<<D as PluginDef>::Cmd, <D as PluginDef>::In, <D as PluginDef>::Out>>;

/// プラグインごとに違う所。
pub trait PluginDef: 'static {
    type Cmd: Command + 'static;
    type In: 'static;
    type Out: 'static;
    /// 設定の `mode` で選ぶ役の種類。
    type Mode: Copy;

    fn mode(value: Option<&str>) -> Self::Mode;

    /// 設定の `mode` から役を作る。作れなければ（浮動メニューの内容がないなど）、ペインを閉じる。
    fn build(mode: Self::Mode, config: &BTreeMap<String, String>) -> Option<BoxedPane<Self>>;

    /// 購読するイベント。権限の答え（`PermissionRequestResult`）も、プラグインが入れる。
    fn subscriptions(mode: Self::Mode) -> Vec<EventType>;

    /// 浮動メニューか。浮動メニューは、権限を断られたら呼び出し元に失敗を知らせて閉じる。
    fn is_popup(mode: Self::Mode) -> bool;

    /// 権限も求めず、何も購読しない役か（知らない `mode`）。
    fn inert(mode: Self::Mode) -> bool {
        let _ = mode;
        false
    }

    /// 役を作った直後、権限を求める前に役へ渡すイベント（保存してあった内容など）。
    fn on_load(mode: Self::Mode) -> Vec<Ev<Self>> {
        let _ = mode;
        Vec::new()
    }

    /// 失敗したコマンドの stdout から理由を読む関数（kit の `translate` に渡す）。
    const JSON_ERROR: Option<StdoutReason> = None;

    /// kit の `translate` が読まない、このプラグインだけの Zellij のイベント。
    fn translate_own(event: &Event) -> Option<Ev<Self>> {
        let _ = event;
        None
    }

    /// pipe のメッセージ。既定は kit の共有のもの（`translate_pipe`）だけを読む。
    fn translate_pipe_own(name: &str, payload: Option<&str>) -> Option<Ev<Self>> {
        translate_pipe(name, payload)
    }

    /// kit が実行しない、このプラグインの効果（`Effect::Ext`）を実行する。答えがあれば、役に渡すイベントで返す。
    fn run(out: Self::Out) -> Option<Ev<Self>>;
}

pub struct Host<D: PluginDef> {
    role: Option<BoxedPane<D>>,
    mode: Option<D::Mode>,
    origin: Option<u32>,
    started: bool,
    def: PhantomData<D>,
}

// `register_plugin!` は `Default` で作る。derive すると `D: Default` が要るので、手で書く
impl<D: PluginDef> Default for Host<D> {
    fn default() -> Self {
        Host { role: None, mode: None, origin: None, started: false, def: PhantomData }
    }
}

impl<D: PluginDef> Host<D> {
    /// イベントを役に渡し、出た効果を実行する。効果の答えのイベントも、待ち行列に積んで同じように渡す。
    fn dispatch(&mut self, event: Ev<D>) -> bool {
        let mut queue = vec![event];
        let mut dirty = false;
        while let Some(event) = queue.pop() {
            let Some(role) = &mut self.role else { return dirty };
            let now_ms = unix_now_ms();
            role.layout_mut().now_ms = now_ms;
            let effects = role.handle(event);
            dirty |= role.take_dirty();
            let follow_up: Vec<Ev<D>> = effects.into_iter().filter_map(apply).filter_map(D::run).collect();
            queue.extend(follow_up);
        }
        dirty
    }
}

impl<D: PluginDef> ZellijPlugin for Host<D> {
    fn load(&mut self, configuration: BTreeMap<String, String>) {
        let mode = D::mode(configuration.get("mode").map(String::as_str));
        self.mode = Some(mode);
        self.origin = configuration.get("origin").and_then(|o| o.parse().ok());
        self.role = D::build(mode, &configuration);
        let Some(role) = &mut self.role else {
            close_self();
            return;
        };
        if D::inert(mode) {
            return;
        }
        role.layout_mut().own_id = Some(get_plugin_ids().plugin_id);
        for event in D::on_load(mode) {
            self.dispatch(event);
        }
        request_permission(&PERMISSIONS);
        subscribe(&D::subscriptions(mode));
    }

    fn update(&mut self, event: Event) -> bool {
        if granted_once(&event, &mut self.started) {
            self.dispatch(ev::Event::Granted);
            return true;
        }
        if self.mode.is_some_and(D::is_popup) && popup_denied(&event, self.origin) {
            return false;
        }
        match translate(&event, D::JSON_ERROR).or_else(|| D::translate_own(&event)) {
            Some(event) => self.dispatch(event),
            None => false,
        }
    }

    fn pipe(&mut self, message: PipeMessage) -> bool {
        let event = D::translate_pipe_own(&message.name, message.payload.as_deref());
        event.is_some_and(|event| self.dispatch(event))
    }

    fn render(&mut self, rows: usize, cols: usize) {
        // クリックの当たり判定が描画と同じ行の並びを使えるよう、描く前に大きさを役に伝える
        self.dispatch(ev::Event::Resize { rows, cols });
        if let Some(role) = &self.role {
            print!("{}", role.draw(rows, cols).join("\n"));
        }
    }
}
