use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const UTF8_BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];
static TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "tana_integ_{}_{}_{}",
            label,
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("failed to create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn bin_cmd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_tana"))
}

fn read_csv_rows(path: &Path) -> Vec<Vec<String>> {
    let bytes = fs::read(path).expect("failed to read csv");
    assert!(
        bytes.len() >= 3 && bytes[..3] == UTF8_BOM,
        "CSV must start with UTF-8 BOM: {}",
        path.display()
    );
    let text = std::str::from_utf8(&bytes[3..]).expect("CSV must be valid UTF-8");
    assert!(
        text.ends_with("\r\n"),
        "CSV must end with CRLF: {}",
        path.display()
    );

    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut chars = text.chars().peekable();
    let mut in_quotes = false;

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(ch);
            }
        } else {
            match ch {
                '"' => in_quotes = true,
                ',' => {
                    row.push(std::mem::take(&mut field));
                }
                '\r' => {
                    assert_eq!(chars.next(), Some('\n'), "bare CR found in CSV");
                    row.push(std::mem::take(&mut field));
                    rows.push(std::mem::take(&mut row));
                }
                '\n' => {
                    panic!("bare LF found outside quoted field in CSV");
                }
                other => field.push(other),
            }
        }
    }
    assert!(!in_quotes, "unterminated quote in CSV");
    rows
}

