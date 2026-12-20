use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;

use crate::platform;

const UTF8_BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];
const CSV_BUF_CAPACITY: usize = 128 * 1024;

/// RFC 4180 最小引用で1フィールドを追記する。
/// `,` `"` `\r` `\n` を含む場合のみ `"..."` で囲み、内部の `"` は `""` に置換する。
pub fn write_csv_field(buf: &mut String, field: &str) {
    if field
        .bytes()
        .any(|b| matches!(b, b',' | b'"' | b'\r' | b'\n'))
    {
        buf.push('"');
        for ch in field.chars() {
            if ch == '"' {
                buf.push_str("\"\"");
            } else {
                buf.push(ch);
            }
        }
        buf.push('"');
    } else {
        buf.push_str(field);
    }
}

/// 1行分のCSVレコード（CRLF終端）をバッファへ追記する。
pub fn write_csv_row(buf: &mut String, fields: &[&str]) {
    for (i, field) in fields.iter().enumerate() {
        if i > 0 {
            buf.push(',');
        }
        write_csv_field(buf, field);
    }
    buf.push_str("\r\n");
}

/// flushおよびクローズが完了し、最終パスへのリネーム確定待ちの状態。
/// commitされずにDropされた場合、一時ファイルを自動削除する。
pub struct PendingCommit {
    temp_path: PathBuf,
    final_path: PathBuf,
    committed: bool,
}

impl PendingCommit {
    pub fn commit(mut self) -> io::Result<()> {
        fs::rename(&self.temp_path, &self.final_path)?;
        self.committed = true;
        Ok(())
    }
}

impl Drop for PendingCommit {
    fn drop(&mut self) {
        if !self.committed {
            let _ = fs::remove_file(&self.temp_path);
        }
    }
}

/// 一時ファイルへBOM+CRLFのCSVを書き込み、finish/commit時に最終パスへリネームするライター。
/// 確定されずにDropされた場合、一時ファイルを自動削除する。
pub struct AtomicCsvWriter {
    writer: Option<BufWriter<File>>,
    temp_path: PathBuf,
    final_path: PathBuf,
    committed: bool,
}

impl AtomicCsvWriter {
    pub fn create(final_path: PathBuf, temp_path: PathBuf, header: &[&str]) -> io::Result<Self> {
        let fs_final = platform::to_fs_path(&final_path);
        let fs_temp = platform::to_fs_path(&temp_path);
        let file = File::create(&fs_temp)?;
        let mut this = Self {
            writer: Some(BufWriter::with_capacity(CSV_BUF_CAPACITY, file)),
            temp_path: fs_temp,
            final_path: fs_final,
            committed: false,
        };

        let mut header_line = String::with_capacity(128);
        write_csv_row(&mut header_line, header);

        if let Some(w) = this.writer.as_mut() {
            w.write_all(&UTF8_BOM)?;
            w.write_all(header_line.as_bytes())?;
        }
        Ok(this)
    }

    pub fn write_raw(&mut self, data: &str) -> io::Result<()> {
        if let Some(w) = self.writer.as_mut() {
            w.write_all(data.as_bytes())?;
        }
        Ok(())
    }

    pub fn write_row(&mut self, fields: &[&str]) -> io::Result<()> {
        let mut line = String::with_capacity(128);
        write_csv_row(&mut line, fields);
        self.write_raw(&line)
    }

    /// バッファをflushしてファイルを閉じ、リネーム確定待ち状態を返す。
    pub fn finish(mut self) -> io::Result<PendingCommit> {
        if let Some(mut w) = self.writer.take() {
            w.flush()?;
            drop(w);
        }
        self.committed = true;
        let temp_path = std::mem::take(&mut self.temp_path);
        let final_path = std::mem::take(&mut self.final_path);
        Ok(PendingCommit {
            temp_path,
            final_path,
            committed: false,
        })
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn commit(self) -> io::Result<()> {
        self.finish()?.commit()
    }
}

impl Drop for AtomicCsvWriter {
    fn drop(&mut self) {
        if !self.committed {
            // Windowsでは開いたままのファイルを削除できないため先にハンドルを閉じる
            drop(self.writer.take());
            let _ = fs::remove_file(&self.temp_path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_escaping_minimal_quoting() {
        let mut buf = String::new();
        write_csv_row(
            &mut buf,
            &[
                "plain",
                "with,comma",
                "with\"quote",
                "line1\nline2",
                "cr\rhere",
                "日本語 テスト",
                "",
            ],
        );
        assert_eq!(
            buf,
            "plain,\"with,comma\",\"with\"\"quote\",\"line1\nline2\",\"cr\rhere\",日本語 テスト,\r\n"
        );
    }

    #[test]
    fn atomic_writer_commit_and_drop_cleanup() {
        let dir = std::env::temp_dir().join(format!("filelist_csv_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);

        // commit成功ケース
        let final_ok = dir.join("ok.csv");
        let tmp_ok = dir.join("ok.csv.tmp.1");
        {
            let mut w =
                AtomicCsvWriter::create(final_ok.clone(), tmp_ok.clone(), &["列1", "列2"]).unwrap();
            w.write_row(&["a", "b,c"]).unwrap();
            w.commit().unwrap();
        }
        assert!(final_ok.exists());
        assert!(!tmp_ok.exists());
        let bytes = fs::read(&final_ok).unwrap();
        assert_eq!(&bytes[..3], &UTF8_BOM);
        assert_eq!(
            std::str::from_utf8(&bytes[3..]).unwrap(),
            "列1,列2\r\na,\"b,c\"\r\n"
        );

        // 未コミットDropクリーンアップケース
        let final_aborted = dir.join("aborted.csv");
        let tmp_aborted = dir.join("aborted.csv.tmp.1");
        {
            let _w = AtomicCsvWriter::create(final_aborted.clone(), tmp_aborted.clone(), &["列1"])
                .unwrap();
            assert!(tmp_aborted.exists());
        }
        assert!(!tmp_aborted.exists());
        assert!(!final_aborted.exists());

        // finish後にPendingCommitを未コミットDropすると一時ファイルが削除されるケース
        let final_pending = dir.join("pending_abort.csv");
        let tmp_pending = dir.join("pending_abort.csv.tmp.1");
        {
            let mut w =
                AtomicCsvWriter::create(final_pending.clone(), tmp_pending.clone(), &["列1"])
                    .unwrap();
            w.write_row(&["x"]).unwrap();
            let _pending = w.finish().unwrap();
            assert!(tmp_pending.exists());
            assert!(!final_pending.exists());
        }
        assert!(!tmp_pending.exists());
        assert!(!final_pending.exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
