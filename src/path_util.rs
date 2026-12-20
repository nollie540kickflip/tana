use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};

pub const PATH_SEP: char = if cfg!(windows) { '\\' } else { '/' };

/// 符号なし整数を3桁カンマ区切り文字列へ整形する。
#[allow(clippy::manual_is_multiple_of)]
pub fn format_with_commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    let len = s.len();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputPaths {
    pub detail: PathBuf,
    pub detail_tmp: PathBuf,
    pub summary: PathBuf,
    pub summary_tmp: PathBuf,
    pub error: PathBuf,
    pub error_tmp: PathBuf,
}

impl OutputPaths {
    pub fn all_paths(&self) -> [&Path; 6] {
        [
            &self.detail,
            &self.detail_tmp,
            &self.summary,
            &self.summary_tmp,
            &self.error,
            &self.error_tmp,
        ]
    }
}

/// 出力CSVパスから明細・サマリー・エラーとそれぞれの一時ファイルパスを派生させる。
pub fn derive_output_paths(output_csv: &Path, pid: u32) -> OutputPaths {
    let parent = output_csv.parent();
    let file_name = output_csv
        .file_name()
        .unwrap_or_else(|| OsStr::new("output.csv"));
    let stem = strip_csv_suffix(file_name);

    let mut summary_name = stem.clone();
    summary_name.push("_folders.csv");

    let mut error_name = stem;
    error_name.push("_errors.csv");

    let join_parent = |name: OsString| -> PathBuf {
        match parent {
            Some(p) if !p.as_os_str().is_empty() => p.join(name),
            _ => PathBuf::from(name),
        }
    };

    let detail = output_csv.to_path_buf();
    let summary = join_parent(summary_name);
    let error = join_parent(error_name);

    let detail_tmp = make_temp_path(&detail, pid);
    let summary_tmp = make_temp_path(&summary, pid);
    let error_tmp = make_temp_path(&error, pid);

    OutputPaths {
        detail,
        detail_tmp,
        summary,
        summary_tmp,
        error,
        error_tmp,
    }
}

fn strip_csv_suffix(file_name: &OsStr) -> OsString {
    if let Some(s) = file_name.to_str() {
        let bytes = s.as_bytes();
        if bytes.len() >= 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".csv") {
            return OsString::from(&s[..s.len() - 4]);
        }
    }
    file_name.to_os_string()
}

pub fn make_temp_path(final_path: &Path, pid: u32) -> PathBuf {
    let mut name = final_path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| OsString::from("output"));
    name.push(format!(".tmp.{}", pid));
    match final_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.join(name),
        _ => PathBuf::from(name),
    }
}

/// ファイル名から拡張子を抽出する（小文字・ドットなし）。
/// `.gitignore` や `foo.` のような境界ケースでは空文字列を返す。
pub fn extract_extension(file_name: &str) -> String {
    match file_name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => ext.to_lowercase(),
        _ => String::new(),
    }
}

/// 表示用ルートパスと相対パスを結合する。
pub fn join_display_path(root: &str, rel: &str, sep: char) -> String {
    if rel.is_empty() {
        return root.to_string();
    }
    if root.ends_with(sep) {
        format!("{}{}", root, rel)
    } else {
        format!("{}{}{}", root, sep, rel)
    }
}

/// 探索用ディレクトリパスとエントリ名を結合する（非UTF-8名も保持）。
pub fn join_open_path(dir: &OsStr, name: &OsStr) -> OsString {
    Path::new(dir).join(name).into_os_string()
}

/// Windows絶対パスの末尾の余分な `\` を除去する（`C:\` や `\\?\C:\` は維持）。
pub fn strip_trailing_backslash_windows(path: &str) -> &str {
    let mut s = path;
    while s.ends_with('\\') {
        // ドライブルート `C:\` または `\\?\C:\` の末尾 `\` は残す
        let bytes = s.as_bytes();
        let is_drive_root = bytes.len() == 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
        let is_verbatim_drive_root = bytes.len() == 7
            && bytes.starts_with(br"\\?\")
            && bytes[4].is_ascii_alphabetic()
            && bytes[5] == b':';
        if is_drive_root || is_verbatim_drive_root {
            break;
        }
        if s == r"\\" || s == r"\\?\" {
            break;
        }
        s = &s[..s.len() - 1];
    }
    s
}

