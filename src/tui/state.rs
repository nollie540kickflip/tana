use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::cli::{Config, TuiInitialConfig, DEFAULT_JOBS, MAX_JOBS};
use crate::filter::ExcludeFilter;
use crate::path_util::{derive_output_paths, OutputPaths};
use crate::platform::{self, Timestamp};
use crate::summary::FolderSummaryRow;
use crate::walker::{ProgressSnapshot, WalkEvent, WalkStage, WalkStats};

pub const MAX_LOG_ENTRIES: usize = 500;
pub const MAX_COLLECTED_ERRORS: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Config,
    Running,
    Results,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigField {
    Target,
    Output,
    Jobs,
    MaxDepth,
    ExportCsv,
    Sort,
    Absolute,
    NoSummary,
    ExcludePatterns,
    ExcludeFiles,
}

impl ConfigField {
    pub const ALL: [ConfigField; 10] = [
        ConfigField::Target,
        ConfigField::Output,
        ConfigField::Jobs,
        ConfigField::MaxDepth,
        ConfigField::ExportCsv,
        ConfigField::Sort,
        ConfigField::Absolute,
        ConfigField::NoSummary,
        ConfigField::ExcludePatterns,
        ConfigField::ExcludeFiles,
    ];

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|&f| f == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        let idx = Self::ALL.iter().position(|&f| f == self).unwrap_or(0);
        Self::ALL[(idx + Self::ALL.len() - 1) % Self::ALL.len()]
    }

    pub fn is_text(self) -> bool {
        matches!(
            self,
            ConfigField::Target
                | ConfigField::Output
                | ConfigField::Jobs
                | ConfigField::MaxDepth
                | ConfigField::ExcludePatterns
                | ConfigField::ExcludeFiles
        )
    }

    pub fn is_multiline(self) -> bool {
        matches!(
            self,
            ConfigField::ExcludePatterns | ConfigField::ExcludeFiles
        )
    }

    pub fn is_checkbox(self) -> bool {
        matches!(
            self,
            ConfigField::ExportCsv
                | ConfigField::Sort
                | ConfigField::Absolute
                | ConfigField::NoSummary
        )
    }
}

#[derive(Debug, Clone, Default)]
pub struct TextField {
    pub value: String,
    pub cursor: usize, // char index
}

impl TextField {
    pub fn new(initial: impl Into<String>) -> Self {
        let value = initial.into();
        let cursor = value.chars().count();
        Self { value, cursor }
    }

    fn byte_index(&self, char_idx: usize) -> usize {
        self.value
            .char_indices()
            .nth(char_idx)
            .map(|(i, _)| i)
            .unwrap_or(self.value.len())
    }

    pub fn insert_char(&mut self, ch: char) {
        let byte_idx = self.byte_index(self.cursor);
        self.value.insert(byte_idx, ch);
        self.cursor += 1;
    }

    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let end = self.byte_index(self.cursor);
        let start = self.byte_index(self.cursor - 1);
        self.value.replace_range(start..end, "");
        self.cursor -= 1;
    }

    pub fn delete(&mut self) {
        let len = self.value.chars().count();
        if self.cursor >= len {
            return;
        }
        let start = self.byte_index(self.cursor);
        let end = self.byte_index(self.cursor + 1);
        self.value.replace_range(start..end, "");
    }

    pub fn move_left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn move_right(&mut self) {
        let len = self.value.chars().count();
        if self.cursor < len {
            self.cursor += 1;
        }
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.value.chars().count();
    }

    pub fn text_before_cursor(&self) -> &str {
        let byte_idx = self.byte_index(self.cursor);
        &self.value[..byte_idx]
    }

    pub fn text_after_cursor(&self) -> &str {
        let byte_idx = self.byte_index(self.cursor);
        &self.value[byte_idx..]
    }
}

#[derive(Debug, Clone)]
pub struct ValidationCheck {
    pub label: &'static str,
    pub field: Option<ConfigField>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ValidationReport {
    pub checks: Vec<ValidationCheck>,
}

impl ValidationReport {
    pub fn is_valid(&self) -> bool {
        self.checks.iter().all(|c| c.error.is_none())
    }

    pub fn error_count(&self) -> usize {
        self.checks.iter().filter(|c| c.error.is_some()).count()
    }

    pub fn field_error(&self, field: ConfigField) -> Option<&str> {
        self.checks
            .iter()
            .find(|c| c.field == Some(field))
            .and_then(|c| c.error.as_deref())
    }
}

#[derive(Debug, Clone)]
pub struct ConfigFormState {
    pub focused: ConfigField,
    pub target: TextField,
    pub output: TextField,
    pub jobs: TextField,
    pub max_depth: TextField,
    pub export_csv: bool,
    pub sort: bool,
    pub absolute: bool,
    pub no_summary: bool,
    pub exclude_patterns: TextField,
    pub exclude_files: TextField,
    pub status_notice: Option<String>,
    pub validation: ValidationReport,
}

impl ConfigFormState {
    pub fn from_initial(initial: &TuiInitialConfig) -> Self {
        let target_str = initial
            .target
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let output_str = initial
            .output
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let max_depth_str = initial.max_depth.map(|n| n.to_string()).unwrap_or_default();
        let exclude_patterns_str = initial.exclude_patterns.join("\n");
        let exclude_files_str = initial
            .exclude_files
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("\n");

        let mut form = Self {
            focused: ConfigField::Target,
            target: TextField::new(target_str),
            output: TextField::new(output_str),
            jobs: TextField::new(initial.jobs.to_string()),
            max_depth: TextField::new(max_depth_str),
            export_csv: initial.export_csv,
            sort: initial.sort,
            absolute: initial.absolute,
            no_summary: initial.no_summary,
            exclude_patterns: TextField::new(exclude_patterns_str),
            exclude_files: TextField::new(exclude_files_str),
            status_notice: None,
            validation: ValidationReport { checks: Vec::new() },
        };
        form.refresh_validation();
        form
    }

