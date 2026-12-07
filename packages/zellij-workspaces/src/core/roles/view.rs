use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use unicode_width::UnicodeWidthStr;
use zellij_plugin_kit::core::event::{Event, Key, Mouse, SidebarCmd};
use zellij_plugin_kit::core::layout::{successor_id, Layout, TabRef};
use zellij_plugin_kit::core::lease::FocusLease;
use zellij_plugin_kit::core::list::{visible, Click, ListState, Shown, DOUBLE_CLICK_MS};
use zellij_plugin_kit::core::popup::{Item, Kind, MenuResult, MenuSpec};
use zellij_plugin_kit::core::push::Pushed;
use zellij_plugin_kit::core::role::Role;

use crate::core::cmd::Cmd;
use crate::core::keys::RowKey;
use crate::core::model::{ensure_current, keep_live, validate_group_name, Fold, Folds, Listing, Model, Places, SavedFolds, SavedRepos};
use crate::core::roles::REFRESH_SECS;
use crate::core::tree::{build, GroupLine, Row, TabLine};
use crate::core::worktree::{self, Job};
use crate::core::{pipes, Ev, Fx, Incoming, Outgoing};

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
    DeleteSession,
    NewTab,
    NewGroup,
    NewWorktree,
    DeleteWorktree,
    ForceDeleteWorktree,
}

impl Action {
    const ALL: [Action; 12] = [
        Action::Switch,
        Action::GoToTab,
        Action::RenameTab,
        Action::RenameSession,
        Action::CloseTab,
        Action::KillSession,
        Action::DeleteSession,
        Action::NewTab,
        Action::NewGroup,
        Action::NewWorktree,
        Action::DeleteWorktree,
        Action::ForceDeleteWorktree,
    ];

