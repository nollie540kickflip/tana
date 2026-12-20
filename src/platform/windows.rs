use std::ffi::{c_void, OsStr, OsString};
use std::mem::MaybeUninit;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::OnceLock;

use crate::path_util;
use crate::platform::{DirEntryInfo, DirItem, EntryKind, ResolvedRoot, Timestamp};

#[allow(non_camel_case_types, clippy::upper_case_acronyms)]
type BOOL = i32;
#[allow(non_camel_case_types, clippy::upper_case_acronyms)]
type DWORD = u32;
#[allow(non_camel_case_types, clippy::upper_case_acronyms)]
type WORD = u16;
#[allow(non_camel_case_types, clippy::upper_case_acronyms)]
type LONG = i32;
#[allow(non_camel_case_types, clippy::upper_case_acronyms)]
type WCHAR = u16;
#[allow(non_camel_case_types, clippy::upper_case_acronyms)]
type HANDLE = isize;
#[allow(non_camel_case_types, clippy::upper_case_acronyms)]
type LPCWSTR = *const WCHAR;
#[allow(non_camel_case_types, clippy::upper_case_acronyms)]
type LPWSTR = *mut WCHAR;

type HandlerRoutine = unsafe extern "system" fn(dw_ctrl_type: DWORD) -> BOOL;

const INVALID_HANDLE_VALUE: HANDLE = -1isize;
const INVALID_FILE_ATTRIBUTES: DWORD = 0xFFFF_FFFF;

const FILE_ATTRIBUTE_HIDDEN: DWORD = 0x0000_0002;
const FILE_ATTRIBUTE_SYSTEM: DWORD = 0x0000_0004;
const FILE_ATTRIBUTE_DIRECTORY: DWORD = 0x0000_0010;
const FILE_ATTRIBUTE_REPARSE_POINT: DWORD = 0x0000_0400;

/// リパースタグの名前代理ビット (IsReparseTagNameSurrogate)
const REPARSE_TAG_NAME_SURROGATE_BIT: DWORD = 0x2000_0000;

const FIND_EX_INFO_BASIC: i32 = 1;
const FIND_EX_SEARCH_NAME_MATCH: i32 = 0;
const FIND_FIRST_EX_LARGE_FETCH: DWORD = 0x0000_0002;

const ERROR_FILE_NOT_FOUND: DWORD = 2;
const ERROR_PATH_NOT_FOUND: DWORD = 3;
const ERROR_ACCESS_DENIED: DWORD = 5;
const ERROR_NO_MORE_FILES: DWORD = 18;
const ERROR_SHARING_VIOLATION: DWORD = 32;
const ERROR_BAD_NETPATH: DWORD = 53;
const ERROR_NETNAME_DELETED: DWORD = 64;
const ERROR_NETWORK_ACCESS_DENIED: DWORD = 65;

const TIME_ZONE_ID_INVALID: DWORD = 0xFFFF_FFFF;