    pub fn refresh_validation(&mut self) {
        self.validation = self.validate();
    }

    pub fn reset(&mut self) {
        *self = Self::from_initial(&TuiInitialConfig::default());
        self.status_notice = Some("フォームを初期値にリセットしました".to_string());
    }

    pub fn active_text_field_mut(&mut self) -> Option<&mut TextField> {
        match self.focused {
            ConfigField::Target => Some(&mut self.target),
            ConfigField::Output => Some(&mut self.output),
            ConfigField::Jobs => Some(&mut self.jobs),
            ConfigField::MaxDepth => Some(&mut self.max_depth),
            ConfigField::ExcludePatterns => Some(&mut self.exclude_patterns),
            ConfigField::ExcludeFiles => Some(&mut self.exclude_files),
            ConfigField::ExportCsv
            | ConfigField::Sort
            | ConfigField::Absolute
            | ConfigField::NoSummary => None,
        }
    }

    pub fn toggle_focused_checkbox(&mut self) {
        match self.focused {
            ConfigField::ExportCsv => self.export_csv = !self.export_csv,
            ConfigField::Sort => self.sort = !self.sort,
            ConfigField::Absolute => self.absolute = !self.absolute,
            ConfigField::NoSummary => self.no_summary = !self.no_summary,
            _ => {}
        }
    }

    pub fn parse_exclude_patterns(&self) -> Vec<String> {
        self.exclude_patterns
            .value
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with('#'))
            .map(ToString::to_string)
            .collect()
    }

    pub fn parse_exclude_files(&self) -> Vec<PathBuf> {
        self.exclude_files
            .value
            .lines()
            .flat_map(|line| line.split(','))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .collect()
    }

    pub fn preview_output_paths(&self) -> OutputPaths {
        let base = if self.output.value.trim().is_empty() {
            PathBuf::from("inventory_YYYYMMDD_HHMMSS.csv")
        } else {
            PathBuf::from(self.output.value.trim())
        };
        derive_output_paths(&base, std::process::id())
    }

    pub fn validate(&self) -> ValidationReport {
        let mut checks = Vec::with_capacity(6);

        // 1. Target Folder
        let target_raw = self.target.value.trim();
        let target_err = if target_raw.is_empty() {
            Some("対象フォルダを指定してください".to_string())
        } else {
            let p = PathBuf::from(target_raw);
            let fs_path = platform::to_fs_path(&p);
            if !fs_path.exists() {
                Some(format!("パスが存在しません: '{}'", target_raw))
            } else if !fs_path.is_dir() {
                Some(format!("フォルダではありません: '{}'", target_raw))
            } else {
                None
            }
        };
        checks.push(ValidationCheck {
            label: "Target Folder",
            field: Some(ConfigField::Target),
            error: target_err,
        });

        // 2. Output CSV Path (CSV出力有効時のみ検証)
        let output_raw = self.output.value.trim();
        let output_err = if !self.export_csv || output_raw.is_empty() {
            None
        } else {
            crate::validate_output_path(&PathBuf::from(output_raw)).err()
        };
        checks.push(ValidationCheck {
            label: "Output CSV",
            field: Some(ConfigField::Output),
            error: output_err,
        });

        // 3. Jobs
        let jobs_raw = self.jobs.value.trim();
        let jobs_err = if jobs_raw.is_empty() {
            None
        } else {
            match jobs_raw.parse::<usize>() {
                Ok(n) if (1..=MAX_JOBS).contains(&n) => None,
                Ok(_) => Some(format!("1〜{} の範囲で指定してください", MAX_JOBS)),
                Err(_) => Some("正の整数を入力してください".to_string()),
            }
        };
        checks.push(ValidationCheck {
            label: "Worker Jobs",
            field: Some(ConfigField::Jobs),
            error: jobs_err,
        });

        // 4. Max Depth
        let depth_raw = self.max_depth.value.trim();
        let depth_err = if depth_raw.is_empty() {
            None
        } else {
            match depth_raw.parse::<usize>() {
                Ok(n) if n >= 1 => None,
                Ok(_) => Some("1 以上の整数を指定してください".to_string()),
                Err(_) => Some("正の整数を入力してください".to_string()),
            }
        };
        checks.push(ValidationCheck {
            label: "Max Depth",
            field: Some(ConfigField::MaxDepth),
            error: depth_err,
        });

        // 5. Exclude Files & Patterns
        let ex_patterns = self.parse_exclude_patterns();
        let ex_files = self.parse_exclude_files();
        let exclude_err = ExcludeFilter::from_patterns_and_files(&ex_patterns, &ex_files).err();
        checks.push(ValidationCheck {
            label: "Exclude Rules",
            field: Some(ConfigField::ExcludeFiles),
            error: exclude_err,
        });

        ValidationReport { checks }
    }