fn write_file(path: &Path, content: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

#[test]
fn basic_tree_bom_crlf_summary_and_exit_0() {
    let work = TempDir::new("basic");
    let root = work.path().join("target");
    let out_dir = work.path().join("out");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&out_dir).unwrap();

    write_file(&root.join(".gitignore"), b"abc"); // 3 bytes, ext=""
    write_file(&root.join("a,b.tar.gz"), b"12345"); // 5 bytes, ext="gz", comma in name
    write_file(&root.join("日本語フォルダ/資料.TXT"), b"0123456789"); // 10 bytes, ext="txt"
    fs::create_dir_all(root.join("empty_dir")).unwrap();
    fs::create_dir_all(root.join("nested/deep")).unwrap();
    // Windows の通常ファイル作成 API は末尾ドットを除去するため、Windows では "leaf" を使用する
    let leaf_name = if cfg!(windows) { "leaf" } else { "leaf." };
    write_file(&root.join("nested/deep").join(leaf_name), b"xy"); // 2 bytes, ext=""

    let out_csv = out_dir.join("result.csv");
    let output = bin_cmd()
        .arg(&root)
        .arg("-o")
        .arg(&out_csv)
        .output()
        .expect("failed to execute tana");

    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let summary_csv = out_dir.join("result_folders.csv");
    let error_csv = out_dir.join("result_errors.csv");
    assert!(out_csv.exists());
    assert!(summary_csv.exists());
    assert!(
        !error_csv.exists(),
        "error csv must not exist when no errors"
    );

    // 一時ファイルが残っていないこと
    for entry in fs::read_dir(&out_dir).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!name.contains(".tmp."), "leftover temp file: {}", name);
    }

    let detail_rows = read_csv_rows(&out_csv);
    assert_eq!(
        detail_rows[0],
        vec![
            "種別",
            "相対パス",
            "拡張子",
            "階層",
            "サイズ(bytes)",
            "更新日時",
            "作成日時",
            "属性"
        ]
    );

    let mut by_path: HashMap<String, Vec<String>> = HashMap::new();
    for r in &detail_rows[1..] {
        assert_eq!(r.len(), 8);
        assert_ne!(r[1], ".", "root itself must not be in detail CSV");
        by_path.insert(r[1].clone(), r.clone());
    }

    // 4 files + 4 dirs (empty_dir, nested, nested/deep, 日本語フォルダ) = 8 rows
    assert_eq!(by_path.len(), 8);

    let sep = if cfg!(windows) { "\\" } else { "/" };
    assert_eq!(by_path[".gitignore"][0], "ファイル");
    assert_eq!(by_path[".gitignore"][2], "");
    assert_eq!(by_path[".gitignore"][3], "1");
    assert_eq!(by_path[".gitignore"][4], "3");

    assert_eq!(by_path["a,b.tar.gz"][0], "ファイル");
    assert_eq!(by_path["a,b.tar.gz"][2], "gz");
    assert_eq!(by_path["a,b.tar.gz"][4], "5");

    let jp_file = format!("日本語フォルダ{}資料.TXT", sep);
    assert_eq!(by_path[&jp_file][0], "ファイル");
    assert_eq!(by_path[&jp_file][2], "txt");
    assert_eq!(by_path[&jp_file][3], "2");
    assert_eq!(by_path[&jp_file][4], "10");

    let deep_file = format!("nested{}deep{}{}", sep, sep, leaf_name);
    assert_eq!(by_path[&deep_file][2], "");
    assert_eq!(by_path[&deep_file][3], "3");
    assert_eq!(by_path[&deep_file][4], "2");

    assert_eq!(by_path["empty_dir"][0], "フォルダ");
    assert_eq!(by_path["empty_dir"][2], "");
    assert_eq!(by_path["empty_dir"][4], "0");

    // サマリー検証
    let summary_rows = read_csv_rows(&summary_csv);
    assert_eq!(
        summary_rows[0],
        vec![
            "相対パス",
            "階層",
            "配下合計(bytes)",
            "直下合計(bytes)",
            "配下ファイル数",
            "配下フォルダ数",
            "配下の最新更新日時",
            "エラー数"
        ]
    );
    // 5 folders: root(20B), 日本語フォルダ(10B), nested(2B), nested/deep(2B), empty_dir(0B)
    assert_eq!(summary_rows.len(), 6);
    assert_eq!(summary_rows[1][0], ".");
    assert_eq!(summary_rows[1][1], "0");
    assert_eq!(summary_rows[1][2], "20");
    assert_eq!(summary_rows[1][3], "8");
    assert_eq!(summary_rows[1][4], "4");
    assert_eq!(summary_rows[1][5], "4");
    assert!(!summary_rows[1][6].is_empty());
    assert_eq!(summary_rows[1][7], "0");

    assert_eq!(summary_rows[2][0], "日本語フォルダ");
    assert_eq!(summary_rows[2][2], "10");

    // 同値(2B)はパス昇順: nested -> nested/deep
    assert_eq!(summary_rows[3][0], "nested");
    assert_eq!(summary_rows[3][2], "2");
    assert_eq!(summary_rows[3][3], "0");
    assert_eq!(summary_rows[3][5], "1");

    assert_eq!(summary_rows[4][0], format!("nested{}deep", sep));
    assert_eq!(summary_rows[4][2], "2");
    assert_eq!(summary_rows[4][3], "2");

    assert_eq!(summary_rows[5][0], "empty_dir");
    assert_eq!(summary_rows[5][2], "0");
    assert_eq!(
        summary_rows[5][6], "",
        "empty dir must have blank latest mtime"
    );
}