#[repr(C)]
#[derive(Clone, Copy, Default)]
#[allow(non_camel_case_types, dead_code, clippy::upper_case_acronyms)]
struct FILETIME {
    dw_low_date_time: DWORD,
    dw_high_date_time: DWORD,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
#[allow(non_camel_case_types, dead_code, clippy::upper_case_acronyms)]
struct SYSTEMTIME {
    w_year: WORD,
    w_month: WORD,
    w_day_of_week: WORD,
    w_day: WORD,
    w_hour: WORD,
    w_minute: WORD,
    w_second: WORD,
    w_milliseconds: WORD,
}

#[repr(C)]
#[derive(Clone, Copy)]
#[allow(non_camel_case_types, dead_code, clippy::upper_case_acronyms)]
struct TIME_ZONE_INFORMATION {
    bias: LONG,
    standard_name: [WCHAR; 32],
    standard_date: SYSTEMTIME,
    standard_bias: LONG,
    daylight_name: [WCHAR; 32],
    daylight_date: SYSTEMTIME,
    daylight_bias: LONG,
}

#[repr(C)]
#[allow(non_camel_case_types, dead_code, clippy::upper_case_acronyms)]
struct WIN32_FIND_DATAW {
    dw_file_attributes: DWORD,
    ft_creation_time: FILETIME,
    ft_last_access_time: FILETIME,
    ft_last_write_time: FILETIME,
    n_file_size_high: DWORD,
    n_file_size_low: DWORD,
    dw_reserved0: DWORD,
    dw_reserved1: DWORD,
    c_file_name: [WCHAR; 260],
    c_alternate_file_name: [WCHAR; 14],
}

#[link(name = "kernel32")]
extern "system" {
    fn FindFirstFileExW(
        lp_file_name: LPCWSTR,
        f_info_level_id: i32,
        lp_find_file_data: *mut WIN32_FIND_DATAW,
        f_search_op: i32,
        lp_search_filter: *mut c_void,
        dw_additional_flags: DWORD,
    ) -> HANDLE;

    fn FindNextFileW(h_find_file: HANDLE, lp_find_file_data: *mut WIN32_FIND_DATAW) -> BOOL;

    fn FindClose(h_find_file: HANDLE) -> BOOL;

    fn GetFullPathNameW(
        lp_file_name: LPCWSTR,
        n_buffer_length: DWORD,
        lp_buffer: LPWSTR,
        lp_file_part: *mut LPWSTR,
    ) -> DWORD;

    fn GetFileAttributesW(lp_file_name: LPCWSTR) -> DWORD;

    fn FileTimeToSystemTime(lp_file_time: *const FILETIME, lp_system_time: *mut SYSTEMTIME)
        -> BOOL;

    fn SystemTimeToTzSpecificLocalTime(
        lp_time_zone_information: *const TIME_ZONE_INFORMATION,
        lp_universal_time: *const SYSTEMTIME,
        lp_local_time: *mut SYSTEMTIME,
    ) -> BOOL;

    fn GetTimeZoneInformation(lp_time_zone_information: *mut TIME_ZONE_INFORMATION) -> DWORD;

    fn GetLocalTime(lp_system_time: *mut SYSTEMTIME);

    fn GetLastError() -> DWORD;

    fn SetConsoleCtrlHandler(handler_routine: Option<HandlerRoutine>, add: BOOL) -> BOOL;
}

unsafe extern "system" fn console_ctrl_handler(_ctrl_type: DWORD) -> BOOL {
    crate::platform::set_interrupted();
    1
}

pub fn install_interrupt_handler() {
    // SAFETY: `console_ctrl_handler` はロックフリーな `AtomicBool::store` のみを行う。
    // 登録に失敗しても探索自体は続行する。
    unsafe {
        let _ = SetConsoleCtrlHandler(Some(console_ctrl_handler), 1);
    }
}

pub fn to_fs_path(path: &Path) -> PathBuf {
    match get_full_path_name(path.as_os_str()) {
        Ok(full) => PathBuf::from(to_verbatim_windows_os(&full)),
        Err(_) => path.to_path_buf(),
    }
}

struct FindHandle(HANDLE);

impl Drop for FindHandle {
    fn drop(&mut self) {
        if self.0 != INVALID_HANDLE_VALUE {
            // SAFETY: `self.0` は `FindFirstFileExW` が返した有効なハンドルであり、
            // `FindHandle` が排他的に所有しているため二重クローズは発生しない。
            unsafe {
                FindClose(self.0);
            }
        }
    }
}

static TZ_INFO: OnceLock<Option<TIME_ZONE_INFORMATION>> = OnceLock::new();

fn get_tz_info() -> Option<&'static TIME_ZONE_INFORMATION> {
    TZ_INFO
        .get_or_init(|| {
            let mut tzi = MaybeUninit::<TIME_ZONE_INFORMATION>::zeroed();
            // SAFETY: `tzi.as_mut_ptr()` は `TIME_ZONE_INFORMATION` 型の有効な書き込み先である。
            let res = unsafe { GetTimeZoneInformation(tzi.as_mut_ptr()) };
            if res == TIME_ZONE_ID_INVALID {
                None
            } else {
                // SAFETY: `GetTimeZoneInformation` が成功したため `tzi` は初期化済みである。
                Some(unsafe { tzi.assume_init() })
            }
        })
        .as_ref()
}

