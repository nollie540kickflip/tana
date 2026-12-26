# 開発者ガイド（アーキテクチャ・デザイン・ビルド）

`tana` の内部構成、TUI と探索エンジンの連携設計、Penpot デザインシステム対応、およびビルド・テスト手順をまとめています。

---

## 1. アーキテクチャとモジュール構成

```mermaid
flowchart TB
    MAIN["src/main.rs<br/>エントリポイント・共通検証"]
    CLI["src/cli.rs<br/>引数パーサ (Run / Tui / Help)"]
    TUI["src/tui/<br/>Ratatui TUI (theme / state / runner / views)"]
    WALK["src/walker.rs<br/>並列 / ソート探索・バッチ送信・WalkEvent"]
    SUM["src/summary.rs<br/>フォルダ別集計・ボトムアップ伝播"]
    CSV["src/csv_writer.rs<br/>UTF-8 BOM / CRLF / 原子リネーム書き出し"]
    FLT["src/filter.rs<br/>ワイルドカード除外フィルタ"]
    PLAT["src/platform/<br/>Windows (FindFirstFileExW) / Unix 抽象化"]
    PATH["src/path_util.rs<br/>パス正規化・派生名・自己除外"]

    MAIN --> CLI
    MAIN --> TUI
    MAIN --> WALK
    TUI --> WALK
    WALK --> SUM
    WALK --> CSV
    WALK --> FLT
    WALK --> PLAT
    WALK --> PATH
```

| ファイル / ディレクトリ | 責務 |
| --- | --- |
| `src/main.rs` | CLI / TUI のディスパッチ、出力パス検証、自己除外セット構築、サイズ表記整形 |
| `src/cli.rs` | `OsString` ベースの引数解析（`CliAction::Run` / `CliAction::Tui` / `CliAction::Help`） |
| `src/walker.rs` | マルチスレッド探索（`WorkQueue`）および `--sort` 逐次探索、ライタースレッド、進捗通知 |
| `src/summary.rs` | 連番ノード ID による 1 パス・ボトムアップのフォルダ別容量／件数／最新更新日時集計 |
| `src/csv_writer.rs` | RFC 4180 最小引用・UTF-8 BOM・CRLF 書き出し、一時ファイル自動削除ガード（`AtomicCsvWriter` / `PendingCommit`） |
| `src/filter.rs` | 大小文字無視の `*`/`?` ワイルドカード照合、パターン正規化、`--exclude-file` 読み込み |
| `src/platform/` | Windows（`FindFirstFileExW`・verbatim 長パス・リパースタグ判定・`SetConsoleCtrlHandler`）および Unix 実装 |
| `src/tui/theme.rs` | Penpot Tokyo Night カラーパレット定数、Rounded ブロック・バッジ・表示幅省略ヘルパー |
| `src/tui/state.rs` | 3 画面の純粋状態管理、リアルタイムバリデーション、フィルタ／ソートロジック |
| `src/tui/runner.rs` | バックグラウンドスキャン実行スレッドと `ScanHandle`（キャンセル・メッセージ受信） |
| `src/tui/views/` | `config.rs` / `running.rs` / `results.rs` / `mod.rs`（ヘッダ・フッタ・最小サイズ判定） |
| `src/tui/mod.rs` | ターミナル生モード管理（`Drop` ガード＋パニックフック）、TTY 判定、イベントループ、`TestBackend` テスト |

---

## 2. TUI と探索エンジンの非同期連携

既存の高速 CLI エンジン（`src/walker.rs`）を重複実装せず、以下の 3 つの拡張ポイントで TUI と疎結合に連携しています。

1. **イベント通知（`WalkOptions.event_tx`）**:
   - `None`（CLI モード）: 従来通り 1 秒ごとに標準エラー出力へ `[進捗]` を出力。
   - `Some(tx)`（TUI モード）: 標準エラー出力を抑止し、約 100ms 間隔の `WalkEvent::Progress(ProgressSnapshot)`、ステージ遷移 `WalkEvent::StageChanged(WalkStage)`、個別エラー `WalkEvent::ErrorRecorded` を送信。
2. **個別スキャン中断（`WalkOptions.cancel`）**:
   - グローバルなシグナルフラグ（`platform::INTERRUPTED`）とは別に `Arc<AtomicBool>` を受け取り、TUI セッション内で 1 つのスキャンを中断してもアプリ終了せず設定画面から再実行可能。
3. **サマリー行の直接返却（`WalkStats.summary_rows`）**:
   - `SummaryAggregator::finalize()` が生成した `Vec<FolderSummaryRow>` を CSV 書き出し後にそのまま返却するため、TUI 結果画面が CSV を再パースする必要がない。

---

## 3. Penpot デザインシステム対応

TUI のビジュアルは Penpot の **「Ratatui TUI Design Kit」（Tokyo Night）** に準拠しています。

### カラーパレット（`src/tui/theme.rs`）

