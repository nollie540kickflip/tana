use std::io;
use std::path::PathBuf;

use crate::csv_writer::{AtomicCsvWriter, PendingCommit};
use crate::platform::{self, Timestamp};

pub const SUMMARY_HEADER: [&str; 8] = [
    "相対パス",
    "階層",
    "配下合計(bytes)",
    "直下合計(bytes)",
    "配下ファイル数",
    "配下フォルダ数",
    "配下の最新更新日時",
    "エラー数",
];

#[derive(Debug, Default, Clone)]
pub struct DirectStats {
    pub direct_bytes: u64,
    pub direct_files: u64,
    pub direct_dirs: u64,
    pub direct_latest_mtime: Option<Timestamp>,
    pub direct_errors: u64,
}

#[derive(Debug, Clone)]
struct FolderNode {
    parent_id: Option<usize>,
    display_path: String,
    depth: usize,
    direct_bytes: u64,
    total_bytes: u64,
    total_files: u64,
    total_dirs: u64,
    latest_mtime: Option<Timestamp>,
    total_errors: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderSummaryRow {
    pub id: usize,
    pub parent_id: Option<usize>,
    pub display_path: String,
    pub depth: usize,
    pub total_bytes: u64,
    pub direct_bytes: u64,
    pub total_files: u64,
    pub total_dirs: u64,
    pub latest_mtime: Option<Timestamp>,
    pub total_errors: u64,
}

pub struct SummaryAggregator {
    nodes: Vec<FolderNode>,
}

impl SummaryAggregator {
    pub fn new(root_display_path: String) -> Self {
        Self {
            nodes: vec![FolderNode {
                parent_id: None,
                display_path: root_display_path,
                depth: 0,
                direct_bytes: 0,
                total_bytes: 0,
                total_files: 0,
                total_dirs: 0,
                latest_mtime: None,
                total_errors: 0,
            }],
        }
    }

    /// 新しいフォルダノードを登録して連番IDを返す（常に `parent_id < child_id` が成り立つ）。
    pub fn register_dir(&mut self, parent_id: usize, display_path: String, depth: usize) -> usize {
        let id = self.nodes.len();
        self.nodes.push(FolderNode {
            parent_id: Some(parent_id),
            display_path,
            depth,
            direct_bytes: 0,
            total_bytes: 0,
            total_files: 0,
            total_dirs: 0,
            latest_mtime: None,
            total_errors: 0,
        });
        id
    }

    /// 1フォルダの直下統計を書き込む。
    pub fn record_direct_stats(&mut self, dir_id: usize, stats: DirectStats) {
        if let Some(node) = self.nodes.get_mut(dir_id) {
            node.direct_bytes = stats.direct_bytes;
            node.total_bytes = stats.direct_bytes;
            node.total_files = stats.direct_files;
            node.total_dirs = stats.direct_dirs;
            node.latest_mtime = stats.direct_latest_mtime;
            node.total_errors = stats.direct_errors;
        }
    }

