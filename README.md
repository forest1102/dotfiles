# dotfiles

macOS 用の Nix / nix-darwin / Home Manager 設定です。

この flake は `USER` / `SUDO_USER` / `HOSTNAME` / `SYSTEM` を評価時に参照するため、コマンドには `--impure` を付けます。flake 出力は基本的に `.#default` を使います。

## Nix のインストール

macOS では公式の multi-user installer を使います。

```sh
curl --proto '=https' --tlsv1.2 -L https://nixos.org/nix/install | sh
```

インストール後はターミナルを開き直して、Nix が使えることを確認します。

```sh
nix --version
```

## 初回セットアップ

`darwin-rebuild` がまだ PATH にない場合は、`nix run` で nix-darwin を実行して初回適用します。

```sh
sudo nix --extra-experimental-features "nix-command flakes" run github:nix-darwin/nix-darwin/master#darwin-rebuild -- switch --flake .#default --impure
```

## 設定の反映

macOS 全体の設定と Home Manager の設定をまとめて反映します。

```sh
sudo darwin-rebuild switch --flake .#default --impure
```

反映前にビルドだけ確認する場合は次を使います。

```sh
darwin-rebuild build --flake .#default --impure
```

Home Manager だけを反映したい場合は次を使います。

```sh
home-manager switch --flake .#default --impure
```

## Nix の基本操作

flake の出力を確認します。

```sh
nix flake show --impure
```

依存関係を更新します。

```sh
nix flake update
```

Nix ファイルを整形します。

```sh
nix fmt
```

## Claude / Codex 設定

Claude と Codex の移植可能な個人設定は `modules/home/ai-agents.nix` で管理していて、`darwin-rebuild switch --flake .#default --impure` または `home-manager switch --flake .#default --impure` を実行するだけで自動的に反映されます。手動での同期コマンドは不要です。

symlink として自動配布し、以後も nix 側の変更が switch のたびに反映されるファイル:

- `~/.claude/CLAUDE.md`(共通メモリを含む Claude 向け生成テキスト)
- `~/.codex/AGENTS.md`(共通メモリを含む Codex 向け生成テキスト)
- `~/.config/ai-agents/shared-memory.md`(`modules/home/ai-agents/shared-memory.md` の実体)

既存の実ファイルと衝突する場合は、`flake.nix` の `home-manager.backupFileExtension = "backup"` の設定により `<ファイル名>.backup` に退避してから symlink に置き換わるため、事前に手動で消したりリネームしたりする必要はありません。

一方、`~/.claude/settings.json` と `~/.codex/config.toml` はツール自身が実行時に書き換えるファイルのため symlink 管理できません。これらはファイルがまだ存在しない場合にだけ mode 600 で初期コピー(seed)されます。一度ファイルが存在すれば、それ以降 Home Manager は一切変更しません。nix 側の定義を再度反映したい場合は、対象ファイルを削除してから switch し直してください。

共有するのはモデル、権限、プラグイン有効化、共通指示などの再生成できる設定だけです。認証情報、履歴、セッション、キャッシュ、SQLite DB、自動生成メモリは各 Mac のローカル状態として残します。

`coordinator-driven-development` スキルと Executor は、`forest1102/agent-toolkit` マーケットプレイス（`git@github.com:forest1102/agent-toolkit.git`）のプラグインとして導入します。seed される `settings.json` にマーケットプレイスとプラグインの有効化を含めています。既存の `settings.json` がある Mac では次のコマンドで追加します。

```sh
claude plugin marketplace add git@github.com:forest1102/agent-toolkit.git --scope user
claude plugin install coordinator-driven-development@agent-toolkit --scope user
```

プラグイン本体の初回インストールや Google / GitHub / Gmail / Slack などの外部サービス認証は各 Mac で実行します。

## Zellij

