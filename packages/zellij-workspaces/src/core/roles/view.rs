use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use anodized::spec;
use unicode_width::UnicodeWidthStr;
use zellij_plugin_kit::core::badges::PIPE as BADGES_PIPE;
use zellij_plugin_kit::core::event::{Event, Key, Mouse, SidebarCmd};
use zellij_plugin_kit::core::layout::{successor_id, Layout, TabRef};
use zellij_plugin_kit::core::lease::FocusLease;
use zellij_plugin_kit::core::list::{visible, Click, ListState, Shown, DOUBLE_CLICK_MS};
use zellij_plugin_kit::core::popup::{Item, Kind, MenuResult, MenuSpec};
use zellij_plugin_kit::core::push::Pushed;
use zellij_plugin_kit::core::role::Role;

use crate::core::agents::Observation;
use crate::core::cmd::Cmd;
use crate::core::keys::RowKey;
use crate::core::model::{ensure_current, keep_live, validate_group_name, Fold, Folds, Listing, Model, Places, SavedFolds, SavedRepos, SavedSidebar};
use crate::core::roles::TICK_SECS;
use crate::core::survey::Survey;
use crate::core::tree::{build, GroupLine, Row, RowKind, TabLine};
use crate::core::worktree::{self, Job};
use crate::core::{pipes, Ev, Fx, Incoming, Outgoing};

mod agent_list;

/// 追加の走査までの秒数。`NewTabIn`・kill・delete のあと、残した group の消失を確かめるときに使う。
/// 他のセッションのメタデータは 1 秒ほどに 1 回しか書かれないので、すぐの走査では変化が見えないことがある。
const RESCAN_DELAY_SECS: f64 = 1.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Switch,
    GoToTab,
    RenameTab,
    RenameSession,
    CloseTab,
    KillSession,
    NewTab,
    NewGroup,
    NewWorktree,
    DeleteWorktree,
    ForceDeleteWorktree,
    /// 一覧の Claude のペインへ移る。
    Focus,
    /// 一覧の Claude のペインを閉じる。
    ClosePane,
}

impl Action {
    const ALL: [Action; 13] = [
        Action::Switch,
        Action::GoToTab,
        Action::RenameTab,
        Action::RenameSession,
        Action::CloseTab,
        Action::KillSession,
        Action::NewTab,
        Action::NewGroup,
        Action::NewWorktree,
        Action::DeleteWorktree,
        Action::ForceDeleteWorktree,
        Action::Focus,
        Action::ClosePane,
    ];

    fn id(self) -> &'static str {
        match self {
            Action::Switch => "switch",
            Action::GoToTab => "go_to_tab",
            Action::RenameTab => "rename_tab",
            Action::RenameSession => "rename_session",
            Action::CloseTab => "close_tab",
            Action::KillSession => "kill_session",
            Action::NewTab => "new_tab",
            Action::NewGroup => "new_group",
            Action::NewWorktree => "new_worktree",
            Action::DeleteWorktree => "delete_worktree",
            Action::ForceDeleteWorktree => "force_delete_worktree",
            Action::Focus => "focus",
            Action::ClosePane => "close_pane",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Action::Switch => "Switch",
            Action::GoToTab => "Go to tab",
            Action::RenameTab => "Rename tab",
            Action::RenameSession => "Rename session",
            Action::CloseTab => "Close tab",
            Action::KillSession => "Kill session",
            Action::NewTab => "New tab in this repo",
            Action::NewGroup => "New group",
            Action::NewWorktree => "New worktree",
            Action::DeleteWorktree => "Delete worktree",
            Action::ForceDeleteWorktree => "Force delete (discard changes)",
            Action::Focus => "Focus",
            Action::ClosePane => "Close pane",
        }
    }

    fn from_id(id: &str) -> Option<Action> {
        Action::ALL.into_iter().find(|a| a.id() == id)
    }

    fn item(self, title: &str) -> Item {
        let kind = match self {
            Action::RenameTab | Action::RenameSession => Kind::Input { prefill: title.to_string() },
            Action::NewWorktree => Kind::Input { prefill: String::new() },
            Action::DeleteWorktree => Kind::Confirm,
            _ => Kind::Run,
        };
        Item::new(self.id(), self.label(), kind)
    }
}

/// 開いているグループの矢印（Nerd Font の chevron-down）と、そのあとの空白 1 桁。
pub const ARROW_OPEN: &str = "\u{f078} ";
/// 畳んだグループの矢印（Nerd Font の chevron-right）と、そのあとの空白 1 桁。
pub const ARROW_CLOSED: &str = "\u{f054} ";

/// どの行も、左端に空ける余白の桁数。描画とクリックの当たり判定が、この 1 か所を使う。
/// 余白のクリックは、その行の左端（グループなら矢印）を押したのと同じ。
pub const PAD_COLS: usize = 1;

/// グループ行の、余白を除いた左端から矢印（`ARROW_OPEN` / `ARROW_CLOSED`）が占める桁数。ここまでのクリックは開閉、その右の名前はタブの追加になる。
/// 描画側の矢印の桁と一致させる。
pub const ARROW_COLS: usize = 2;

/// グループ行の矢印と名前。描画と、クリックが名前に当たったかどうかの幅が、この 1 か所を使う。
pub fn group_label(expanded: bool, name: &str) -> String {
    format!("{}{name}", if expanded { ARROW_OPEN } else { ARROW_CLOSED })
}

/// `group_label` の表示幅。この桁より右の空白は、名前ではなく矢印と同じ扱いになる。
pub fn group_label_width(name: &str) -> usize {
    ARROW_COLS + name.width()
}

/// グループ行のどこを押したか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Region {
    Arrow,
    Name,
}

/// ペインの一番下に固定する、新しいグループを作る行。
pub const NEW_LABEL: &str = "+ New";

/// 本文（ヒントと木）に回せる高さと、本文を出すか。`+ New` を出すときは、その 1 行を譲る。
/// 高さが 0（不明）なら本文は全部出し、`+ New` はその後ろに続く。高さが 1 なら `+ New` だけ。
pub fn body_height(height: usize, footer: bool) -> (usize, bool) {
    match (height, footer) {
        (0, _) => (0, true),
        (1, true) => (0, false),
        (h, true) => (h - 1, true),
        (h, false) => (h, true),
    }
}

/// 高さの配り方。木の領域・区切りの線・一覧の領域の行数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Split {
    pub tree: usize,
    pub separator: bool,
    pub list: usize,
}

/// 高さ `height` を、およそ 60% の木の領域、1 行の区切りの線、残りの一覧の領域に分ける。描画とクリックの当たり判定が、この 1 か所を使う。
/// 高さが 0（不明）なら `None` で、どの領域も行のぶんだけ出す。狭いときは、まず木に 1 行、次に一覧に 1 行を渡し、区切りの線は 3 行から。
#[spec(
    ensures: |ref split| split.is_none_or(|s| {
        s.tree + usize::from(s.separator) + s.list == height
            && (height < 1 || s.tree >= 1)
            && (height < 2 || s.list >= 1)
            && s.separator == (height >= 3)
    }),
)]
pub fn split_height(height: usize) -> Option<Split> {
    if height == 0 {
        return None;
    }
    let separator = height >= 3;
    let usable = height - usize::from(separator);
    let tree = if usable < 2 { usable } else { ((usable * 3 + 2) / 5).clamp(1, usable - 1) };
    Some(Split { tree, separator, list: usable - tree })
}

/// 描画に要る、今の画面の中身。`footer` は木の領域の一番下に `+ New` を出すか。
pub enum Screen<'a> {
    Collapsed,
    /// グループがまだ分からない。木の一部だけを先に出さないよう、文字は描かない（ペインはパネルの色で塗る。一覧も出さない）。
    Pending,
    /// `selected` は選択の帯を出す行（フォーカスを借りているあいだだけ）。`anchor` は、スクロールで見える範囲に入れる行
    /// （選択があればその行、なければ今のタブの行）。
    Tree { hint: Option<&'a str>, rows: &'a [Row<'a>], selected: Option<usize>, anchor: Option<usize>, footer: bool },
}

/// 一覧の領域の、描画に要る中身。`selected` は選択の帯を出す Claude の行の位置（フォーカスを借りているあいだだけ。
/// Claude がいないときの `(no agents)` の 1 行は選べない）。`anchor` は、スクロールで見える範囲に入れる行（選択のある行）。
pub struct AgentScreen<'a> {
    pub hint: Option<&'a str>,
    /// Claude と、今のセッションのものか。
    pub agents: Vec<(&'a Observation, bool)>,
    pub selected: Option<usize>,
    pub anchor: Option<usize>,
}

/// ペインの行の割り当て。行はどれも、ペインの先頭からの番号。
pub struct Frame {
    /// 木の領域に出る本文の行（領域の先頭からの位置が、そのままペインの行）。
    pub tree: Vec<Shown>,
    /// `+ New` の行。
    pub footer: Option<usize>,
    /// 木の領域の行数（高さが不明のときは、出ている行のぶん）。
    pub tree_rows: usize,
    pub separator: bool,
    /// 一覧の領域に出る行。
    pub list: Vec<Shown>,
}

impl Frame {
    /// 一覧の領域の先頭の行。
    pub fn list_top(&self) -> usize {
        self.tree_rows + usize::from(self.separator)
    }
}

/// 押した行・ポインタのある行が、どちらの領域にあるか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Area {
    Tree,
    List,
}

/// 今のタブの行（今のセッションのアクティブなタブ。そのグループが畳まれていて出ていなければ、そのグループの行）。
/// 選択がないとき、スクロールはこの行が見える位置にする。
fn current_row(rows: &[Row]) -> Option<usize> {
    let tab = rows.iter().position(|row| matches!(&row.kind, RowKind::Tab(tab) if tab.active && tab.session.is_none()));
    tab.or_else(|| rows.iter().position(|row| matches!(&row.kind, RowKind::Group(group) if group.current)))
}

