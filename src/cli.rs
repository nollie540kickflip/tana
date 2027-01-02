use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

pub const DEFAULT_JOBS: usize = 4;
pub const MAX_JOBS: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub target: PathBuf,
    pub output: Option<PathBuf>,
    pub jobs: usize,
    pub sort: bool,
    pub absolute: bool,
    pub max_depth: Option<usize>,
    pub exclude_patterns: Vec<String>,
    pub exclude_files: Vec<PathBuf>,
    pub no_summary: bool,
    pub no_csv: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TuiInitialConfig {
    pub target: Option<PathBuf>,
    pub output: Option<PathBuf>,
    pub jobs: usize,
    pub sort: bool,
    pub absolute: bool,
    pub max_depth: Option<usize>,
    pub exclude_patterns: Vec<String>,
    pub exclude_files: Vec<PathBuf>,
    pub no_summary: bool,
    pub export_csv: bool,
}

impl Default for TuiInitialConfig {
    fn default() -> Self {
        Self {
            target: None,
            output: None,
            jobs: DEFAULT_JOBS,
            sort: false,
            absolute: false,
            max_depth: None,
            exclude_patterns: Vec::new(),
            exclude_files: Vec::new(),
            no_summary: false,
            export_csv: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliAction {
    Run(Config),
    Tui(TuiInitialConfig),
    Help,
}

pub fn usage() -> &'static str {
    "使い方:
  tana                           TUIモードで起動
  tana --tui [対象フォルダ] [オプション]
                                     指定値を初期値としてTUIモードで起動
  tana <対象フォルダ> [オプション]
                                     CLIモードで棚卸しを実行

オプション:
  --tui                  TUIモードで起動（他オプションはフォーム初期値として反映）
  -o <出力.csv>          出力CSVパス（省略時: カレントに inventory_YYYYMMDD_HHMMSS.csv）
  --jobs <N>             並列ワーカー数（既定: 4、範囲: 1〜1024。--sort 時は無視）
  --sort                 単一スレッドで名前順・深さ優先の決定的な順序で出力
  --absolute             相対パスではなく絶対パスで出力
  --max-depth <N>        探索する最大階層（ルート直下=1、1以上）
  --exclude <PATTERN>    除外パターン（複数指定可。ワイルドカード */?、大小文字無視）
  --exclude-file <FILE>  除外パターン一覧ファイル（1行1パターン、#コメント対応）
  --no-summary           フォルダサマリーCSV (_folders.csv) を出力しない
  --no-csv               CSVファイルを一切出力せず、集計結果のみ表示する
  -h, --help             このヘルプを表示して終了"
}

fn strip_ascii_prefix_os(arg: &OsStr, prefix: &str) -> Option<OsString> {
    debug_assert!(prefix.is_ascii());
    #[cfg(unix)]
    {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};
        arg.as_bytes()
            .strip_prefix(prefix.as_bytes())
            .map(|rest| OsString::from_vec(rest.to_vec()))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        let wide: Vec<u16> = arg.encode_wide().collect();
        let pwide: Vec<u16> = prefix.bytes().map(u16::from).collect();
        wide.strip_prefix(pwide.as_slice()).map(OsString::from_wide)
    }
    #[cfg(not(any(unix, windows)))]
    {
        arg.to_str()
            .and_then(|s| s.strip_prefix(prefix))
            .map(OsString::from)
    }
}

pub fn parse_args<I, S>(args: I) -> Result<CliAction, String>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let mut iter = args.into_iter().map(Into::into);
    let mut positional: Vec<OsString> = Vec::new();
    let mut output: Option<PathBuf> = None;
    let mut jobs: usize = DEFAULT_JOBS;
    let mut sort = false;
    let mut absolute = false;
    let mut max_depth: Option<usize> = None;
    let mut exclude_patterns: Vec<String> = Vec::new();
    let mut exclude_files: Vec<PathBuf> = Vec::new();
    let mut no_summary = false;
    let mut no_csv = false;
    let mut tui_mode = false;
    let mut saw_any_arg = false;
    let mut after_double_dash = false;

