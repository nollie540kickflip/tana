mod cli;
mod csv_writer;
mod filter;
mod path_util;
mod platform;
mod summary;
mod tui;
mod walker;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::cli::CliAction;
use crate::filter::ExcludeFilter;
use crate::path_util::{
    derive_output_paths, format_with_commas, normalize_for_self_exclude, PATH_SEP,
};
use crate::walker::WalkOptions;

fn main() -> ExitCode {
    let config = match cli::parse_args(std::env::args_os().skip(1)) {
        Ok(CliAction::Help) => {
            println!("{}", cli::usage());
            return ExitCode::from(0);
        }
        Ok(CliAction::Tui(initial)) => {
            return match tui::run_tui(initial) {
                Ok(()) => ExitCode::from(0),
                Err(err) => {
                    eprintln!("エラー: {}", err);
                    ExitCode::from(1)
                }
            };
        }
        Ok(CliAction::Run(cfg)) => cfg,
        Err(err) => {
            eprintln!("エラー: {}\n\n{}", err, cli::usage());
            return ExitCode::from(1);
        }
    };

    match run(config) {
        Ok(has_errors) => {
            if has_errors {
                ExitCode::from(2)
            } else {
                ExitCode::from(0)
            }
        }
        Err(err) => {
            eprintln!("エラー: {}", err);
            ExitCode::from(1)
        }
    }
}

fn run(config: cli::Config) -> Result<bool, String> {
    platform::install_interrupt_handler();

    let filter =
        ExcludeFilter::from_patterns_and_files(&config.exclude_patterns, &config.exclude_files)?;

    let root = platform::resolve_and_validate_root(&config.target)?;

    let (output_paths_opt, self_exclude, report_paths) = if config.no_csv {
        (None, HashSet::new(), None)
    } else {
        let output_csv = config
            .output
            .unwrap_or_else(|| PathBuf::from(platform::default_output_filename()));
        validate_output_path(&output_csv)?;
        let output_paths = derive_output_paths(&output_csv, std::process::id());
        let self_exclude = build_self_exclude_set(&root.display_path, &output_paths)?;
        let report_paths = output_paths.clone();
        (Some(output_paths), self_exclude, Some(report_paths))
    };

    let target_display = root.display_path.clone();

    let stats = walker::run_walk(WalkOptions {
        root,
        output_paths: output_paths_opt,
        jobs: config.jobs,
        sort: config.sort,
        absolute: config.absolute,
        max_depth: config.max_depth,
        filter,
        self_exclude,
        no_summary: config.no_summary,
        cancel: None,
        event_tx: None,
    })?;

    eprintln!("=== 棚卸し完了 ===");
    eprintln!("対象フォルダ  : {}", target_display);
    eprintln!("ファイル数    : {}", format_with_commas(stats.files));
    eprintln!("フォルダ数    : {}", format_with_commas(stats.dirs));
    eprintln!("リンク数      : {}", format_with_commas(stats.links));
    eprintln!(
        "合計サイズ    : {} ({} bytes)",
        format_human_bytes(stats.total_bytes),
        format_with_commas(stats.total_bytes)
    );
    eprintln!("エラー数      : {}", format_with_commas(stats.errors));
    eprintln!("除外数        : {}", format_with_commas(stats.excluded));
    eprintln!("所要時間      : {:.2} 秒", stats.elapsed.as_secs_f64());
    if let Some(paths) = report_paths {
        if stats.detail_csv_written {
            eprintln!("明細CSV       : {}", paths.detail.display());
        }
        if stats.summary_csv_written {
            eprintln!("サマリーCSV   : {}", paths.summary.display());
        }
        if stats.error_csv_written {
            eprintln!("エラーCSV     : {}", paths.error.display());
        }
    } else {
        eprintln!("CSV出力       : なし (--no-csv)");
    }

    Ok(stats.errors > 0)
}

fn ends_with_path_separator(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        matches!(
            path.as_os_str().encode_wide().last(),
            Some(c) if c == b'/' as u16 || c == b'\\' as u16
        )
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().last() == Some(&b'/')
    }
    #[cfg(not(any(windows, unix)))]
    {
        path.to_string_lossy().ends_with('/')
    }
}

pub(crate) fn validate_output_path(output_csv: &Path) -> Result<(), String> {
    if ends_with_path_separator(output_csv) || output_csv.file_name().is_none() {
        return Err(format!(
            "出力先にファイル名がありません: '{}'",
            output_csv.display()
        ));
    }
    let fs_output = platform::to_fs_path(output_csv);
    if fs_output.is_dir() {
        return Err(format!(
            "出力先 '{}' はディレクトリです。ファイルパスを指定してください",
            output_csv.display()
        ));
    }
    if let Some(parent) = output_csv.parent() {
        if !parent.as_os_str().is_empty() && !platform::to_fs_path(parent).is_dir() {
            return Err(format!(
                "出力先の親ディレクトリ '{}' が存在しません",
                parent.display()
            ));
        }
    }
    Ok(())
}

pub(crate) fn build_self_exclude_set(
    root_display: &str,
    output_paths: &path_util::OutputPaths,
) -> Result<HashSet<String>, String> {
    let norm_root = normalize_for_self_exclude(root_display, cfg!(windows));
    let root_prefix = if norm_root.ends_with(PATH_SEP) {
        norm_root.clone()
    } else {
        format!("{}{}", norm_root, PATH_SEP)
    };

    let mut set = HashSet::new();
    for p in output_paths.all_paths() {
        let norm_p = platform::resolve_path_for_exclude(p)?;
        if norm_p == norm_root || norm_p.starts_with(&root_prefix) {
            set.insert(norm_p);
        }
    }
    Ok(set)
}

pub(crate) fn format_human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    if bytes < 1024 {
        return format!("{} B", bytes);
    }
    let mut val = bytes as f64;
    let mut unit_idx = 0;
    while val >= 1024.0 && unit_idx + 1 < UNITS.len() {
        val /= 1024.0;
        unit_idx += 1;
    }
    format!("{:.2} {}", val, UNITS[unit_idx])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_and_size_formatting() {
        assert_eq!(format_with_commas(0), "0");
        assert_eq!(format_with_commas(999), "999");
        assert_eq!(format_with_commas(1_000), "1,000");
        assert_eq!(format_with_commas(1_234_567), "1,234,567");

        assert_eq!(format_human_bytes(0), "0 B");
        assert_eq!(format_human_bytes(1023), "1023 B");
        assert_eq!(format_human_bytes(1024), "1.00 KB");
        assert_eq!(format_human_bytes(1_572_864), "1.50 MB");
    }
}