/// パスの最後の名前（行の表示と同じ）。
fn leaf(path: &std::path::Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// 浮動メニューの注記 1 行の、切れずに出る最大の桁数（浮動メニューの幅の上限から、余白を引いたもの）。
const NOTE_COLS: usize = 54;

/// `text` を、語の区切りで `cols` 桁以内の行に分ける（1 語で `cols` を超えるものは、そのまま 1 行にする）。
fn wrap(text: &str, cols: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(line) if line.width() + 1 + word.width() <= cols => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_string()),
        }
    }
    lines
}

/// worktree を消す確認。どの行（worktree の行、その中のタブの行）から選んでも同じで、worktree の行を指す。
/// 浮動メニューの `Kind::Confirm` が作る確認と同じ形（既定は先頭の Cancel）。
fn delete_confirmation(root: &std::path::Path) -> MenuSpec {
    let name = leaf(root);
    let notes = [format!("Removes {name} and closes the panes inside it."), "The branch stays; ignored files are deleted.".to_string()];
    let action = Action::DeleteWorktree;
    MenuSpec {
        target: serde_json::to_string(&RowKey::Worktree(root.to_path_buf())).unwrap_or_default(),
        title: format!("{} {name}?", action.label()),
        notes: notes.iter().flat_map(|note| wrap(note, NOTE_COLS)).collect(),
        items: vec![Item::new("", "Cancel", Kind::Cancel), Item::new(action.id(), action.label(), Kind::Run)],
        dialog: false,
    }
}

/// 変更・untracked のファイルがあって git が断ったあとの、変更を捨てて消すかの確認（既定は先頭の Cancel）。
fn force_confirmation(root: &std::path::Path) -> MenuSpec {
    let name = leaf(root);
    let notes = [format!("{name} has modified or untracked files."), "Force delete discards them. The branch stays.".to_string()];
    let action = Action::ForceDeleteWorktree;
    MenuSpec {
        target: serde_json::to_string(&RowKey::Worktree(root.to_path_buf())).unwrap_or_default(),
        title: format!("Force delete {name}?"),
        notes: notes.iter().flat_map(|note| wrap(note, NOTE_COLS)).collect(),
        items: vec![Item::new("", "Cancel", Kind::Cancel), Item::new(action.id(), action.label(), Kind::Run)],
        dialog: false,
    }
}

#[derive(Default)]
pub struct View {
    model: Model,
    list: ListState<RowKey>,
    /// 畳んでいるグループ。セッションに依らず、セッションを移っても引き継ぐ。グループは、ここになければ開いて見える。
    closed: BTreeSet<String>,
    /// 走査（`SessionScan`）の結果を受け取ったか（失敗したときは、最後の `SessionUpdate` で代える）。
    /// 最初に届く `SessionUpdate` は、サーバーが持つ古い一覧のことがあるので、描く根拠にしない。
    scanned: bool,
    /// `TabUpdate` を受け取ったか。受け取るまでは、今のセッションのタブが分からない。
    tabs_known: bool,
    /// 届いた一覧そのまま（今のセッションの補いを入れる前）。`Mode` で名前が分かったときに、補い直す。
    raw: Listing,
    /// 最初の走査より前に届いた最後の `SessionUpdate` の一覧。最初の走査が失敗したときの代わりにする。
    /// 最初の走査のあとは、`SessionUpdate` は使わない（自分の走査と、他の view が配る一覧のほうが新しい）。
    last_update: Option<Listing>,
    /// 名前が変わる前の、今のセッションの名前。新しい名前を今のセッションとして報告する一覧（自分の走査か、配られた一覧）が届くまで、
    /// 届く一覧から外す（メタデータが 1 秒ほど古い名前を持ち続けるので、古い名前が今のでないセッションとして載ってしまう）。
    renamed_from: Option<String>,
    /// 前の走査で、生きていたはずの group がないと報告されたので、残してある名前。
    /// 次の自分の走査でも同じなら、消えたと認める（書き込み中のメタデータを 1 回読んだだけでは、消えたと決めない）。
    suspect: BTreeSet<String>,
    /// 前の自分の走査にない、畳んだ印か保存済みの git の場所を持っている名前。次の走査にもなければ、消えたセッションとして忘れる。
    absent_last: BTreeSet<String>,
    /// 最後に読んだ、保存済みの git の場所（`/cache/places.json`）。daemon が配るまでの、今のセッションの初期値に使う。
    saved_places: SavedRepos,
    /// daemon から今のセッションの git の場所（`workspaces-repos`）を受け取ったか。受け取ったら、保存済みの場所は使わない。
    repos_known: bool,
    /// 追加の走査（`NewTabIn`・kill・delete のあと、残した group の確かめ）の予定時刻（ミリ秒。早い順）。
    /// Zellij の `Timer` はどのタイマーか区別できないので、鳴った時刻が予定を過ぎていれば追加の分、過ぎていなければ周期の分として扱う。
    /// 周期のタイマーの鎖は 1 本に保つ。
    extra_due: Vec<u64>,
    /// 自分の操作で変えた開き具合（グループ、変えたあとの開き具合）。番号を進めるときに `SetFold` として出す。
    pending_folds: Vec<(String, Fold)>,
    /// 最後に一覧にあった今のセッションの名前。一覧から抜けたときの補いに使う。
    current_name: Option<String>,
    /// 開き具合を変えた回数。他の view へ配る内容の新しさになる。
    seq: u64,
    /// `seq` を付けた view の plugin id。同じ `seq` の競合は、`(seq, from)` の大きいほうに全員が揃える。
    from: u32,
    /// 最後に番号を付けたときの、畳んでいるグループ。変わったら番号を進める。
    shared_fold: BTreeSet<String>,
    /// 配る内容を調べ直す必要があるか（開き具合を変えたとき、view の並びが変わったとき）。
    touched: bool,
    pushed: Pushed,
    /// 直前のグループ行のクリック（グループ、領域、時刻、押す前の開き具合）。同じ領域がすぐ続けて押されたときだけ、ダブルクリックとして扱う。
    last_click: Option<(String, Region, u64, Fold)>,
    /// 前回の `siblings()`。変わったときだけ、配る先を調べ直す。
    siblings: Vec<u32>,
    hint: Option<String>,
    /// 一覧の領域のヒント（Zellij に問えなかった、ペインが見つからない、など）。木のヒントとは別に、一覧の領域の先頭に出る。
    agent_hint: Option<String>,
    /// 出している Claude の一覧の問い合わせ（2 段）。答えがそろうまで、または今の段を始めてから `IN_FLIGHT_SECS` たつまで、次を始めない。
    survey: Option<Survey>,
    /// 最後に始めた問い合わせの世代。始めるたびに 1 進め、答えを今の問い合わせのものと突き合わせるのに使う。
    survey_generation: u64,
    /// 問おうとしたとき、生きているセッションがまだ 1 つも分からなかった。分かったら、すぐ問う。
    ask_when_known: bool,
    /// 今のセッションに繋がっているクライアントがいない（誰も見ていない背景のセッション）。このあいだは Claude の一覧を問わない。
    unwatched: bool,
    /// 一覧を 1 度でも受け取ったか（受け取るまでは、空の印で他のインスタンスの印を消さない）。
    loaded: bool,
    /// タブの印を配った先と内容（開き具合の `pushed` とは別）。
    badges_pushed: Pushed,
    /// 前にセッションを走査した時刻（UNIX ミリ秒。追加の走査も数える）。周期のタイマーは、`SCAN_SECS` 以上たつまで走査しない。
    last_scan: Option<u64>,
    /// 最後に見たポインタの行（クリックと `Mouse::Hover`）。スクロールの知らせには位置がないので、どちらの領域のスクロールかをこれで決める。
    pointer: Option<usize>,
    /// 最後に開いたメニューが、一覧の領域のものか（開けなかったときのヒントの出し先）。
    menu_in_list: bool,
    /// サイドバーを畳んでいるか。どのタブ・どのセッションの view も同じ値（`/cache/sidebar.json` と `workspaces-sidebar`）。
    collapsed: bool,
    /// 同じセッションの別の view が決めた開閉（`workspaces-sidebar`）を受け取ったか。受け取ったあとは、起動時に読んだ保存済みの値を使わない。
    sidebar_told: bool,
    /// `focus` の keybind でフォーカスを借りているあいだだけ `Some`。選択の帯は、このあいだだけ出る。
    lease: Option<FocusLease>,
    width: usize,
    height: usize,
    menu_unavailable: bool,
    dirty: bool,
    group_layout: Option<String>,
    /// worktree の置き場所の `~` に使うホーム。最初の worktree を作るときに `Cmd::Home` で尋ね、あとは覚えておく。
    home: Option<PathBuf>,
}

const DEFAULT_GROUP_LAYOUT: &str = "workspace";

impl View {
    pub fn new(config: &BTreeMap<String, String>) -> View {
        View { group_layout: config.get("layout").cloned(), ..View::default() }
    }

    fn active_repo(&self) -> Option<&PathBuf> {
        self.model.layout.tabs.iter().find(|t| t.active).and_then(|t| self.model.repos.get(&t.tab_id)).map(|place| &place.repo)
    }

    /// 開いて見えるグループか。自分で畳んだもの（`closed`）でなければ開いて見える（今のセッションに依らない）。
    fn is_open(&self, name: &str) -> bool {
        !self.closed.contains(name)
    }

    /// 自分の操作の跡。畳んでいるか、開いて見えるか。
    fn fold_of(&self, name: &str) -> Fold {
        if self.is_open(name) {
            Fold::Open
        } else {
            Fold::Closed
        }
    }