#[test]
fn sort_order_and_parallel_equivalence() {
    let work = TempDir::new("sort_vs_par");
    let root = work.path().join("target");
    let out_dir = work.path().join("out");
    fs::create_dir_all(&out_dir).unwrap();

    write_file(&root.join("z.txt"), b"1");
    write_file(&root.join("a.txt"), b"22");
    write_file(&root.join("B.txt"), b"333");
    // Windows (NTFS) や macOS (APFS) の大文字小文字非区別 FS では B.txt と b.txt が同一ファイルになる
    let case_sensitive = !root.join("b.txt").exists();
    if case_sensitive {
        write_file(&root.join("b.txt"), b"4444");
    }
    write_file(&root.join("DirA/sub_z.txt"), b"5");
    write_file(&root.join("DirA/sub_a.txt"), b"66");
    write_file(&root.join("dirb/c.txt"), b"777");

    let sort_csv = out_dir.join("sort.csv");
    let par_csv = out_dir.join("par.csv");

    let st1 = bin_cmd()
        .args([
            root.to_str().unwrap(),
            "-o",
            sort_csv.to_str().unwrap(),
            "--sort",
        ])
        .status()
        .unwrap();
    assert_eq!(st1.code(), Some(0));

    let st2 = bin_cmd()
        .args([
            root.to_str().unwrap(),
            "-o",
            par_csv.to_str().unwrap(),
            "--jobs",
            "4",
        ])
        .status()
        .unwrap();
    assert_eq!(st2.code(), Some(0));

    let sort_rows = read_csv_rows(&sort_csv);
    let sep = if cfg!(windows) { "\\" } else { "/" };
    let actual_order: Vec<String> = sort_rows[1..].iter().map(|r| r[1].clone()).collect();
    let mut expected_order = vec!["a.txt".to_string(), "B.txt".to_string()];
    if case_sensitive {
        expected_order.push("b.txt".to_string());
    }
    expected_order.extend([
        "DirA".to_string(),
        format!("DirA{}sub_a.txt", sep),
        format!("DirA{}sub_z.txt", sep),
        "dirb".to_string(),
        format!("dirb{}c.txt", sep),
        "z.txt".to_string(),
    ]);
    assert_eq!(actual_order, expected_order);

    // 明細集合の一致
    let par_rows = read_csv_rows(&par_csv);
    let mut sort_set = sort_rows[1..].to_vec();
    let mut par_set = par_rows[1..].to_vec();
    sort_set.sort();
    par_set.sort();
    assert_eq!(sort_set, par_set);

    // サマリーCSVは完全一致
    let sort_sum = fs::read(out_dir.join("sort_folders.csv")).unwrap();
    let par_sum = fs::read(out_dir.join("par_folders.csv")).unwrap();
    assert_eq!(sort_sum, par_sum);
}

#[test]
fn absolute_max_depth_and_no_summary() {
    let work = TempDir::new("flags");
    let root = work.path().join("target");
    let out_dir = work.path().join("out");
    fs::create_dir_all(&out_dir).unwrap();

    write_file(&root.join("top.txt"), b"1234");
    write_file(&root.join("sub/mid.txt"), b"56789");
    write_file(&root.join("sub/deep/bot.txt"), b"0");

    // --absolute + --max-depth 1
    let out1 = out_dir.join("abs_d1.csv");
    let st1 = bin_cmd()
        .args([
            root.to_str().unwrap(),
            "-o",
            out1.to_str().unwrap(),
            "--absolute",
            "--max-depth=1",
            "--sort",
        ])
        .status()
        .unwrap();
    assert_eq!(st1.code(), Some(0));

    let detail1 = read_csv_rows(&out1);
    assert_eq!(detail1.len(), 3); // header + sub + top.txt
    assert!(detail1[1][1].ends_with("sub"));
    assert!(Path::new(&detail1[1][1]).is_absolute());
    assert!(detail1[2][1].ends_with("top.txt"));
    assert!(Path::new(&detail1[2][1]).is_absolute());

    let sum1 = read_csv_rows(&out_dir.join("abs_d1_folders.csv"));
    assert_eq!(sum1.len(), 3); // header + root + sub
    assert!(Path::new(&sum1[1][0]).is_absolute());
    assert_eq!(sum1[1][1], "0");
    assert_eq!(sum1[1][2], "4");
    // 辿らなかった sub もサマリーに含まれるが配下値は 0 / 空欄
    assert!(sum1[2][0].ends_with("sub"));
    assert_eq!(sum1[2][1], "1");
    assert_eq!(sum1[2][2], "0");
    assert_eq!(sum1[2][4], "0");
    assert_eq!(sum1[2][6], "");

    // --no-summary
    let out2 = out_dir.join("nosum.csv");
    let st2 = bin_cmd()
        .args([
            root.to_str().unwrap(),
            "-o",
            out2.to_str().unwrap(),
            "--no-summary",
        ])
        .status()
        .unwrap();
    assert_eq!(st2.code(), Some(0));
    assert!(out2.exists());
    assert!(!out_dir.join("nosum_folders.csv").exists());
}

