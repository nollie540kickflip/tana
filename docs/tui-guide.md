# TUI 操作ガイド

`filelist` は、Tokyo Night テーマ（Ratatui）のインタラクティブな TUI（ターミナル UI）を備えています。設定入力からリアルタイム進捗、フォルダ別容量サマリーの確認までを端末上で完結できます。

---

## 1. 起動方法と動作要件

```powershell
# 引数なしで TUI を起動
.\filelist.exe

# 初期値をプリフィルして TUI を起動
.\filelist.exe --tui C:\Work\ShareData -o D:\reports\share.csv --jobs 8
```

- **対象フォルダを直接指定した場合**（`--tui` なし）は、従来の CLI モードとして実行されます。
- **対話的ターミナル（TTY）が必要**: パイプやリダイレクト等の非 TTY 環境で引数なし / `--tui` 起動すると、ハングせずエラーメッセージを表示して終了コード `1` で終了します。
- **ターミナルサイズ**: 最小 `72×20` 文字（推奨 `120×36` 以上）。最小サイズ未満の場合はリサイズ案内が表示されます。

---

## 2. 画面遷移

```mermaid
stateDiagram-v2
    [*] --> Config : filelist / filelist --tui
    Config --> Running : [F5 / Ctrl+S] Start Scan
    Config --> [*] : [Esc / Ctrl+C] Quit

    Running --> Results : Scan Completed
    Running --> Config : [c / Ctrl+C] Abort → [Enter / Esc]

    Results --> Config : [n] New Scan
    Results --> [*] : [q] Quit
```

---

## 3. 各画面の使い方とショートカットキー

### 画面 1: Inventory Configuration（設定フォーム）

左ペインで棚卸し条件を入力し、右ペインで**出力予定パス（Output Preview）**と**リアルタイムバリデーション（Validation）**を確認できます。

| 項目 | 説明 |
| --- | --- |
| **TARGET FOLDER \*** | 棚卸し対象のフォルダパス（必須）。存在・ディレクトリ判定をリアルタイム検証 |
| **OUTPUT CSV PATH** | 出力 CSV パス（省略時は `inventory_YYYYMMDD_HHMMSS.csv`） |
| **WORKER JOBS** | 並列ワーカー数（`1`〜`1024`、既定 `4`） |
| **MAX DEPTH** | 探索する最大階層（`1` 以上、省略時は無制限） |
| **Deterministic Sort** | 単一スレッドで名前順・深さ優先の決定的な順序で出力（`--sort`） |
| **Absolute Paths** | 相対パスではなく絶対パスで出力（`--absolute`） |
| **No Summary CSV** | フォルダサマリー CSV（`*_folders.csv`）を生成しない（`--no-summary`） |
| **EXCLUDE PATTERNS** | 除外パターンを 1 行 1 パターンで記述（`#` 行はコメント扱い） |
| **EXCLUDE FILES** | 除外パターン一覧ファイルのパスを 1 行 1 パス（またはカンマ区切り）で指定 |

**ショートカットキー**:

| キー | 動作 |
| --- | --- |
| `Tab` / `Shift+Tab` | 次／前のフィールドへ移動（単一行入力では `↑` / `↓` も可） |
| `Space` / `Enter` | チェックボックスの ON/OFF 切替（複数行入力での `Enter` は改行） |
| `F5` / `Ctrl+S` | バリデーション通過後に棚卸しを開始 |
| `Ctrl+R` | フォームを初期値にリセット |
| `Esc` / `Ctrl+C` | アプリを終了 |

---

### 画面 2: Batch Progress（リアルタイム進捗）

探索の進行状況をリアルタイムで可視化します。

- **上段ステータス**: スピナー、対象パス、経過時間、進捗バー、スループット（`items/s`）、ワーカー数、現在探索中のフォルダ。
- **中段左（Execution Pipeline）**: 4 段階（1. 検証・除外構築 → 2. 探索＆明細 CSV 書き出し → 3. サマリー集計 → 4. 原子リネーム確定）の進行状況と所要時間。
- **中段右（Live Counters）**: `FILES`（＋リンク数）、`FOLDERS`（＋除外数）、`TOTAL SIZE`、`ERRORS` の 4 カード。
- **下段（Live Stream Output）**: 開始・ステージ遷移・エラー発生のタイムスタンプ付きログ。

**ショートカットキー**:

| キー | 動作 |
| --- | --- |
| `f` | ログストリームの「エラーのみ表示」ON/OFF 切替 |
| `c` / `Ctrl+C` | 探索を安全に中断（一時ファイルを自動削除） |
| `Enter` / `Esc` | 中断または致命的エラー発生時に設定画面へ戻る |
| `q` | 実行中なら中断したうえでアプリを終了 |

---

### 画面 3: Results Explorer（結果データグリッド）

棚卸し完了後、生成された CSV を Excel で開く前に端末上で容量分布やエラー内容を確認できます。

- **タブ**:
  - `[1] Folders`: フォルダ別容量サマリー（既定は配下合計サイズ降順）
  - `[2] Errors`: アクセス拒否などのエラー一覧
  - `[3] Output CSVs`: 出力された明細 CSV・サマリー CSV・エラー CSV のパス一覧
- **下部インスペクタ（Selection Metadata）**: 選択中フォルダのフルパス、配下合計／直下合計の正確なバイト数、最新更新日時、全体に占める容量比率ゲージを表示。

**ショートカットキー**:

| キー | 動作 |
| --- | --- |
| `j` / `k` / `↑` / `↓` | 行を 1 行移動 |
| `PageUp` / `PageDown` | 10 行単位で移動 |
| `g` / `Home`、`G` / `End` | 先頭／末尾へ移動 |
| `1` / `2` / `3` | タブ切替（Folders / Errors / Output CSVs） |
| `/` | パス部分一致フィルタ入力を開始（`Enter` で確定、`Esc` でクリア） |
| `s` | ソート順切替（`SIZE ↓` → `FILES ↓` → `PATH ↑` → `ERRORS ↓`） |
| `n` | 設定画面へ戻り、新しい条件で再スキャン |
| `q` / `Ctrl+C` | アプリを終了 |

---

## 4. 大規模フォルダでのメモリ保護

数百万ファイル規模のファイルサーバーでも省メモリで動作するよう、TUI 上では**フォルダサマリーとエラー一覧のみ**をメモリに保持します（全ファイルの明細行はストリーミングで直接明細 CSV へ書き出します）。

- **ライブログ**: 最新 `500` 件のリングバッファ
- **エラー一覧（画面表示）**: 最大 `10,000` 件でキャップ（超過時はタイトルに注記を表示）。**エラー CSV（`*_errors.csv`）には上限なく全件書き出されます**。

---

← [README に戻る](../README.md) | 次へ: [CLI・CSV リファレンス](cli-reference.md)
