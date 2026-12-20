use std::fs;
use std::path::PathBuf;

use crate::platform;

#[derive(Debug, Default, Clone)]
pub struct ExcludeFilter {
    name_patterns: Vec<Vec<char>>,
    path_patterns: Vec<Vec<char>>,
}

impl ExcludeFilter {
    pub fn from_patterns_and_files(
        cli_patterns: &[String],
        exclude_files: &[PathBuf],
    ) -> Result<Self, String> {
        let mut raw_patterns: Vec<String> = Vec::new();
        // CLIの --exclude は前後空白をトリムせずそのまま渡す
        for pat in cli_patterns {
            if !pat.is_empty() {
                raw_patterns.push(pat.clone());
            }
        }
        for file_path in exclude_files {
            let fs_path = platform::to_fs_path(file_path);
            let content = fs::read_to_string(&fs_path).map_err(|e| {
                format!(
                    "除外ファイル '{}' を読み込めません: {}",
                    file_path.display(),
                    e
                )
            })?;
            raw_patterns.extend(parse_exclude_file_content(&content));
        }
        Ok(Self::from_pattern_lines(&raw_patterns))
    }

    pub fn from_pattern_lines(patterns: &[String]) -> Self {
        let mut name_patterns = Vec::new();
        let mut path_patterns = Vec::new();

        for raw in patterns {
            let normalized = normalize_pattern(raw);
            if normalized.is_empty() {
                continue;
            }
            if normalized.contains('/') || normalized.contains('\\') {
                let unified = normalized.replace('\\', "/").to_lowercase();
                path_patterns.push(compress_stars(&unified));
            } else {
                let lower = normalized.to_lowercase();
                name_patterns.push(compress_stars(&lower));
            }
        }

        Self {
            name_patterns,
            path_patterns,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.name_patterns.is_empty() && self.path_patterns.is_empty()
    }

    pub fn is_excluded(&self, entry_name: &str, rel_path: &str) -> bool {
        if !self.name_patterns.is_empty() {
            let name_chars: Vec<char> = entry_name.to_lowercase().chars().collect();
            for pat in &self.name_patterns {
                if wildcard_match_chars(pat, &name_chars) {
                    return true;
                }
            }
        }

        if !self.path_patterns.is_empty() {
            let rel_chars: Vec<char> = rel_path
                .to_lowercase()
                .chars()
                .map(|c| if c == '\\' { '/' } else { c })
                .collect();
            for pat in &self.path_patterns {
                if wildcard_match_chars(pat, &rel_chars) {
                    return true;
                }
            }
        }

        false
    }
}

/// 先頭の `./`・`.\` と末尾の `/`・`\` を除去する。
fn normalize_pattern(raw: &str) -> &str {
    let mut s = raw;
    loop {
        if let Some(rest) = s.strip_prefix("./") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix(".\\") {
            s = rest;
        } else {
            break;
        }
    }
    while let Some(rest) = s.strip_suffix('/').or_else(|| s.strip_suffix('\\')) {
        s = rest;
    }
    s
}

/// 除外ファイルの内容をパースする（BOM・CRLF・空行・#コメント・前後空白に対応）。
pub fn parse_exclude_file_content(content: &str) -> Vec<String> {
    let without_bom = content.strip_prefix('\u{FEFF}').unwrap_or(content);
    let mut out = Vec::new();
    for line in without_bom.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        out.push(trimmed.to_string());
    }
    out
}

fn compress_stars(s: &str) -> Vec<char> {
    let mut out = Vec::with_capacity(s.len());
    let mut prev_star = false;
    for ch in s.chars() {
        if ch == '*' {
            if !prev_star {
                out.push('*');
                prev_star = true;
            }
        } else {
            out.push(ch);
            prev_star = false;
        }
    }
    out
}