#[test]
fn exclude_cli_and_file() {
    let work = TempDir::new("exclude");
    let root = work.path().join("target");
    let out_dir = work.path().join("out");
    fs::create_dir_all(&out_dir).unwrap();

    write_file(&root.join("keep.txt"), b"ok");
    write_file(&root.join("ignore.TMP"), b"no");
    write_file(&root.join("skip_dir/child1.txt"), b"no1");
    write_file(&root.join("skip_dir/child2.txt"), b"no2");
    write_file(&root.join("sub/keep2.txt"), b"ok2");
    write_file(&root.join("sub/secret/a.txt"), b"no3");

    let ex_file = work.path().join("exclude.txt");
    // BOM + CRLF + コメント + 空行 + 前後空白
    fs::write(
        &ex_file,
        "\u{FEFF}  # 除外設定\r\n\r\n  skip_dir  \r\n  sub/secret \r\n",
    )
    .unwrap();

    let out_csv = out_dir.join("filtered.csv");
    let output = bin_cmd()
        .args([
            root.to_str().unwrap(),
            "-o",
            out_csv.to_str().unwrap(),
            "--exclude",
            "*.tmp",
            "--exclude-file",
            ex_file.to_str().unwrap(),
            "--sort",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));

    let rows = read_csv_rows(&out_csv);
    let sep = if cfg!(windows) { "\\" } else { "/" };
    let paths: Vec<String> = rows[1..].iter().map(|r| r[1].clone()).collect();
    assert_eq!(
        paths,
        vec![
            "keep.txt".to_string(),
            "sub".to_string(),
            format!("sub{}keep2.txt", sep),
        ]
    );

    // 除外数は ignore.TMP(1) + skip_dir(1, 配下は数えない) + sub/secret(1) = 3
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("除外数        : 3"),
        "unexpected stderr:\n{}",
        stderr
    );
}

#[test]
fn self_exclude_output_inside_target() {
    let work = TempDir::new("self_exclude");
    let root = work.path().join("target");
    write_file(&root.join("data.txt"), b"hello");

    let out_csv = root.join("out.csv");

    // 1回目（新規作成）と 2回目（既存出力ファイルあり）の両方で確認
    for _ in 0..2 {
        let output = bin_cmd()
            .args([
                root.to_str().unwrap(),
                "-o",
                out_csv.to_str().unwrap(),
                "--sort",
            ])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0));

        let rows = read_csv_rows(&out_csv);
        let paths: Vec<String> = rows[1..].iter().map(|r| r[1].clone()).collect();
        assert_eq!(paths, vec!["data.txt".to_string()]);

        // 自己除外は除外数にカウントしない
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("除外数        : 0"),
            "self exclude must not increment excluded count:\n{}",
            stderr
        );
    }
}

#[cfg(unix)]
#[test]
fn symlink_no_loop_and_recorded_as_link() {
    use std::os::unix::fs::symlink;

    let work = TempDir::new("symlink");
    let root = work.path().join("target");
    let out_dir = work.path().join("out");
    fs::create_dir_all(root.join("sub")).unwrap();
    fs::create_dir_all(&out_dir).unwrap();
    write_file(&root.join("real.txt"), b"123456");

    // 親ディレクトリを指す循環シンボリックリンクとファイルリンク
    symlink(&root, root.join("sub/loop_to_root")).unwrap();
    symlink(root.join("real.txt"), root.join("link_to_file.txt")).unwrap();

    let out_csv = out_dir.join("sym.csv");
    let status = bin_cmd()
        .args([
            root.to_str().unwrap(),
            "-o",
            out_csv.to_str().unwrap(),
            "--sort",
        ])
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(0));

    let rows = read_csv_rows(&out_csv);
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    for r in &rows[1..] {
        map.insert(r[1].clone(), r.clone());
    }
    assert_eq!(map.len(), 4); // link_to_file.txt, real.txt, sub, sub/loop_to_root

    assert_eq!(map["link_to_file.txt"][0], "リンク");
    assert_eq!(map["link_to_file.txt"][2], ""); // リンクは拡張子空
    assert_eq!(map["link_to_file.txt"][4], "0"); // リンクはサイズ0

    assert_eq!(map["sub/loop_to_root"][0], "リンク");
    assert_eq!(map["sub/loop_to_root"][4], "0");

    // サマリーの配下ファイル数にリンクは含めない（real.txt のみで 1）
    let sum_rows = read_csv_rows(&out_dir.join("sym_folders.csv"));
    assert_eq!(sum_rows[1][0], ".");
    assert_eq!(sum_rows[1][4], "1");
    assert_eq!(sum_rows[1][5], "1"); // sub のみ
}

