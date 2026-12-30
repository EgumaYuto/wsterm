# wsterm

Claude Code と並行作業するための macOS 用ターミナル。

```sh
mise install
mise exec -- cargo run --release
```

## Workspace の自動作成

- 新規ターミナル (⌘T) を開くと、Workspace が 1 つ作られる。
- タブが複数ある Workspace で `claude` を起動すると、そのタブが専用の Workspace に移る。
- 名前は Git リポジトリ名とブランチ名から決まる。手動でつけた名前が優先される。

## 復元

起動すると、前回の Workspace、タブ、名前、作業ディレクトリ、文字サイズを復元する。
シェルは新しく起動する。画面の内容は残らず、Claude Code も自動では起動しない (`claude --continue` で会話を続けられる)。

- 保存先は `~/Library/Application Support/wsterm/state.json`。
- wsterm を 2 つ以上起動した場合、復元と保存をするのは最初の 1 つだけ。

## ショートカット

| キー | 動作 |
|---|---|
| ⌘T | 新規ターミナル (新しい Workspace) |
| ⌘D | 今の Workspace にタブを追加 |
| ⌘W | 閉じる (Claude Code の実行中は 2 回) |
| ⌘R / ダブルクリック | Workspace の名前を変更 |
| ⇧⌘R / ダブルクリック | Agent の名前を変更 |
| ⌘1–9, ⇧⌘[ / ⇧⌘] | Workspace を切り替え |
| ⌘+ / ⌘- | 文字サイズ |
| ⇧Enter | Claude Code で改行 |

## 構成

- `model.rs`: Workspace / Agent のルール
- `process.rs`: 前面プロセスから Claude Code と cwd を検出
- `session.rs`: PTY と端末エミュレーション (`alacritty_terminal`)
- `state.rs`: Workspace の保存と復元
- `view.rs`, `input.rs`: 描画と入力
- `app.rs`: サイドバーとショートカット