    fn id(self) -> &'static str {
        match self {
            Action::Switch => "switch",
            Action::GoToTab => "go_to_tab",
            Action::RenameTab => "rename_tab",
            Action::RenameSession => "rename_session",
            Action::CloseTab => "close_tab",
            Action::KillSession => "kill_session",
            Action::DeleteSession => "delete_session",
            Action::NewTab => "new_tab",
            Action::NewGroup => "new_group",
            Action::NewWorktree => "new_worktree",
            Action::DeleteWorktree => "delete_worktree",
            Action::ForceDeleteWorktree => "force_delete_worktree",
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
            Action::DeleteSession => "Delete session",
            Action::NewTab => "New tab in this repo",
            Action::NewGroup => "New group",
            Action::NewWorktree => "New worktree",
            Action::DeleteWorktree => "Delete worktree",
            Action::ForceDeleteWorktree => "Force delete (discard changes)",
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

/// 描画に要る、今の画面の中身。`footer` は木の下に `+ New` を出すか。
pub enum Screen<'a> {
    Collapsed,
    /// グループがまだ分からない。木の一部だけを先に出さないよう、文字は描かない（ペインはパネルの色で塗る）。
    Pending,
    Tree { hint: Option<&'a str>, rows: &'a [Row<'a>], selected: Option<usize>, footer: bool },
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
    /// 開いているグループ。セッションに依らず、セッションを移っても引き継ぐ。
    open: BTreeSet<String>,
    /// 畳んでいるグループ。今のグループは、ここになければ開いて見える。
    closed: BTreeSet<String>,
    /// 今のグループだったことのあるグループ。生きている間は、畳んでいなければ開いて見える（セッションを移っても元のグループが開いたまま見える）。
    visited: BTreeSet<String>,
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
    /// 前の走査で、生きていたはずの group が終わった・ないと報告されたので、残してある名前。
    /// 次の自分の走査でも同じなら、消えたと認める（書き込み中のメタデータを 1 回読んだだけでは、消えたと決めない）。
    suspect: BTreeSet<String>,
    /// 前の自分の走査にない、開き具合か保存済みの git の場所を持っている名前。次の走査にもなければ、消えたセッションとして忘れる。
    absent_last: BTreeSet<String>,
    /// 最後に読んだ、保存済みの git の場所と知らされた cwd（`/cache/places.json`）。daemon が配るまでの、今のセッションの初期値に使う。
    saved_places: SavedRepos,
    /// daemon から今のセッションの git の場所（`workspaces-repos`）を受け取ったか。受け取ったら、保存済みの場所は使わない。
    repos_known: bool,
    /// 追加の走査のタイマー（`NewTabIn`・kill・delete のあと、残した group の確かめ）の残り数。
    /// 先に鳴ったものを追加の分として使い、周期のタイマーの鎖は 1 本に保つ。
    extra_timers: usize,
    /// 自分の操作で変えた開き具合（グループ、変えたあとの開き具合）。番号を進めるときに `SetFold` として出す。
    pending_folds: Vec<(String, Fold)>,
    /// 最後に一覧にあった今のセッションの名前。一覧から抜けたときの補いに使う。
    current_name: Option<String>,
    /// 開き具合を変えた回数。他の view へ配る内容の新しさになる。
    seq: u64,
    /// `seq` を付けた view の plugin id。同じ `seq` の競合は、`(seq, from)` の大きいほうに全員が揃える。
    from: u32,
    /// 最後に番号を付けたときの、開いているグループ、畳んでいるグループ、今のグループだったことのあるグループ。変わったら番号を進める。
    shared_fold: (BTreeSet<String>, BTreeSet<String>, BTreeSet<String>),
    /// 配る内容を調べ直す必要があるか（開き具合を変えたとき、view の並びが変わったとき）。
    touched: bool,
    pushed: Pushed,
    /// 直前のグループ行のクリック（グループ、領域、時刻、押す前の開き具合）。同じ領域がすぐ続けて押されたときだけ、ダブルクリックとして扱う。
    last_click: Option<(String, Region, u64, Fold)>,
    /// 前回の `siblings()`。変わったときだけ、配る先を調べ直す。
    siblings: Vec<u32>,
    hint: Option<String>,
    collapsed: bool,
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

    /// 開いて見えるグループか。`open`（自分で開いた）にあるか、`closed`（自分で畳んだ）になくて、
    /// 今のグループか、前に今のグループだった生きているグループ（`visited`）のとき。
    /// 終わったグループは、自分で開いたとき（`open`）だけ開いて見える。
    fn is_open(&self, name: &str) -> bool {
        if self.open.contains(name) {
            return true;
        }
        if self.closed.contains(name) {
            return false;
        }
        self.model.groups.iter().any(|g| g.name == name && (g.current || (self.visited.contains(name) && !g.exited)))
    }

    /// 自分の操作の跡。開いた・畳んだ・どちらでもない（既定）の 3 つ。
    fn fold_of(&self, name: &str) -> Fold {
        if self.open.contains(name) {
            Fold::Open
        } else if self.closed.contains(name) {
            Fold::Closed
        } else {
            Fold::Default
        }
    }

    /// 今のグループを、今のグループだったことのあるものとして入れる（`visited`）。開き具合そのものは決めない。
    /// ユーザーの操作ではないので番号は進めず、配る内容の基準（`shared_fold`）にも同じに入れる。
    /// セッションを移っても元のグループが開いたままに見えるよう、保存済みの内容にこの名前だけを足す（`MarkVisited`）。
    /// 古い内容で丸ごと上書きしないよう、全体の保存はしない。
    fn materialise(&mut self) -> Vec<Fx> {
        // 一覧が古いかもしれないうちは決めない
        if !self.scanned {
            return Vec::new();
        }
        let Some(current) = self.model.groups.iter().find(|g| g.current) else { return Vec::new() };
        if self.visited.contains(&current.name) {
            return Vec::new();
        }
        let current_name = current.name.clone();
        self.visited.insert(current_name.clone());
        self.shared_fold.2.insert(current_name.clone());
        self.dirty = true;
        vec![Fx::Ext(Outgoing::MarkVisited { name: current_name })]
    }

    /// 自分の走査の一覧にまったくない名前（生きても、復活できる終わったものでもない）が、2 回続けてなければ、消えたセッション。
    /// 3 つの集合から忘れる。同じ名前で作り直したセッションが、古い開き具合を引き継がない。保存済みの内容からも、1 回の差分で忘れる。
    /// 開き具合の変化なので、番号を進めて他の view にも配る（`share` が、基準との違いから進める）。
    /// 保存済みの git の場所も、同じ決め方で忘れる（作り直したセッションのタブを、古い場所でまとめない）。
    /// 一覧が変わらなくても、自分の走査のたびに調べる。
    fn forget_deleted(&mut self, scan: &Listing) -> Vec<Fx> {
        if scan.0.is_empty() {
            return Vec::new();
        }
        let present = |name: &String| scan.0.iter().any(|g| &g.name == name) || self.model.groups.iter().any(|g| g.current && &g.name == name);
        let known = self.open.iter().chain(&self.closed).chain(&self.visited).chain(self.saved_places.keys());
        let absent: BTreeSet<String> = known.filter(|name| !present(name)).cloned().collect();
        // 一覧にまだ残してある group（確かめ中）の名前は、忘れない
        let gone: Vec<String> = absent.intersection(&self.absent_last).filter(|name| !self.model.groups.iter().any(|g| &g.name == *name)).cloned().collect();
        self.absent_last = absent.into_iter().filter(|name| !gone.contains(name)).collect();
        let mut effects = Vec::new();
        let places: Vec<String> = gone.iter().filter(|name| self.saved_places.remove(*name).is_some()).cloned().collect();
        if !places.is_empty() {
            effects.push(Fx::Ext(Outgoing::ForgetPlaces { names: places }));
        }
        let gone: Vec<String> =
            gone.into_iter().filter(|name| self.open.contains(name) || self.closed.contains(name) || self.visited.contains(name)).collect();
        if gone.is_empty() {
            return effects;
        }
        for name in &gone {
            for set in [&mut self.open, &mut self.closed, &mut self.visited] {
                set.remove(name);
            }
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

    /// daemon が配るまでの、今のセッションの git の場所と知らされた cwd。セッションに入るたびに plugin が起動し直されるので、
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
        // 先に知らされた cwd（`workspaces-cwd`）のほうが新しい
        for (pane, cwd) in seed.overrides {
            self.model.cwd_overrides.entry(pane).or_insert(cwd);
        }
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
                exited: g.exited,
            })
            .collect();
        // EXITED は、展開していない限りまとめて数だけ見せる
        let exited_hidden = groups.iter().filter(|g| g.exited && !g.current && !g.expanded).count();
        let groups: Vec<GroupLine> = groups.into_iter().filter(|g| !(g.exited && !g.current && !g.expanded)).collect();
        let current = tab_lines(&m.layout.tabs, None);
        let others: Vec<(String, Vec<TabLine>)> = groups
            .iter()
            .filter(|g| !g.current && g.expanded && !g.exited)
            .map(|g| (g.name.clone(), tab_lines(m.other_tabs.get(&g.name).map_or(&[][..], Vec::as_slice), Some(&g.name))))
            .collect();
        let rows = build(&groups, exited_hidden, &current, &others);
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
            let selected = rows.iter().position(|row| row.selectable && row.key.is_some() && row.key == self.list.selected);
            f(Screen::Tree { hint: self.hint.as_deref(), rows, selected, footer: self.has_footer() })
        })
    }