#[test]
fn nonexistent_target_and_bad_args_exit_1() {
    let work = TempDir::new("err1");
    let missing = work.path().join("does_not_exist");
    let out_csv = work.path().join("out.csv");

    // 存在しない対象
    let st = bin_cmd()
        .args([missing.to_str().unwrap(), "-o", out_csv.to_str().unwrap()])
        .status()
        .unwrap();
    assert_eq!(st.code(), Some(1));
    assert!(!out_csv.exists());

    // 出力先の親ディレクトリが存在しない
    let valid_dir = work.path().join("valid");
    fs::create_dir_all(&valid_dir).unwrap();
    let bad_out = work.path().join("no_parent/out.csv");
    let st_parent = bin_cmd()
        .args([valid_dir.to_str().unwrap(), "-o", bad_out.to_str().unwrap()])
        .status()
        .unwrap();
    assert_eq!(st_parent.code(), Some(1));

    // 出力先がパス区切りで終わる場合（存在しないディレクトリ末尾 `/`）も終了コード1
    let trailing_sep_out = format!("{}/", work.path().join("nonexistent_dir").display());
    let st_trailing = bin_cmd()
        .args([valid_dir.to_str().unwrap(), "-o", &trailing_sep_out])
        .status()
        .unwrap();
    assert_eq!(st_trailing.code(), Some(1));
    assert!(!work.path().join("nonexistent_dir").exists());

    // 引数誤り（オプションのみで対象フォルダなし）
    assert_eq!(bin_cmd().args(["--sort"]).status().unwrap().code(), Some(1));
    // 非TTY環境での引数なし起動（TUI）は安全に終了コード1を返す
    let non_tty = bin_cmd()
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .unwrap();
    assert_eq!(non_tty.status.code(), Some(1));
    assert_eq!(
        bin_cmd()
            .args([valid_dir.to_str().unwrap(), "--jobs", "0"])
            .status()
            .unwrap()
            .code(),
        Some(1)
    );
    assert_eq!(
        bin_cmd()
            .args([valid_dir.to_str().unwrap(), "--max-depth", "0"])
            .status()
            .unwrap()
            .code(),
        Some(1)
    );
    assert_eq!(
        bin_cmd()
            .args([valid_dir.to_str().unwrap(), "--unknown"])
            .status()
            .unwrap()
            .code(),
        Some(1)
    );

    // --help は stdout に出して 0
    let help_out = bin_cmd().arg("--help").output().unwrap();
    assert_eq!(help_out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&help_out.stdout).contains("tana"));
}

