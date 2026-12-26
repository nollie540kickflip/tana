# filelist

Windows / Linux 向けのファイル棚卸し **TUI / CLI** ツールです。ローカルフォルダやファイルサーバー（SMB・UNC パス）配下のファイル・フォルダを高速に一覧化し、Excel でそのまま開いて集計できる CSV（UTF-8 BOM 付き・CRLF）を出力します。

## 主な特徴

- **インタラクティブ TUI ＋ 既存 CLI の両対応**: 引数なし起動または `--tui` で Tokyo Night テーマの TUI を起動し、設定・リアルタイム進捗・フォルダ別容量グリッドを端末内で完結。`<対象フォルダ>` を直接指定すれば従来の CLI・バッチ運用もそのまま利用可能。
- **単体バイナリで配布・実行が簡単**: 追加ランタイムやインストール作業が不要な単体バイナリとして動作。
- **明細＋フォルダサマリーを同時出力**: 全エントリの明細 CSV に加え、フォルダ別の配下合計サイズ・件数・最新更新日時を集計したフォルダサマリー CSV（`*_folders.csv`）を自動生成。
- **Windows ファイルシステム向け設計**: ローカルドライブ・ネットワークドライブ・UNC パス（`\\server\share\...`）・260 文字超の長いパスに対応。Windows では `FindFirstFileExW`（`FindExInfoBasic` + `FIND_FIRST_EX_LARGE_FETCH`）を直接呼び出し、ファイルごとの追加問い合わせなしで高速列挙。

> **注意**: 現時点で Windows 実機での動作確認は未完了です。本番ファイルサーバーで使用する前に、まずテストフォルダで動作確認を行ってください（詳細は [開発者ガイド（検証状況）](docs/development.md#5-検証状況) を参照）。

---

## クイックスタート

### TUI モードで使う（対話操作）

```powershell
# 引数なしで TUI を起動
.\filelist.exe

# 対象フォルダやオプションを初期値として TUI を起動
.\filelist.exe --tui C:\Work\ShareData --jobs 8
```

1. **設定画面**で対象フォルダ等を入力し、`F5`（または `Ctrl+S`）でスキャン開始
2. **進捗画面**でパイプライン・ファイル数・合計サイズ・エラーログをリアルタイム確認（`c` / `Ctrl+C` で安全中断）
3. **結果画面**でフォルダ別容量サマリーやエラー一覧を検索・ソートして確認（`n` で再スキャン、`q` で終了）

### CLI モードで使う（PowerShell / バッチ）

```powershell
# 棚卸しを実行（-o 省略時はカレントに inventory_YYYYMMDD_HHMMSS.csv を生成）
.\filelist.exe C:\Work\ShareData

# 出力先・並列数を指定して実行
.\filelist.exe \\fileserver\share\project -o D:\reports\project.csv --jobs 8
```

出力される CSV（UTF-8 BOM 付き・CRLF）はエクスプローラーからダブルクリックして Excel でそのまま開けます：
- **明細 CSV**: `inventory_YYYYMMDD_HHMMSS.csv`
- **フォルダサマリー CSV**: `inventory_YYYYMMDD_HHMMSS_folders.csv`（容量降順）
- **エラー CSV**: `inventory_YYYYMMDD_HHMMSS_errors.csv`（アクセス拒否等のエラー発生時のみ）

---

## ドキュメント一覧

| ドキュメント | 内容 |
| --- | --- |
| [TUI 操作ガイド](docs/tui-guide.md) | TUI の起動方法、3 画面の画面遷移・機能・全ショートカットキー、大規模時のメモリ保護仕様 |
| [CLI・CSV リファレンス](docs/cli-reference.md) | CLI 実行例、全オプション一覧、CSV 列仕様、終了コード、除外パターン仕様・制限事項 |
| [Excel 集計レシピ](docs/excel-recipes.md) | ピボットテーブルでの拡張子別集計、大容量・アーカイブ候補フォルダの特定、二重計上防止の注意 |
| [開発者ガイド](docs/development.md) | アーキテクチャ、TUI と探索エンジンの連携設計、Penpot デザイン対応表、ビルド・テスト・検証状況 |

---

## ビルド（クイックコマンド）

```bash
cargo build --release   # リリースビルド
cargo test              # テスト実行
```

Windows 向けクロスコンパイルや静的解析の詳細手順は [開発者ガイド](docs/development.md#4-ビルドテスト手順) を参照してください。
