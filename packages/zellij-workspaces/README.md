# zellij-workspaces

Zellij のタブを「セッション（group）→ リポジトリ → タブ」の木で見せるサイドバー。

## モード

`load_plugins` やレイアウトの `plugin` で `mode` を設定する。

| mode | 役割 |
| --- | --- |
| `view`（既定） | 左のサイドバー。group・リポジトリ・タブの木。タブの切り替え、名前変更、閉じる、リポジトリでの新規タブ、新しい group |
| `daemon` | セッションに 1 つ、画面なし。タブ名の自動付け、閉じたときの移動（最近使った順）、リポジトリの判定と view への配布 |
| `bar` | 下の 1 行。モード名、そのモードのキー、右端にセッション名とバッジの文字 |
| `popup` | 右クリックで view が開く浮動メニュー（内部用） |

リポジトリは、各タブの最初の端末ペインの cwd から `git rev-parse --git-common-dir` で求めた、メインのリポジトリのルート（worktree でも本体）。

## 新しい group

名前を入力する（初期値はアクティブなタブのリポジトリのディレクトリ名）。同じ名前のセッションがあればそこへ移り、なければアクティブなタブのリポジトリを cwd にして、レイアウトでセッションを作って移る。

| 設定 | 意味 |
| --- | --- |
| `layout` | 新しいセッションのレイアウト名。既定は `workspace` |

## キー操作の受け口

keybind から `MessagePlugin` で view に送る。同じ URL・同じ設定のすべての view に届き、アクティブなタブの view だけが動く。

```kdl
MessagePlugin "file:~/.config/zellij/plugins/zellij-workspaces.wasm" {
    name "keybind"
    payload "collapse"   // 畳む / 戻す。"focus" で一時的にフォーカスを借りる
    mode "view"
}
```

## バッジ API（`workspaces-badges`）

外のプログラムが、タブの印とバーの右端の文字を出すための pipe。plugin id を指定して送るか、`zellij pipe` で送る。

```sh
zellij pipe --name workspaces-badges -- '{"source":"agents","tabs":{"3":"●"},"bar":"2● 1!"}'
```

payload は JSON。

| フィールド | 型 | 意味 |
| --- | --- | --- |
| `source` | 文字列 | 送り主の名前。この単位で最新の内容に置き換わる |
| `tabs` | `{"<tab_id>": "<印>"}` | タブ名の後ろに出す印。タブ id は Zellij のタブ id |
| `bar` | 文字列 | バーの右端（セッション名の後ろ）に出す文字 |

- 同じ `source` からは最新のメッセージだけが有効になる（差分ではなく全体の置き換え）。
- `tabs` と `bar` がどちらも空なら、その `source` の分を消す。
- 複数の `source` がある場合、タブの印は `source` の名前順につなげ、バーの文字は空白で区切ってつなげる。
- 存在しないタブ id は無視する。読めない JSON は捨てる。

## ビルド

```sh
cargo test
cargo build --release --target wasm32-wasip1
```