#[cfg(unix)]
#[test]
fn unreadable_dir_records_error_and_exit_2() {
    use std::os::unix::fs::PermissionsExt;

    let work = TempDir::new("chmod000");
    let root = work.path().join("target");
    let locked = root.join("locked");
    let out_dir = work.path().join("out");
    fs::create_dir_all(&locked).unwrap();
    fs::create_dir_all(&out_dir).unwrap();
    write_file(&root.join("ok.txt"), b"ok");
    write_file(&locked.join("hidden.txt"), b"secret");

    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();

    // root ユーザー等で chmod 000 でも読めてしまう環境はスキップする
    if fs::read_dir(&locked).is_ok() {
        let _ = fs::set_permissions(&locked, fs::Permissions::from_mode(0o755));
        return;
    }

    let out_csv = out_dir.join("errtest.csv");
    let status = bin_cmd()
        .args([root.to_str().unwrap(), "-o", out_csv.to_str().unwrap()])
        .status()
        .unwrap();

    // クリーンアップできるよう先に権限を戻す
    let _ = fs::set_permissions(&locked, fs::Permissions::from_mode(0o755));

    assert_eq!(status.code(), Some(2));

    let err_csv = out_dir.join("errtest_errors.csv");
    assert!(err_csv.exists());
    let err_rows = read_csv_rows(&err_csv);
    assert_eq!(err_rows[0], vec!["相対パス", "エラー内容"]);
    assert_eq!(err_rows.len(), 2);
    assert_eq!(err_rows[1][0], "locked");
    assert!(!err_rows[1][1].is_empty());

    let sum_rows = read_csv_rows(&out_dir.join("errtest_folders.csv"));
    let sum_map: HashMap<String, Vec<String>> = sum_rows[1..]
        .iter()
        .map(|r| (r[0].clone(), r.clone()))
        .collect();
    assert_eq!(sum_map["."][7], "1");
    assert_eq!(sum_map["locked"][7], "1");
}

#[test]
fn parallel_thousands_of_files_no_loss_or_dup() {
    let work = TempDir::new("scale");
    let root = work.path().join("target");
    let out_dir = work.path().join("out");
    fs::create_dir_all(&out_dir).unwrap();

    let dir_count = 30usize;
    let files_per_dir = 100usize;
    let payload = b"0123456789"; // 10 bytes
    for d in 0..dir_count {
        let sub = root.join(format!("dir_{:02}", d));
        fs::create_dir_all(&sub).unwrap();
        for f in 0..files_per_dir {
            fs::write(sub.join(format!("file_{:03}.dat", f)), payload).unwrap();
        }
    }

    let out_csv = out_dir.join("scale.csv");
    let status = bin_cmd()
        .args([
            root.to_str().unwrap(),
            "-o",
            out_csv.to_str().unwrap(),
            "--jobs",
            "4",
        ])
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(0));

    let rows = read_csv_rows(&out_csv);
    let expected_files = dir_count * files_per_dir;
    assert_eq!(rows.len() - 1, expected_files + dir_count);

    let mut seen = HashSet::new();
    let mut file_cnt = 0usize;
    let mut dir_cnt = 0usize;
    for r in &rows[1..] {
        assert!(seen.insert(r[1].clone()), "duplicate path found: {}", r[1]);
        match r[0].as_str() {
            "ファイル" => file_cnt += 1,
            "フォルダ" => dir_cnt += 1,
            other => panic!("unexpected kind: {}", other),
        }
    }
    assert_eq!(file_cnt, expected_files);
    assert_eq!(dir_cnt, dir_count);

    let sum_rows = read_csv_rows(&out_dir.join("scale_folders.csv"));
    assert_eq!(sum_rows[1][0], ".");
    assert_eq!(sum_rows[1][2], (expected_files * payload.len()).to_string());
    assert_eq!(sum_rows[1][4], expected_files.to_string());
    assert_eq!(sum_rows[1][5], dir_count.to_string());
}

#[test]
fn no_csv_skips_all_csv_outputs() {
    let work = TempDir::new("no_csv");
    let root = work.path().join("target");
    let out_dir = work.path().join("out");
    fs::create_dir_all(&out_dir).unwrap();

    write_file(&root.join("a.txt"), b"hello");
    write_file(&root.join("sub/b.txt"), b"world!!");

    let out_csv = out_dir.join("should_not_exist.csv");
    let output = bin_cmd()
        .current_dir(&out_dir)
        .args([
            root.to_str().unwrap(),
            "-o",
            out_csv.to_str().unwrap(),
            "--no-csv",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("CSV出力       : なし (--no-csv)"));
    assert!(stderr.contains("ファイル数    : 2"));
    assert!(
        fs::read_dir(&out_dir).unwrap().next().is_none(),
        "no files should be created when --no-csv is set"
    );
}