/// Windows絶対パスを拡張長パス (`\\?\...` / `\\?\UNC\...`) に変換する。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn to_verbatim_windows_path(abs_path: &str) -> String {
    let normalized = abs_path.replace('/', "\\");
    let trimmed = strip_trailing_backslash_windows(&normalized);
    if trimmed.starts_with(r"\\?\") || trimmed.starts_with(r"\\.\") {
        trimmed.to_string()
    } else if let Some(rest) = trimmed.strip_prefix(r"\\") {
        format!(r"\\?\UNC\{}", rest)
    } else {
        format!(r"\\?\{}", trimmed)
    }
}

/// Windows拡張長パス (`\\?\...` / `\\?\UNC\...`) を表示用パスへ復元する。
pub fn strip_verbatim_windows_path(path: &str) -> String {
    if path.len() >= 8
        && path.as_bytes()[..4] == *br"\\?\"
        && path.as_bytes()[4..8].eq_ignore_ascii_case(b"UNC\\")
    {
        format!(r"\\{}", &path[8..])
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        path.to_string()
    }
}

/// Windowsの `FindFirstFileExW` 用検索パターンを構築する。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn build_windows_search_pattern(verbatim_dir: &str) -> String {
    if verbatim_dir.ends_with('\\') {
        format!("{}*", verbatim_dir)
    } else {
        format!(r"{}\*", verbatim_dir)
    }
}

/// 自己除外の比較用にパスを正規化する。
/// Windows: verbatim除去・区切りを `\` に統一・末尾 `\` 整理・小文字化。
/// 非Windows: 区切り `/` 統一・連続 `/` 圧縮・末尾 `/` 整理（ルート `/` 除く）。
pub fn normalize_for_self_exclude(path: &str, is_windows: bool) -> String {
    if is_windows {
        let replaced = path.replace('/', "\\");
        let stripped = strip_verbatim_windows_path(&replaced);
        let trimmed = strip_trailing_backslash_windows(&stripped);
        trimmed.to_lowercase()
    } else {
        let mut out = String::with_capacity(path.len());
        let mut prev_slash = false;
        for ch in path.chars() {
            if ch == '/' {
                if !prev_slash {
                    out.push('/');
                    prev_slash = true;
                }
            } else {
                out.push(ch);
                prev_slash = false;
            }
        }
        while out.len() > 1 && out.ends_with('/') {
            out.pop();
        }
        out
    }
}

