# wt-launcher

セッションの最初のプロンプトを送る前に、入力欄の上の行で「新しい git worktree を作ってそこで続けるか、いまの場所で続けるか」を選ぶ Claude Code mod。Claude Code だけに依存する（git は `$.process.run` で呼ぶ）。

## 役割

- 行は `Worktree: [Continue here ▾]`（ホットキー `w`、押すたびに `Create worktree` と `Continue here` が入れ替わる）。初期値は設定 `worktree_default`。`Create worktree` を選んでいる間は、フッターに `→ worktree` が出る。
- `Create worktree` を選んでいる間だけ、同じ行に `Base: [名前 ▾]`（ホットキー `b`）が出る。新しいブランチの起点で、初期値は設定 `worktree_base`。
  - 押すと一覧（`Select`）が開き、もう一度押すと閉じる。並びは、既定、いまの HEAD（`HEAD (ブランチ名)`、detached ならコミット名）、ローカルのブランチ、リモートの追跡ブランチ（`origin/HEAD` は除く）。ローカルとリモートはそれぞれ最近のコミット順の上位 20 件まで（絞り込みの入力は付けていない）。`default-branch` は `origin/HEAD` の指す実際の名前（`origin/main` など）、無ければ `main` / `master` に直して一覧の先頭に出す。
  - 一覧は `b` を最初に押したときに `git for-each-ref` などで 1 回だけ読み、描画のたびには git を呼ばない（読み込み中の Promise は共有する）。読むまでボタンの名前は設定の値（`default-branch` など）のまま。git が動かない・時間切れのときは、既定だけの一覧になり、帯は消えず、次に `b` を押したときに読み直す。読み込み中に帯が出し直されたら、その結果は捨てる。
  - 一覧が開くと、キーをそこへ向けるよう頼む（`$.ui.focus`、待たない。実機では未確認）。`w` と `b` は `Button` の `hotkey` で、押したときに帯がキーを持っていなければ頼みは断られうる。その場合は Tab で一覧へ移る。一覧は、送信、`Worktree` の切り替え、人がリングを一覧と `Base` のボタン以外へ移したとき（移り先の要素が無いエンジンの停止点も含む）に閉じる。プラグイン自身の `$.ui.focus` では閉じない。Esc でプロンプトへ戻るだけのときは閉じないので、もう一度 `b` で閉じる。
  - 選ばなければ従来どおり `worktree_base` から解決する。選んだ起点が送信までに無くなっていたら、他の失敗と同じく作ったものを残さず理由を行に出す。`Continue here` に戻すとボタンも一覧も消える（選んだ値は覚えている）。
- 行を出すのは、描画の時点で次の全部が成り立つときだけ。そのセッションの最初のプロンプトの前（`$.session.turns() === 0`）、この mod がまだ処理していない、git のリポジトリの中（linked worktree の中でもよい）、`hasSurvey` でない。出すと決めたものは `register` のクロージャ（`memo.offered`）に覚え、送信はこれだけを見る。描画の中では状態を書けないため、`$.state` ではない。
- 送信（`prompt.submit`）で対象になるのは、人が入力欄から送った文だけ（コマンド、メタ、composer 以外は素通し）。対象の最初の送信で処理済みにする（`Continue here` でも）。以後は何もしない。例外は素通しで、送信は止めない（fail open）。
- `Create worktree` のとき、同じ送信の中で次を順に行う。
  1. ブランチ名を作る（`generation_model` で `{ branch }` を生成。失敗したら日付とプロンプトの先頭から決める。どちらも `branch_prefix` を付け、`git check-ref-format --branch` で確かめ、既存のブランチと重なれば `-2`, `-3` … を付ける）。
  2. `worktree_path` を展開する。すでにあるパスなら失敗。
  3. 起点を決める（`Base` を選んでいればその値、選んでいなければ `worktree_base` から）。
  4. `git worktree add --no-track -b <branch> -- <path> <base>`（リモートの追跡ブランチから作っても upstream は付けない）。
  5. `EnterWorktree`（`path`）でセッションを移す。
  6. プロンプトをそのまま流す。
  どこかで失敗したら、作った worktree とブランチを消し、処理済みの印を戻して行を出し直し、理由を行に出して、プロンプトを入力欄に戻す（`{ drop }`）。

## 設定

Claude Code の `userConfig`（`/config` か `pluginConfigs`）で設定する。既定は `hooks/core/config.ts` の 1 か所にある。`worktree_default` だけは、`options` を持つ項目に既定が必須なため `plugin.json` にも `default` を書いている（`core/config.ts` と同じ値にする）。知らない値と型の違う値は、下の層の値に倒す。

| キー | 既定 | 意味 |
|---|---|---|
| `worktree_path` | `{repo}/.claude/worktrees/{name}` | 作る場所。`{repo}`（main の worktree のルート）、`{repoName}`、`{branch}`、`{name}`（ブランチの `/` を `-` にしたもの）、先頭の `~` を展開する。相対パスは `{repo}` からの相対。他の `{…}` を含む値は無効 |
| `worktree_base` | `default-branch` | 新しいブランチの起点。`default-branch`（`origin/HEAD`、無ければローカルの `main`、`master`）、`head`（セッションのいる worktree の `HEAD`）、任意の ref（`git rev-parse --verify` で確かめる）。`-` で始まる値は無効 |
| `worktree_default` | `continue` | 行の初期値（`continue` / `create`） |
| `branch_prefix` | 空 | 生成した名前の前に付ける（例 `feat/`）。`-` で始まる値は無効 |
| `branch_instructions` | 空 | 名前を生成するプロンプトに足す文 |
| `generation_model` | `haiku` | 名前の生成に使うモデル |