    /// ID降順の1パスで子から親へ集計値を伝播し、配下合計降順・同値はパス昇順で返す。
    pub fn finalize(mut self) -> Vec<FolderSummaryRow> {
        for id in (1..self.nodes.len()).rev() {
            let parent_id = match self.nodes[id].parent_id {
                Some(pid) => pid,
                None => continue,
            };
            let child_bytes = self.nodes[id].total_bytes;
            let child_files = self.nodes[id].total_files;
            let child_dirs = self.nodes[id].total_dirs;
            let child_mtime = self.nodes[id].latest_mtime;
            let child_errors = self.nodes[id].total_errors;

            let parent = &mut self.nodes[parent_id];
            parent.total_bytes = parent.total_bytes.saturating_add(child_bytes);
            parent.total_files = parent.total_files.saturating_add(child_files);
            parent.total_dirs = parent.total_dirs.saturating_add(child_dirs);
            parent.total_errors = parent.total_errors.saturating_add(child_errors);
            if let Some(cm) = child_mtime {
                parent.latest_mtime = Some(parent.latest_mtime.map_or(cm, |pm| pm.max(cm)));
            }
        }

        let mut rows: Vec<FolderSummaryRow> = self
            .nodes
            .into_iter()
            .enumerate()
            .map(|(id, n)| FolderSummaryRow {
                id,
                parent_id: n.parent_id,
                display_path: n.display_path,
                depth: n.depth,
                total_bytes: n.total_bytes,
                direct_bytes: n.direct_bytes,
                total_files: n.total_files,
                total_dirs: n.total_dirs,
                latest_mtime: n.latest_mtime,
                total_errors: n.total_errors,
            })
            .collect();

        rows.sort_by(|a, b| {
            b.total_bytes
                .cmp(&a.total_bytes)
                .then_with(|| a.display_path.cmp(&b.display_path))
        });

        rows
    }
}

pub fn write_summary_csv(
    rows: &[FolderSummaryRow],
    final_path: PathBuf,
    temp_path: PathBuf,
) -> io::Result<PendingCommit> {
    let mut writer = AtomicCsvWriter::create(final_path, temp_path, &SUMMARY_HEADER)?;
    for row in rows {
        let depth_s = row.depth.to_string();
        let total_bytes_s = row.total_bytes.to_string();
        let direct_bytes_s = row.direct_bytes.to_string();
        let total_files_s = row.total_files.to_string();
        let total_dirs_s = row.total_dirs.to_string();
        let latest_mtime_s = row
            .latest_mtime
            .map(platform::format_timestamp)
            .unwrap_or_default();
        let errors_s = row.total_errors.to_string();

        writer.write_row(&[
            &row.display_path,
            &depth_s,
            &total_bytes_s,
            &direct_bytes_s,
            &total_files_s,
            &total_dirs_s,
            &latest_mtime_s,
            &errors_s,
        ])?;
    }
    writer.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_level_propagation_and_sorting() {
        let mut agg = SummaryAggregator::new(".".to_string());
        // ルート(0) 直下に a(1), b(2)。a(1) 直下に a/sub(3)。b(2) は空。
        let a = agg.register_dir(0, "a".to_string(), 1);
        let b = agg.register_dir(0, "b".to_string(), 1);
        let a_sub = agg.register_dir(a, "a/sub".to_string(), 2);

        agg.record_direct_stats(
            0,
            DirectStats {
                direct_bytes: 100,
                direct_files: 1,
                direct_dirs: 2,
                direct_latest_mtime: Some(1000),
                direct_errors: 0,
            },
        );
        agg.record_direct_stats(
            a,
            DirectStats {
                direct_bytes: 50,
                direct_files: 1,
                direct_dirs: 1,
                direct_latest_mtime: Some(2000),
                direct_errors: 1,
            },
        );
        agg.record_direct_stats(
            b,
            DirectStats {
                direct_bytes: 250,
                direct_files: 2,
                direct_dirs: 0,
                direct_latest_mtime: Some(1500),
                direct_errors: 0,
            },
        );
        agg.record_direct_stats(
            a_sub,
            DirectStats {
                direct_bytes: 200,
                direct_files: 3,
                direct_dirs: 0,
                direct_latest_mtime: Some(5000),
                direct_errors: 2,
            },
        );

        let rows = agg.finalize();
        // total_bytes:
        //   root = 100 + 250 + 250 = 600
        //   a    = 50 + 200 = 250
        //   b    = 250 (同値なのでパス昇順で "a" -> "b")
        //   a/sub = 200
        assert_eq!(rows.len(), 4);

        assert_eq!(rows[0].display_path, ".");
        assert_eq!(rows[0].id, 0);
        assert_eq!(rows[0].parent_id, None);
        assert_eq!(rows[0].depth, 0);
        assert_eq!(rows[0].total_bytes, 600);
        assert_eq!(rows[0].direct_bytes, 100);
        assert_eq!(rows[0].total_files, 7);
        assert_eq!(rows[0].total_dirs, 3);
        assert_eq!(rows[0].latest_mtime, Some(5000));
        assert_eq!(rows[0].total_errors, 3);

        assert_eq!(rows[1].display_path, "a");
        assert_eq!(rows[1].id, a);
        assert_eq!(rows[1].parent_id, Some(0));
        assert_eq!(rows[1].total_bytes, 250);
        assert_eq!(rows[1].direct_bytes, 50);
        assert_eq!(rows[1].total_files, 4);
        assert_eq!(rows[1].total_dirs, 1);
        assert_eq!(rows[1].latest_mtime, Some(5000));
        assert_eq!(rows[1].total_errors, 3);

        assert_eq!(rows[2].display_path, "b");
        assert_eq!(rows[2].id, b);
        assert_eq!(rows[2].parent_id, Some(0));
        assert_eq!(rows[2].total_bytes, 250);
        assert_eq!(rows[2].direct_bytes, 250);
        assert_eq!(rows[2].total_files, 2);
        assert_eq!(rows[2].total_dirs, 0);
        assert_eq!(rows[2].latest_mtime, Some(1500));
        assert_eq!(rows[2].total_errors, 0);

        assert_eq!(rows[3].display_path, "a/sub");
        assert_eq!(rows[3].id, a_sub);
        assert_eq!(rows[3].parent_id, Some(a));
        assert_eq!(rows[3].total_bytes, 200);
        assert_eq!(rows[3].direct_bytes, 200);
        assert_eq!(rows[3].total_files, 3);
        assert_eq!(rows[3].total_dirs, 0);
        assert_eq!(rows[3].latest_mtime, Some(5000));
        assert_eq!(rows[3].total_errors, 2);
    }
}