    /// 自分の走査の一覧にまったくない名前が、2 回続けてなければ、消えたセッション。
    /// 畳んだ印から忘れる。同じ名前で作り直したセッションが、古い開き具合を引き継がない。保存済みの内容からも、1 回の差分で忘れる。
    /// 開き具合の変化なので、番号を進めて他の view にも配る（`share` が、基準との違いから進める）。
    /// 保存済みの git の場所も、同じ決め方で忘れる（作り直したセッションのタブを、古い場所でまとめない）。
    /// 一覧が変わらなくても、自分の走査のたびに調べる。
    fn forget_deleted(&mut self, scan: &Listing) -> Vec<Fx> {
        if scan.0.is_empty() {
            return Vec::new();
        }
        let present = |name: &String| scan.0.iter().any(|g| &g.name == name) || self.model.groups.iter().any(|g| g.current && &g.name == name);
        let known = self.closed.iter().chain(self.saved_places.keys());
        let absent: BTreeSet<String> = known.filter(|name| !present(name)).cloned().collect();
        // 一覧にまだ残してある group（確かめ中）の名前は、忘れない
        let gone: Vec<String> = absent.intersection(&self.absent_last).filter(|name| !self.model.groups.iter().any(|g| &g.name == *name)).cloned().collect();
        self.absent_last = absent.into_iter().filter(|name| !gone.contains(name)).collect();
        let mut effects = Vec::new();
        let places: Vec<String> = gone.iter().filter(|name| self.saved_places.remove(*name).is_some()).cloned().collect();
        if !places.is_empty() {
            effects.push(Fx::Ext(Outgoing::ForgetPlaces { names: places }));
        }
        let gone: Vec<String> = gone.into_iter().filter(|name| self.closed.contains(name)).collect();
        if gone.is_empty() {
            return effects;
        }
        for name in &gone {
            self.closed.remove(name);
        }
        self.touched = true;
        self.dirty = true;
        effects.push(Fx::Ext(Outgoing::ForgetFolds { names: gone }));
        effects
    }

    /// 保存済みの git の場所を読んだ（起動時と、走査のたび）。daemon が今のセッションの場所を配るまでは、その初期値にする。
    fn saved_places(&mut self, places: SavedRepos) -> Vec<Fx> {
        self.saved_places = places;
        self.seed_repos();
        Vec::new()
    }

    /// daemon が配るまでの、今のセッションの git の場所。セッションに入るたびに plugin が起動し直されるので、
    /// daemon が git に問い直すあいだも、前と同じリポジトリ → worktree → タブの形で描く。
    /// セッションの名前は `ModeUpdate` のものか、まだ届いていなければ走査の一覧にある今のセッションのもの。
    fn seed_repos(&mut self) {
        if self.repos_known {
            return;
        }
        let Some(session) = self.model.layout.session.as_ref().or(self.current_name.as_ref()) else { return };
        let seed = self.saved_places.get(session).cloned().unwrap_or_default();
        self.dirty |= self.model.repos != seed.places;
        self.model.repos = seed.places;
    }

    /// 木を描いてよいか。走査が届き、今のセッションのタブが届き、一覧に今のセッションがあるとき。
    /// どれかが欠けると、タブの行だけ・group だけの木が先に出て、形が変わる。
    fn ready(&self) -> bool {
        self.scanned && self.tabs_known && self.model.groups.iter().any(|g| g.current)
    }

