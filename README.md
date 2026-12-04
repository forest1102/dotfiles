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

セッションのレイアウトは保存され（`session_serialization = true`）、あとから再開できます。Claude のペインは、`agentctl run-claude --cwd <dir> --then-shell` を、そのディレクトリで始まるコマンドのペインとして動かします。agentctl は Claude を、端末の前面のジョブとして（別のプロセスグループで）動かします。Zellij は前面のプロセスの名前（`claude`）で Claude のペインを見つけるためです。Claude が終わると（`Ctrl-c` など）、agentctl が自分をシェル（`zsh`）に置き換えるので、最後の画面が固まって残る（Enter で Claude が再実行される）ことはなく、同じペインが普通のシェルになります。agentctl の準備中（設定・git・Zellij への依頼）の `Ctrl-c` は無視され、Claude はそのまま起動します。起動した後の `Ctrl-c` は前面の Claude に届き、Claude だけが終わって、ペインはシェルになります。そのシェルを抜けると（`exit`）、ペインが閉じます。Claude の実行中は、シェルがないので `Ctrl-z`（一時停止）は効かず、すぐ再開されます。Claude が `SIGKILL` などで死んだときは、agentctl が端末の設定（raw モードなど）を起動前に戻し、代替画面などのモードも戻します。保存したセッションを再開したときも、Claude は自動では起動せず、Claude のペインは worktree で始まる普通のシェルとして復元されます。これは `agentctl run-claude` が、起動の前に `zellij action set-resurrect-command` で「`zsh`（Zellij の `default_shell` と同じ文字列）を worktree で起動する」と宣言しているためです（`pane-cwd record` も、worktree に移るたびに復元先のディレクトリを更新します）。シェルの名前は `agentLauncher.shell`（既定は `zsh`）で、`default_shell` と `AGENTCTL_SHELL` の両方に使われます。以前の設定で保存されたセッションには Claude の待機ペイン（コマンドのペイン）が残っているので、一度 `zellij delete-all-sessions` で消してください（`--force` を付けなければ、動いているセッションは止まりません）。今動いているセッションの、以前の作りのままの Claude のペインは、Claude を起動し直す（ペインを作り直す）まで、古い挙動のままです。Zellij のセッションを「グループ」、タブを「ワークスペース」として扱います。どのタブにも、左にサイドバー（上が `zellij-workspaces`、下が `agentctl-agents`）、下に 1 行のバーが付きます。エージェントの起動方法は [agentctl](#agentctl) を参照してください。

### キーバインド

herdr と同じ `ctrl+b` プレフィックス方式です。Zellij の既定のキー（`ctrl+p` / `ctrl+t` / `ctrl+n` / `ctrl+o` / `ctrl+s` / `ctrl+h` / `ctrl+g` など）は Neovim や Claude Code と衝突するため、`clear-defaults` で全て外しています。`ctrl+b` だけを Zellij が受け取り、次の 1 キーで操作します。`Esc` か `Enter` でプレフィックスを取り消せます。`ctrl+b ctrl+b` で `ctrl+b` そのものをアプリへ送ります。

| 操作 | キー（`ctrl+b` の後） |
| --- | --- |
| 右に分割 / 下に分割（Claude が今いる worktree に合わせて開く） | `v` / `-` |
| 右に分割 / 下に分割（Zellij 既定の開き方。フォーカス中のペインと同じ場所） | `V` / `_` |
| ペインの移動 | `h` `j` `k` `l` / 矢印 |
| ペインの入れ替え | `H` `J` `K` `L` |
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
| サイドバーの開閉（現在のタブ） | `b`（workspaces と agents の両方） |
| workspaces / agents にフォーカス | `s` / `a`（フォーカス中は `j` `k` `Enter`、`Esc` で戻る） |
| 新しい worktree（ブランチ名を尋ね、シェルのタブを開く） / 新しいグループ（セッション） | `G` / `o`（`o` は名前を尋ねる） |
| セッションマネージャー（グループ = セッションの切り替え） | `w` または `g` |
| デタッチ（起動したまま抜ける） | `q` |
| フローティングペインの表示切替 / ペインの浮動化 | `f` / `F` |
| レイアウトの切替 | `Space` |

herdr にあって Zellij に対応がないもの: 設定画面（herdr の `s`。Zellij では `s` を workspaces のフォーカスに使っています）、キー一覧（`?`）、設定の再読み込み（`R`、Zellij は設定ファイルの変更を自動で反映します）、コピーモードの範囲選択（`v` `y`、Zellij ではマウスのドラッグでコピーします）。herdr の「ワークスペース」と「タブ」はどちらも Zellij のタブに対応させています（Zellij のセッションを「グループ」として扱います）。herdr の worktree の操作は、サイドバーの木（グループ → リポジトリ → worktree → タブ）の上での作成と削除に対応します。

### サイドバーと下部のバー

サイドバーは 2 つの Zellij プラグイン（wasm）で、どちらも `modules/home/agent-launcher.nix` がビルドして `~/.config/zellij/plugins/` に置きます。レイアウトの枠は `agentctl layout --default` が作る唯一の KDL で、`modules/home/zellij.nix` がそれを `~/.config/zellij/layouts/workspace.kdl` にして、`default_layout "workspace"` で既定にします（`default` という名前は Zellij 組み込みのレイアウトと同じになり、セッションマネージャーが組み込みの方を選んでしまうため使いません）。

| プラグイン | 場所 | 役割 |
| --- | --- | --- |
| `zellij-workspaces` | 左の列の上 / 下のバー / セッションに 1 つの daemon | グループ（セッション）→ リポジトリ → worktree → タブの木（worktree の行は、そこでタブが開いている間だけ出る）。タブの切り替え・名前変更・閉じる・リポジトリでの新規タブ・worktree の作成と削除（メニューの `New worktree` / `Delete worktree`）。daemon はタブ名の自動付けと、閉じたときの移動 |
| `agentctl-agents` | 左の列の下 | Zellij の中で動いている Claude の一覧（`agentctl list`）と状態（作業中・許可待ち・待機）。`o` か先頭の `order:` の行で並べ方（grouped / priority）を切り替える。ペインへの移動・閉じる、worktree の削除、パスのクリックで Neovim を開く。その下に、shep が今動かしているもの（`shep ps --json` の feature のエージェントと実行。daemon は出さない）を `shep ↗` の見出しの下に並べる。見出しのクリック、shep の行のダブルクリックか `Enter` で、`shep tui` を浮動ペインで開く |

`zellij-workspaces` は agentctl に依存しません（agentctl の crate を使いません）。agentctl を呼ぶのは、worktree の置き場所を読む `agentctl config --cwd <dir> --json` だけで、agentctl が無い・失敗したときは既定の置き場所（`~/.worktrees/{repoName}/{name}`）で作ります。外のプログラムは `workspaces-badges` という pipe で、タブの印と下部のバーの右端の文字を出せます（`agentctl-agents` はこれでエージェントの件数を出しています）。

shep の一覧は、アクティブなタブの view が定期のタイマーで、10 秒に 1 回だけ `shep ps --json` で尋ねます（タブが前に出たときにはすぐには尋ねません）（shep は node の CLI で、1 回に 1 秒ほどかかるため。答えを待つのは 30 秒まで）。`shep` が Zellij から見つからない・失敗した・読めないときと、何も動いていないときは、shep の節ごと出しません（エラーのヒントも出しません）。

```sh
zellij pipe --name workspaces-badges -- '{"source":"agents","tabs":{"3":"●"},"bar":"2● 1!"}'
```

タブがどの worktree に属するかは、タブの最初のペインの cwd で決まります。Claude が EnterWorktree などで別のディレクトリに移ると、ペインのプロセスの cwd は変わらないので、外のプログラムが `workspaces-cwd` という pipe でそのペインの cwd を知らせます（`agentctl pane-cwd record` / `forget` と、Claude が終わったときの `agentctl run-claude --then-shell` と zsh の `claude` 関数が送ります。`claude` 関数は、外側の Claude の Bash ツールの中で起動したとき（`AGENTCTL_PANE_CWD_HOOKED` が同じセッションとペインを指すとき）は、外側の知らせを取り消さないよう送りません）。知らされた cwd はプロセスの cwd より優先され、タブは Claude が今いる worktree の下に移ります（`"cwd": null` で取り消すと元に戻ります）。

```sh
zellij pipe --name workspaces-cwd -- '{"pane":7,"cwd":"/Users/me/.worktrees/repo/feature-x"}'
```

worktree の作成は、リポジトリ / worktree の行のメニューの `New worktree` か `ctrl+b G` で、ブランチ名を尋ねます。そのブランチがすでに worktree にあればそこでタブを開き、ローカルか origin にあればチェックアウトし、なければ今のチェックアウトの HEAD から作ります。置き場所は agentctl の設定 `worktree.path`（既定は `~/.worktrees/{repoName}/{name}`）で、Claude は起動せずシェルのタブだけを開きます。削除は worktree の行か、worktree の中のタブの `Delete worktree` で、確認のあと `git worktree remove` を実行します。変更や untracked のファイルがあって git が断ったときは、もう一度確認してから `--force` します。確認のあと（`--force` の前にも）今のセッションのペインの cwd を問い、消せたら、cwd（知らされた値があればそれ）がその worktree の中にあるペインだけを閉じます（浮いているペインも閉じます）。ブランチは消さず、メインのチェックアウトには削除を出しません。`claude -w` などの Claude Code 自身の worktree は `<repo>/.claude/worktrees/<name>` のままで、知らされた cwd によって同じ木に正しく出ます。

下部のバーは Zellij の status-bar ではなく、`zellij-workspaces` の `mode "bar"` で描いています。左に現在の入力モード（NORMAL / PREFIX / RESIZE / SCROLL など）、中央にそのモードで使えるキー、右にグループ名とバッジの文字を出します。キーは Zellij の実際のキー割り当てから作るので、`zellij.nix` の `keybinds` を変えれば自動で追従します。

### Zellij のバージョンとサイドバープラグイン

Zellij 本体は、他のパッケージと同じ `nixpkgs`（`nixpkgs-unstable`）から取得しています。agentctl とプラグインは、他の crate と同じルートの Cargo workspace（`Cargo.lock` も `target/` も共通）にあり、プラグイン（`zellij-workspaces`、`agentctl-agents`）は `zellij-tile = "0.46"` でビルドします。動作を確かめたのは、ホストの Zellij 0.46.0 と、`Cargo.lock` に記録された zellij-tile 0.46.x の組み合わせです。Zellij を上げたら、下の手順でプラグインも更新して、動作を確かめてください。

更新するときは次を実行します。

```sh
nix flake update nixpkgs
cargo update -p zellij-tile
```

`nixpkgs` を上げると Zellij 以外のパッケージもまとめて上がります。

アップグレード後は、古い Zellij のセッションを起動したままにせず、`zellij kill-all-sessions` などで終了してから開き直してください。

## agentctl

`agentctl` は、Zellij の中で動いている Claude を一覧し（ペインで動いているコマンドと画面から状態を判定する）、git worktree を作って Claude を起動するコマンドです。Home Manager の `home.packages` からインストールされます（定義は `modules/home/agent-launcher.nix`）。

agentctl のテストは `darwin-rebuild` や `home-manager switch` のたびには走らせません。`nix flake check --impure` で走らせます（手元で走らせるときは `cargo test -p agentctl` を使います）。

設定ファイルは `~/.config/agentctl/config.toml` に置かれます。`config.toml` は無いときだけ、`modules/home/agent-launcher.nix` の `settings` から作ります。そのあとは直接編集します。Nix の `settings` を変えても既存のファイルには効きません（効かせたいときは、ファイルを消してから切り替えます）。以前の Nix ストアへのシンボリックリンクは、普通のファイルに置き換わります。

worktree の置き場所（`worktree.path`）の既定は、この dotfiles では `~/.worktrees/{repoName}/{name}` です。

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

Zellij のペインの中（`ZELLIJ_SESSION_NAME` と `ZELLIJ_PANE_ID` がある）では、`run-claude` は `claude` に `--settings '<JSON>'` で hooks を足します（利用者の `settings.json` の hooks とは併合されます）。起動の前に、そのペインが保存したセッションの再開で「`zsh` を、そのディレクトリで起動する」ペインになるよう Zellij に頼みます（`zellij action set-resurrect-command`。失敗しても Claude は起動します。入れ子の `claude` では頼みません）。hooks は `agentctl pane-cwd record` / `forget` を呼び、Claude が今いるディレクトリを記録します（EnterWorktree などで worktree に移っても、ペインのプロセスの cwd は変わらないため）。記録は `ctrl+b v` / `-` が、新しいペインを Claude の worktree で開くために使います。利用者が自分で `--settings` を渡したときは hooks を足さず（重ねた場合の扱いを確かめていないため）、そのペインの古い記録を消してから起動します。その場合 `v` / `-` は記録を使わず、フォーカス中のペインの cwd で開きます。hooks を付けた `claude` は、環境変数 `AGENTCTL_PANE_CWD_HOOKED=<セッション>/<ペイン ID>` を付けて起動します。その Claude の Bash ツールなどから入れ子で `claude` を起動しても（同じセッションとペインのときだけ）hooks を重ねず、外側の記録を上書きして消さないためです。値は新しく作ったセッションなどにも引き継がれますが、セッションとペインが違うので効きません（`group new` は、作るセッションの環境から外します）。

### コマンド

すべてのコマンドに共通の `--json` を付けると、結果と、エラーの `{"error":{"kind","message","files"?}}` を JSON で返します（終了コードは 0 か 1 だけです）。`kind` は `not_found` / `refused` / `dirty` / `unmerged` / `not_in_zellij` / `invalid` / `io` です。

| コマンド | 内容 |
| --- | --- |
| `list` | Zellij の全セッションで動いている Claude のペインと状態（`working` / `blocked` / `idle` / `unknown`）。状態の判定の規則は `~/.config/agentctl/detect.toml` で置き換えられる |
| `launch --target new\|child --branch B [--cwd D] [--base R] [--focus]` | worktree を作り、新しい Zellij タブで Claude と Neovim を起動する。置き場所は設定の `worktree.path`（agentctl の既定は `{repo}/.claude/worktrees/{name}`、この dotfiles の設定では `~/.worktrees/{repoName}/{name}`） |
| `workspace --repo R [--focus]` | ディレクトリを Claude 付きの新しいタブで開く |
| `run-claude [--cwd D] [--then-shell] -- args` | アカウントを解決して `claude` に置き換わる。`--then-shell` は、Claude を端末の前面のジョブとして動かし、終わったら `$AGENTCTL_SHELL` に置き換わる（レイアウトのペインが使う。zsh の `claude` 関数は付けず、今までどおり置き換わる）。Zellij の中では、cwd を記録する hooks と、復元先の宣言も足す（下の説明）。`--then-shell` は Claude が終わったとき、`workspaces-cwd` の知らせを取り消す（zsh の `claude` 関数は、`run-claude` が戻ったあとに自分で取り消す） |
| `new-pane --direction right\|down [--pane N] [--session S] [--fallback-cwd D]` | ペイン N（フォーカス中の端末）を分けて、新しい端末ペインを開く。N が今 Claude を動かしていて、記録したディレクトリが残っていればそこで、なければ `--fallback-cwd`、それも無ければ Zellij の既定で開く（`ctrl+b v` / `-` が `agentctl-agents` 経由で呼ぶ） |
| `pane-cwd record` / `pane-cwd forget` | Claude Code の hook 用（`run-claude` が足す）。`record` は、標準入力の hook の JSON の `cwd`（`CwdChanged` は `new_cwd`）を、このペインの記録にし、保存したセッションの復元先のディレクトリも更新する。`forget` は自分のセッションの記録を消す（復元先は消さない）。Claude を止める終了コード 2 は返さない（失敗しても Claude は止まらない）。Zellij の中では、サイドバーに cwd を知らせる pipe `workspaces-cwd` も送る（`forget` は取り消し） |
| `remove --path P [--force] [--delete-branch]` | worktree を消し、その中のペインを閉じる。未コミットの変更（`dirty`）やマージされていないブランチ（`unmerged`）があれば断る |
| `status-check --path P` | `remove` の前に、未コミットのファイルとマージ状況を調べる |
| `open --path P[:L[:C]] [--cwd D]` | そのファイルを持つ worktree の Neovim（`launch` が `--listen` で起動したもの）で開く |
| `group new NAME [--cwd D] [--switch]` | グループ（Zellij のセッション）を、画面を開かずに作る（レイアウトは `workspace`）。`--switch` は、Zellij の中から今のクライアントをそのグループへ移す。名前が空・重複・`-` 始まり・`/` を含むときは `invalid` |
| `group list` | グループの一覧（現在か、終了済みか、エージェントの数: working / blocked / total）。終了済みのセッションは、保存したレイアウトから再開できるもの（`session_serialization = true`）。再開すると Claude のペインは、worktree で始まる普通のシェルになる |
| `group remove NAME [--force]` | グループを消す（セッションを止めて削除する）。動いているエージェントがあるか、現在のグループなら、`--force` がないと `refused`（エージェントの一覧を `files` に入れる） |
| `project add PATH [--config-dir D]` / `project remove PATH` / `project list` | 利用者が足すプロジェクト（`~/.config/agentctl/projects.toml`、Nix は触らない）。PATH はディレクトリで、正規のパスにして保存する。`--config-dir` を付けると、そのプロジェクトのアカウントになる。Nix が書いたものは `refused` で、変えられない |
| `projects` / `config` | プロジェクト（`source` は `nix` / `user`）とアカウント、設定の一覧 |
| `layout --default` | セッションの既定のレイアウト（KDL）を出力する |

Claude の一覧は、記録を持たずに毎回 Zellij のペインから見つけます。持つ記録は、Claude が今いるディレクトリだけです。`${XDG_STATE_HOME:-~/.local/state}/agentctl/panes/<セッション名>/<ペイン ID>` に、`{"cwd": "/…", "session_id": "…"}`（`session_id` は Claude のセッション。別のセッションの終わりで消さないため）の JSON で書きます。セッションの終わり（SessionEnd）で消しますが、異常終了では残ることがあります。`new-pane` は、そのペインが今 Claude を動かしていて、ディレクトリが残っているときだけ使うので、古い記録を拾うことはありません。

既知の制約:

- 記録はセッション名ごとに置くので、セッションの名前を変えたあとは、すでに動いている Claude では `v` / `-` が記録を見つけられず、フォーカス中のペインの cwd（fallback）で開きます（Claude を起動し直すと、新しい名前で記録します）。復元先の登録も、名前を変えたセッションでは外れることがあります。
- Claude が `--then-shell` のペインで終わると、agentctl は、そのペインの復元先の宣言を消してからシェルになります（`zellij action set-resurrect-command --clear`。失敗しても続けます）。そのため、終わったあとのシェルは、Zellij が検出したシェル（`default_shell` と一致するので素のペイン）と、実際の cwd で保存されます。`--then-shell` を使わないペイン（zsh の `claude` 関数など）の `forget`（SessionEnd）は、復元先を消しません。
- 以前のレイアウトのコマンドのペイン（Claude が `command="claude"` として動いているもの）は、起動し直すまで古い挙動のままです。

サイドバーのプラグインの場所は `AGENTCTL_WORKSPACES_WASM` / `AGENTCTL_AGENTS_WASM` で、`agent-launcher.nix` が `~/.config/zellij/plugins/` 以下の固定のパスを設定します。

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
