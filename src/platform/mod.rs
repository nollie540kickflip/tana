use std::ffi::{OsStr, OsString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

pub fn is_interrupted() -> bool {
    INTERRUPTED.load(Ordering::Acquire)
}

pub(crate) fn set_interrupted() {
    INTERRUPTED.store(true, Ordering::Release);
}

/// 1601-01-01 00:00:00 UTC からの 100ns ticks。未設定は `Option<Timestamp>` の `None`。
pub type Timestamp = i64;

#[cfg_attr(windows, allow(dead_code))]
pub const TICKS_PER_SEC: i64 = 10_000_000;
#[cfg_attr(windows, allow(dead_code))]
pub const UNIX_EPOCH_OFFSET_SECS: i64 = 11_644_473_600;
#[cfg_attr(windows, allow(dead_code))]
pub const UNIX_EPOCH_TICKS: i64 = UNIX_EPOCH_OFFSET_SECS * TICKS_PER_SEC;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Dir,
    Link,
}

impl EntryKind {
    pub fn as_ja_str(self) -> &'static str {
        match self {
            EntryKind::File => "ファイル",
            EntryKind::Dir => "フォルダ",
            EntryKind::Link => "リンク",
        }
    }
}

#[derive(Debug, Clone)]
pub struct DirEntryInfo {
    pub name: OsString,
    pub kind: EntryKind,
    pub size: u64,
    pub mtime: Option<Timestamp>,
    pub ctime: Option<Timestamp>,
    pub attrs: &'static str,
}

#[derive(Debug)]
pub enum DirItem {
    Entry(DirEntryInfo),
    Error {
        entry_name: Option<OsString>,
        message: String,
    },
}

#[derive(Debug, Default)]
pub struct DirReadOutput {
    pub entries: Vec<DirEntryInfo>,
    pub errors: Vec<(Option<OsString>, String)>,
}

pub fn read_dir_entries(dir_open_path: &OsStr) -> Result<DirReadOutput, String> {
    let mut output = DirReadOutput::default();
    read_dir_streaming(dir_open_path, |item| {
        match item {
            DirItem::Entry(entry) => output.entries.push(entry),
            DirItem::Error {
                entry_name,
                message,
            } => output.errors.push((entry_name, message)),
        }
        Ok(())
    })?;
    Ok(output)
}

#[derive(Debug, Clone)]
pub struct ResolvedRoot {
    pub open_path: OsString,
    pub display_path: String,
}

/// Howard Hinnant のアルゴリズムにより、Unixエポック(1970-01-01)からの経過日数から
/// グレゴリオ暦の (年, 月, 日) を求める。
#[cfg_attr(windows, allow(dead_code))]
pub fn civil_from_days(days_since_unix_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_unix_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m as u32, d as u32)
}

#[cfg_attr(windows, allow(dead_code))]
fn decompose_utc(ts: Timestamp) -> (i64, u32, u32, u32, u32, u32) {
    let ticks_since_unix = i128::from(ts) - i128::from(UNIX_EPOCH_TICKS);
    let unix_secs = ticks_since_unix.div_euclid(i128::from(TICKS_PER_SEC));
    let days = unix_secs.div_euclid(86_400) as i64;
    let sec_of_day = unix_secs.rem_euclid(86_400) as u32;
    let hour = sec_of_day / 3_600;
    let min = (sec_of_day % 3_600) / 60;
    let sec = sec_of_day % 60;
    let (year, month, day) = civil_from_days(days);
    (year, month, day, hour, min, sec)
}

/// タイムスタンプを UTC 基準で `yyyy-MM-dd HH:mm:ss` に整形する。
#[cfg_attr(windows, allow(dead_code))]
pub fn format_utc_timestamp(ts: Timestamp) -> String {
    let (year, month, day, hour, min, sec) = decompose_utc(ts);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        year, month, day, hour, min, sec
    )
}

/// タイムスタンプを UTC 基準で `YYYYMMDD_HHMMSS` に整形する。
#[cfg_attr(windows, allow(dead_code))]
pub fn format_utc_compact(ts: Timestamp) -> String {
    let (year, month, day, hour, min, sec) = decompose_utc(ts);
    format!(
        "{:04}{:02}{:02}_{:02}{:02}{:02}",
        year, month, day, hour, min, sec
    )
}