Zellij は Home Manager で導入しています。Ghostty を開いて `zellij` を実行すると起動します。テーマは Ghostty や Neovim に合わせて rose-pine です。

Zellij のタブを「ワークスペース」として扱い、1 つのセッションの中で使います。どのタブにも、左にサイドバー（上が今のセッションのリポジトリ → worktree → タブの木、下が Claude の一覧）、下に 1 行のバーが付きます。サイドバーは他のセッションを出しません。タブはその最初のペインの cwd でリポジトリにまとまり、ペインの中で `cd` すると 5 秒ほどで木の場所も追従します。セッションを切り替えるとレイアウトがずれたりちらついたりするので、作業はリポジトリごとにタブを分けて、同じセッションの中でまとめます。タブの本体は普通のシェルのペインで、Claude は自動では起動しません（`claude` コマンドで起動します）。終わったセッションは保存も復元もしません（`session_serialization = false`）。どのセッションも、いつも今のレイアウトで始まります。以前のレイアウトで保存されたセッションが残っているときは、切り替えのあとに一度 `zellij delete-all-sessions` で消してください（`--force` を付けなければ、動いているセッションは止まりません）。今動いているセッションは、起動し直すまで以前の作りのままです。動いている古い Claude は、以前の agentctl が足した hooks（`agentctl pane-cwd record` / `forget`）を持ったままで、新しい agentctl ではその呼び出しが失敗します。Claude を起動し直せば（hooks は足されなくなるので）消えます。Claude のアカウントをプロジェクトごとに分ける方法は [agentctl](#agentctl) を参照してください。

### キーバインド

herdr と同じ `ctrl+b` プレフィックス方式です。Zellij の既定のキー（`ctrl+p` / `ctrl+t` / `ctrl+n` / `ctrl+o` / `ctrl+s` / `ctrl+h` / `ctrl+g` など）は Neovim や Claude Code と衝突するため、`clear-defaults` で全て外しています。`ctrl+b` だけを Zellij が受け取り、次の 1 キーで操作します。`Esc` か `Enter` でプレフィックスを取り消せます。`ctrl+b ctrl+b` で `ctrl+b` そのものをアプリへ送ります。

| 操作 | キー（`ctrl+b` の後） |
| --- | --- |
| 右に分割 / 下に分割 | `v` / `-` |
| ペインの移動 | `h` `j` `k` `l` / 矢印 |
| ペインを順に巡る | `Tab` / `Shift+Tab` |
| ズーム（全画面） / ペインを閉じる | `z` / `x` |
| ペイン名の変更 | `P` |
| スクロールバックをエディタで開く | `e` |
| リサイズモード | `r`（`h` `j` `k` `l` で拡大、`H` `J` `K` `L` で縮小、`Esc` で終了） |
| スクロール / 検索モード | `[`（`j` `k` `d` `u`、`/` で検索、`n` / `N`、`Esc` か `q` で終了） |
| 新規タブ / 次のタブ / 前のタブ | `c` / `n` / `p` |
| タブ 1 から 9 | `1` から `9` |
| タブ名の変更 / タブを閉じる | `T` / `X` |
| ワークスペース（= タブ）の新規作成 / 名前変更 / 閉じる | `N` / `W` / `D`（それぞれ `c` / `T` / `X` と同じ動き） |
| サイドバーの開閉（全タブ・全セッション） | `b` |
| サイドバーにフォーカス | `g`（フォーカス中は `j` `k` `Enter`、`Esc` で戻る） |
| 新しい worktree（ブランチ名を尋ね、シェルのタブを開く） / 既にある worktree を開く（一覧から選ぶ） | `G` / `O` |
| セッションマネージャー | `w` |
| デタッチ（起動したまま抜ける） | `q` |


herdr にあって Zellij に対応がないもの: 設定画面（`s`）、キー一覧（`?`）、設定の再読み込み（`R`、Zellij は設定ファイルの変更を自動で反映します）、コピーモードの範囲選択（`v` `y`、Zellij ではマウスのドラッグでコピーします）、ペインの入れ替え（`H` `J` `K` `L`）。herdr の「ワークスペース」と「タブ」はどちらも Zellij のタブに対応させています。サイドバーの木は herdr のワークスペースの木と同じ形で、メインのチェックアウトのタブが親、同じリポジトリの worktree のタブがその下の子（`├─` / `└─`）になります。親の行は、右端の `▾` かメニューの `Collapse` / `Expand` で畳めます。herdr の worktree の操作は、サイドバーの木の上での作成・削除（`New worktree` / `Delete worktree checkout...`）と、既にある worktree を開く操作（`Open worktree...`、`ctrl+b O`）に対応します。Zellij にだけあるフローティングペインやレイアウトの切り替えは、キーを割り当てていません。

### サイドバーと下部のバー

サイドバーは 1 つの Zellij プラグイン `zellij-workspaces`（wasm）で、`modules/home/agent-launcher.nix` がビルドして `~/.config/zellij/plugins/` に置きます。タブの枠（左に幅 32 のサイドバー、下に 1 行のバー、本体は普通のシェルのペイン）は `modules/home/zellij.nix` が KDL で直接書き、`~/.config/zellij/layouts/workspace.kdl` にして、`default_layout "workspace"` で既定にします（`default` という名前は Zellij 組み込みのレイアウトと同じになり、セッションマネージャーが組み込みの方を選んでしまうため使いません）。

| mode | 場所 | 役割 |
| --- | --- | --- |
| `view` | 左のサイドバー | 上が、今のセッションのタブの herdr と同じ木（メインのチェックアウトのタブが親、worktree のタブがその下の子。行の頭に Claude の状態の印。子を持つ親は右端の `▾` で畳める）。親の名前の下に、ブランチと origin との差（`↑` push する数、`↓` pull する数）を灰色で出す（子は名前の後ろに差だけ）。タブの切り替え・名前変更・閉じる・そのタブのチェックアウトでの新規タブ・worktree の作成と削除と既にある worktree を開く（メニューの `New worktree` / `Delete worktree checkout...` / `Open worktree...`）。下が、今のセッションで動いている Claude の一覧と状態（作業中・許可待ち・待機）。herdr と同じく 1 つの Claude を 2 行（状態・場所・タブ / 作業のタイトル）で出す。ペインへの移動と閉じる |
| `bar` | 下の 1 行 | 現在の入力モード、そのモードで使えるキー、右にセッション名とバッジの文字 |
| `daemon` | セッションに 1 つ（画面なし） | タブ名の自動付け、閉じたときの移動、ブランチと origin との差の問い直し、origin からの定期の fetch |

`zellij-workspaces` は agentctl に依存しません（agentctl の crate も、`agentctl` コマンドも使いません）。Claude の一覧と状態は、プラグインが Zellij のペインから直接求めます。プラグインの操作と仕組みの詳細は [packages/zellij-workspaces/README.md](packages/zellij-workspaces/README.md) にあります。

worktree の作成は、メインのチェックアウトのタブのメニューの `New worktree` か `ctrl+b G` で、ブランチ名を尋ねます。そのブランチがすでに worktree にあればそこでタブを開き、ローカルか origin にあればチェックアウトし、なければ今のチェックアウトの HEAD から作ります。Claude は起動せず、シェルのタブだけを開きます。削除は worktree の中のタブの `Delete worktree checkout...` で、確認のあと `git worktree remove` を実行します。変更や untracked のファイルがあって git が断ったときは、もう一度確認してから `--force` します。ブランチは消さず、メインのチェックアウトには削除を出しません。

タブ名の下の `↓N`（pull する数）は、手元の `origin/<ブランチ>` と比べた数です。新しくしておくため、daemon がタブのあるリポジトリごとに 5 分おきに `git fetch origin` を走らせます（認証は尋ねず、60 秒で打ち切ります）。間隔は `modules/home/zellij.nix` の `fetchSecs` で変えられ、`0` にすると fetch しません。ssh エージェントが GUI で承認を求める設定だと、fetch のたびに承認を求められることがあります。そのときは `0` にしてください。比べる先は upstream、なければ origin の同じ名前のブランチです。

Claude の状態（作業中・許可待ち・待機）は、herdr の Claude の判定の規則をそのまま使い、herdr と同じく、どの規則にも当たらない画面は待機、transcript の表示中などは前の状態のまま、作業中から画面に証拠のない待機へは 2 回続けて見えたときだけ移ります。

下部のバーは Zellij の status-bar ではなく、`zellij-workspaces` の `mode "bar"` で描いています。左に現在の入力モード（NORMAL / PREFIX / RESIZE / SCROLL など）、中央にそのモードで使えるキー（PREFIX ではサイドバーの `b` `g` `G` `O` も）、右にセッション名とバッジの文字を出します。キーは Zellij の実際のキー割り当てから作るので、`zellij.nix` の `keybinds` を変えれば自動で追従します。

### Zellij のバージョンとサイドバープラグイン

Zellij 本体は、他のパッケージと同じ `nixpkgs`（`nixpkgs-unstable`）から取得しています。agentctl とプラグインは、他の crate と同じルートの Cargo workspace（`Cargo.lock` も `target/` も共通）にあり、プラグイン（`zellij-workspaces`）は `zellij-tile = "0.46"` でビルドします。動作を確かめたのは、ホストの Zellij 0.46.0 と、`Cargo.lock` に記録された zellij-tile 0.46.x の組み合わせです。Zellij を上げたら、下の手順でプラグインも更新して、動作を確かめてください。

更新するときは次を実行します。

```sh
nix flake update nixpkgs
cargo update -p zellij-tile
```

`nixpkgs` を上げると Zellij 以外のパッケージもまとめて上がります。

アップグレード後は、古い Zellij のセッションを起動したままにせず、`zellij kill-all-sessions` などで終了してから開き直してください。

## agentctl

`agentctl` は、Claude Code のプロジェクトごとの設定を扱うコマンドです。ディレクトリに対応する Claude のアカウント（`CLAUDE_CONFIG_DIR`）を解決して `claude` を起動し、プロジェクトの登録を管理します。Zellij の操作や worktree は扱いません（それはサイドバーのプラグイン `zellij-workspaces` の役割で、agentctl には依存しません）。Home Manager の `home.packages` からインストールされます（定義は `modules/home/agent-launcher.nix`）。

agentctl のテストは `darwin-rebuild` や `home-manager switch` のたびには走らせません。`nix flake check --impure` で走らせます（手元で走らせるときは `cargo test -p agentctl` を使います）。

設定ファイルは `~/.config/agentctl/config.toml` に置かれます。`config.toml` は無いときだけ、`modules/home/agent-launcher.nix` の `settings` から作ります。そのあとは直接編集します。Nix の `settings` を変えても既存のファイルには効きません（効かせたいときは、ファイルを消してから切り替えます）。以前の Nix ストアへのシンボリックリンクは、普通のファイルに置き換わります。

プロジェクトごとに Claude のアカウントを分ける場合は、`settings.projects` に追加します。`path` は、そのディレクトリと、その下のすべての場所（サブディレクトリ、その下のリポジトリ、worktree）に効きます。登録が重なるときは、深いほうが優先です。ただしリポジトリの中では、今の worktree の中に登録したもの、メインのリポジトリのルートを含む登録の順に、worktree の外の祖先（`~/.worktrees` や `~` など）の登録より先に当たります（worktree はリポジトリの外に置けるため）。リポジトリ自体が未登録でも、リポジトリを含む登録（メインのルートの祖先）があればそれが先で、どれも無いときだけ、worktree の外の祖先のうち深いものが使われます。

```nix
projects = [
  {
    path = "/Users/isseimoritawork/work/example";
    claude_config_dir = "~/.claude-accounts/example";
  }
];
```

生成される TOML では次の形になります。

```toml
[[projects]]
path = "/Users/isseimoritawork/work/example"
claude_config_dir = "~/.claude-accounts/example"
```

`home-manager switch` のとき、`claude_config_dir` のディレクトリを次の内容で用意します。既存のファイルは上書きしません。

- ディレクトリを権限 700 で作成する
- `CLAUDE.md` と `agents` を `~/.claude` へのシンボリックリンクにする
- `~/.claude/settings.json` があり、`settings.json` がまだない場合だけ、権限 600 でコピーする

アカウントごとに、初回だけ `/login` が必要です。次のように起動して一度ログインしてください。

```sh
CLAUDE_CONFIG_DIR=~/.claude-accounts/example claude
```

zsh の `claude` は関数で、`agentctl run-claude --cwd "$PWD" -- "$@"` を呼ぶだけです。`run-claude` はカレントディレクトリに対応するアカウントを解決し、その起動にだけ `CLAUDE_CONFIG_DIR` を渡します。プロジェクトに一致せず `claude.default_config_dir` も既定のままなら、`CLAUDE_CONFIG_DIR` は設定しません（設定すると、`~/.claude` でも Claude Code の Keychain の項目名と設定の場所が変わるため）。シェルで明示した `CLAUDE_CONFIG_DIR=… claude` は、プロジェクトの設定より優先します。

### コマンド

すべてのコマンドに共通の `--json` を付けると、結果と、エラーの `{"error":{"kind","message"}}` を JSON で返します（終了コードは 0 か 1 だけです）。`kind` は `not_found` / `refused` / `invalid` / `io` です。

| コマンド | 内容 |
| --- | --- |
| `run-claude [--cwd D] -- args` | アカウントを解決して `claude` に置き換わる。設定が読めなくても、既定のアカウントで起動する |
| `project add PATH [--config-dir D]` / `project remove PATH` / `project list` | 利用者が足すプロジェクト（`~/.config/agentctl/projects.toml`、Nix は触らない）。PATH はディレクトリで、正規のパスにして保存する。`--config-dir` を付けると、そのプロジェクトのアカウントになる。Nix が書いたものは `refused` で、変えられない |
| `projects` / `config` | プロジェクト（`source` は `nix` / `user`）とアカウント、設定の一覧 |

## nvw

`nvw` は git worktree を作成または開いて、そのディレクトリを Neovim で開くコマンドです。Home Manager の `home.packages` からインストールされます。

```sh
nvw <branch> [base-ref]
```

例:

```sh
nvw feature/example
nvw feature/example origin/main
```

`base-ref` を省略した場合は `HEAD` を使います。既に同名の worktree ディレクトリがある場合は作成せず、そのディレクトリをそのまま Neovim で開きます。

Neovim 内からは remote plugin 経由で同じ作成処理を呼び出せます。

```vim
:Nvw <branch> [base-ref]
:WorktreeCreate <branch>
```

`<leader>wc` も `:Nvw` と同じ Rust 実装を使います。remote plugin host は Home Manager が生成する `nvw-rplugin` から起動され、通常は直接実行しません。

worktree はメイン worktree の直下にある `.worktree` ディレクトリへ作成されます。branch 名の `/` や空白は `-` に置き換えられます。

```text
<main-worktree>/.worktree/<sanitized-branch>
```

branch が既に存在する場合:

```sh
git worktree add <worktree-path> <branch>
```

branch が存在しない場合:

```sh
git worktree add -b <branch> <worktree-path> <base-ref>
```

`.worktree/init.sh` がある場合は、worktree 作成後にそのディレクトリで実行します。init script には次の環境変数が渡されます。

```text
WORKTREE_MAIN_ROOT=<main-worktree>
WORKTREE_PATH=<worktree-path>
WORKTREE_BRANCH=<branch>
WORKTREE_BASE=<base-ref>
```

## nvim-git-changes

`nvim-git-changes` は Neovim の `:GitChangedFiles` 用 remote plugin です。`nvw` とは別の Rust crate として管理し、git の変更一覧取得、porcelain v2 の解析、`HEAD:<file>` の内容取得だけを担当します。

Neovim 側の Snacks picker、diff window、keymap は Lua 設定に残します。Rust 側は非同期 remote function として呼び出され、完了時に Lua の受信関数へ結果を返します。

```vim
:GitChangedFiles
:GitChangedFilesClose
```

`<leader>ge` も `:GitChangedFiles` と同じ表示を切り替えます。変更一覧では `M` / `A` / `D` / `R` / `??` の短い状態ラベルを表示し、rename は `old -> new` として扱います。

## Mermaid 図のインライン表示

Markdown バッファ内の mermaid コードブロックは、snacks.nvim の `image` モジュールで画像として展開表示されます（Markdown 自体のレンダリングは render-markdown.nvim が担当し、mermaid 部分だけ snacks.image が担います）。

表示には kitty graphics protocol に対応した外側のターミナル（Ghostty / kitty / WezTerm など）が必要です。iTerm2 や Terminal.app では画像は表示されません。

Terminal.app は herdr（tmux 相当の multiplexer）越しでも kitty graphics protocol に対応していないため、`modules/home/ghostty.nix` で Ghostty をインストールしています。`darwin-rebuild switch` 後、Ghostty.app は `~/Applications/Home Manager Apps` 以下に配置されます（home-manager の app 管理が copy 方式のため、シンボリックリンクではなく実体がコピーされます）。herdr は Ghostty の中で起動してください。

mermaid の描画には `mmdc`（mermaid-cli）を使い、内部で Google Chrome（`/Applications/Google Chrome.app/Contents/MacOS/Google Chrome`）を起動して PNG に変換します。別の Chromium/Chrome を使いたい場合は環境変数 `PUPPETEER_EXECUTABLE_PATH` で上書きできます。

セットアップ状態は `:checkhealth snacks` で確認できます。

mermaid をターミナル上で ASCII 表示したい場合は `leaf`（Rust 製の Markdown プレビューア）も導入しています。Markdown バッファで `<leader>ml` を押すと、右側のターミナル分割で `leaf -w <ファイル>`（watch モード）が開き、保存するたびに再描画されます。設定は `leaf --config` から変更できます。

## フォント設定

フォントは `modules/darwin/default.nix` の `fonts.packages` で管理します。現在は FiraCode Nerd Font と JetBrainsMono Nerd Font を入れています。

```nix
fonts.packages = with pkgs; [
  nerd-fonts.fira-code
  nerd-fonts.jetbrains-mono
];
```

フォントを追加したい場合は、このリストに package を追加してから `darwin-rebuild switch` を実行します。

Nix でフォントをインストールした後、実際に使うフォントは各アプリ側で選びます。macOS 標準機能ではシステム UI 全体のフォント変更は扱いません。

```text
Terminal.app:
設定 > プロファイル > テキスト > フォント > 変更 > FiraCode Nerd Font

iTerm2:
Settings > Profiles > Text > Font > FiraCode Nerd Font

VS Code:
Settings > Editor: Font Family に 'FiraCode Nerd Font' を追加

Ghostty:
programs.ghostty.settings の font-family / font-size で管理（modules/home/ghostty.nix）
JetBrainsMono Nerd Font 13.5pt。行間（adjust-cell-height）と余白を広げて GUI エディタに近い見た目にしている
```

## 参考

- [Nix download](https://nixos.org/download/)
- [nix-darwin README](https://github.com/nix-darwin/nix-darwin)