    while let Some(arg) = iter.next() {
        saw_any_arg = true;
        if after_double_dash {
            positional.push(arg);
            continue;
        }

        if arg == "--" {
            after_double_dash = true;
            continue;
        }
        if arg == "-h" || arg == "--help" {
            return Ok(CliAction::Help);
        }
        if arg == "--tui" {
            tui_mode = true;
            continue;
        }
        if arg == "--sort" {
            sort = true;
            continue;
        }
        if arg == "--absolute" {
            absolute = true;
            continue;
        }
        if arg == "--no-summary" {
            no_summary = true;
            continue;
        }
        if arg == "--no-csv" {
            no_csv = true;
            continue;
        }
        if arg == "-o" {
            let val = iter
                .next()
                .ok_or_else(|| "オプション -o に値が指定されていません".to_string())?;
            if val.is_empty() {
                return Err("オプション -o の値が空です".to_string());
            }
            output = Some(PathBuf::from(val));
            continue;
        }
        if let Some(rest) = strip_ascii_prefix_os(&arg, "-o=") {
            if rest.is_empty() {
                return Err("オプション -o の値が空です".to_string());
            }
            output = Some(PathBuf::from(rest));
            continue;
        }
        if let Some(rest) = strip_ascii_prefix_os(&arg, "-o") {
            output = Some(PathBuf::from(rest));
            continue;
        }
        if arg == "--jobs" {
            let val = iter
                .next()
                .ok_or_else(|| "オプション --jobs に値が指定されていません".to_string())?;
            jobs = parse_jobs(&val.to_string_lossy())?;
            continue;
        }
        if let Some(rest) = strip_ascii_prefix_os(&arg, "--jobs=") {
            jobs = parse_jobs(&rest.to_string_lossy())?;
            continue;
        }
        if arg == "--max-depth" {
            let val = iter
                .next()
                .ok_or_else(|| "オプション --max-depth に値が指定されていません".to_string())?;
            max_depth = Some(parse_max_depth(&val.to_string_lossy())?);
            continue;
        }
        if let Some(rest) = strip_ascii_prefix_os(&arg, "--max-depth=") {
            max_depth = Some(parse_max_depth(&rest.to_string_lossy())?);
            continue;
        }
        if arg == "--exclude" {
            let val = iter
                .next()
                .ok_or_else(|| "オプション --exclude に値が指定されていません".to_string())?;
            exclude_patterns.push(val.to_string_lossy().into_owned());
            continue;
        }
        if let Some(rest) = strip_ascii_prefix_os(&arg, "--exclude=") {
            exclude_patterns.push(rest.to_string_lossy().into_owned());
            continue;
        }
        if arg == "--exclude-file" {
            let val = iter
                .next()
                .ok_or_else(|| "オプション --exclude-file に値が指定されていません".to_string())?;
            if val.is_empty() {
                return Err("オプション --exclude-file の値が空です".to_string());
            }
            exclude_files.push(PathBuf::from(val));
            continue;
        }
        if let Some(rest) = strip_ascii_prefix_os(&arg, "--exclude-file=") {
            if rest.is_empty() {
                return Err("オプション --exclude-file の値が空です".to_string());
            }
            exclude_files.push(PathBuf::from(rest));
            continue;
        }
        if strip_ascii_prefix_os(&arg, "-").is_some() && arg != "-" {
            return Err(format!("不明なオプションです: {}", arg.to_string_lossy()));
        }

        positional.push(arg);
    }

    if positional.len() > 1 {
        return Err("対象フォルダは1つだけ指定してください".to_string());
    }

    if !saw_any_arg || tui_mode {
        let export_csv = output.is_some() && !no_csv;
        return Ok(CliAction::Tui(TuiInitialConfig {
            target: positional.pop().map(PathBuf::from),
            output,
            jobs,
            sort,
            absolute,
            max_depth,
            exclude_patterns,
            exclude_files,
            no_summary,
            export_csv,
        }));
    }

    if positional.is_empty() {
        return Err("対象フォルダを指定してください".to_string());
    }

    Ok(CliAction::Run(Config {
        target: PathBuf::from(positional.remove(0)),
        output,
        jobs,
        sort,
        absolute,
        max_depth,
        exclude_patterns,
        exclude_files,
        no_summary,
        no_csv,
    }))
}

fn parse_jobs(raw: &str) -> Result<usize, String> {
    let n: usize = raw
        .parse()
        .map_err(|_| format!("--jobs の値が不正です: {}", raw))?;
    if !(1..=MAX_JOBS).contains(&n) {
        return Err(format!(
            "--jobs は 1 以上 {} 以下で指定してください: {}",
            MAX_JOBS, raw
        ));
    }
    Ok(n)
}

