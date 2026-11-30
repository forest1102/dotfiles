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

## tmux

tmux のステータスバーは画面上部に二段で表示されます。上段にはセッション一覧と日時、下段には現在のセッションにあるウィンドウ一覧が並びます。現在選択しているセッションとウィンドウは反転・太字で表示されます。

セッション名またはウィンドウ名をクリックすると、その項目へ移動できます。マウス操作を含む設定は Home Manager で管理しているため、変更は次のコマンドで反映します。

```sh
home-manager switch --flake .#default --impure
```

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

フォントは `modules/darwin/default.nix` の `fonts.packages` で管理します。現在は FiraCode Nerd Font を入れています。

```nix
fonts.packages = with pkgs; [
  nerd-fonts.fira-code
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
Terminal.app と同じ FiraCode Nerd Font 12pt
```

## 参考

- [Nix download](https://nixos.org/download/)
- [nix-darwin README](https://github.com/nix-darwin/nix-darwin)
