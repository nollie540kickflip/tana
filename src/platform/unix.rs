use std::ffi::OsStr;
use std::fs;
use std::os::raw::c_int;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::path_util;
use crate::platform::{
    format_utc_compact, format_utc_timestamp, system_time_to_timestamp, DirEntryInfo, DirItem,
    EntryKind, ResolvedRoot, Timestamp, UNIX_EPOCH_TICKS,
};

const SIGINT: c_int = 2;
const SIGTERM: c_int = 15;

type SigHandler = extern "C" fn(c_int);

extern "C" {
    fn signal(sig: c_int, handler: SigHandler) -> usize;
}

extern "C" fn handle_signal(_sig: c_int) {
    crate::platform::set_interrupted();
}

pub fn install_interrupt_handler() {
    // SAFETY: `handle_signal` はロックフリーな `AtomicBool::store` のみを行う。
    // 登録に失敗しても探索自体は続行する。
    unsafe {
        let _ = signal(SIGINT, handle_signal);
        let _ = signal(SIGTERM, handle_signal);
    }
}

pub fn to_fs_path(path: &Path) -> PathBuf {
    path.to_path_buf()
}

pub fn resolve_and_validate_root(target: &Path) -> Result<ResolvedRoot, String> {
    let cwd = std::env::current_dir()
        .map_err(|e| format!("カレントディレクトリを取得できません: {}", e))?;
    let abs = path_util::normalize_lexical_unix(target, &cwd);

    let meta = fs::metadata(&abs).map_err(|e| {
        format!(
            "対象フォルダ '{}' にアクセスできません: {}",
            target.display(),
            e
        )
    })?;
    if !meta.is_dir() {
        return Err(format!(
            "指定されたパス '{}' はフォルダではありません",
            target.display()
        ));
    }

    // ルート自体が開けるかを探索開始前に確認する（ルート確認1回のみ例外）
    fs::read_dir(&abs)
        .map_err(|e| format!("対象フォルダ '{}' を開けません: {}", target.display(), e))?;

    let display_path = abs.to_string_lossy().into_owned();
    Ok(ResolvedRoot {
        open_path: abs.into_os_string(),
        display_path,
    })
}

pub fn resolve_path_for_exclude(path: &Path) -> Result<String, String> {
    let cwd = std::env::current_dir()
        .map_err(|e| format!("カレントディレクトリを取得できません: {}", e))?;
    let abs = path_util::normalize_lexical_unix(path, &cwd);
    Ok(path_util::normalize_for_self_exclude(
        &abs.to_string_lossy(),
        false,
    ))
}

pub fn read_dir_streaming<F>(dir_open_path: &OsStr, mut on_item: F) -> Result<(), String>
where
    F: FnMut(DirItem) -> Result<(), ()>,
{
    let rd = fs::read_dir(dir_open_path).map_err(|e| e.to_string())?;

    for entry_res in rd {
        let entry = match entry_res {
            Ok(e) => e,
            Err(e) => {
                if on_item(DirItem::Error {
                    entry_name: None,
                    message: e.to_string(),
                })
                .is_err()
                {
                    break;
                }
                continue;
            }
        };

        let name = entry.file_name();
        // Unix では DirEntry::metadata() は lstat 相当でありシンボリックリンクを辿らない
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(e) => {
                if on_item(DirItem::Error {
                    entry_name: Some(name),
                    message: e.to_string(),
                })
                .is_err()
                {
                    break;
                }
                continue;
            }
        };

        let ft = meta.file_type();
        let kind = if ft.is_symlink() {
            EntryKind::Link
        } else if ft.is_dir() {
            EntryKind::Dir
        } else {
            EntryKind::File
        };

        let size = if kind == EntryKind::File {
            meta.len()
        } else {
            0
        };
        let mtime = meta.modified().ok().and_then(system_time_to_timestamp);
        let ctime = meta.created().ok().and_then(system_time_to_timestamp);

        if on_item(DirItem::Entry(DirEntryInfo {
            name,
            kind,
            size,
            mtime,
            ctime,
            attrs: "",
        }))
        .is_err()
        {
            break;
        }
    }

    Ok(())
}

pub fn format_timestamp(ts: Timestamp) -> String {
    format_utc_timestamp(ts)
}

pub fn default_output_filename() -> String {
    let ts = system_time_to_timestamp(SystemTime::now()).unwrap_or(UNIX_EPOCH_TICKS);
    format!("inventory_{}.csv", format_utc_compact(ts))
}