    pub fn to_config(&self) -> Result<Config, String> {
        let report = self.validate();
        if let Some(first_err) = report.checks.iter().find_map(|c| c.error.clone()) {
            return Err(first_err);
        }

        let target = PathBuf::from(self.target.value.trim());
        let output = {
            let trimmed = self.output.value.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(PathBuf::from(trimmed))
            }
        };
        let jobs = {
            let trimmed = self.jobs.value.trim();
            if trimmed.is_empty() {
                DEFAULT_JOBS
            } else {
                trimmed
                    .parse::<usize>()
                    .map_err(|_| "並列ワーカー数が不正です".to_string())?
            }
        };
        let max_depth = {
            let trimmed = self.max_depth.value.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(
                    trimmed
                        .parse::<usize>()
                        .map_err(|_| "最大階層が不正です".to_string())?,
                )
            }
        };

        Ok(Config {
            target,
            output: if self.export_csv { output } else { None },
            jobs,
            sort: self.sort,
            absolute: self.absolute,
            max_depth,
            exclude_patterns: self.parse_exclude_patterns(),
            exclude_files: self.parse_exclude_files(),
            no_summary: if self.export_csv {
                self.no_summary
            } else {
                false
            },
            no_csv: !self.export_csv,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepStatus {
    Queued,
    Running,
    Done(Duration),
    Failed,
    Aborted,
}

#[derive(Debug, Clone)]
pub struct PipelineStep {
    pub title: &'static str,
    pub status: StepStatus,
    pub started_at: Option<Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone)]
pub struct LogEntry {
    pub elapsed: Duration,
    pub level: LogLevel,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorRecord {
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct RunningState {
    pub target_label: String,
    pub output_label: String,
    pub export_csv: bool,
    pub jobs: usize,
    pub sort: bool,
    pub no_summary: bool,
    pub started_at: Instant,
    pub spinner_tick: usize,
    pub steps: [PipelineStep; 4],
    pub current_stage: WalkStage,
    pub snapshot: ProgressSnapshot,
    pub logs: VecDeque<LogEntry>,
    pub errors_only: bool,
    pub collected_errors: Vec<ErrorRecord>,
    pub error_overflow: bool,
    pub abort_requested: bool,
    pub fatal_error: Option<String>,
}

impl RunningState {
    pub fn new(config: &Config) -> Self {
        let now = Instant::now();
        let export_csv = !config.no_csv;
        let output_label = if !export_csv {
            "(CSV export disabled — in-memory scan)".to_string()
        } else {
            config
                .output
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| "inventory_YYYYMMDD_HHMMSS.csv (auto)".to_string())
        };
        let mut state = Self {
            target_label: config.target.to_string_lossy().into_owned(),
            output_label,
            export_csv,
            jobs: config.jobs,
            sort: config.sort,
            no_summary: config.no_summary,
            started_at: now,
            spinner_tick: 0,
            steps: [
                PipelineStep {
                    title: "Validate target & build exclude rules",
                    status: StepStatus::Running,
                    started_at: Some(now),
                },
                PipelineStep {
                    title: if export_csv {
                        "Walk filesystem & stream detail CSV"
                    } else {
                        "Walk filesystem (in-memory scan)"
                    },
                    status: StepStatus::Queued,
                    started_at: None,
                },
                PipelineStep {
                    title: if export_csv {
                        "Aggregate folder summary CSV"
                    } else {
                        "Aggregate folder disk usage"
                    },
                    status: StepStatus::Queued,
                    started_at: None,
                },
                PipelineStep {
                    title: if export_csv {
                        "Commit atomic CSV files"
                    } else {
                        "Finalize results view"
                    },
                    status: StepStatus::Queued,
                    started_at: None,
                },
            ],
            current_stage: WalkStage::Preparing,
            snapshot: ProgressSnapshot {
                files: 0,
                dirs: 0,
                links: 0,
                total_bytes: 0,
                errors: 0,
                excluded: 0,
                current_dir: ".".to_string(),
                elapsed: Duration::ZERO,
            },
            logs: VecDeque::with_capacity(MAX_LOG_ENTRIES),
            errors_only: false,
            collected_errors: Vec::new(),
            error_overflow: false,
            abort_requested: false,
            fatal_error: None,
        };
        state.push_log(
            LogLevel::Info,
            format!("棚卸しを開始します: {}", config.target.display()),
        );
        state
    }

    pub fn push_log(&mut self, level: LogLevel, message: String) {
        if self.logs.len() >= MAX_LOG_ENTRIES {
            self.logs.pop_front();
        }
        self.logs.push_back(LogEntry {
            elapsed: self.started_at.elapsed(),
            level,
            message,
        });
    }

    pub fn tick(&mut self) {
        self.spinner_tick = self.spinner_tick.wrapping_add(1);
        if self.fatal_error.is_none() && self.current_stage != WalkStage::Completed {
            self.snapshot.elapsed = self.started_at.elapsed();
        }
    }

    pub fn apply_event(&mut self, event: WalkEvent) {
        match event {
            WalkEvent::StageChanged(stage) => self.advance_stage(stage),
            WalkEvent::Progress(snap) => {
                self.snapshot = snap;
            }
            WalkEvent::ErrorRecorded { path, message } => {
                if self.collected_errors.len() < MAX_COLLECTED_ERRORS {
                    self.collected_errors.push(ErrorRecord {
                        path: path.clone(),
                        message: message.clone(),
                    });
                } else {
                    self.error_overflow = true;
                }
                self.push_log(LogLevel::Error, format!("{}: {}", path, message));
            }
        }
    }

    fn finish_running_steps(&mut self, now: Instant) {
        for step in &mut self.steps {
            if matches!(step.status, StepStatus::Running) {
                let dur = step
                    .started_at
                    .map(|s| now.saturating_duration_since(s))
                    .unwrap_or(Duration::ZERO);
                step.status = StepStatus::Done(dur);
            }
        }
    }

    fn advance_stage(&mut self, stage: WalkStage) {
        let now = Instant::now();
        self.current_stage = stage;
        self.finish_running_steps(now);

        match stage {
            WalkStage::Preparing => {
                self.steps[0].status = StepStatus::Running;
                self.steps[0].started_at = Some(now);
            }
            WalkStage::Walking => {
                if matches!(self.steps[0].status, StepStatus::Queued) {
                    self.steps[0].status = StepStatus::Done(Duration::ZERO);
                }
                self.steps[1].status = StepStatus::Running;
                self.steps[1].started_at = Some(now);
                self.push_log(
                    LogLevel::Info,
                    if self.sort {
                        "探索開始（単一スレッド・名前順ソートモード）".to_string()
                    } else {
                        format!("並列探索開始（ワーカー数: {}）", self.jobs)
                    },
                );
            }
            WalkStage::Summarizing => {
                self.steps[2].status = StepStatus::Running;
                self.steps[2].started_at = Some(now);
                if self.no_summary {
                    self.push_log(
                        LogLevel::Info,
                        "フォルダサマリー生成はスキップ設定（--no-summary）".to_string(),
                    );
                } else {
                    self.push_log(
                        LogLevel::Info,
                        "フォルダ別容量サマリーを集計中...".to_string(),
                    );
                }
            }
            WalkStage::Committing => {
                self.steps[3].status = StepStatus::Running;
                self.steps[3].started_at = Some(now);
                self.push_log(LogLevel::Info, "出力CSVファイルを確定中...".to_string());
            }
            WalkStage::Completed => {
                for step in &mut self.steps {
                    if matches!(step.status, StepStatus::Queued | StepStatus::Running) {
                        step.status = StepStatus::Done(Duration::ZERO);
                    }
                }
                self.push_log(LogLevel::Info, "棚卸しが完了しました".to_string());
            }
        }
    }

    pub fn mark_failed(&mut self, err: String) {
        let status = if self.abort_requested {
            StepStatus::Aborted
        } else {
            StepStatus::Failed
        };
        for step in &mut self.steps {
            if matches!(step.status, StepStatus::Running) {
                step.status = status;
            }
        }
        self.push_log(
            if self.abort_requested {
                LogLevel::Warn
            } else {
                LogLevel::Error
            },
            err.clone(),
        );
        self.fatal_error = Some(err);
    }

    pub fn completed_step_count(&self) -> usize {
        self.steps
            .iter()
            .filter(|s| matches!(s.status, StepStatus::Done(_)))
            .count()
    }

    pub fn throughput_per_sec(&self) -> f64 {
        let secs = self.snapshot.elapsed.as_secs_f64();
        if secs <= 0.05 {
            return 0.0;
        }
        (self.snapshot.files + self.snapshot.dirs + self.snapshot.links) as f64 / secs
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultsTab {
    Summary,
    Usage,
    Errors,
    OutputFiles,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageChartMode {
    Bars,
    Treemap,
}

impl UsageChartMode {
    pub fn toggle(self) -> Self {
        match self {
            UsageChartMode::Bars => UsageChartMode::Treemap,
            UsageChartMode::Treemap => UsageChartMode::Bars,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            UsageChartMode::Bars => "BAR",
            UsageChartMode::Treemap => "TREEMAP",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageItemKind {
    Folder { row_idx: usize },
    DirectFiles,
}

#[derive(Debug, Clone)]
pub struct UsageEntry {
    pub label: String,
    pub full_path: String,
    pub bytes: u64,
    pub share_of_parent: f64,
    pub share_of_root: f64,
    pub files: u64,
    pub dirs: u64,
    pub errors: u64,
    pub latest_mtime: Option<Timestamp>,
    pub kind: UsageItemKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortColumn {
    TotalBytesDesc,
    TotalFilesDesc,
    PathAsc,
    ErrorsDesc,
}

impl SortColumn {
    pub fn next(self) -> Self {
        match self {
            SortColumn::TotalBytesDesc => SortColumn::TotalFilesDesc,
            SortColumn::TotalFilesDesc => SortColumn::PathAsc,
            SortColumn::PathAsc => SortColumn::ErrorsDesc,
            SortColumn::ErrorsDesc => SortColumn::TotalBytesDesc,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SortColumn::TotalBytesDesc => "SIZE ↓",
            SortColumn::TotalFilesDesc => "FILES ↓",
            SortColumn::PathAsc => "PATH ↑",
            SortColumn::ErrorsDesc => "ERRORS ↓",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ResultsState {
    pub stats: WalkStats,
    pub output_paths: Option<OutputPaths>,
    pub target_display: String,
    pub errors: Vec<ErrorRecord>,
    pub error_overflow: bool,
    pub tab: ResultsTab,
    pub filter_query: String,
    pub filter_active: bool,
    pub sort: SortColumn,
    pub filtered_summary_indices: Vec<usize>,
    pub filtered_error_indices: Vec<usize>,
    pub selected_index: usize,
    pub scroll_offset: usize,
    pub id_to_row: HashMap<usize, usize>,
    pub children_by_parent_id: HashMap<usize, Vec<usize>>,
    pub root_row_idx: Option<usize>,
    pub usage_current_row_idx: Option<usize>,
    pub usage_mode: UsageChartMode,
    pub usage_entries: Vec<UsageEntry>,
}

impl ResultsState {
    pub fn new(
        stats: WalkStats,
        output_paths: Option<OutputPaths>,
        target_display: String,
        errors: Vec<ErrorRecord>,
        error_overflow: bool,
    ) -> Self {
        let default_tab = if stats.summary_rows.is_empty() && !errors.is_empty() {
            ResultsTab::Errors
        } else if stats.summary_rows.is_empty() {
            ResultsTab::OutputFiles
        } else {
            ResultsTab::Summary
        };

        let mut id_to_row = HashMap::with_capacity(stats.summary_rows.len());
        let mut children_by_parent_id: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut root_row_idx = None;
        for (idx, row) in stats.summary_rows.iter().enumerate() {
            id_to_row.insert(row.id, idx);
            if let Some(pid) = row.parent_id {
                children_by_parent_id.entry(pid).or_default().push(idx);
            } else if root_row_idx.is_none() {
                root_row_idx = Some(idx);
            }
        }
        if root_row_idx.is_none() && !stats.summary_rows.is_empty() {
            root_row_idx = Some(0);
        }

        let mut state = Self {
            stats,
            output_paths,
            target_display,
            errors,
            error_overflow,
            tab: default_tab,
            filter_query: String::new(),
            filter_active: false,
            sort: SortColumn::TotalBytesDesc,
            filtered_summary_indices: Vec::new(),
            filtered_error_indices: Vec::new(),
            selected_index: 0,
            scroll_offset: 0,
            id_to_row,
            children_by_parent_id,
            root_row_idx,
            usage_current_row_idx: root_row_idx,
            usage_mode: UsageChartMode::Bars,
            usage_entries: Vec::new(),
        };
        state.rebuild_views();
        state
    }

    pub fn rebuild_views(&mut self) {
        let q = self.filter_query.trim().to_lowercase();

        let mut summary_idx: Vec<usize> = self
            .stats
            .summary_rows
            .iter()
            .enumerate()
            .filter(|(_, row)| q.is_empty() || row.display_path.to_lowercase().contains(&q))
            .map(|(i, _)| i)
            .collect();

        let rows = &self.stats.summary_rows;
        match self.sort {
            SortColumn::TotalBytesDesc => summary_idx.sort_by(|&a, &b| {
                rows[b]
                    .total_bytes
                    .cmp(&rows[a].total_bytes)
                    .then_with(|| rows[a].display_path.cmp(&rows[b].display_path))
            }),
            SortColumn::TotalFilesDesc => summary_idx.sort_by(|&a, &b| {
                rows[b]
                    .total_files
                    .cmp(&rows[a].total_files)
                    .then_with(|| rows[b].total_bytes.cmp(&rows[a].total_bytes))
            }),
            SortColumn::PathAsc => {
                summary_idx.sort_by(|&a, &b| rows[a].display_path.cmp(&rows[b].display_path));
            }
            SortColumn::ErrorsDesc => summary_idx.sort_by(|&a, &b| {
                rows[b]
                    .total_errors
                    .cmp(&rows[a].total_errors)
                    .then_with(|| rows[b].total_bytes.cmp(&rows[a].total_bytes))
            }),
        }
        self.filtered_summary_indices = summary_idx;

        self.filtered_error_indices = self
            .errors
            .iter()
            .enumerate()
            .filter(|(_, rec)| {
                q.is_empty()
                    || rec.path.to_lowercase().contains(&q)
                    || rec.message.to_lowercase().contains(&q)
            })
            .map(|(i, _)| i)
            .collect();

        self.rebuild_usage_entries();
        self.clamp_selection();
    }

    pub fn rebuild_usage_entries(&mut self) {
        self.usage_entries.clear();
        let Some(cur_idx) = self.usage_current_row_idx else {
            return;
        };
        let Some(cur) = self.stats.summary_rows.get(cur_idx) else {
            return;
        };

        let q = self.filter_query.trim().to_lowercase();
        let parent_bytes = cur.total_bytes;
        let root_bytes = self
            .root_row_idx
            .and_then(|ri| self.stats.summary_rows.get(ri))
            .map(|r| r.total_bytes)
            .unwrap_or(self.stats.total_bytes)
            .max(parent_bytes);

        let mut child_files_sum: u64 = 0;
        let mut entries: Vec<UsageEntry> = Vec::new();

        if let Some(child_indices) = self.children_by_parent_id.get(&cur.id) {
            for &c_idx in child_indices {
                let row = &self.stats.summary_rows[c_idx];
                child_files_sum = child_files_sum.saturating_add(row.total_files);
                let label = folder_leaf_name(&row.display_path);
                if !q.is_empty()
                    && !label.to_lowercase().contains(&q)
                    && !row.display_path.to_lowercase().contains(&q)
                {
                    continue;
                }
                let share_of_parent = if parent_bytes == 0 {
                    0.0
                } else {
                    (row.total_bytes as f64 / parent_bytes as f64).clamp(0.0, 1.0)
                };
                let share_of_root = if root_bytes == 0 {
                    0.0
                } else {
                    (row.total_bytes as f64 / root_bytes as f64).clamp(0.0, 1.0)
                };
                entries.push(UsageEntry {
                    label,
                    full_path: row.display_path.clone(),
                    bytes: row.total_bytes,
                    share_of_parent,
                    share_of_root,
                    files: row.total_files,
                    dirs: row.total_dirs,
                    errors: row.total_errors,
                    latest_mtime: row.latest_mtime,
                    kind: UsageItemKind::Folder { row_idx: c_idx },
                });
            }
        }

        let direct_files = cur.total_files.saturating_sub(child_files_sum);
        if cur.direct_bytes > 0 || (entries.is_empty() && direct_files > 0) {
            let label = "[direct files]".to_string();
            if q.is_empty() || label.contains(&q) || cur.display_path.to_lowercase().contains(&q) {
                let share_of_parent = if parent_bytes == 0 {
                    0.0
                } else {
                    (cur.direct_bytes as f64 / parent_bytes as f64).clamp(0.0, 1.0)
                };
                let share_of_root = if root_bytes == 0 {
                    0.0
                } else {
                    (cur.direct_bytes as f64 / root_bytes as f64).clamp(0.0, 1.0)
                };
                entries.push(UsageEntry {
                    label,
                    full_path: format!("{} (direct files)", cur.display_path),
                    bytes: cur.direct_bytes,
                    share_of_parent,
                    share_of_root,
                    files: direct_files,
                    dirs: 0,
                    errors: 0,
                    latest_mtime: cur.latest_mtime,
                    kind: UsageItemKind::DirectFiles,
                });
            }
        }

        entries.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.label.cmp(&b.label)));
        self.usage_entries = entries;
    }

    pub fn usage_current_row(&self) -> Option<&FolderSummaryRow> {
        self.usage_current_row_idx
            .and_then(|idx| self.stats.summary_rows.get(idx))
    }

    pub fn usage_breadcrumbs(&self) -> Vec<String> {
        let mut chain = Vec::new();
        let mut cursor = self.usage_current_row_idx;
        let mut guard = 0usize;
        while let Some(idx) = cursor {
            guard += 1;
            if guard > 256 {
                break;
            }
            let Some(row) = self.stats.summary_rows.get(idx) else {
                break;
            };
            if row.parent_id.is_none() {
                chain.push(if row.display_path == "." {
                    folder_leaf_name(&self.target_display)
                } else {
                    row.display_path.clone()
                });
                break;
            }
            chain.push(folder_leaf_name(&row.display_path));
            cursor = row
                .parent_id
                .and_then(|pid| self.id_to_row.get(&pid).copied());
        }
        chain.reverse();
        chain
    }

    pub fn drill_down_usage(&mut self) -> bool {
        let Some(entry) = self.usage_entries.get(self.selected_index) else {
            return false;
        };
        let UsageItemKind::Folder { row_idx } = entry.kind else {
            return false;
        };
        self.usage_current_row_idx = Some(row_idx);
        self.selected_index = 0;
        self.scroll_offset = 0;
        self.rebuild_usage_entries();
        self.clamp_selection();
        true
    }

    pub fn drill_up_usage(&mut self) -> bool {
        let Some(cur_idx) = self.usage_current_row_idx else {
            return false;
        };
        let Some(cur) = self.stats.summary_rows.get(cur_idx) else {
            return false;
        };
        let Some(parent_id) = cur.parent_id else {
            return false;
        };
        let Some(&parent_idx) = self.id_to_row.get(&parent_id) else {
            return false;
        };
        self.usage_current_row_idx = Some(parent_idx);
        self.rebuild_usage_entries();
        self.selected_index = self
            .usage_entries
            .iter()
            .position(|e| e.kind == UsageItemKind::Folder { row_idx: cur_idx })
            .unwrap_or(0);
        self.scroll_offset = 0;
        self.clamp_selection();
        true
    }

    pub fn toggle_usage_mode(&mut self) {
        self.usage_mode = self.usage_mode.toggle();
    }

    pub fn open_selected_folder_in_usage(&mut self) -> bool {
        let Some(&row_idx) = self.filtered_summary_indices.get(self.selected_index) else {
            return false;
        };
        self.usage_current_row_idx = Some(row_idx);
        self.tab = ResultsTab::Usage;
        self.selected_index = 0;
        self.scroll_offset = 0;
        self.rebuild_usage_entries();
        self.clamp_selection();
        true
    }

    pub fn selected_usage_entry(&self) -> Option<&UsageEntry> {
        self.usage_entries.get(self.selected_index)
    }

    pub fn has_children(&self, row_idx: usize) -> bool {
        self.stats
            .summary_rows
            .get(row_idx)
            .and_then(|r| self.children_by_parent_id.get(&r.id))
            .is_some_and(|v| !v.is_empty())
    }

    pub fn current_len(&self) -> usize {
        match self.tab {
            ResultsTab::Summary => self.filtered_summary_indices.len(),
            ResultsTab::Usage => self.usage_entries.len(),
            ResultsTab::Errors => self.filtered_error_indices.len(),
            ResultsTab::OutputFiles => {
                usize::from(self.stats.detail_csv_written)
                    + usize::from(self.stats.summary_csv_written)
                    + usize::from(self.stats.error_csv_written)
            }
        }
    }

    pub fn clamp_selection(&mut self) {
        let len = self.current_len();
        if len == 0 {
            self.selected_index = 0;
            self.scroll_offset = 0;
        } else if self.selected_index >= len {
            self.selected_index = len - 1;
        }
        if self.scroll_offset > self.selected_index {
            self.scroll_offset = self.selected_index;
        }
    }

    pub fn sync_scroll(&mut self, visible_rows: usize) {
        if visible_rows == 0 {
            self.scroll_offset = 0;
            return;
        }
        let len = self.current_len();
        if len == 0 {
            self.scroll_offset = 0;
            return;
        }
        if self.selected_index < self.scroll_offset {
            self.scroll_offset = self.selected_index;
        } else if self.selected_index >= self.scroll_offset + visible_rows {
            self.scroll_offset = self.selected_index + 1 - visible_rows;
        }
        let max_offset = len.saturating_sub(visible_rows);
        if self.scroll_offset > max_offset {
            self.scroll_offset = max_offset;
        }
    }

    pub fn move_selection(&mut self, delta: isize) {
        let len = self.current_len();
        if len == 0 {
            self.selected_index = 0;
            return;
        }
        let next = self.selected_index as isize + delta;
        self.selected_index = next.clamp(0, (len - 1) as isize) as usize;
    }

    pub fn select_tab(&mut self, tab: ResultsTab) {
        if self.tab != tab {
            self.tab = tab;
            self.selected_index = 0;
            self.scroll_offset = 0;
            self.clamp_selection();
        }
    }

    pub fn cycle_sort(&mut self) {
        self.sort = self.sort.next();
        self.rebuild_views();
    }

    pub fn selected_summary_row(&self) -> Option<&FolderSummaryRow> {
        let &idx = self.filtered_summary_indices.get(self.selected_index)?;
        self.stats.summary_rows.get(idx)
    }

    pub fn selected_error_record(&self) -> Option<&ErrorRecord> {
        let &idx = self.filtered_error_indices.get(self.selected_index)?;
        self.errors.get(idx)
    }
}

fn folder_leaf_name(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return path.to_string();
    }
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed)
        .to_string()
}

pub struct AppState {
    pub screen: Screen,
    pub config_form: ConfigFormState,
    pub running: Option<RunningState>,
    pub results: Option<ResultsState>,
    pub should_quit: bool,
}

impl AppState {
    pub fn new(initial: TuiInitialConfig) -> Self {
        Self {
            screen: Screen::Config,
            config_form: ConfigFormState::from_initial(&initial),
            running: None,
            results: None,
            should_quit: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::TuiInitialConfig;

    #[test]
    fn config_validation_rejects_empty_target_and_bad_numbers() {
        let mut form = ConfigFormState::from_initial(&TuiInitialConfig::default());
        let report = form.validate();
        assert!(!report.is_valid());
        assert!(report.field_error(ConfigField::Target).is_some());

        form.target = TextField::new(".");
        form.jobs = TextField::new("0");
        form.max_depth = TextField::new("abc");
        let report2 = form.validate();
        assert!(!report2.is_valid());
        assert!(report2.field_error(ConfigField::Target).is_none());
        assert!(report2.field_error(ConfigField::Jobs).is_some());
        assert!(report2.field_error(ConfigField::MaxDepth).is_some());

        form.jobs = TextField::new("8");
        form.max_depth = TextField::new("3");
        let report3 = form.validate();
        assert!(report3.is_valid());
        let cfg = form.to_config().unwrap();
        assert_eq!(cfg.jobs, 8);
        assert_eq!(cfg.max_depth, Some(3));
    }

    #[test]
    fn results_filtering_and_sorting() {
        let rows = vec![
            FolderSummaryRow {
                id: 0,
                parent_id: None,
                display_path: ".".to_string(),
                depth: 0,
                total_bytes: 1000,
                direct_bytes: 100,
                total_files: 10,
                total_dirs: 2,
                latest_mtime: None,
                total_errors: 1,
            },
            FolderSummaryRow {
                id: 1,
                parent_id: Some(0),
                display_path: "alpha".to_string(),
                depth: 1,
                total_bytes: 600,
                direct_bytes: 600,
                total_files: 2,
                total_dirs: 0,
                latest_mtime: None,
                total_errors: 0,
            },
            FolderSummaryRow {
                id: 2,
                parent_id: Some(0),
                display_path: "beta".to_string(),
                depth: 1,
                total_bytes: 300,
                direct_bytes: 300,
                total_files: 7,
                total_dirs: 0,
                latest_mtime: None,
                total_errors: 3,
            },
        ];
        let stats = WalkStats {
            files: 10,
            dirs: 2,
            links: 0,
            total_bytes: 1000,
            errors: 3,
            excluded: 0,
            elapsed: Duration::from_secs(1),
            detail_csv_written: true,
            error_csv_written: false,
            summary_csv_written: true,
            summary_rows: rows,
        };
        let out = derive_output_paths(&PathBuf::from("out.csv"), 1);
        let mut res = ResultsState::new(stats, Some(out), "/tmp".to_string(), vec![], false);

        assert_eq!(res.filtered_summary_indices, vec![0, 1, 2]);
        res.cycle_sort(); // TotalFilesDesc
        assert_eq!(res.filtered_summary_indices, vec![0, 2, 1]);
        res.cycle_sort(); // PathAsc
        assert_eq!(res.filtered_summary_indices, vec![0, 1, 2]);
        res.cycle_sort(); // ErrorsDesc
        assert_eq!(res.filtered_summary_indices, vec![2, 0, 1]);

        res.filter_query = "ALP".to_string();
        res.rebuild_views();
        assert_eq!(res.filtered_summary_indices, vec![1]);
    }

    #[test]
    fn usage_drill_down_and_up() {
        let rows = vec![
            FolderSummaryRow {
                id: 0,
                parent_id: None,
                display_path: ".".to_string(),
                depth: 0,
                total_bytes: 1000,
                direct_bytes: 100,
                total_files: 10,
                total_dirs: 3,
                latest_mtime: None,
                total_errors: 0,
            },
            FolderSummaryRow {
                id: 1,
                parent_id: Some(0),
                display_path: "media".to_string(),
                depth: 1,
                total_bytes: 700,
                direct_bytes: 200,
                total_files: 6,
                total_dirs: 1,
                latest_mtime: None,
                total_errors: 0,
            },
            FolderSummaryRow {
                id: 3,
                parent_id: Some(1),
                display_path: "media/video".to_string(),
                depth: 2,
                total_bytes: 500,
                direct_bytes: 500,
                total_files: 4,
                total_dirs: 0,
                latest_mtime: None,
                total_errors: 0,
            },
            FolderSummaryRow {
                id: 2,
                parent_id: Some(0),
                display_path: "docs".to_string(),
                depth: 1,
                total_bytes: 200,
                direct_bytes: 200,
                total_files: 2,
                total_dirs: 0,
                latest_mtime: None,
                total_errors: 0,
            },
        ];
        let stats = WalkStats {
            files: 10,
            dirs: 3,
            links: 0,
            total_bytes: 1000,
            errors: 0,
            excluded: 0,
            elapsed: Duration::from_secs(1),
            detail_csv_written: false,
            error_csv_written: false,
            summary_csv_written: false,
            summary_rows: rows,
        };
        let mut res = ResultsState::new(stats, None, "/work/root".to_string(), vec![], false);
        res.select_tab(ResultsTab::Usage);

        // ルート直下: media (700), docs (200), [direct files] (100)
        assert_eq!(res.usage_entries.len(), 3);
        assert_eq!(res.usage_entries[0].label, "media");
        assert_eq!(res.usage_entries[1].label, "docs");
        assert_eq!(res.usage_entries[2].label, "[direct files]");
        assert_eq!(res.usage_entries[2].files, 2);

        // media へドリルダウン
        assert!(res.drill_down_usage());
        assert_eq!(res.usage_breadcrumbs(), vec!["root", "media"]);
        assert_eq!(res.usage_entries.len(), 2);
        assert_eq!(res.usage_entries[0].label, "video");
        assert_eq!(res.usage_entries[1].label, "[direct files]");
        assert_eq!(res.usage_entries[1].bytes, 200);

        // 親へ戻ると media が再選択される
        assert!(res.drill_up_usage());
        assert_eq!(res.usage_breadcrumbs(), vec!["root"]);
        assert_eq!(res.selected_index, 0);
        assert!(!res.drill_up_usage());
    }

    #[test]
    fn running_log_ring_buffer_caps_at_max() {
        let cfg = Config {
            target: PathBuf::from("."),
            output: None,
            jobs: 4,
            sort: false,
            absolute: false,
            max_depth: None,
            exclude_patterns: vec![],
            exclude_files: vec![],
            no_summary: false,
            no_csv: true,
        };
        let mut running = RunningState::new(&cfg);
        for i in 0..(MAX_LOG_ENTRIES + 50) {
            running.push_log(LogLevel::Info, format!("msg {}", i));
        }
        assert_eq!(running.logs.len(), MAX_LOG_ENTRIES);
    }
}