    fn with_rows<R>(&self, f: impl FnOnce(&[Row<'_>]) -> R) -> R {
        let m = &self.model;
        // 他のセッションのタブも、そのセッションの daemon が保存した場所で、今のセッションと同じ形にまとめる
        let tab_lines = |tabs: &[TabRef], session: Option<&str>| {
            let places = match session {
                None => Some(&m.repos),
                Some(name) => m.other_places.get(name),
            };
            let mut lines: Vec<TabLine> = tabs
                .iter()
                .map(|t| TabLine {
                    position: t.position,
                    tab_id: t.tab_id,
                    name: t.name.clone(),
                    active: t.active,
                    session: session.map(str::to_string),
                    repo: places.and_then(|places| places.get(&t.tab_id)).map(|place| place.repo.clone()),
                    worktree: places.and_then(|places| places.get(&t.tab_id)).and_then(|place| place.worktree.clone()),
                    badge: if session.is_none() { m.badges.tab(t.tab_id) } else { String::new() },
                })
                .collect();
            lines.sort_by_key(|t| t.position);
            lines
        };
        let groups: Vec<GroupLine> = m
            .groups
            .iter()
            .map(|g| GroupLine {
                name: g.name.clone(),
                current: g.current,
                expanded: self.is_open(&g.name),
            })
            .collect();
        let current = tab_lines(&m.layout.tabs, None);
        let others: Vec<(String, Vec<TabLine>)> = groups
            .iter()
            .filter(|g| !g.current && g.expanded)
            .map(|g| (g.name.clone(), tab_lines(m.other_tabs.get(&g.name).map_or(&[][..], Vec::as_slice), Some(&g.name))))
            .collect();
        let rows = build(&groups, &current, &others);
        f(&rows)
    }

    /// 今の画面の中身。`Row` は一時の値を借りるので、使う側の関数に渡す。
    pub fn with_screen<R>(&self, f: impl FnOnce(Screen<'_>) -> R) -> R {
        if self.collapsed {
            return f(Screen::Collapsed);
        }
        if !self.ready() {
            return f(Screen::Pending);
        }
        self.with_rows(|rows| {
            let cursor = rows.iter().position(|row| row.selectable && row.key.is_some() && row.key == self.list.selected);
            // 選択の帯は、フォーカスを借りているあいだだけ。借りていないときは、どの view も同じ描き方（今のタブの帯と棒だけ）
            let selected = cursor.filter(|_| self.lease.is_some());
            f(Screen::Tree { hint: self.hint.as_deref(), rows, selected, anchor: cursor.or_else(|| current_row(rows)), footer: self.has_footer() })
        })
    }

    /// 木の領域の一番下に `+ New` を出すか。グループが分かっていて、畳んでいないとき。
    pub fn has_footer(&self) -> bool {
        !self.collapsed && !self.model.groups.is_empty()
    }

    /// ペインの行の割り当て。クリックの当たり判定と描画が、同じ並びを使う。畳んでいるときと、木がまだ描けないときは `None`（何も当たらない）。
    pub fn frame(&self) -> Option<Frame> {
        let (hint, len, anchor, footer) = self.with_screen(|screen| match screen {
            Screen::Collapsed | Screen::Pending => None,
            Screen::Tree { hint, rows, anchor, footer, .. } => Some((usize::from(hint.is_some()), rows.len().max(1), anchor, footer)),
        })?;
        let split = split_height(self.height);
        let tree_height = split.map_or(0, |split| split.tree);
        let (room, show) = body_height(tree_height, footer);
        let tree = if show { visible(hint, len, anchor, room) } else { Vec::new() };
        // `+ New` は領域の一番下に固定する。高さが分からないときだけ、本文の後ろに続ける
        let footer_at = footer.then(|| if tree_height == 0 { tree.len() } else { tree_height - 1 });
        let tree_rows = if tree_height == 0 { tree.len() + usize::from(footer) } else { tree_height };
        let agents = self.agent_screen();
        let list_len = agents.agents.len().max(1);
        let list = match split {
            None => visible(usize::from(agents.hint.is_some()), list_len, agents.anchor, 0),
            Some(split) if split.list == 0 => Vec::new(),
            Some(split) => visible(usize::from(agents.hint.is_some()), list_len, agents.anchor, split.list),
        };
        Some(Frame { tree, footer: footer_at, tree_rows, separator: split.is_none_or(|split| split.separator), list })
    }

    /// 押した行が、木の行か、一覧の行か。区切りの線、ヒント、空の行、`+ New` は `None`。
    fn target_at(&self, line: usize) -> Option<RowKey> {
        let frame = self.frame()?;
        if line < frame.tree_rows {
            return self.with_screen(|screen| {
                let Screen::Tree { rows, .. } = screen else { return None };
                match frame.tree.get(line)? {
                    Shown::Header(_) => None,
                    Shown::Body(at) => rows.get(*at).and_then(|row| row.key.clone()),
                }
            });
        }
        match frame.list.get(line.checked_sub(frame.list_top())?)? {
            Shown::Header(_) => None,
            Shown::Body(at) => self.model.agents.get(*at).map(RowKey::of_agent),
        }
    }

    /// その行を持つ領域（区切りの線は、どちらでもない）。
    fn area_at(&self, line: usize) -> Option<Area> {
        let frame = self.frame()?;
        if line < frame.tree_rows {
            Some(Area::Tree)
        } else {
            (line >= frame.list_top()).then_some(Area::List)
        }
    }

    /// 行がペインのどこにあるか（出ていなければ先頭）。メニューを開く高さに使う。
    fn line_of(&self, key: &RowKey) -> usize {
        let Some(frame) = self.frame() else { return 0 };
        (0..frame.list_top() + frame.list.len()).find(|line| self.target_at(*line).as_ref() == Some(key)).unwrap_or(0)
    }

    /// 選べる木の行。
    fn tree_keys(&self) -> Vec<RowKey> {
        if !self.ready() {
            return Vec::new();
        }
        self.with_rows(|rows| rows.iter().filter(|r| r.selectable).filter_map(|r| r.key.clone()).collect())
    }

    /// 選べる行。木の行のあとに、一覧の行が続く（選択は 1 本）。
    fn selectable_keys(&self) -> Vec<RowKey> {
        let mut keys = self.tree_keys();
        if self.ready() {
            keys.extend(self.agent_keys());
        }
        keys
    }

    fn set_hint(&mut self, hint: Option<String>) {
        if self.hint != hint {
            self.hint = hint;
            self.dirty = true;
        }
    }

    /// 木と一覧のヒントを両方消す（キーや押した操作が、答えになる）。
    fn clear_hints(&mut self) {
        self.set_hint(None);
        self.set_agent_hint(None);
    }

    fn is_current(&self, name: &str) -> bool {
        self.model.groups.iter().any(|g| g.name == name && g.current)
    }

    /// 畳んだグループの中の行が選ばれていたら、選択をそのグループの行へ移す。
    /// リポジトリと worktree の行は、今のセッションのタブにだけ出る。
    fn settle_selection(&mut self) {
        let hidden = match &self.list.selected {
            Some(RowKey::Tab { session: None, .. } | RowKey::Repo(_) | RowKey::Worktree(_)) => {
                self.model.groups.iter().find(|g| g.current && !self.is_open(&g.name))
            }
            Some(RowKey::Tab { session: Some(name), .. }) if !self.is_open(name) => self.model.groups.iter().find(|g| &g.name == name),
            _ => None,
        };
        if let Some(group) = hidden {
            self.dirty |= self.list.select(Some(RowKey::Group(group.name.clone())));
        }
    }

    /// 開き具合を `fold` にする（自分の操作）。
    fn set_fold(&mut self, name: &str, fold: Fold) {
        self.dirty = true;
        self.touched = true;
        match fold {
            Fold::Open => self.closed.remove(name),
            Fold::Closed => self.closed.insert(name.to_string()),
        };
        self.pending_folds.push((name.to_string(), fold));
        self.settle_selection();
    }

    /// 開いて見えるなら畳み、畳んで見えるなら開く。
    fn toggle_group(&mut self, name: &str) {
        let fold = if self.is_open(name) { Fold::Closed } else { Fold::Open };
        self.set_fold(name, fold);
    }

    /// グループの名前のクリック。そのグループに新しいタブを足す。
    fn add_tab(&mut self, name: &str) -> Vec<Fx> {
        let Some(group) = self.model.groups.iter().find(|g| g.name == name) else { return Vec::new() };
        if group.current {
            // 畳んだままでは足したタブが見えない
            if !self.is_open(name) {
                self.toggle_group(name);
            }
            self.touched = true;
            vec![Fx::NewTab { cwd: None }]
        } else {
            vec![Fx::Run(Cmd::NewTabIn { session: name.to_string() })]
        }
    }

    fn go_to_tab(&self, session: &str, id: u64) -> Vec<Fx> {
        self.model
            .other_tabs
            .get(session)
            .and_then(|tabs| tabs.iter().find(|t| t.tab_id == id))
            .map(|t| vec![Fx::SwitchSessionTab { name: session.to_string(), position: t.position }])
            .unwrap_or_default()
    }

    fn activate(&mut self, key: &RowKey) -> Vec<Fx> {
        match key {
            RowKey::Group(name) => {
                self.toggle_group(&name.clone());
                Vec::new()
            }
            RowKey::Tab { session: None, id } => {
                self.model.layout.tab(*id).map(|t| vec![Fx::FocusTab { position: t.position }]).unwrap_or_default()
            }
            RowKey::Tab { session: Some(session), id } => self.go_to_tab(session, *id),
            RowKey::Agent { session, pane_id } => self.go_to(session, *pane_id),
            // 見出し・リポジトリ・worktree の行は、メニューを開く
            RowKey::GroupsHeader | RowKey::Repo(_) | RowKey::Worktree(_) => {
                let line = self.line_of(key);
                self.open_menu(self.menu_spec(key), line)
            }
        }
    }

    fn new_group(&mut self, name: String) -> Vec<Fx> {
        if self.model.groups.iter().any(|group| group.name == name) {
            return vec![Fx::SwitchSession { name }];
        }
        match validate_group_name(&name) {
            Ok(()) => {
                let cwd = self.active_repo().cloned();
                let layout = self.group_layout.clone().unwrap_or_else(|| DEFAULT_GROUP_LAYOUT.to_string());
                vec![Fx::Ext(Outgoing::SwitchSessionWithLayout { name, cwd, layout })]
            }
            Err(hint) => {
                self.set_hint(Some(hint));
                Vec::new()
            }
        }
    }

    /// アクティブなタブを閉じるときは、先に直前に見ていたタブ（なければ左隣）へ移る。
    fn close_tab(&self, id: u64) -> Vec<Fx> {
        let layout = &self.model.layout;
        let mut effects = Vec::new();
        if layout.tab(id).is_some_and(|t| t.active) {
            let next = successor_id(id, &layout.mru, &layout.tabs, |other| other != id).and_then(|next| layout.tab(next));
            effects.extend(next.map(|tab| Fx::FocusTab { position: tab.position }));
        }
        effects.push(Fx::CloseTab { tab_id: id });
        effects
    }

    fn menu_spec(&self, key: &RowKey) -> Option<MenuSpec> {
        let m = &self.model;
        let spec = |title: String, actions: Vec<Action>| MenuSpec {
            target: serde_json::to_string(key).unwrap_or_default(),
            items: actions.iter().map(|a| a.item(&title)).collect(),
            title,
            notes: Vec::new(),
            dialog: false,
        };
        match key {
            RowKey::GroupsHeader => {
                let mut spec = spec("Groups".into(), vec![Action::NewGroup]);
                let prefill = self.active_repo().and_then(|repo| repo.file_name()).map(|n| n.to_string_lossy().into_owned());
                spec.items[0].kind = Kind::Input { prefill: prefill.unwrap_or_default() };
                Some(spec)
            }
            RowKey::Group(name) => {
                let group = m.groups.iter().find(|g| &g.name == name)?;
                Some(if group.current {
                    spec(name.clone(), vec![Action::RenameSession])
                } else {
                    spec(name.clone(), vec![Action::Switch, Action::KillSession])
                })
            }
            RowKey::Tab { session: None, id } => {
                let tab = m.layout.tab(*id)?;
                let mut actions = Vec::new();
                // アクティブなタブへの Switch は意味がない
                if !tab.active {
                    actions.push(Action::Switch);
                }
                actions.extend([Action::RenameTab, Action::CloseTab]);
                // worktree の中のタブだけ（メインのチェックアウトは消さない）
                if m.repos.get(id).is_some_and(|place| place.worktree.is_some()) {
                    actions.push(Action::DeleteWorktree);
                }
                if m.repos.contains_key(id) {
                    actions.push(Action::NewTab);
                }
                let mut spec = spec(tab.name.clone(), actions);
                // worktree の中のタブなら、新しいタブもその worktree に開く
                if m.repos.get(id).is_some_and(|place| place.worktree.is_some()) {
                    spec.items.iter_mut().filter(|item| item.id == Action::NewTab.id()).for_each(|item| item.label = "New tab here".into());
                }
                Some(spec)
            }
            RowKey::Tab { session: Some(session), id } => {
                let tab = m.other_tabs.get(session)?.iter().find(|t| t.tab_id == *id)?;
                Some(spec(tab.name.clone(), vec![Action::GoToTab, Action::RenameTab, Action::CloseTab]))
            }
            RowKey::Repo(root) => {
                let title = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                Some(spec(title, vec![Action::NewTab, Action::NewWorktree]))
            }
            RowKey::Worktree(root) => {
                let title = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let mut spec = spec(title, vec![Action::NewTab, Action::NewWorktree, Action::DeleteWorktree]);
                // 開くタブの cwd は worktree のルート（リポジトリのルートではない）
                spec.items[0].label = "New tab here".into();
                Some(spec)
            }
            RowKey::Agent { session, pane_id } => self.agent_menu(session, *pane_id),
        }
    }

    fn open_menu(&mut self, spec: Option<MenuSpec>, anchor_line: usize) -> Vec<Fx> {
        let Some(spec) = spec else { return Vec::new() };
        // 開けなかったことは、押した行のある領域のヒントに出す
        let in_list = self.area_at(anchor_line) == Some(Area::List);
        let layout = &self.model.layout;
        let (Some(origin), Some(pane), false) = (layout.own_id, layout.own_pane(), self.menu_unavailable) else {
            self.menu_hint(in_list);
            return Vec::new();
        };
        let Some(url) = pane.plugin_url.clone() else {
            self.menu_hint(in_list);
            return Vec::new();
        };
        self.menu_in_list = in_list;
        let (width, height) = spec.popup_size();
        let mut line = pane.y + anchor_line;
        if self.height > 0 && line + height > pane.y + self.height {
            line = (pane.y + self.height).saturating_sub(height);
        }
        vec![Fx::OpenPopup { spec, origin, url, line, column: pane.x + self.width, width, height }]
    }

    fn perform(&mut self, result: MenuResult) -> Vec<Fx> {
        if let Some(next) = result.next {
            let target = serde_json::from_str::<RowKey>(&result.target).ok();
            let line = target.as_ref().map_or(0, |key| self.line_of(key));
            // worktree を消す確認は、どの行から選んでも同じもの（worktree の名前と注記）にする
            if next.items.iter().any(|item| item.id == Action::DeleteWorktree.id()) {
                let Some(root) = target.and_then(|key| self.worktree_of(&key)) else {
                    self.set_hint(Some("the worktree is no longer open".into()));
                    return Vec::new();
                };
                return self.open_menu(Some(delete_confirmation(&root)), line);
            }
            return self.open_menu(Some(next), line);
        }
        let (Ok(target), Some(action)) = (serde_json::from_str::<RowKey>(&result.target), Action::from_id(&result.item)) else {
            return Vec::new();
        };
        if let RowKey::Agent { session, pane_id } = target {
            return self.agent_action(action, session, pane_id);
        }
        if let (Action::NewGroup, RowKey::GroupsHeader, Some(name)) = (action, &target, &result.text) {
            return self.new_group(name.clone());
        }
        if let (Action::NewWorktree, Some(branch)) = (action, &result.text) {
            return self.new_worktree(&target, branch.clone());
        }
        if let Action::DeleteWorktree | Action::ForceDeleteWorktree = action {
            let force = action == Action::ForceDeleteWorktree;
            return self.delete_worktree(&target, force);
        }
        let m = &self.model;
        match (action, target, result.text) {
            (Action::Switch, RowKey::Group(name), _) => vec![Fx::SwitchSession { name }],
            (Action::Switch, RowKey::Tab { session: None, id }, _) => {
                m.layout.tab(id).map(|t| vec![Fx::FocusTab { position: t.position }]).unwrap_or_default()
            }
            (Action::GoToTab, RowKey::Tab { session: Some(session), id }, _) => self.go_to_tab(&session, id),
            (Action::RenameTab, RowKey::Tab { session: None, id }, Some(name)) => vec![Fx::RenameTab { tab_id: id, name }],
            (Action::RenameTab, RowKey::Tab { session: Some(session), id }, Some(name)) => {
                vec![Fx::Run(Cmd::RenameTabIn { session, tab_id: id, name })]
            }
            (Action::RenameSession, RowKey::Group(_), Some(name)) => vec![Fx::RenameSession { name }],
            (Action::CloseTab, RowKey::Tab { session: None, id }, _) => self.close_tab(id),
            (Action::CloseTab, RowKey::Tab { session: Some(session), id }, _) => {
                vec![Fx::Run(Cmd::CloseTabIn { session, tab_id: id })]
            }
            (Action::KillSession, RowKey::Group(name), _) => vec![Fx::Run(Cmd::KillSession { name })],
            (Action::NewTab, RowKey::Repo(root) | RowKey::Worktree(root), _) => vec![Fx::NewTab { cwd: Some(root) }],
            (Action::NewTab, RowKey::Tab { session: None, id }, _) => {
                vec![Fx::NewTab { cwd: m.repos.get(&id).map(|place| place.worktree.clone().unwrap_or_else(|| place.repo.clone())) }]
            }
            _ => Vec::new(),
        }
    }

    fn sidebar_cmd(&mut self, cmd: SidebarCmd) -> Vec<Fx> {
        if !self.model.layout.is_active_tab() {
            return Vec::new();
        }
        self.dirty = true;
        match cmd {
            // keybind はセッションの全 view に届くが、新しい値を決めるのはアクティブなタブの view だけ。
            // 他の view へは、反転ではなく決めた値を配る（反転だと、view によって結果がずれる）
            SidebarCmd::Collapse => {
                self.collapsed = !self.collapsed;
                let mut effects = vec![Fx::SetCollapsed(self.collapsed)];
                effects.extend(self.share_collapsed());
                effects
            }
            SidebarCmd::Focus => {
                let was_collapsed = self.collapsed;
                let (lease, mut effects) = FocusLease::acquire(&self.model.layout, &mut self.collapsed);
                // 畳んでいたサイドバーは、借りるときに開く。開いたことも、全 view に伝える
                if was_collapsed && !self.collapsed {
                    effects.extend(self.share_collapsed());
                }
                // サイドバーにフォーカスがあるまま（借りている最中に）もう一度借りたときは、戻り先の端末が求まらないので、前の戻り先を残す。
                // Esc を押さずに別の端末へ移ってから借りたときは、その端末を新しい戻り先にする
                if self.lease.is_none() || self.model.layout.focused_terminal().is_some() {
                    self.lease = Some(lease);
                }
                self.select_current_tab();
                effects
            }
            // グループが分からないうちは、同じ名前のセッションがあるかも分からない
            SidebarCmd::NewGroup if !self.ready() => Vec::new(),
            SidebarCmd::NewGroup => {
                let line = self.line_of(&RowKey::GroupsHeader);
                self.new_group_dialog(line)
            }
            SidebarCmd::NewWorktree => self.new_worktree_dialog(),
        }
    }

    /// 開閉を決めた view が、保存して（次に起動する view も同じになるように）、同じセッションの他の view に配る。
    fn share_collapsed(&self) -> Vec<Fx> {
        let mut effects = vec![Fx::Ext(Outgoing::SaveSidebar { collapsed: self.collapsed })];
        let to = self.model.layout.siblings(crate::core::WASM);
        if !to.is_empty() {
            let json = serde_json::to_string(&SavedSidebar { collapsed: self.collapsed }).unwrap_or_default();
            effects.push(Fx::Ext(Outgoing::Push { to, name: pipes::SIDEBAR, json }));
        }
        effects
    }

    /// 木の、今のタブの行を選ぶ（畳んだグループの中なら、そのグループの行）。フォーカスを借りたときの始まりの行。
    /// 前に選んでいた行は引き継がない（借りるたびに、どの view も同じ行から始める）。
    fn select_current_tab(&mut self) {
        let Some(tab) = self.model.layout.tabs.iter().find(|t| t.active) else {
            self.dirty |= self.list.select(None);
            return;
        };
        self.list.select(Some(RowKey::Tab { session: None, id: tab.tab_id }));
        self.settle_selection();
    }

    /// `ctrl+b G`。今のタブの場所（worktree の中ならその worktree、でなければリポジトリ）を元に、ブランチ名の入力から始める。
    fn new_worktree_dialog(&mut self) -> Vec<Fx> {
        let place = self.model.layout.tabs.iter().find(|t| t.active).and_then(|t| self.model.repos.get(&t.tab_id));
        let Some(place) = place else {
            self.set_hint(Some("no repository known for this tab yet".into()));
            return Vec::new();
        };
        let key = match &place.worktree {
            Some(worktree) => RowKey::Worktree(worktree.clone()),
            None => RowKey::Repo(place.repo.clone()),
        };
        let dialog = self.menu_spec(&key).map(|spec| MenuSpec {
            dialog: true,
            items: spec.items.into_iter().filter(|item| item.id == Action::NewWorktree.id()).collect(),
            ..spec
        });
        let line = self.line_of(&key);
        self.open_menu(dialog, line)
    }

    /// メニューで入力したブランチの worktree を、行の場所から作り始める。元はリポジトリの行ならメインのルート、worktree の行ならその worktree。
    /// 手順は `Cmd` が持ち回り、ホームが分かっていれば、それを尋ねる手順を飛ばす。置き場所は固定（`worktree::DEFAULT_PATH`）。
    fn new_worktree(&mut self, target: &RowKey, branch: String) -> Vec<Fx> {
        let (src, repo) = match target {
            RowKey::Repo(root) => (root.clone(), root.clone()),
            RowKey::Worktree(root) => {
                let repo = self.model.repos.values().find(|place| place.worktree.as_ref() == Some(root)).map(|place| place.repo.clone());
                // 置き場所の `{repo}` に要るメインのルートが分からない（タブが閉じられた）ときは、推し量らない
                let Some(repo) = repo else {
                    self.set_hint(Some("the worktree is no longer open".into()));
                    return Vec::new();
                };
                (root.clone(), repo)
            }
            _ => return Vec::new(),
        };
        if let Err(hint) = worktree::validate_branch(&branch) {
            self.set_hint(Some(hint));
            return Vec::new();
        }
        let job = Job { src, repo, branch };
        match self.home.clone() {
            Some(home) => vec![self.list_worktrees(job, &home)],
            None => vec![Fx::Run(Cmd::Home { job })],
        }
    }

    /// 置き場所を決めて、ブランチがもうどこかの worktree にあるかを問う手順へ進む。
    fn list_worktrees(&self, job: Job, home: &std::path::Path) -> Fx {
        let path = worktree::place(worktree::DEFAULT_PATH, &job.repo, &job.branch, home);
        Fx::Run(Cmd::WorktreeList { job, path })
    }

    /// worktree を作る手順の 1 つが終わった。結果で次の手順に進む。git が断ったら、その理由をヒントにして止まる（何も消さない）。
    fn worktree_step(&mut self, cmd: Cmd, result: Result<String, String>) -> Vec<Fx> {
        match (cmd, result) {
            (Cmd::Home { job }, Ok(out)) => {
                let home = PathBuf::from(out.trim());
                // 相対のホームで `~` を展開すると、リポジトリの下に `~` を作ってしまう
                if !home.is_absolute() {
                    self.hint = Some("cannot tell the home directory".into());
                    return Vec::new();
                }
                let step = self.list_worktrees(job, &home);
                self.home = Some(home);
                vec![step]
            }
            // もうどこかの worktree にあるブランチは、そこにタブを開くだけ
            (Cmd::WorktreeList { job, path }, Ok(out)) => match worktree::checked_out_at(&out, &job.branch) {
                Some(at) => vec![Fx::NewTab { cwd: Some(at) }],
                None => vec![Fx::Run(Cmd::BranchKnown { job, path })],
            },
            (Cmd::BranchKnown { job, path }, Ok(out)) => {
                let existing = worktree::known_branch(&out, &job.branch);
                vec![Fx::Run(Cmd::WorktreeAdd { job, path, existing })]
            }
            (Cmd::WorktreeAdd { path, .. }, Ok(_)) => vec![Fx::NewTab { cwd: Some(path) }],
            (_, Err(error)) => {
                self.hint = Some(worktree::refusal(&error));
                Vec::new()
            }
            (_, Ok(_)) => Vec::new(),
        }
    }

    /// 行が指す linked worktree のルート。worktree の行か、worktree の中にある今のセッションのタブ。メインのチェックアウトは `None`。
    fn worktree_of(&self, key: &RowKey) -> Option<PathBuf> {
        match key {
            RowKey::Worktree(root) => Some(root.clone()),
            RowKey::Tab { session: None, id } => self.model.repos.get(id).and_then(|place| place.worktree.clone()),
            _ => None,
        }
    }

    /// 行が指す worktree のメインのリポジトリ。分からない（その worktree のタブがもうない）ときは、推し量らずにヒントを出して `None`。
    fn main_repo_of(&mut self, root: &std::path::Path) -> Option<PathBuf> {
        let repo = self.model.repos.values().find(|place| place.worktree.as_deref() == Some(root)).map(|place| place.repo.clone());
        let repo = repo.filter(|repo| repo != root);
        if repo.is_none() {
            self.set_hint(Some("the worktree is no longer open".into()));
        }
        repo
    }

    /// 確認を経て、行が指す worktree を消し始める。消すと cwd を答えられなくなるペインがあるので、先に今のセッションのペインの cwd を問う。
    /// `--force` のときも問い直す（確かめているあいだに、ペインが worktree に出入りしているかもしれない）。
    fn delete_worktree(&mut self, target: &RowKey, force: bool) -> Vec<Fx> {
        let Some(root) = self.worktree_of(target) else { return Vec::new() };
        if self.main_repo_of(&root).is_none() {
            return Vec::new();
        }
        vec![Fx::Ext(Outgoing::QueryPaneCwds { root, pane_ids: self.terminal_panes(), force })]
    }

    /// 消す前に問うたペインの cwd が届いた。中にいるペイン（プロセスの cwd で見る）を持って消す。
    fn pane_cwds(&mut self, root: PathBuf, cwds: &BTreeMap<u32, PathBuf>, force: bool) -> Vec<Fx> {
        let Some(repo) = self.main_repo_of(&root) else { return Vec::new() };
        let close = self.inside(&root, cwds);
        vec![Fx::Run(Cmd::WorktreeRemove { repo, path: root, force, close })]
    }

    /// worktree を消し終えた、または git が断った。消せたら、消す前に求めた中にいるペインを閉じる。断られたら何も閉じない。
    /// 変更・untracked のファイルで断られたら（`--force` なしのときだけ）、変更を捨てて消すかをもう一度確かめる。他の理由はヒントにする。
    fn removed(&mut self, path: PathBuf, force: bool, close: Vec<u32>, result: Result<String, String>) -> Vec<Fx> {
        match result {
            Ok(_) if close.is_empty() => Vec::new(),
            Ok(_) => vec![Fx::Ext(Outgoing::ClosePanes { pane_ids: close })],
            Err(error) if !force && worktree::refused_for_changes(&error) => {
                let line = self.line_of(&RowKey::Worktree(path.clone()));
                self.open_menu(Some(force_confirmation(&path)), line)
            }
            Err(error) => {
                self.hint = Some(worktree::refusal(&error));
                Vec::new()
            }
        }
    }

    /// 今のセッションの、隠れていない端末ペイン（浮いているペインも入る）。
    fn terminal_panes(&self) -> Vec<u32> {
        let panes = self.model.layout.panes.values().flatten();
        let ids: BTreeSet<u32> = panes.filter(|p| !p.is_plugin && !p.is_suppressed).map(|p| p.id).collect();
        ids.into_iter().collect()
    }

    /// worktree の中にいるペイン。ペインの cwd は、プロセスの cwd（`cwds`）。答えられなかったペインは数えない。
    fn inside(&self, root: &std::path::Path, cwds: &BTreeMap<u32, PathBuf>) -> Vec<u32> {
        let panes: BTreeMap<u32, PathBuf> = self.terminal_panes().into_iter().filter_map(|id| Some((id, cwds.get(&id)?.clone()))).collect();
        worktree::panes_inside(root, &panes)
    }

    /// 一覧を挟まず、名前の入力から始める（キーの近道と `+ New` で同じ）。
    fn new_group_dialog(&mut self, line: usize) -> Vec<Fx> {
        let dialog = self.menu_spec(&RowKey::GroupsHeader).map(|spec| MenuSpec { dialog: true, ..spec });
        self.open_menu(dialog, line)
    }

    fn on_key(&mut self, key: Key) -> Vec<Fx> {
        self.clear_hints();
        self.last_click = None;
        match key {
            Key::Down | Key::Char('j') => self.dirty |= self.list.step(&self.selectable_keys(), true),
            Key::Up | Key::Char('k') => self.dirty |= self.list.step(&self.selectable_keys(), false),
            Key::Enter => {
                if let Some(selected) = self.list.selected.clone() {
                    return self.activate(&selected);
                }
            }
            Key::Char('m') => {
                if let Some(selected) = self.list.selected.clone() {
                    let line = self.line_of(&selected);
                    return self.open_menu(self.menu_spec(&selected), line);
                }
            }
            Key::Esc | Key::Backspace | Key::CtrlC | Key::Char(_) => {}
        }
        Vec::new()
    }

    /// スクロールで選択を動かす領域と行の範囲。スクロールの知らせには位置がないので、最後のポインタの行のある領域のもの。
    /// ポインタを見ていないとき（区切りの線の上も）は、今の選択のある領域、選択もなければ木。
    fn scroll_area(&self) -> (Area, Vec<RowKey>) {
        if !self.ready() {
            return (Area::Tree, Vec::new());
        }
        let selected = || matches!(self.list.selected, Some(RowKey::Agent { .. })).then_some(Area::List);
        match self.pointer.and_then(|line| self.area_at(line)).or_else(selected).unwrap_or(Area::Tree) {
            Area::Tree => (Area::Tree, self.tree_keys()),
            Area::List => (Area::List, self.agent_keys()),
        }
    }

    /// スクロールの 1 歩。
    /// 借りていないときは、見えない選択を動かすだけでは端の近くで表示が動かない（基準の行は真ん中に置かれる）ので、
    /// 表示が 1 行ずつ動くように選択を置く（端に着いたら止まる）。
    /// 借りているあいだは、選択を 1 行ずつ動かす。選択がなければ、今見えている位置（木なら今のタブの行、一覧なら見えている先頭の行）を起点にして
    /// そこから 1 つ動く（端の行へ飛ばない）。選択が別の領域にあるときは、起点を選ぶだけで動かさない。
    fn scroll(&mut self, down: bool) {
        let (area, keys) = self.scroll_area();
        if keys.is_empty() {
            return;
        }
        if self.lease.is_none() {
            if let Some(target) = self.edge_target(area, down) {
                self.dirty |= self.list.select(Some(target));
            }
            return;
        }
        let selected = self.list.selected.clone();
        if selected.as_ref().is_some_and(|selected| keys.contains(selected)) {
            self.dirty |= self.list.step(&keys, down);
            return;
        }
        let start = match area {
            Area::Tree => self.with_rows(|rows| current_row(rows).and_then(|at| rows[at].key.clone())),
            Area::List => self.frame().and_then(|frame| {
                frame.list.iter().find_map(|shown| match shown {
                    Shown::Body(at) => self.model.agents.get(*at).map(RowKey::of_agent),
                    Shown::Header(_) => None,
                })
            }),
        };
        if let Some(start) = start.filter(|start| keys.contains(start)) {
            self.dirty |= self.list.select(Some(start));
            // 選択が別の領域にあったときは、起点を選ぶだけ。選択がなかったときは、そこから 1 つ動かす
            if selected.is_none() {
                self.dirty |= self.list.step(&keys, down);
            }
        }
    }

    /// 借りていないときのスクロールで、表示を 1 行動かすために選ぶ行。見えている範囲（先頭 `s`、`room` 行、全部で `n` 行）の先頭を 1 つ動かした位置が
    /// 基準の行を真ん中に置く位置になるよう、行を選ぶ（空行などで選べなければ、進む向きの次の選べる行）。全部見えている、端に着いている、のときは `None`。
    fn edge_target(&self, area: Area, down: bool) -> Option<RowKey> {
        let frame = self.frame()?;
        let (shown, n, items): (&[Shown], usize, Vec<(usize, RowKey)>) = match area {
            Area::Tree => {
                let (n, items) = self.with_rows(|rows| {
                    let items = rows.iter().enumerate().filter(|(_, row)| row.selectable).filter_map(|(at, row)| Some((at, row.key.clone()?))).collect();
                    (rows.len(), items)
                });
                (&frame.tree, n, items)
            }
            Area::List => (&frame.list, self.model.agents.len(), self.model.agents.iter().enumerate().map(|(at, agent)| (at, RowKey::of_agent(agent))).collect()),
        };
        let bodies: Vec<usize> = shown
            .iter()
            .filter_map(|line| match line {
                Shown::Body(at) => Some(*at),
                Shown::Header(_) => None,
            })
            .collect();
        let (start, room) = (*bodies.first()?, bodies.len());
        if room >= n {
            return None;
        }
        let moved = if down { (start + 1).min(n - room) } else { start.saturating_sub(1) };
        if moved == start {
            return None;
        }
        let at = moved + room / 2;
        let picked = if down { items.iter().find(|(i, _)| *i >= at).or(items.last()) } else { items.iter().rev().find(|(i, _)| *i <= at).or(items.first()) };
        picked.map(|(_, key)| key.clone())
    }

    fn on_mouse(&mut self, mouse: Mouse) -> Vec<Fx> {
        // ポインタが動いただけでは、ヒントも選択も変えない
        if let Mouse::Hover { line } = mouse {
            self.pointer = Some(line);
            return Vec::new();
        }
        // 押した行は、ヒントを消す前の画面の行
        let clicked = match mouse {
            Mouse::RightClick { line } | Mouse::LeftClick { line, .. } => {
                self.pointer = Some(line);
                self.target_at(line)
            }
            Mouse::ScrollUp | Mouse::ScrollDown | Mouse::Hover { .. } => None,
        };
        let footer = self.frame().and_then(|frame| frame.footer);
        self.clear_hints();
        match mouse {
            Mouse::ScrollUp => self.scroll(false),
            Mouse::ScrollDown => self.scroll(true),
            Mouse::Hover { .. } => {}
            Mouse::RightClick { line } => {
                self.last_click = None;
                if let Some(key) = clicked {
                    let selectable = self.selectable_keys();
                    self.dirty |= self.list.select(Some(key.clone()).filter(|k| selectable.contains(k)));
                    return self.open_menu(self.menu_spec(&key), line);
                }
            }
            Mouse::LeftClick { line, col, at_ms } => {
                self.dirty = true;
                if footer == Some(line) {
                    self.last_click = None;
                    return self.new_group_dialog(line);
                }
                return self.click_row(clicked, col, at_ms);
            }
        }
        Vec::new()
    }

    /// 行の左クリック。グループの行は、矢印（と名前より右の空白）なら開閉、名前ならそのグループへのタブの追加。
    fn click_row(&mut self, clicked: Option<RowKey>, col: usize, at_ms: u64) -> Vec<Fx> {
        let first = self.last_click.take();
        let region = match &clicked {
            Some(RowKey::Group(name)) if (ARROW_COLS..group_label_width(name)).contains(&col.saturating_sub(PAD_COLS)) => Region::Name,
            _ => Region::Arrow,
        };
        match self.list.click(clicked, at_ms, &self.selectable_keys()) {
            // グループ行のダブルクリックは、同じグループの同じ領域が続けて押されたときだけ（領域が違えば、これは最初のクリック）
            Some(Click::Single(RowKey::Group(name)) | Click::Double(RowKey::Group(name))) => {
                let before = first.as_ref().filter(|(g, r, at, _)| *g == name && *r == region && at_ms.saturating_sub(*at) <= DOUBLE_CLICK_MS).map(|(_, _, _, before)| *before);
                let double = before.is_some();
                match (double, region) {
                    // 矢印のダブルクリックは 1 回目の開閉を、押す前の開き具合に戻し、
                    // そのセッションへ切り替える（今のセッションなら戻すだけ）
                    (true, Region::Arrow) => {
                        self.set_fold(&name, before.unwrap_or(Fold::Open));
                        if self.is_current(&name) {
                            Vec::new()
                        } else {
                            vec![Fx::SwitchSession { name }]
                        }
                    }
                    // 名前の 2 回目の素早いクリックは何もしない（タブを 2 つ作らない）
                    (true, Region::Name) => Vec::new(),
                    (false, _) => self.group_click(name, region, at_ms),
                }
            }
            Some(Click::Double(key)) => self.activate(&key),
            _ => Vec::new(),
        }
    }

    fn group_click(&mut self, name: String, region: Region, at_ms: u64) -> Vec<Fx> {
        let before = self.fold_of(&name);
        let effects = match region {
            Region::Arrow => {
                self.toggle_group(&name);
                Vec::new()
            }
            Region::Name => self.add_tab(&name),
        };
        self.last_click = Some((name, region, at_ms, before));
        effects
    }

    /// 配る内容。
    fn folds(&self) -> Folds {
        Folds {
            seq: self.seq,
            from: self.from,
            sender: self.model.layout.own_id.unwrap_or(0),
            closed: self.closed.clone(),
        }
    }

    /// 自分の操作で開き具合が変わったら、他の view に配り、変えた分だけを保存する（`SetFold`）（新しく現れた view には今の内容を送る）。
    /// 開き具合が変わったときだけ番号を進める。
    /// 自分の plugin id が分かるまでは配らない。触られていない view（`seq` が 0）の内容も、
    /// 新しく現れた相手に 1 回送る。受け取った側が自分のほうが新しければ返すので、実質「内容をください」になる。
    fn share(&mut self) -> Vec<Fx> {
        let Some(own) = self.model.layout.own_id else { return Vec::new() };
        if !std::mem::take(&mut self.touched) {
            return Vec::new();
        }
        let mut effects = Vec::new();
        if self.closed != self.shared_fold {
            self.seq += 1;
            self.from = own;
            self.shared_fold = self.closed.clone();
            effects.extend(self.pending_folds.drain(..).map(|(name, fold)| Fx::Ext(Outgoing::SetFold { name, fold })));
        }
        self.pending_folds.clear();
        let json = serde_json::to_string(&self.folds()).unwrap_or_default();
        let to = self.pushed.plan(&json, self.model.layout.siblings(crate::core::WASM));
        if !to.is_empty() {
            effects.push(Fx::Ext(Outgoing::Push { to, name: pipes::FOLDS, json }));
        }
        effects
    }

    /// 他の view から届いた内容。`(seq, from)` が自分より小さければ、古い内容として採用しない。
    /// 大きいときだけ採用し、小さいときは、送ってきた view（`sender`）にだけ自分の内容を 1 回返す。
    /// 採用したときも、受け手が配り直す嵐にならないよう、配る先を記録するだけで送らない（保存もしない）。
    fn receive(&mut self, folds: Folds) -> Vec<Fx> {
        let (theirs, mine) = ((folds.seq, folds.from), (self.seq, self.from));
        let mut effects = Vec::new();
        if folds.seq > 0 && theirs > mine {
            (self.seq, self.from) = theirs;
            self.shared_fold = folds.closed.clone();
            self.closed = folds.closed;
            self.settle_selection();
            self.dirty = true;
            let json = serde_json::to_string(&self.folds()).unwrap_or_default();
            let _ = self.pushed.plan(&json, self.model.layout.siblings(crate::core::WASM));
        } else if theirs < mine && self.seq > 0 && self.model.layout.own_id.is_some_and(|own| own != folds.sender) {
            let json = serde_json::to_string(&self.folds()).unwrap_or_default();
            effects.push(Fx::Ext(Outgoing::Push { to: vec![folds.sender], name: pipes::FOLDS, json }));
        }
        effects
    }

    /// 起動時に読んだ保存済みの開き具合。番号は 0 のままなので、セッション内の新しい内容（番号が 1 以上）が届けば負ける。
    /// 自分で操作した後や、すでに他の view の内容を採用した後は使わない。
    fn adopt_saved(&mut self, saved: SavedFolds) -> Vec<Fx> {
        if self.seq != 0 || saved.closed == self.closed {
            return Vec::new();
        }
        self.shared_fold = saved.closed.clone();
        self.closed = saved.closed;
        self.settle_selection();
        self.dirty = true;
        Vec::new()
    }

    /// 起動時に読んだ保存済みのサイドバーの開閉。畳んでいたら、権限が降りたとき（`Granted`）に畳む。
    /// 同じセッションの他の view が決めた値（`workspaces-sidebar`）が先に届いていれば、そちらが新しいので使わない。
    fn adopt_saved_sidebar(&mut self, saved: SavedSidebar) -> Vec<Fx> {
        if self.sidebar_told {
            return Vec::new();
        }
        self.dirty |= self.collapsed != saved.collapsed;
        self.collapsed = saved.collapsed;
        Vec::new()
    }

    /// 同じセッションの別のタブの view が決めた、サイドバーの開閉。保存は決めた view がしたので、ここでは畳むだけ（反転ではなく、値そのもの）。
    fn told_sidebar(&mut self, told: SavedSidebar) -> Vec<Fx> {
        self.sidebar_told = true;
        if self.collapsed == told.collapsed {
            return Vec::new();
        }
        self.collapsed = told.collapsed;
        self.dirty = true;
        vec![Fx::SetCollapsed(told.collapsed)]
    }

    /// 名前を変えた直後は、メタデータがしばらく古い名前を持っていて、走査が古い名前を今のでないセッションとして載せる。
    /// 新しい名前を今のセッションとして報告する一覧が届くまで、古い名前を（タブも）一覧から外す。報告されたら、外すのをやめる。
    fn drop_renamed(&mut self, listing: &mut Listing) {
        let Some(old) = self.renamed_from.clone() else { return };
        let reported = self.model.layout.session.as_ref().is_some_and(|new| listing.0.iter().any(|g| g.current && &g.name == new));
        if reported {
            self.renamed_from = None;
            return;
        }
        listing.0.retain(|g| g.name != old);
        listing.1.remove(&old);
    }

    /// `SessionUpdate`（サーバーが持つ一覧）。最初の走査より前のものだけ、走査が失敗したときの代わりに取っておく。
    /// 最初の走査のあとは使わない（書き込み中のメタデータを読んだ古い一覧のことがあり、自分の走査と他の view が配る一覧のほうが新しい）。
    fn session_update(&mut self, listing: Listing) -> Vec<Fx> {
        if !self.scanned {
            self.last_update = Some(listing);
        }
        Vec::new()
    }

    /// 他の view が配った一覧。送り手が確かめた一覧なので、group の消失も受け入れる。
    fn session_push(&mut self, mut listing: Listing) -> Vec<Fx> {
        self.drop_renamed(&mut listing);
        // 確かめ済みの一覧に取って代わられたので、前の走査で残した名前の疑いは持ち越さない
        self.suspect.clear();
        self.apply_listing(listing, false)
    }

    /// 自分の走査の結果。
    /// 前に生きていた group がないと報告されたら、残して、少し遅れてもう 1 回走査する。続けて同じなら、消えたと認める。
    /// 取り込んだ一覧が変わったときは、その一覧（確かめたもの）を他の view にも配る。サーバーは走査した view にしか結果を返さず、
    /// 他の view は次の報告まで古い一覧のままなので、タブが前に出てきたときに古い木を見せないようにする。
    fn session_scan(&mut self, incoming: Listing) -> Vec<Fx> {
        let mut scan = incoming;
        let was_scanned = self.scanned;
        self.drop_renamed(&mut scan);
        let mut effects = Vec::new();
        let applied = if self.scanned {
            let mut confirmed = self.suspect.clone();
            confirmed.extend(self.renamed_from.clone());
            let (applied, kept) = keep_live(&self.raw, scan.clone(), &confirmed);
            // 確かめの走査は、予約済みの一番遅い予定が `RESCAN_DELAY_SECS` 後より前なら予約する（kill などの予約が間近でも、
            // 確かめの走査は今から `RESCAN_DELAY_SECS` あけて 1 回。予定と `SetTimeout` は必ず対）
            if !kept.is_empty() && self.extra_due.iter().max().is_none_or(|latest| *latest < self.rescan_at()) {
                self.schedule_extra();
                effects.push(Fx::SetTimeout(RESCAN_DELAY_SECS));
            }
            self.suspect = kept;
            applied
        } else {
            scan.clone()
        };
        // 最初の走査は、まだ確かめていないので配らない（配られた側は、送り手が確かめたものとして、消失も受け入れる）
        let json = (was_scanned && applied != self.raw).then(|| serde_json::to_string(&applied).unwrap_or_default());
        effects.extend(self.apply_listing(applied, true));
        effects.extend(self.forget_deleted(&scan));
        if let Some(json) = json {
            let to = self.model.layout.siblings(crate::core::WASM);
            if !to.is_empty() {
                effects.push(Fx::Ext(Outgoing::Push { to, name: pipes::SESSIONS, json }));
            }
        }
        effects
    }

    /// 走査が失敗した。最初の走査の代わりに、それまでに届いた最後の `SessionUpdate` で描き始める（なければ、次を待つ）。
    fn scan_failed(&mut self) -> Vec<Fx> {
        match (self.scanned, self.last_update.clone()) {
            (false, Some(mut listing)) => {
                self.drop_renamed(&mut listing);
                self.apply_listing(listing, true)
            }
            _ => Vec::new(),
        }
    }

    /// 届いた一覧を取り込む。一覧が変わらなければ何もしない。描いてよくなるのは、最初の走査（か、その代わり）が届いてから。
    fn apply_listing(&mut self, listing: Listing, scanned: bool) -> Vec<Fx> {
        let first_scan = scanned && !self.scanned;
        if listing == self.raw && !first_scan {
            return Vec::new();
        }
        self.raw = listing;
        self.scanned |= scanned;
        self.dirty |= first_scan;
        self.rebuild_listing();
        self.seed_repos();
        self.settle_selection();
        Vec::new()
    }

    /// 届いた一覧から、描く一覧を作る。一覧に今のセッションがなければ、分かっている名前で補う。
    fn rebuild_listing(&mut self) {
        let (mut groups, mut tabs) = self.raw.clone();
        match groups.iter().find(|g| g.current) {
            Some(current) => self.current_name = Some(current.name.clone()),
            None => {
                let name = self.model.layout.session.clone().or_else(|| self.current_name.clone());
                ensure_current(&mut groups, &mut tabs, name.as_deref());
            }
        }
        let places: Places = tabs
            .iter()
            .map(|(session, tabs)| (session.clone(), tabs.iter().filter_map(|t| Some((t.tab_id, t.place.clone()?))).collect()))
            .collect();
        let tabs: BTreeMap<String, Vec<TabRef>> =
            tabs.into_iter().map(|(session, tabs)| (session, tabs.into_iter().map(TabRef::from).collect())).collect();
        self.dirty |= self.model.groups != groups || self.model.other_tabs != tabs || self.model.other_places != places;
        self.model.groups = groups;
        self.model.other_tabs = tabs;
        self.model.other_places = places;
    }

    fn cmd_done(&mut self, cmd: Cmd, result: Result<String, String>) -> Vec<Fx> {
        // 2 秒ごとの一覧は、答えがそろって、一覧かヒントが変わったときだけ描き直す（`listed` が決める）
        if matches!(cmd, Cmd::ListPanes { .. } | Cmd::DumpScreen { .. }) {
            return self.survey_answer(&cmd, result);
        }
        self.dirty = true;
        match (cmd, result) {
            // ペインが変わったので、次の定期を待たずに一覧を取り直す
            (Cmd::ClosePane { .. }, result) => {
                self.agent_hint = result.err();
                self.refresh_agents()
            }
            (
                cmd @ (Cmd::Home { .. }
                | Cmd::WorktreeList { .. }
                | Cmd::BranchKnown { .. }
                | Cmd::WorktreeAdd { .. }),
                result,
            ) => self.worktree_step(cmd, result),
            (Cmd::WorktreeRemove { path, force, close, .. }, result) => self.removed(path, force, close, result),
            // 足したタブが木に出るよう、そのグループを開いて、走査し直す
            // 他のセッションのメタデータは 1 秒ほどに 1 回しか書かれないので、少し遅れてもう 1 回走査する
            (Cmd::NewTabIn { session }, Ok(_)) => {
                self.closed.remove(&session);
                self.pending_folds.push((session, Fold::Open));
                self.touched = true;
                self.schedule_extra();
                vec![self.scan(), Fx::SetTimeout(RESCAN_DELAY_SECS)]
            }
            // 消えたセッションが木から消えるよう、走査し直す。ソケットが少しのあいだ残ることがあるので、こちらも少し遅れてもう 1 回走査する。
            // 他のセッションのタブの名前変更・閉じる操作も、メタデータが 1 秒ほどに 1 回しか書かれないので、同じにする
            (Cmd::KillSession { .. } | Cmd::RenameTabIn { .. } | Cmd::CloseTabIn { .. }, Ok(_)) => {
                self.schedule_extra();
                vec![self.scan(), Fx::SetTimeout(RESCAN_DELAY_SECS)]
            }
            (_, Err(error)) => {
                self.hint = Some(error);
                Vec::new()
            }
            (_, Ok(_)) => Vec::new(),
        }
    }
}

impl Role<Cmd, Incoming, Outgoing> for View {
    fn handle(&mut self, event: Ev) -> Vec<Fx> {
        let was_active = self.model.layout.is_active_tab();
        let mut key = None;
        let replan = matches!(event, Event::Tabs(_) | Event::Panes(_));
        let mut effects = match event {
            Event::Granted => {
                let mut effects = vec![Fx::SetSelectable(false), self.scan(), Fx::SetTimeout(TICK_SECS)];
                // 起動時に読んだ開閉を、権限が降りてから反映する（ペインは開いた状態で作られる）
                if self.collapsed {
                    effects.push(Fx::SetCollapsed(true));
                }
                effects.extend(self.refresh_agents());
                effects
            }
            // 追加の走査の予定時刻を過ぎて鳴ったタイマーは、追加の分（走査だけして、鳴らし直さない）。周期のタイマーの鎖は 1 本のまま
            Event::Timer if self.extra_due.first().is_some_and(|due| self.model.layout.now_ms >= *due) => {
                self.extra_due.remove(0);
                vec![self.scan()]
            }
            // 周期のタイマーは 2 秒ごと。アクティブなタブの view だけが、一覧を問い、前の走査から `SCAN_SECS` 以上たっていれば走査する
            Event::Timer => {
                let mut effects = Vec::new();
                if self.model.layout.is_active_tab() {
                    if self.scan_due() {
                        effects.push(self.scan());
                    }
                    effects.extend(self.refresh_agents());
                }
                effects.push(Fx::SetTimeout(TICK_SECS));
                effects
            }
            Event::Resize { rows, cols } => {
                self.dirty |= (self.height, self.width) != (rows, cols);
                (self.height, self.width) = (rows, cols);
                Vec::new()
            }
            Event::Tabs(tabs) => {
                self.dirty |= self.model.layout.set_tabs(tabs).changed || !self.tabs_known;
                self.tabs_known = true;
                Vec::new()
            }
            Event::Panes(panes) => {
                self.dirty |= self.model.layout.set_panes(panes);
                let siblings = self.model.layout.siblings(crate::core::WASM);
                if siblings != self.siblings {
                    self.siblings = siblings;
                    self.touched = true;
                }
                // Esc 以外（`ctrl+b h` / `l`、別のペインのクリック）でフォーカスが端末へ移ったら、借りを終えて選択を消す
                let mut effects = Vec::new();
                if let Some(lease) = self.lease.as_mut() {
                    if lease.on_panes(&self.model.layout, &mut effects) {
                        self.lease = None;
                        self.dirty |= self.list.select(None);
                    }
                }
                effects
            }
            // 名前が分かったら、一覧に抜けている今のセッションを補い直す
            Event::Mode { session, .. } => {
                let previous = self.model.layout.session.clone();
                let changed = previous != session;
                self.model.layout.session = session.clone();
                if let (Some(old), Some(new)) = (previous, session) {
                    if changed {
                        // 名前を変えた。取り込んだ一覧の今の group の名前を、新しい名前にして、古い名前は報告されるまで外す
                        for group in self.raw.0.iter_mut().filter(|g| g.current && g.name == old) {
                            group.name = new.clone();
                        }
                        self.current_name = Some(new);
                        self.renamed_from = Some(old);
                    }
                }
                if changed {
                    self.dirty = true;
                    self.seed_repos();
                    self.rebuild_listing();
                    self.settle_selection();
                    Vec::new()
                } else {
                    Vec::new()
                }
            }
            Event::Ext(Incoming::Badges(badges)) => {
                self.dirty |= self.model.badges.apply(badges);
                Vec::new()
            }
            Event::Ext(Incoming::Repos(repos)) => {
                self.repos_known = true;
                self.dirty |= self.model.repos != repos.places;
                self.model.repos = repos.places;
                Vec::new()
            }
            Event::Ext(Incoming::PaneCwds { root, cwds, force }) => self.pane_cwds(root, &cwds, force),
            Event::Ext(Incoming::Folds(folds)) => self.receive(folds),
            Event::Ext(Incoming::SavedFolds(saved)) => self.adopt_saved(saved),
            Event::Ext(Incoming::SavedSidebar(saved)) => self.adopt_saved_sidebar(saved),
            Event::Ext(Incoming::Sidebar(told)) => self.told_sidebar(told),
            Event::Ext(Incoming::SavedPlaces(places)) => self.saved_places(places),
            Event::Ext(Incoming::Sessions { groups, tabs, clients }) => {
                self.unwatched = clients.map_or(self.unwatched, |clients| clients == 0);
                self.session_update((groups, tabs))
            }
            Event::Ext(Incoming::SessionPush { groups, tabs }) => self.session_push((groups, tabs)),
            Event::Ext(Incoming::SessionScan { groups, tabs }) => self.session_scan((groups, tabs)),
            Event::Ext(Incoming::SessionScanFailed) => self.scan_failed(),
            Event::Sidebar(cmd) => self.sidebar_cmd(cmd),
            Event::MenuResult(result) => self.perform(result),
            Event::MenuFailed => {
                self.menu_unavailable = true;
                self.menu_hint(self.menu_in_list);
                Vec::new()
            }
            Event::CmdDone { cmd, result } => self.cmd_done(cmd, result),
            Event::Key(k) => {
                key = Some(k);
                self.on_key(k)
            }
            Event::Mouse(mouse) => self.on_mouse(mouse),
            _ => Vec::new(),
        };
        effects.extend(self.share());
        effects.extend(self.ask_if_waiting_for_sessions());
        let active = self.model.layout.is_active_tab();
        // タブが前に出てきたら、すぐ走査し直し、一覧も問い直す。
        // 印の送り先は全タブで共有していて、他のタブの view が書き換えたあとなので、前に送った内容は信じず、最初の一覧で必ず送り直す
        if !was_active && active {
            // マウスで動かした行は、前に出てきた view では引き継がない（どの view も、今のタブの行が見える位置から始める）
            if self.lease.is_none() {
                self.dirty |= self.list.select(None);
            }
            effects.push(self.scan());
            self.badges_pushed = Pushed::default();
            self.loaded = false;
            effects.extend(self.refresh_agents());
        }
        // バーなどの宛先が増えたら、そこにも印を送る
        if replan && active && self.loaded {
            effects.extend(self.push_badges(true));
        }
        if let Some(lease) = &self.lease {
            if lease.release(key, false, &mut effects) {
                // フォーカスを返したら、選択も消す（次に借りるときは、今のタブの行から始める）
                self.lease = None;
                self.dirty |= self.list.select(None);
            }
        }
        effects
    }

    fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    fn layout_mut(&mut self) -> &mut Layout {
        &mut self.model.layout
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_height_is_shared_about_60_40_and_both_areas_keep_a_row_as_long_as_there_is_room() {
        assert_eq!(split_height(0), None, "an unknown height is not shared");
        let shared = |height| split_height(height).expect("a known height");
        assert_eq!(shared(20), Split { tree: 11, separator: true, list: 8 });
        assert_eq!(shared(34), Split { tree: 20, separator: true, list: 13 });
        for height in 1..120 {
            let split = shared(height);
            assert_eq!(split.tree + usize::from(split.separator) + split.list, height, "{height}: every row is somebody's");
            assert!(split.tree >= 1, "{height}: the tree keeps a row");
            assert_eq!(split.list >= 1, height >= 2, "{height}: and the list, once there are two rows");
            assert_eq!(split.separator, height >= 3, "{height}: the line only when both areas have a row");
            if height >= 10 {
                let tree = split.tree as f64 / (height - 1) as f64;
                assert!((0.55..=0.65).contains(&tree), "{height}: the tree has {tree:.2} of the rows");
            }
        }
    }
}