fn parse_max_depth(raw: &str) -> Result<usize, String> {
    let n: usize = raw
        .parse()
        .map_err(|_| format!("--max-depth の値が不正です: {}", raw))?;
    if n < 1 {
        return Err(format!("--max-depth は 1 以上で指定してください: {}", raw));
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults() {
        let action = parse_args(["./target"]).unwrap();
        assert_eq!(
            action,
            CliAction::Run(Config {
                target: PathBuf::from("./target"),
                output: None,
                jobs: 4,
                sort: false,
                absolute: false,
                max_depth: None,
                exclude_patterns: vec![],
                exclude_files: vec![],
                no_summary: false,
                no_csv: false,
            })
        );
    }

    #[test]
    fn all_options_separate_and_equals() {
        let action = parse_args([
            "C:\\data",
            "-oout.csv",
            "--jobs=8",
            "--sort",
            "--absolute",
            "--max-depth=3",
            "--exclude",
            "*.tmp",
            "--exclude=node_modules",
            "--exclude-file=ex.txt",
            "--no-summary",
            "--no-csv",
        ])
        .unwrap();

        assert_eq!(
            action,
            CliAction::Run(Config {
                target: PathBuf::from("C:\\data"),
                output: Some(PathBuf::from("out.csv")),
                jobs: 8,
                sort: true,
                absolute: true,
                max_depth: Some(3),
                exclude_patterns: vec!["*.tmp".to_string(), "node_modules".to_string()],
                exclude_files: vec![PathBuf::from("ex.txt")],
                no_summary: true,
                no_csv: true,
            })
        );
    }

    #[test]
    fn short_output_separate_and_double_dash() {
        let action = parse_args(["-o", "result.csv", "--", "--weird-dir"]).unwrap();
        assert_eq!(
            action,
            CliAction::Run(Config {
                target: PathBuf::from("--weird-dir"),
                output: Some(PathBuf::from("result.csv")),
                jobs: 4,
                sort: false,
                absolute: false,
                max_depth: None,
                exclude_patterns: vec![],
                exclude_files: vec![],
                no_summary: false,
                no_csv: false,
            })
        );
    }

    #[test]
    fn help_flags() {
        assert_eq!(parse_args(["--help"]).unwrap(), CliAction::Help);
        assert_eq!(parse_args(["-h"]).unwrap(), CliAction::Help);
    }

    #[test]
    fn no_args_launches_tui() {
        assert_eq!(
            parse_args::<[&str; 0], &str>([]).unwrap(),
            CliAction::Tui(TuiInitialConfig::default())
        );
    }

    #[test]
    fn tui_flag_prefills_options() {
        let action = parse_args([
            "--tui",
            "./data",
            "-o",
            "out.csv",
            "--jobs=8",
            "--sort",
            "--max-depth=2",
            "--exclude=*.tmp",
        ])
        .unwrap();
        assert_eq!(
            action,
            CliAction::Tui(TuiInitialConfig {
                target: Some(PathBuf::from("./data")),
                output: Some(PathBuf::from("out.csv")),
                jobs: 8,
                sort: true,
                absolute: false,
                max_depth: Some(2),
                exclude_patterns: vec!["*.tmp".to_string()],
                exclude_files: vec![],
                no_summary: false,
                export_csv: true,
            })
        );

        let tui_only = parse_args(["--tui"]).unwrap();
        assert_eq!(tui_only, CliAction::Tui(TuiInitialConfig::default()));

        let tui_no_csv = parse_args(["--tui", "./data", "-o", "out.csv", "--no-csv"]).unwrap();
        match tui_no_csv {
            CliAction::Tui(cfg) => assert!(!cfg.export_csv),
            _ => panic!("unexpected action"),
        }
    }

    #[test]
    fn invalid_values_and_errors() {
        assert!(parse_args(["--sort"]).is_err());
        assert!(parse_args(["a", "b"]).is_err());
        assert!(parse_args(["--tui", "a", "b"]).is_err());
        assert!(parse_args(["dir", "--jobs", "0"]).is_err());
        assert!(parse_args(["dir", "--jobs=1025"]).is_err());
        assert!(parse_args(["dir", "--jobs=abc"]).is_err());
        assert!(parse_args(["dir", "--max-depth", "0"]).is_err());
        assert!(parse_args(["dir", "--max-depth=-1"]).is_err());
        assert!(parse_args(["dir", "-o"]).is_err());
        assert!(parse_args(["dir", "-o="]).is_err());
        assert!(parse_args(["dir", "--exclude"]).is_err());
        assert!(parse_args(["dir", "--exclude-file"]).is_err());
        assert!(parse_args(["dir", "--exclude-file="]).is_err());
        assert!(parse_args(["dir", "--unknown"]).is_err());
    }

    #[test]
    fn short_output_equals_form() {
        let action = parse_args(["dir", "-o=out.csv"]).unwrap();
        match action {
            CliAction::Run(cfg) => assert_eq!(cfg.output, Some(PathBuf::from("out.csv"))),
            _ => panic!("unexpected action"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_attached_option_values() {
        use std::os::unix::ffi::OsStringExt;

        let out_arg = OsString::from_vec(b"-o/tmp/\xff.csv".to_vec());
        let ex_arg = OsString::from_vec(b"--exclude-file=/tmp/\xfe.txt".to_vec());
        let action = parse_args([OsString::from("dir"), out_arg, ex_arg]).unwrap();
        match action {
            CliAction::Run(cfg) => {
                assert_eq!(
                    cfg.output,
                    Some(PathBuf::from(OsString::from_vec(b"/tmp/\xff.csv".to_vec())))
                );
                assert_eq!(
                    cfg.exclude_files,
                    vec![PathBuf::from(OsString::from_vec(b"/tmp/\xfe.txt".to_vec()))]
                );
            }
            _ => panic!("unexpected action"),
        }
    }
}