## プロジェクトごとの設定

`<repo>/.claude/wt-launcher.json` に同じキーを書くと、ユーザー設定の上に重なる（既定 < ユーザー設定 < プロジェクト）。

```json
{
  "worktree_path": "{repo}/.wt/{name}",
  "worktree_base": "develop",
  "branch_prefix": "feat/"
}
```

- 信頼できないリポジトリが書けるファイルなので、`worktree_path` は展開した結果が `{repo}` の中に収まるときだけ採用する。`..`、絶対パス、`~` で外に出る値は無視し、行に警告を出す。
- JSON のオブジェクトでないファイルは無視し、行に警告を出す。

## 読み込み

Nix ストアではなくリポジトリのチェックアウトを `CLAUDE_CODE_PLUGIN_DIRS` で指す（エンジンが `.claude-plugin/types/` を書き込むため）。

```sh
CLAUDE_CODE_PLUGIN_DIRS=$PWD/modules/home/ai-agents/claude/mods/wt-launcher claude
```

## テスト

```sh
claude plugin validate modules/home/ai-agents/claude/mods/wt-launcher
claude plugin test modules/home/ai-agents/claude/mods/wt-launcher
node --experimental-strip-types modules/home/ai-agents/claude/mods/wt-launcher/scripts/git-contract.ts   # 本物の git に contract を当てる
```

## 層

依存の向きは presentation → core、infrastructure → core。presentation は組み立て役として infrastructure の `divert.ts`（`$` を呼ぶ関数）も import する。core はどちらも `claude-code` も import しない。

| 層 | ファイル | 役割 |
|---|---|---|
| presentation | `hooks/presentation/band.tsx`、`register.tsx` | 帯の描画とボタン、イベントのつなぎ込み |
| core | `hooks/core/{config,worktree,naming,bases,create,flow,plan}.ts` | 設定の重ね方、パス・ブランチ名、起点の候補、作成の手順と失敗時の後始末（`create.ts`）、送信の状態遷移（`flow.ts`） |
| infrastructure | `hooks/infrastructure/divert.ts` | `$.process`・`$.tool`・`$.fs`・`$.model`・`$.session` と状態の atom |

core の手順は generator で、外へ頼みたいこと（git、モデル、EnterWorktree、状態の保存）を `Op` として yield し、infrastructure が `$` で行って答えを返す。失敗は generator の中へ投げ返すので、戻す処理も core にある。`git worktree add` が途中で失敗すると本物の git は `-b` のブランチを残すことがあるため、add を始めたあとの失敗では、残っていればそのブランチも消す（置き場所は他者のものかもしれないので消さない）。add が `a branch named … already exists` で断ったときは、他者が先に作ったブランチなので消さない。ブランチ名の重なりは大文字小文字を区別せずに比べ（macOS の既定のファイルシステムでは `Fix/Login` と `fix/login` が同じ ref になる）、決めた名前は git にも聞いて確かめる。git は `LC_ALL=C` で呼び、`worktree add` だけ長めの時間切れ（10 分）にする。失敗の理由は、`fatal:` か `error:` で始まる最後の行から終わりまで。

## テスト

`x.ts` と `x.test.ts` は 1 対 1。例外は、型と `ask` だけの `core/plan.ts`（テストなし）、contract そのものである `git-contract.ts`（`infrastructure/divert.test.ts` が偽物に当てる）、`register.tsx` の薄いつなぎ（`register.test.tsx` は例外のときに入力を止めないことと、送信を通した 1 本の流れ）。土台は `hooks/testkit.tsx`（偽の git の `FakeGit`、偽の `$`）と `hooks/gen.ts`（`forAll`）。

- core の純粋な関数（`config`、`worktree`、`naming`、`bases`）: `forAll` の性質と決まった入力の例。
- core の手順（`create`）: 偽の世界で最後まで動かし、失敗したら何も残らないことを性質で確かめる。
- core の状態遷移（`flow`）: 帯の描画・切り替え・Base の選択・送信（失敗つき）の列を、参照モデルと突き合わせる。操作・モデル・不変条件はファイルの先頭に書いてある。
- 境界の contract: git の結果の形は `hooks/git-contract.ts` の関数（どの実装も満たすべきもの）で、`infrastructure/divert.test.ts` が `FakeGit` に当て、`node --experimental-strip-types scripts/git-contract.ts` が本物の一時リポジトリに当てる（`claude plugin test` の中では git を動かせないため、手元で動かす）。後半は `$` 越しの実行・保存・設定の読み込み・後始末の cwd。
- presentation（`band`、`register`）: 帯の描画（出る・出ない、選択、Base、警告と失敗の表示）と、例外のときに入力を止めないこと。
