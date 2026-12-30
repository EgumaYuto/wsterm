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
- `view.rs`, `input.rs`: 描画と入力
- `app.rs`: サイドバーとショートカット
