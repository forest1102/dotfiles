pub mod badges;
pub mod cmd;
pub mod keys;
pub mod model;
pub mod roles;
pub mod tree;
pub mod worktree;

use zellij_plugin_kit::core::badges::Badges;
use zellij_plugin_kit::core::event::{Effect, Event};

use self::cmd::Cmd;

#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    Badges(Badges),
    /// daemon が求めた、タブごとの git の場所と、知らされた cwd（`workspaces-repos`）。
    Repos(model::Repos),
    Cwd { pane_id: u32, cwd: std::path::PathBuf },
    /// 外から知らされたペインの cwd（`workspaces-cwd`）。`None` は取り消し。daemon と view の両方に届く。
    CwdOverride { pane_id: u32, cwd: Option<std::path::PathBuf> },
    Folds(model::Folds),
    /// `/cache` に保存してあった開き具合。起動時に 1 回だけ届く。
    SavedFolds(model::SavedFolds),
    /// `/cache` に保存してある、セッションごとの git の場所と知らされた cwd。daemon と view の起動時と、view の走査のたびに届く。
    SavedPlaces(model::SavedRepos),
    /// 走査で分かった今のセッションの名前。daemon は画面なしの plugin で、`ModeUpdate` はモードが変わるまで届かないため、これで知る。
    CurrentSession(String),
    /// Zellij の `SessionUpdate`。サーバーが持つ一覧（他の view の走査で更新される）で、古いことがある。
    Sessions { groups: Vec<model::Group>, tabs: std::collections::BTreeMap<String, Vec<model::SessionTab>> },
    /// 他の view が走査して、変わった一覧（`workspaces-sessions`）。送り手が確かめた一覧なので、group の消失も受け入れる。
    SessionPush { groups: Vec<model::Group>, tabs: std::collections::BTreeMap<String, Vec<model::SessionTab>> },
    /// `RefreshSessions` で走査した、いまのグループの並びと他のセッションのタブ。これが最初に届くまで、木は描かない。
    SessionScan { groups: Vec<model::Group>, tabs: std::collections::BTreeMap<String, Vec<model::SessionTab>> },
    /// `RefreshSessions` の走査に失敗した。最後に届いた `SessionUpdate` の内容があれば、それで描き始める。
    SessionScanFailed,
    /// `QueryPaneCwds` の答え。プロセスの cwd が分かったペインだけが入る。`force` は問いのものをそのまま返す。
    PaneCwds { root: std::path::PathBuf, cwds: std::collections::BTreeMap<u32, std::path::PathBuf>, force: bool },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outgoing {
    QueryCwd { pane_id: u32 },
    PushRepos { to: Vec<u32>, json: String },
    PushFolds { to: Vec<u32>, json: String },
    /// 自分の操作で `name` の開き具合を変えたことを `/cache` の保存内容に反映する（`Default` は、開くも畳むも外す）。
    /// 読み直した内容にこの 1 件だけを足して書く（全体を書き戻さない）。読めない内容のときは書かない。
    SetFold { name: String, fold: model::Fold },
    /// `name` を、今のグループだったことのあるものとして、保存内容に足す（読み直して足す。読めなければ書かない）。
    MarkVisited { name: String },
    /// 消えたセッションの名前を、保存内容から忘れる（読み直して外す。読めなければ書かない）。
    ForgetFolds { names: Vec<String> },
    /// `session` のタブごとの git の場所と知らされた cwd を、`/cache` の保存内容に書く（読み直して、そのセッションの分だけを置き換える）。
    SavePlaces { session: String, repos: model::Repos },
    /// 今のセッションの名前を、セッションの走査で求める。分かれば `Incoming::CurrentSession` で返す。
    QuerySession,
    /// セッションの git の場所を、保存内容から忘れる（消えたセッションと、名前を変える前の名前）。
    ForgetPlaces { names: Vec<String> },
    /// 走査で変わった一覧（`Incoming::Sessions` と同じ内容の JSON）を、他の view に配る。
    PushSessions { to: Vec<u32>, json: String },
    /// `get_session_list()` でセッションを走査し直し、`Incoming::SessionScan` で返す。Zellij 0.46 は他のセッションを自分では走査しない。
    RefreshSessions,
    SwitchSessionWithLayout { name: String, cwd: Option<std::path::PathBuf>, layout: String },
    /// 消す worktree（`root`）の中にいるペインを探すため、ペインのプロセスの cwd を問う。答えは `Incoming::PaneCwds`。
    /// `force` は、答えのあとに `--force` で消すか（確かめ済み）。
    QueryPaneCwds { root: std::path::PathBuf, pane_ids: Vec<u32>, force: bool },
    /// 今のセッションの端末ペインを閉じる。
    ClosePanes { pane_ids: Vec<u32> },
}

pub type Ev = Event<Cmd, Incoming>;
pub type Fx = Effect<Cmd, Outgoing>;

pub mod pipes {
    pub const REPOS: &str = "workspaces-repos";
    pub const FOLDS: &str = "workspaces-folds";
    /// 走査で変わったグループの一覧。タブが前に出たときに、背景の view が古い木を見せないよう、走査した view が配る。
    pub const SESSIONS: &str = "workspaces-sessions";
    /// 外のプログラムが、ペインの cwd を知らせる。本文は `{"pane": <id>, "cwd": "<絶対パス>"}`、取り消しは `"cwd": null`。
    pub const CWD: &str = "workspaces-cwd";
}

pub const WASM: &str = "zellij-workspaces.wasm";