    /// 木の下に `+ New` を出すか。グループが分かっていて、畳んでいないとき。
    pub fn has_footer(&self) -> bool {
        !self.collapsed && !self.model.groups.is_empty()
    }

    /// 画面に出ている本文の行と、`+ New` の行の位置。クリックの当たり判定と描画が、同じ並びを使う。
    fn frame(&self) -> (Vec<Shown>, Option<usize>) {
        self.with_screen(|screen| match screen {
            Screen::Collapsed | Screen::Pending => (Vec::new(), None),
            Screen::Tree { hint, rows, selected, footer } => {
                let (room, show) = body_height(self.height, footer);
                let shown = if show { visible(usize::from(hint.is_some()), rows.len().max(1), selected, room) } else { Vec::new() };
                let at = footer.then(|| if self.height == 0 { shown.len() } else { self.height - 1 });
                (shown, at)
            }
        })
    }

    fn shown(&self) -> Vec<Shown> {
        self.frame().0
    }

    fn target_at(&self, line: usize) -> Option<RowKey> {
        self.with_screen(|screen| {
            let Screen::Tree { rows, .. } = screen else { return None };
            match self.shown().get(line)? {
                Shown::Header(_) => None,
                Shown::Body(at) => rows.get(*at).and_then(|row| row.key.clone()),
            }
        })
    }

    /// 行が画面のどこにあるか（出ていなければ先頭）。
    fn line_of(&self, key: &RowKey) -> usize {
        (0..self.shown().len()).find(|line| self.target_at(*line).as_ref() == Some(key)).unwrap_or(0)
    }

    fn selectable_keys(&self) -> Vec<RowKey> {
        if !self.ready() {
            return Vec::new();
        }
        self.with_rows(|rows| rows.iter().filter(|r| r.selectable).filter_map(|r| r.key.clone()).collect())
    }