/// `SystemTime` を 1601-01-01 UTC からの 100ns ticks に変換する。
#[cfg_attr(windows, allow(dead_code))]
pub fn system_time_to_timestamp(st: SystemTime) -> Option<Timestamp> {
    match st.duration_since(UNIX_EPOCH) {
        Ok(d) => {
            let secs = i64::try_from(d.as_secs()).ok()?;
            let sec_ticks = secs.checked_mul(TICKS_PER_SEC)?;
            let sub_ticks = (d.subsec_nanos() / 100) as i64;
            UNIX_EPOCH_TICKS
                .checked_add(sec_ticks)?
                .checked_add(sub_ticks)
        }
        Err(e) => {
            let d = e.duration();
            let secs = i64::try_from(d.as_secs()).ok()?;
            let sec_ticks = secs.checked_mul(TICKS_PER_SEC)?;
            let sub_ticks = (d.subsec_nanos() / 100) as i64;
            UNIX_EPOCH_TICKS
                .checked_sub(sec_ticks)?
                .checked_sub(sub_ticks)
        }
    }
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(not(windows))]
mod unix;
#[cfg(not(windows))]
pub use unix::*;

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn ts_from_unix_secs(secs: i64) -> Timestamp {
        UNIX_EPOCH_TICKS + secs * TICKS_PER_SEC
    }

    #[test]
    fn epoch_and_before_epoch() {
        assert_eq!(
            format_utc_timestamp(ts_from_unix_secs(0)),
            "1970-01-01 00:00:00"
        );
        assert_eq!(
            format_utc_timestamp(ts_from_unix_secs(-1)),
            "1969-12-31 23:59:59"
        );
        // 1969-12-31 23:59:59.500 UTC は秒切り捨てで 23:59:59 になること
        assert_eq!(
            format_utc_timestamp(UNIX_EPOCH_TICKS - 5_000_000),
            "1969-12-31 23:59:59"
        );
    }

    #[test]
    fn leap_years_and_non_leap_1900() {
        // 2000-02-29 12:34:56 UTC (2000年は400の倍数でうるう年)
        // 1970..2000: 30年 + うるう日7回(72,76,80,84,88,92,96) = 10957日, +31(Jan)+28 = 11016日
        let d2000 = 11_016_i64 * 86_400 + 12 * 3_600 + 34 * 60 + 56;
        assert_eq!(
            format_utc_timestamp(ts_from_unix_secs(d2000)),
            "2000-02-29 12:34:56"
        );

        // 2024-02-29 00:00:00 UTC (2024年はうるう年)
        // 2024-01-01 は 1970から54年 + うるう日13回(72..2020) = 19723日, +31+28 = 19782日
        let d2024 = 19_782_i64 * 86_400;
        assert_eq!(
            format_utc_timestamp(ts_from_unix_secs(d2024)),
            "2024-02-29 00:00:00"
        );

        // 1900年は100の倍数かつ400の倍数でないため非うるう年: 1900-02-28 の翌日は 1900-03-01
        // 1900-01-01 は -25567日, 1900-02-28 は -25509日
        assert_eq!(civil_from_days(-25_509), (1900, 2, 28));
        assert_eq!(civil_from_days(-25_508), (1900, 3, 1));
    }

    #[test]
    fn system_time_conversion() {
        let after = UNIX_EPOCH + Duration::new(86_400 + 3_661, 500_000_000);
        let ts_after = system_time_to_timestamp(after).unwrap();
        assert_eq!(format_utc_timestamp(ts_after), "1970-01-02 01:01:01");

        let before = UNIX_EPOCH - Duration::new(1, 0);
        let ts_before = system_time_to_timestamp(before).unwrap();
        assert_eq!(format_utc_timestamp(ts_before), "1969-12-31 23:59:59");
    }

    #[test]
    fn extreme_timestamps_do_not_overflow() {
        let min_str = format_utc_timestamp(i64::MIN);
        let max_str = format_utc_timestamp(i64::MAX);
        assert!(!min_str.is_empty());
        assert!(!max_str.is_empty());
    }
}