/// 再帰バックトラックなしの二ポインタ反復法によるワイルドカード照合。
/// `*` は任意文字列（区切り文字含む）、`?` は任意の1文字にマッチ。
pub fn wildcard_match_chars(pattern: &[char], text: &[char]) -> bool {
    let mut pi = 0;
    let mut ti = 0;
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0;

    while ti < text.len() {
        if pi < pattern.len() && (pattern[pi] == '?' || pattern[pi] == text[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pattern.len() && pattern[pi] == '*' {
            star_pi = Some(pi);
            pi += 1;
            star_ti = ti;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }

    while pi < pattern.len() && pattern[pi] == '*' {
        pi += 1;
    }

    pi == pattern.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn match_ci(pat: &str, text: &str) -> bool {
        let p = compress_stars(&pat.to_lowercase());
        let t: Vec<char> = text.to_lowercase().chars().collect();
        wildcard_match_chars(&p, &t)
    }

    #[test]
    fn wildcard_basic_and_case_insensitive() {
        assert!(match_ci("*.TMP", "foo.tmp"));
        assert!(match_ci("*.tmp", "FOO.TMP"));
        assert!(!match_ci("*.tmp", "foo.txt"));
        assert!(match_ci("file_?.txt", "file_1.txt"));
        assert!(!match_ci("file_?.txt", "file_12.txt"));
        assert!(match_ci("*", ""));
        assert!(match_ci("a*b*c", "axxxbyyyc"));
    }

    #[test]
    fn wildcard_japanese_and_consecutive_stars() {
        assert!(match_ci("資料_?.xlsx", "資料_あ.xlsx"));
        assert!(!match_ci("資料_?.xlsx", "資料_あい.xlsx"));
        assert!(match_ci("***テスト***", "これはテストです"));
        // 連続 * でバックトラック爆発しないことの確認
        let evil_pat = "*a*a*a*a*a*a*a*a*a*a*b";
        let evil_txt = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaac";
        assert!(!match_ci(evil_pat, evil_txt));
    }

    #[test]
    fn name_vs_relative_path_matching() {
        let filter = ExcludeFilter::from_pattern_lines(&[
            "*.log".to_string(),
            "build/*".to_string(),
            r"sub\cache".to_string(),
        ]);

        // 名前パターンはどの階層のエントリ名にもマッチ
        assert!(filter.is_excluded("app.LOG", "dir/sub/app.LOG"));
        // 相対パスパターンはエントリ名単体ではなく相対パスにマッチ
        assert!(filter.is_excluded("a.o", "build/a.o"));
        assert!(filter.is_excluded("a.o", r"build\nested\a.o"));
        assert!(!filter.is_excluded("build", "other/build"));
        // パターン内の \ と / は相互に一致
        assert!(filter.is_excluded("cache", "sub/cache"));
        assert!(filter.is_excluded("cache", r"sub\cache"));
        assert!(!filter.is_excluded("cache", "other/cache"));
    }

    #[test]
    fn exclude_file_parsing() {
        let content = "\u{FEFF}  # コメント行\r\n\r\n  *.tmp  \r\n#別コメント\n  dir/sub/* \n";
        let parsed = parse_exclude_file_content(content);
        assert_eq!(parsed, vec!["*.tmp".to_string(), "dir/sub/*".to_string()]);
    }

    #[test]
    fn pattern_normalization_and_untrimmed_cli() {
        let filter = ExcludeFilter::from_pattern_lines(&[
            "node_modules/".to_string(),
            "./build".to_string(),
            "sub/dir/".to_string(),
            r".\dist\".to_string(),
            r"a\b\".to_string(),
            "./".to_string(),
            r".\".to_string(),
            "/".to_string(),
            r"\".to_string(),
        ]);

        assert!(filter.is_excluded("node_modules", "node_modules"));
        assert!(filter.is_excluded("node_modules", "pkg/node_modules"));
        assert!(filter.is_excluded("build", "build"));
        assert!(filter.is_excluded("build", "nested/build"));
        assert!(filter.is_excluded("dist", "dist"));
        assert!(filter.is_excluded("dir", "sub/dir"));
        assert!(filter.is_excluded("dir", r"sub\dir"));
        assert!(!filter.is_excluded("dir", "other/sub/dir"));
        assert!(filter.is_excluded("b", "a/b"));
        // 空になったパターンは無視され、無関係なファイルにマッチしないこと
        assert!(!filter.is_excluded("keep.txt", "keep.txt"));
        assert!(!filter.is_excluded("", ""));

        // CLIパターンは前後空白を保持する
        let cli_filter =
            ExcludeFilter::from_patterns_and_files(&[" spaced.txt ".to_string()], &[]).unwrap();
        assert!(cli_filter.is_excluded(" spaced.txt ", " spaced.txt "));
        assert!(!cli_filter.is_excluded("spaced.txt", "spaced.txt"));
    }
}