| トークン | Hex | Ratatui `Color::Rgb` | 用途 |
| --- | --- | --- | --- |
| `bg.terminal` | `#1A1B26` | `Rgb(26, 27, 38)` | 画面全体背景 |
| `bg.surface` | `#24283B` | `Rgb(36, 40, 59)` | ヘッダ・カード・フォーカス入力欄背景 |
| `bg.highlight` | `#2F3549` | `Rgb(47, 53, 73)` | 選択行・実行中パイプライン行 |
| `bg.titlebar` | `#16161E` | `Rgb(22, 22, 30)` | フッタバー背景・バッジ文字色 |
| `border.default` | `#414868` | `Rgb(65, 72, 104)` | 非フォーカス枠線（`BorderType::Rounded`） |
| `border.focused` | `#7AA2F7` | `Rgb(122, 162, 247)` | フォーカス中枠線 |
| `fg.primary` | `#C0CAF5` | `Rgb(192, 202, 245)` | 本文・主要ラベル |
| `fg.secondary` | `#A9B1D6` | `Rgb(169, 177, 214)` | 補助テキスト・キーヒント |
| `fg.muted` | `#565F89` | `Rgb(86, 95, 137)` | プレースホルダ・待機中項目・区切り |
| `accent.blue` | `#7AA2F7` | `Rgb(122, 162, 247)` | プライマリアクション・ヘッダ・タブ選択 |
| `accent.cyan` | `#7DCFFF` | `Rgb(125, 207, 255)` | 実行中・サイズ・カーソル |
| `accent.green` | `#9ECE6A` | `Rgb(158, 206, 106)` | 完了・バリデーション OK |
| `accent.yellow` | `#E0AF68` | `Rgb(224, 175, 104)` | 警告・EDIT モード・エラーあり完了 |
| `accent.red` | `#F7768E` | `Rgb(247, 118, 142)` | エラー・必須マーク・失敗 |
| `accent.purple` | `#BB9AF7` | `Rgb(187, 154, 247)` | フィルタモード・容量比率ゲージ |

### 画面テンプレートマッピング

| 画面 | Penpot テンプレート | 実装ファイル |
| --- | --- | --- |
| Inventory Configuration | Template E（Record Detail & Edit Form） | `src/tui/views/config.rs` |
| Batch Progress | Template G（Batch Progress & Task Runner） | `src/tui/views/running.rs` |
| Results Explorer | Template D（Enterprise Search & Data Grid）+ Template A（Metadata） | `src/tui/views/results.rs` |

---

## 4. ビルド・テスト手順

### 通常ビルド（ネイティブ）

```bash
cargo build --release
```

生成物: `target/release/tana`（Windows では `target\release\tana.exe`）

### テストと静的解析

```bash
# 全テスト実行（単体テスト 33 件 + 結合テスト 9 件）
cargo test

# Clippy（警告をすべてエラー扱い）
cargo clippy --all-targets -- -D warnings
```

### Linux から Windows 向けクロスコンパイル（`x86_64-pc-windows-gnu`）

`.cargo/config.toml` に MinGW-w64 リンカ（`x86_64-w64-mingw32-gcc`）と静的 CRT リンク（`+crt-static`）が設定済みです。

```bash
# 事前準備（Debian / Ubuntu の例）
sudo apt-get install gcc-mingw-w64-x86-64
rustup target add x86_64-pc-windows-gnu

# リリースビルド
cargo build --release --target x86_64-pc-windows-gnu
```

生成物: `target/x86_64-pc-windows-gnu/release/tana.exe`

### GitHub Actions（CI・自動リリース）

- **CI（`.github/workflows/ci.yml`）**: `main` への push および Pull Request 時に、`cargo fmt --all -- --check`（Linux）と `cargo clippy --all-targets --locked -- -D warnings` / `cargo test --locked`（Linux / Windows / macOS Apple Silicon）を自動実行します。
- **リリースビルド（`.github/workflows/release.yml`）**: `v*` 形式のタグを push すると、以下の 3 プラットフォーム向けバイナリを並列ビルドし、`SHA256SUMS.txt` とともに GitHub Releases へ自動公開します（`-` を含むタグは Pre-release 扱い）。
  - Windows (x86_64): `tana-<tag>-x86_64-pc-windows-msvc.zip`（静的 CRT リンク）
  - macOS (Apple Silicon): `tana-<tag>-aarch64-apple-darwin.tar.gz`
  - Linux (x86_64): `tana-<tag>-x86_64-unknown-linux-musl.tar.gz`（musl 静的リンク）

```bash
# タグを作成してリリースワークフローを起動する例
git tag v0.2.0
git push origin v0.2.0
```

---

## 5. 検証状況

### 検証済み（Linux 環境）
- **自動テスト**: 単体テスト 33 件（CLI・除外フィルタ・パス正規化・サマリー集計・TUI 状態管理・`TestBackend` による 3 画面レンダリング含む）＋結合テスト 9 件が全合格
- **静的解析**: `cargo clippy --all-targets -- -D warnings` 警告 0 件
- **探索性能実測**（Linux VM、100,000 ファイル＋1,200 フォルダ、CLI 探索エンジン）: 並列（`--jobs 4`）約 0.4〜0.5 秒、`--sort` 約 0.7 秒、最大メモリ約 11 MB

### Windows 実機では未検証の項目

実運用前にテストフォルダで以下を確認してください：
- UNC パス（`\\server\share\...`）および 260 文字超の長いパスでの動作
- ジャンクションおよびリパースポイント判定
- 属性列（`H` / `S` / `HS`）の表示
- アクセス拒否発生時の挙動・エラー CSV 出力
- Excel での文字化けなし確認・SMB 越しの実行速度
- Windows Terminal / PowerShell 上での TUI 描画・日本語入力・キーイベント動作

---

← [README に戻る](../README.md)