    fn set_hint(&mut self, hint: Option<String>) {
        if self.hint != hint {
            self.hint = hint;
            self.dirty = true;
        }
    }

    fn is_exited(&self, name: &str) -> bool {
        self.model.groups.iter().any(|g| g.name == name && g.exited && !g.current)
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

    /// 開き具合を `fold` にする（自分の操作。`Default` は、開くも畳むも外す）。
    fn set_fold(&mut self, name: &str, fold: Fold) {
        self.dirty = true;
        self.touched = true;
        self.open.remove(name);
        self.closed.remove(name);
        match fold {
            Fold::Open => self.open.insert(name.to_string()),
            Fold::Closed => self.closed.insert(name.to_string()),
            Fold::Default => false,
        };
        self.pending_folds.push((name.to_string(), fold));
        self.settle_selection();
    }

    /// 開いて見えるなら畳み、畳んで見えるなら開く。
    fn toggle_group(&mut self, name: &str) {
        let fold = if self.is_open(name) { Fold::Closed } else { Fold::Open };
        self.set_fold(name, fold);
    }

    /// グループの名前のクリック。そのグループに新しいタブを足す（終わったセッションには足せないので開閉）。
    fn add_tab(&mut self, name: &str) -> Vec<Fx> {
        let Some(group) = self.model.groups.iter().find(|g| g.name == name) else { return Vec::new() };
        if group.current {
            // 畳んだままでは足したタブが見えない
            if !self.is_open(name) {
                self.toggle_group(name);
            }
            self.touched = true;
            vec![Fx::NewTab { cwd: None }]
        } else if group.exited {
            self.toggle_group(name);
            Vec::new()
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
                let mut spec = if group.current {
                    spec(name.clone(), vec![Action::RenameSession])
                } else {
                    let end = if group.exited { Action::DeleteSession } else { Action::KillSession };
                    spec(name.clone(), vec![Action::Switch, end])
                };
                if group.exited {
                    if let Some(switch) = spec.items.iter_mut().find(|i| i.id == Action::Switch.id()) {
                        switch.label = "Switch (resurrect)".into();
                    }
                }
                Some(spec)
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
        }
    }

    fn open_menu(&mut self, spec: Option<MenuSpec>, anchor_line: usize) -> Vec<Fx> {
        let Some(spec) = spec else { return Vec::new() };
        let layout = &self.model.layout;
        let (Some(origin), Some(pane), false) = (layout.own_id, layout.own_pane(), self.menu_unavailable) else {
            self.set_hint(Some("menu unavailable".into()));
            return Vec::new();
        };
        let Some(url) = pane.plugin_url.clone() else {
            self.set_hint(Some("menu unavailable".into()));
            return Vec::new();
        };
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
            (Action::DeleteSession, RowKey::Group(name), _) => vec![Fx::Run(Cmd::DeleteSession { name })],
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
            SidebarCmd::Collapse => {
                self.collapsed = !self.collapsed;
                vec![Fx::SetCollapsed(self.collapsed)]
            }
            SidebarCmd::Focus => {
                let (lease, effects) = FocusLease::acquire(&self.model.layout, &mut self.collapsed);
                // サイドバーにフォーカスがあるまま（借りている最中に）もう一度借りたときは、戻り先の端末が求まらないので、前の戻り先を残す。
                // Esc を押さずに別の端末へ移ってから借りたときは、その端末を新しい戻り先にする
                if self.lease.is_none() || self.model.layout.focused_terminal().is_some() {
                    self.lease = Some(lease);
                }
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
    /// 手順は `Cmd` が持ち回り、ホームが分かっていれば、それを尋ねる手順を飛ばす。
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
        vec![Fx::Run(if self.home.is_some() { Cmd::WorktreeConfig { job } } else { Cmd::Home { job } })]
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
                self.home = Some(home);
                vec![Fx::Run(Cmd::WorktreeConfig { job })]
            }
            // agentctl が無い・読めないときは、既定の置き場所にする
            (Cmd::WorktreeConfig { job }, result) => {
                let Some(home) = self.home.clone() else { return vec![Fx::Run(Cmd::Home { job })] };
                let template = result.ok().and_then(|out| worktree::template_of(&out)).unwrap_or_else(|| worktree::DEFAULT_PATH.to_string());
                let path = worktree::place(&template, &job.repo, &job.branch, &home);
                vec![Fx::Run(Cmd::WorktreeList { job, path })]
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

    /// 消す前に問うたペインの cwd が届いた。中にいるペイン（知らされた cwd があればそれ、なければプロセスの cwd で見る）を持って消す。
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

    /// worktree の中にいるペイン。ペインの cwd は、知らされた cwd があればそれ、なければプロセスの cwd（`cwds`）。
    fn inside(&self, root: &std::path::Path, cwds: &BTreeMap<u32, PathBuf>) -> Vec<u32> {
        let effective: BTreeMap<u32, PathBuf> =
            self.terminal_panes().into_iter().filter_map(|id| Some((id, self.model.effective_cwd(id, cwds.get(&id))?))).collect();
        worktree::panes_inside(root, &effective)
    }

    /// 一覧を挟まず、名前の入力から始める（キーの近道と `+ New` で同じ）。
    fn new_group_dialog(&mut self, line: usize) -> Vec<Fx> {
        let dialog = self.menu_spec(&RowKey::GroupsHeader).map(|spec| MenuSpec { dialog: true, ..spec });
        self.open_menu(dialog, line)
    }

    fn on_key(&mut self, key: Key) -> Vec<Fx> {
        self.set_hint(None);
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

    fn on_mouse(&mut self, mouse: Mouse) -> Vec<Fx> {
        // 押した行は、ヒントを消す前の画面の行
        let clicked = match mouse {
            Mouse::RightClick { line } | Mouse::LeftClick { line, .. } => self.target_at(line),
            Mouse::ScrollUp | Mouse::ScrollDown => None,
        };
        let footer = self.frame().1;
        self.set_hint(None);
        match mouse {
            Mouse::ScrollUp => self.dirty |= self.list.step(&self.selectable_keys(), false),
            Mouse::ScrollDown => self.dirty |= self.list.step(&self.selectable_keys(), true),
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
            // 終わったセッションにはタブを足せない。名前の上も矢印と同じ開閉（復活は右クリックメニューの Switch (resurrect)）
            Some(RowKey::Group(name))
                if (ARROW_COLS..group_label_width(name)).contains(&col.saturating_sub(PAD_COLS)) && !self.is_exited(name) =>
            {
                Region::Name
            }
            _ => Region::Arrow,
        };
        match self.list.click(clicked, at_ms, &self.selectable_keys()) {
            // グループ行のダブルクリックは、同じグループの同じ領域が続けて押されたときだけ（領域が違えば、これは最初のクリック）
            Some(Click::Single(RowKey::Group(name)) | Click::Double(RowKey::Group(name))) => {
                let before = first.as_ref().filter(|(g, r, at, _)| *g == name && *r == region && at_ms.saturating_sub(*at) <= DOUBLE_CLICK_MS).map(|(_, _, _, before)| *before);
                let double = before.is_some();
                match (double, region) {
                    // 矢印のダブルクリックは 1 回目の開閉を、押す前の開き具合（一度も操作していなければ既定）に戻し、
                    // そのセッションへ切り替える（今のセッションなら戻すだけ）
                    (true, Region::Arrow) => {
                        self.set_fold(&name, before.unwrap_or(Fold::Default));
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
            open: self.open.clone(),
            closed: self.closed.clone(),
            visited: self.visited.clone(),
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
        let fold = (self.open.clone(), self.closed.clone(), self.visited.clone());
        if fold != self.shared_fold {
            self.seq += 1;
            self.from = own;
            self.shared_fold = fold;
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
            self.shared_fold = (folds.open.clone(), folds.closed.clone(), folds.visited.clone());
            self.open = folds.open;
            self.closed = folds.closed;
            self.visited = folds.visited;
            effects.extend(self.materialise());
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
        if self.seq != 0 || (&saved.open, &saved.closed, &saved.visited) == (&self.open, &self.closed, &self.visited) {
            return Vec::new();
        }
        self.shared_fold = (saved.open.clone(), saved.closed.clone(), saved.visited.clone());
        self.open = saved.open;
        self.closed = saved.closed;
        self.visited = saved.visited;
        self.settle_selection();
        self.dirty = true;
        self.materialise()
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
    /// 前に生きていた group が終わった・ないと報告されたら、残して、少し遅れてもう 1 回走査する。続けて同じなら、消えたと認める。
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
            // 確かめの走査は、待っているものがなければ 1 つだけ予約する（kill などの予約と、続けて 2 つ鳴らさない）
            if !kept.is_empty() && self.extra_timers == 0 {
                self.extra_timers += 1;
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
        let effects = self.materialise();
        self.settle_selection();
        effects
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
        self.dirty = true;
        match (cmd, result) {
            (
                cmd @ (Cmd::Home { .. }
                | Cmd::WorktreeConfig { .. }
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
                self.open.insert(session.clone());
                self.pending_folds.push((session, Fold::Open));
                self.touched = true;
                self.extra_timers += 1;
                vec![Fx::Ext(Outgoing::RefreshSessions), Fx::SetTimeout(RESCAN_DELAY_SECS)]
            }
            // 消えたセッションが木から消えるよう、走査し直す。ソケットが少しのあいだ残ることがあるので、こちらも少し遅れてもう 1 回走査する。
            // 他のセッションのタブの名前変更・閉じる操作も、メタデータが 1 秒ほどに 1 回しか書かれないので、同じにする
            (
                Cmd::KillSession { .. }
                | Cmd::DeleteSession { .. }
                | Cmd::RenameTabIn { .. }
                | Cmd::CloseTabIn { .. },
                Ok(_),
            ) => {
                self.extra_timers += 1;
                vec![Fx::Ext(Outgoing::RefreshSessions), Fx::SetTimeout(RESCAN_DELAY_SECS)]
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
        let mut effects = match event {
            Event::Granted => vec![Fx::SetSelectable(false), Fx::Ext(Outgoing::RefreshSessions), Fx::SetTimeout(REFRESH_SECS)],
            // 追加の走査のタイマーは、先に鳴ったほうを使う。周期のタイマーの鎖は 1 本のまま
            Event::Timer if self.extra_timers > 0 => {
                self.extra_timers -= 1;
                vec![Fx::Ext(Outgoing::RefreshSessions)]
            }
            Event::Timer => {
                let mut effects = if self.model.layout.is_active_tab() { vec![Fx::Ext(Outgoing::RefreshSessions)] } else { Vec::new() };
                effects.push(Fx::SetTimeout(REFRESH_SECS));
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
                Vec::new()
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
                    self.materialise()
                } else {
                    Vec::new()
                }
            }
            Event::Ext(Incoming::Badges(badges)) => {
                self.dirty |= self.model.badges.apply(badges);
                Vec::new()
            }
            // 知らされた cwd は、daemon が持つものに揃える（取り消しも、この view が開く前の知らせも届く）
            Event::Ext(Incoming::Repos(repos)) => {
                self.repos_known = true;
                self.dirty |= self.model.repos != repos.places;
                self.model.repos = repos.places;
                self.model.cwd_overrides = repos.overrides;
                Vec::new()
            }
            Event::Ext(Incoming::PaneCwds { root, cwds, force }) => self.pane_cwds(root, &cwds, force),
            // 消した worktree の中にいるペインを閉じるのに使う。描く内容は変わらない
            Event::Ext(Incoming::CwdOverride { pane_id, cwd }) => {
                match cwd {
                    Some(cwd) => self.model.cwd_overrides.insert(pane_id, cwd),
                    None => self.model.cwd_overrides.remove(&pane_id),
                };
                Vec::new()
            }
            Event::Ext(Incoming::Folds(folds)) => self.receive(folds),
            Event::Ext(Incoming::SavedFolds(saved)) => self.adopt_saved(saved),
            Event::Ext(Incoming::SavedPlaces(places)) => self.saved_places(places),
            Event::Ext(Incoming::Sessions { groups, tabs }) => self.session_update((groups, tabs)),
            Event::Ext(Incoming::SessionPush { groups, tabs }) => self.session_push((groups, tabs)),
            Event::Ext(Incoming::SessionScan { groups, tabs }) => self.session_scan((groups, tabs)),
            Event::Ext(Incoming::SessionScanFailed) => self.scan_failed(),
            Event::Sidebar(cmd) => self.sidebar_cmd(cmd),
            Event::MenuResult(result) => self.perform(result),
            Event::MenuFailed => {
                self.menu_unavailable = true;
                self.set_hint(Some("menu unavailable".into()));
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
        // タブが前に出てきたら、すぐ走査し直す
        if !was_active && self.model.layout.is_active_tab() {
            effects.push(Fx::Ext(Outgoing::RefreshSessions));
        }
        if let Some(lease) = &self.lease {
            if lease.release(key, false, &mut effects) {
                self.lease = None;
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