fn to_wide_null(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn format_win_error(code: DWORD) -> String {
    match code {
        ERROR_FILE_NOT_FOUND => format!("ファイルが見つかりません (エラーコード {})", code),
        ERROR_PATH_NOT_FOUND => format!("パスが見つかりません (エラーコード {})", code),
        ERROR_ACCESS_DENIED => format!("アクセスが拒否されました (エラーコード {})", code),
        ERROR_SHARING_VIOLATION => format!("別のプロセスが使用中です (エラーコード {})", code),
        ERROR_BAD_NETPATH => format!("ネットワークパスが見つかりません (エラーコード {})", code),
        ERROR_NETNAME_DELETED => format!("ネットワーク名が利用できません (エラーコード {})", code),
        ERROR_NETWORK_ACCESS_DENIED => {
            format!(
                "ネットワークアクセスが拒否されました (エラーコード {})",
                code
            )
        }
        _ => format!("エラーコード {}", code),
    }
}

fn get_full_path_name(path: &OsStr) -> Result<OsString, String> {
    let wide = to_wide_null(path);
    let mut buf: Vec<u16> = vec![0; 260];
    loop {
        let buf_len =
            u32::try_from(buf.len()).map_err(|_| "パスが長すぎるため処理できません".to_string())?;
        // SAFETY: `wide` はヌル終端 UTF-16 文字列であり、`buf` は `buf_len` 要素の書き込み可能な領域を持つ。
        let len =
            unsafe { GetFullPathNameW(wide.as_ptr(), buf_len, buf.as_mut_ptr(), ptr::null_mut()) };
        if len == 0 {
            // SAFETY: `GetLastError` はスレッドローカルのエラーコードを読み取るのみで前提条件はない。
            let err = unsafe { GetLastError() };
            return Err(format_win_error(err));
        }
        let len = len as usize;
        if len < buf.len() {
            return Ok(OsString::from_wide(&buf[..len]));
        }
        buf.resize(len + 1, 0);
    }
}

fn is_ascii_alpha_u16(c: u16) -> bool {
    (b'A' as u16..=b'Z' as u16).contains(&c) || (b'a' as u16..=b'z' as u16).contains(&c)
}

fn strip_trailing_backslash_wide(wide: &mut Vec<u16>) {
    const BS: u16 = b'\\' as u16;
    const COLON: u16 = b':' as u16;
    const VERB_PREFIX: [u16; 4] = [b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
    const UNC_PREFIX: [u16; 2] = [b'\\' as u16, b'\\' as u16];

    while wide.last().copied() == Some(BS) {
        let is_drive_root = wide.len() == 3 && is_ascii_alpha_u16(wide[0]) && wide[1] == COLON;
        let is_verbatim_drive_root = wide.len() == 7
            && wide.starts_with(&VERB_PREFIX)
            && is_ascii_alpha_u16(wide[4])
            && wide[5] == COLON;
        if is_drive_root || is_verbatim_drive_root {
            break;
        }
        if wide.as_slice() == UNC_PREFIX || wide.as_slice() == VERB_PREFIX {
            break;
        }
        wide.pop();
    }
}

fn to_verbatim_windows_os(full: &OsStr) -> OsString {
    if let Some(s) = full.to_str() {
        return OsString::from(path_util::to_verbatim_windows_path(s));
    }

    // 非UTF-8（孤立サロゲート等）を含む場合は UTF-16 単位で verbatim 化
    let mut wide: Vec<u16> = full
        .encode_wide()
        .map(|c| if c == b'/' as u16 { b'\\' as u16 } else { c })
        .collect();
    strip_trailing_backslash_wide(&mut wide);
    let prefix_verb: [u16; 4] = [b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
    let prefix_dev: [u16; 4] = [b'\\' as u16, b'\\' as u16, b'.' as u16, b'\\' as u16];
    let prefix_unc: [u16; 2] = [b'\\' as u16, b'\\' as u16];

    if wide.starts_with(&prefix_verb) || wide.starts_with(&prefix_dev) {
        OsString::from_wide(&wide)
    } else if wide.starts_with(&prefix_unc) {
        let mut out: Vec<u16> = r"\\?\UNC\".encode_utf16().collect();
        out.extend_from_slice(&wide[2..]);
        OsString::from_wide(&out)
    } else {
        let mut out: Vec<u16> = r"\\?\".encode_utf16().collect();
        out.append(&mut wide);
        OsString::from_wide(&out)
    }
}

fn build_wide_search_pattern(dir_open_path: &OsStr) -> Vec<u16> {
    if let Some(s) = dir_open_path.to_str() {
        let pat = path_util::build_windows_search_pattern(s);
        return pat.encode_utf16().chain(std::iter::once(0)).collect();
    }

    let mut pattern: Vec<u16> = dir_open_path.encode_wide().collect();
    if pattern.last().copied() != Some(b'\\' as u16) {
        pattern.push(b'\\' as u16);
    }
    pattern.push(b'*' as u16);
    pattern.push(0);
    pattern
}

pub fn resolve_and_validate_root(target: &Path) -> Result<ResolvedRoot, String> {
    let full = get_full_path_name(target.as_os_str()).map_err(|e| {
        format!(
            "対象フォルダ '{}' のパスを解決できません: {}",
            target.display(),
            e
        )
    })?;
    let open_path = to_verbatim_windows_os(&full);
    let open_wide = to_wide_null(&open_path);

    // SAFETY: `open_wide` はヌル終端 UTF-16 文字列である。
    let attrs = unsafe { GetFileAttributesW(open_wide.as_ptr()) };
    if attrs == INVALID_FILE_ATTRIBUTES {
        // SAFETY: `GetLastError` はスレッドローカルのエラーコードを読み取るのみ。
        let err = unsafe { GetLastError() };
        return Err(format!(
            "対象フォルダ '{}' にアクセスできません: {}",
            target.display(),
            format_win_error(err)
        ));
    }
    if (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0 {
        return Err(format!(
            "指定されたパス '{}' はフォルダではありません",
            target.display()
        ));
    }

    // ルート自体が開けるかを探索開始前に確認する
    let pattern = build_wide_search_pattern(&open_path);
    let mut data = MaybeUninit::<WIN32_FIND_DATAW>::zeroed();
    // SAFETY: `pattern` はヌル終端 UTF-16、`data.as_mut_ptr()` は有効な書き込み先である。
    let handle = unsafe {
        FindFirstFileExW(
            pattern.as_ptr(),
            FIND_EX_INFO_BASIC,
            data.as_mut_ptr(),
            FIND_EX_SEARCH_NAME_MATCH,
            ptr::null_mut(),
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        // SAFETY: `GetLastError` はスレッドローカルのエラーコードを読み取るのみ。
        let err = unsafe { GetLastError() };
        if err != ERROR_FILE_NOT_FOUND && err != ERROR_NO_MORE_FILES {
            return Err(format!(
                "対象フォルダ '{}' を開けません: {}",
                target.display(),
                format_win_error(err)
            ));
        }
    } else {
        let _guard = FindHandle(handle);
    }

    let stripped = path_util::strip_verbatim_windows_path(&open_path.to_string_lossy());
    let display_path = path_util::strip_trailing_backslash_windows(&stripped).to_string();

    Ok(ResolvedRoot {
        open_path,
        display_path,
    })
}

pub fn resolve_path_for_exclude(path: &Path) -> Result<String, String> {
    let full = get_full_path_name(path.as_os_str())?;
    Ok(path_util::normalize_for_self_exclude(
        &full.to_string_lossy(),
        true,
    ))
}

fn filetime_to_timestamp(ft: FILETIME) -> Option<Timestamp> {
    let raw = ((ft.dw_high_date_time as u64) << 32) | (ft.dw_low_date_time as u64);
    if raw == 0 {
        None
    } else {
        i64::try_from(raw).ok()
    }
}

fn find_data_to_entry(data: &WIN32_FIND_DATAW) -> Option<DirEntryInfo> {
    let name_len = data
        .c_file_name
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(data.c_file_name.len());
    let name_slice = &data.c_file_name[..name_len];

    // `.` と `..` をスキップ
    if name_slice == [b'.' as u16] || name_slice == [b'.' as u16, b'.' as u16] {
        return None;
    }

    let attrs_raw = data.dw_file_attributes;
    let is_reparse = (attrs_raw & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
    let is_link = is_reparse && (data.dw_reserved0 & REPARSE_TAG_NAME_SURROGATE_BIT) != 0;
    let is_dir = (attrs_raw & FILE_ATTRIBUTE_DIRECTORY) != 0;

    let kind = if is_link {
        EntryKind::Link
    } else if is_dir {
        EntryKind::Dir
    } else {
        EntryKind::File
    };

    let size = if kind == EntryKind::File {
        ((data.n_file_size_high as u64) << 32) | (data.n_file_size_low as u64)
    } else {
        0
    };

    let attrs = match (
        (attrs_raw & FILE_ATTRIBUTE_HIDDEN) != 0,
        (attrs_raw & FILE_ATTRIBUTE_SYSTEM) != 0,
    ) {
        (true, true) => "HS",
        (true, false) => "H",
        (false, true) => "S",
        (false, false) => "",
    };

    Some(DirEntryInfo {
        name: OsString::from_wide(name_slice),
        kind,
        size,
        mtime: filetime_to_timestamp(data.ft_last_write_time),
        ctime: filetime_to_timestamp(data.ft_creation_time),
        attrs,
    })
}

pub fn read_dir_streaming<F>(dir_open_path: &OsStr, mut on_item: F) -> Result<(), String>
where
    F: FnMut(DirItem) -> Result<(), ()>,
{
    let pattern = build_wide_search_pattern(dir_open_path);
    let mut data_uninit = MaybeUninit::<WIN32_FIND_DATAW>::zeroed();

    // SAFETY: `pattern` はヌル終端 UTF-16、`data_uninit.as_mut_ptr()` は有効な書き込み先である。
    let handle = unsafe {
        FindFirstFileExW(
            pattern.as_ptr(),
            FIND_EX_INFO_BASIC,
            data_uninit.as_mut_ptr(),
            FIND_EX_SEARCH_NAME_MATCH,
            ptr::null_mut(),
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };

    if handle == INVALID_HANDLE_VALUE {
        // SAFETY: `GetLastError` はスレッドローカルのエラーコードを読み取るのみ。
        let err = unsafe { GetLastError() };
        if err == ERROR_FILE_NOT_FOUND || err == ERROR_NO_MORE_FILES {
            return Ok(());
        }
        return Err(format_win_error(err));
    }

    let handle_guard = FindHandle(handle);
    // SAFETY: `FindFirstFileExW` が有効なハンドルを返したため `data_uninit` は初期化済みである。
    let mut data = unsafe { data_uninit.assume_init() };

    loop {
        if let Some(entry) = find_data_to_entry(&data) {
            if on_item(DirItem::Entry(entry)).is_err() {
                break;
            }
        }

        // SAFETY: `handle_guard.0` は有効な検索ハンドルであり、`&mut data` は有効な書き込み先である。
        let ok = unsafe { FindNextFileW(handle_guard.0, &mut data) };
        if ok == 0 {
            // SAFETY: `GetLastError` はスレッドローカルのエラーコードを読み取るのみ。
            let err = unsafe { GetLastError() };
            if err != ERROR_NO_MORE_FILES {
                let _ = on_item(DirItem::Error {
                    entry_name: None,
                    message: format_win_error(err),
                });
            }
            break;
        }
    }

    Ok(())
}

pub fn format_timestamp(ts: Timestamp) -> String {
    if ts <= 0 {
        return String::new();
    }
    let raw = ts as u64;
    let ft = FILETIME {
        dw_low_date_time: (raw & 0xFFFF_FFFF) as DWORD,
        dw_high_date_time: (raw >> 32) as DWORD,
    };

    let mut utc_st = SYSTEMTIME::default();
    // SAFETY: `&ft` と `&mut utc_st` はそれぞれ有効なポインタである。
    let ok = unsafe { FileTimeToSystemTime(&ft, &mut utc_st) };
    if ok == 0 {
        return String::new();
    }

    let mut local_st = SYSTEMTIME::default();
    let tz_ptr = match get_tz_info() {
        Some(tzi) => tzi as *const TIME_ZONE_INFORMATION,
        None => ptr::null(),
    };
    // SAFETY: `tz_ptr` は有効な静的参照または NULL（現在のタイムゾーン使用）、
    // `&utc_st` と `&mut local_st` は有効なポインタである。
    let converted = unsafe { SystemTimeToTzSpecificLocalTime(tz_ptr, &utc_st, &mut local_st) };
    if converted == 0 {
        return String::new();
    }

    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        local_st.w_year,
        local_st.w_month,
        local_st.w_day,
        local_st.w_hour,
        local_st.w_minute,
        local_st.w_second
    )
}

pub fn default_output_filename() -> String {
    let mut st = SYSTEMTIME::default();
    // SAFETY: `&mut st` は `SYSTEMTIME` の有効な書き込み先である。
    unsafe {
        GetLocalTime(&mut st);
    }
    format!(
        "inventory_{:04}{:02}{:02}_{:02}{:02}{:02}.csv",
        st.w_year, st.w_month, st.w_day, st.w_hour, st.w_minute, st.w_second
    )
}