/// 非Windows向け: カレントディレクトリと結合し、`.` / `..` を字句的に正規化する
/// （シンボリックリンクは解決しない）。
#[cfg_attr(windows, allow(dead_code))]
pub fn normalize_lexical_unix(path: &Path, cwd: &Path) -> PathBuf {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    };

    let mut stack: Vec<Component<'_>> = Vec::new();
    for comp in joined.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if let Some(Component::Normal(_)) = stack.last() {
                    stack.pop();
                }
            }
            Component::RootDir => {
                stack.clear();
                stack.push(Component::RootDir);
            }
            Component::Prefix(p) => {
                stack.push(Component::Prefix(p));
            }
            Component::Normal(c) => {
                stack.push(Component::Normal(c));
            }
        }
    }

    if stack.is_empty() {
        return PathBuf::from("/");
    }

    let mut out = PathBuf::new();
    for comp in stack {
        out.push(comp.as_os_str());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_edge_cases() {
        assert_eq!(extract_extension("FILE.TXT"), "txt");
        assert_eq!(extract_extension("a.tar.gz"), "gz");
        assert_eq!(extract_extension(".gitignore"), "");
        assert_eq!(extract_extension("foo."), "");
        assert_eq!(extract_extension("README"), "");
        assert_eq!(extract_extension(".env.local"), "local");
        assert_eq!(extract_extension("."), "");
        assert_eq!(extract_extension(".."), "");
        assert_eq!(extract_extension("日本語.PDF"), "pdf");
    }

    #[test]
    fn output_path_derivation() {
        let p1 = derive_output_paths(Path::new("out.csv"), 123);
        assert_eq!(p1.detail, PathBuf::from("out.csv"));
        assert_eq!(p1.detail_tmp, PathBuf::from("out.csv.tmp.123"));
        assert_eq!(p1.summary, PathBuf::from("out_folders.csv"));
        assert_eq!(p1.summary_tmp, PathBuf::from("out_folders.csv.tmp.123"));
        assert_eq!(p1.error, PathBuf::from("out_errors.csv"));
        assert_eq!(p1.error_tmp, PathBuf::from("out_errors.csv.tmp.123"));

        let p2 = derive_output_paths(Path::new("dir/OUT.CSV"), 42);
        assert_eq!(p2.summary, PathBuf::from("dir/OUT_folders.csv"));
        assert_eq!(p2.error, PathBuf::from("dir/OUT_errors.csv"));

        let p3 = derive_output_paths(Path::new("dir/out.txt"), 9);
        assert_eq!(p3.summary, PathBuf::from("dir/out.txt_folders.csv"));
        assert_eq!(p3.error, PathBuf::from("dir/out.txt_errors.csv"));

        // 日本語ファイル名（文字境界安全性の確認）
        let p4 = derive_output_paths(Path::new("棚卸し"), 1);
        assert_eq!(p4.summary, PathBuf::from("棚卸し_folders.csv"));
    }

    #[test]
    fn verbatim_conversion_and_strip() {
        assert_eq!(to_verbatim_windows_path(r"C:\foo\bar"), r"\\?\C:\foo\bar");
        assert_eq!(to_verbatim_windows_path(r"C:\foo\bar\"), r"\\?\C:\foo\bar");
        assert_eq!(to_verbatim_windows_path(r"C:\"), r"\\?\C:\");
        assert_eq!(
            to_verbatim_windows_path(r"\\server\share\dir"),
            r"\\?\UNC\server\share\dir"
        );
        assert_eq!(
            to_verbatim_windows_path(r"\\server\share\"),
            r"\\?\UNC\server\share"
        );
        assert_eq!(
            to_verbatim_windows_path(r"\\?\C:\already\here"),
            r"\\?\C:\already\here"
        );
        assert_eq!(
            to_verbatim_windows_path(r"\\?\UNC\srv\shr"),
            r"\\?\UNC\srv\shr"
        );

        assert_eq!(
            strip_verbatim_windows_path(r"\\?\C:\foo\bar"),
            r"C:\foo\bar"
        );
        assert_eq!(strip_verbatim_windows_path(r"\\?\C:\"), r"C:\");
        assert_eq!(
            strip_verbatim_windows_path(r"\\?\UNC\server\share\foo"),
            r"\\server\share\foo"
        );
        assert_eq!(
            strip_verbatim_windows_path(r"\\?\unc\server\share"),
            r"\\server\share"
        );
        assert_eq!(strip_verbatim_windows_path(r"C:\plain"), r"C:\plain");
    }

    #[test]
    fn windows_search_pattern() {
        assert_eq!(build_windows_search_pattern(r"\\?\C:\foo"), r"\\?\C:\foo\*");
        assert_eq!(build_windows_search_pattern(r"\\?\C:\"), r"\\?\C:\*");
        assert_eq!(
            build_windows_search_pattern(r"\\?\UNC\server\share\foo"),
            r"\\?\UNC\server\share\foo\*"
        );
        assert_eq!(
            build_windows_search_pattern(r"\\?\UNC\server\share\"),
            r"\\?\UNC\server\share\*"
        );
    }

    #[test]
    fn self_exclude_normalization() {
        assert_eq!(
            normalize_for_self_exclude(r"\\?\C:\Data\Out.CSV", true),
            r"c:\data\out.csv"
        );
        assert_eq!(
            normalize_for_self_exclude(r"\\?\UNC\Server\Share\Out.csv", true),
            r"\\server\share\out.csv"
        );
        assert_eq!(normalize_for_self_exclude("/tmp//a/b/", false), "/tmp/a/b");
        assert_eq!(normalize_for_self_exclude("/", false), "/");
    }

    #[test]
    fn lexical_unix_normalization() {
        let cwd = Path::new("/home/user/work");
        assert_eq!(
            normalize_lexical_unix(Path::new("./a/../b/c/"), cwd),
            PathBuf::from("/home/user/work/b/c")
        );
        assert_eq!(
            normalize_lexical_unix(Path::new("/a/b/../../.."), cwd),
            PathBuf::from("/")
        );
    }

    #[test]
    fn display_path_joining() {
        assert_eq!(join_display_path(r"C:\", "a.txt", '\\'), r"C:\a.txt");
        assert_eq!(join_display_path(r"C:\dir", "a.txt", '\\'), r"C:\dir\a.txt");
        assert_eq!(join_display_path("/", "a.txt", '/'), "/a.txt");
        assert_eq!(
            join_display_path("/tmp/dir", "a.txt", '/'),
            "/tmp/dir/a.txt"
        );
        assert_eq!(join_display_path("/tmp/dir", "", '/'), "/tmp/dir");
    }
}
