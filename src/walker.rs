use std::collections::HashSet;
use std::ffi::OsString;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::csv_writer::{write_csv_row, AtomicCsvWriter, PendingCommit};
use crate::filter::ExcludeFilter;
use crate::path_util::{
    self, extract_extension, format_with_commas, join_display_path, join_open_path, OutputPaths,
    PATH_SEP,
};
use crate::platform::{self, DirEntryInfo, DirItem, EntryKind, ResolvedRoot};
use crate::summary::{self, DirectStats, FolderSummaryRow, SummaryAggregator};

pub const DETAIL_HEADER: [&str; 8] = [
    "種別",
    "相対パス",
    "拡張子",
    "階層",
    "サイズ(bytes)",
    "更新日時",
    "作成日時",
    "属性",
];

pub const ERROR_HEADER: [&str; 2] = ["相対パス", "エラー内容"];

const CHANNEL_CAPACITY: usize = 64;
const BATCH_BYTE_LIMIT: usize = 64 * 1024;
const BATCH_ROW_LIMIT: usize = 512;
const MAX_EVENT_ERRORS: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalkStage {
    Preparing,
    Walking,
    Summarizing,
    Committing,
    Completed,
}

#[derive(Debug, Clone)]
pub struct ProgressSnapshot {
    pub files: u64,
    pub dirs: u64,
    pub links: u64,
    pub total_bytes: u64,
    pub errors: u64,
    pub excluded: u64,
    pub current_dir: String,
    pub elapsed: Duration,
}

#[derive(Debug, Clone)]
pub enum WalkEvent {
    StageChanged(WalkStage),
    Progress(ProgressSnapshot),
    ErrorRecorded { path: String, message: String },
}

pub struct WalkOptions {
    pub root: ResolvedRoot,
    pub output_paths: Option<OutputPaths>,
    pub jobs: usize,
    pub sort: bool,
    pub absolute: bool,
    pub max_depth: Option<usize>,
    pub filter: ExcludeFilter,
    pub self_exclude: HashSet<String>,
    pub no_summary: bool,
    pub cancel: Option<Arc<AtomicBool>>,
    pub event_tx: Option<mpsc::Sender<WalkEvent>>,
}

#[derive(Debug, Clone)]
pub struct WalkStats {
    pub files: u64,
    pub dirs: u64,
    pub links: u64,
    pub total_bytes: u64,
    pub errors: u64,
    pub excluded: u64,
    pub elapsed: Duration,
    pub detail_csv_written: bool,
    pub error_csv_written: bool,
    pub summary_csv_written: bool,
    pub summary_rows: Vec<FolderSummaryRow>,
}

enum WriterMsg {
    DetailBatch(String),
    ErrorRow { path: String, message: String },
}

struct Progress {
    files: AtomicU64,
    dirs: AtomicU64,
    links: AtomicU64,
    total_bytes: AtomicU64,
    errors: AtomicU64,
    excluded: AtomicU64,
    current_dir: Mutex<String>,
    stop: Mutex<bool>,
    stop_cvar: Condvar,
}

impl Progress {
    fn new() -> Self {
        Self {
            files: AtomicU64::new(0),
            dirs: AtomicU64::new(0),
            links: AtomicU64::new(0),
            total_bytes: AtomicU64::new(0),
            errors: AtomicU64::new(0),
            excluded: AtomicU64::new(0),
            current_dir: Mutex::new(".".to_string()),
            stop: Mutex::new(false),
            stop_cvar: Condvar::new(),
        }
    }

    fn request_stop(&self) {
        let mut stopped = self.stop.lock().unwrap_or_else(|e| e.into_inner());
        *stopped = true;
        self.stop_cvar.notify_all();
    }

    fn set_current_dir(&self, rel_path: &str) {
        if let Ok(mut guard) = self.current_dir.try_lock() {
            guard.clear();
            if rel_path.is_empty() {
                guard.push('.');
            } else {
                guard.push_str(rel_path);
            }
        }
    }
}

struct WorkTask {
    open_path: OsString,
    rel_path: String,
    depth: usize,
    dir_id: usize,
}

struct QueueState {
    stack: Vec<WorkTask>,
    active_workers: usize,
    closed: bool,
}

struct WorkQueue {
    state: Mutex<QueueState>,
    cvar: Condvar,
}

impl WorkQueue {
    fn new(initial_task: WorkTask) -> Self {
        Self {
            state: Mutex::new(QueueState {
                stack: vec![initial_task],
                active_workers: 0,
                closed: false,
            }),
            cvar: Condvar::new(),
        }
    }

    fn pop(&self) -> Option<WorkTask> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if state.closed {
                return None;
            }
            if let Some(task) = state.stack.pop() {
                state.active_workers += 1;
                return Some(task);
            }
            if state.active_workers == 0 {
                state.closed = true;
                self.cvar.notify_all();
                return None;
            }
            state = self.cvar.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn push_many(&self, tasks: Vec<WorkTask>) {
        if tasks.is_empty() {
            return;
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.closed {
            return;
        }
        state.stack.extend(tasks);
        self.cvar.notify_all();
    }

    fn finish_task(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.active_workers = state.active_workers.saturating_sub(1);
        if state.stack.is_empty() && state.active_workers == 0 {
            state.closed = true;
            self.cvar.notify_all();
        }
    }

    fn close(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.closed = true;
        state.stack.clear();
        self.cvar.notify_all();
    }
}

struct ActiveGuard<'a>(&'a WorkQueue);

impl Drop for ActiveGuard<'_> {
    fn drop(&mut self) {
        self.0.finish_task();
    }
}

/// ワーカーが正常終了前にパニック等でDropされた際、abortを立ててキューを閉じるガード。
struct WorkerPanicGuard<'a> {
    abort: &'a AtomicBool,
    queue: &'a WorkQueue,
    completed: bool,
}

impl<'a> WorkerPanicGuard<'a> {
    fn new(abort: &'a AtomicBool, queue: &'a WorkQueue) -> Self {
        Self {
            abort,
            queue,
            completed: false,
        }
    }

    fn disarm(&mut self) {
        self.completed = true;
    }
}

impl Drop for WorkerPanicGuard<'_> {
    fn drop(&mut self) {
        if !self.completed {
            self.abort.store(true, Ordering::Release);
            self.queue.close();
        }
    }
}

struct BatchSender<'a> {
    tx: Option<&'a mpsc::SyncSender<WriterMsg>>,
    buf: String,
    count: usize,
}

impl<'a> BatchSender<'a> {
    fn new(tx: Option<&'a mpsc::SyncSender<WriterMsg>>) -> Self {
        let cap = if tx.is_some() { BATCH_BYTE_LIMIT } else { 0 };
        Self {
            tx,
            buf: String::with_capacity(cap),
            count: 0,
        }
    }

    fn push_entry(
        &mut self,
        entry: &DirEntryInfo,
        name_str: &str,
        display_path: &str,
        depth: usize,
    ) -> Result<(), ()> {
        if self.tx.is_none() {
            return Ok(());
        }
        let ext = if entry.kind == EntryKind::File {
            extract_extension(name_str)
        } else {
            String::new()
        };
        let depth_s = depth.to_string();
        let size_s = entry.size.to_string();
        let mtime_s = entry
            .mtime
            .map(platform::format_timestamp)
            .unwrap_or_default();
        let ctime_s = entry
            .ctime
            .map(platform::format_timestamp)
            .unwrap_or_default();

        write_csv_row(
            &mut self.buf,
            &[
                entry.kind.as_ja_str(),
                display_path,
                &ext,
                &depth_s,
                &size_s,
                &mtime_s,
                &ctime_s,
                entry.attrs,
            ],
        );
        self.count += 1;

        if self.buf.len() >= BATCH_BYTE_LIMIT || self.count >= BATCH_ROW_LIMIT {
            self.flush()?;
        }
        Ok(())
    }

    fn send_error(&self, path: String, message: String) -> Result<(), ()> {
        match self.tx {
            Some(tx) => tx
                .send(WriterMsg::ErrorRow { path, message })
                .map_err(|_| ()),
            None => Ok(()),
        }
    }

    fn flush(&mut self) -> Result<(), ()> {
        let Some(tx) = self.tx else {
            return Ok(());
        };
        if self.buf.is_empty() {
            return Ok(());
        }
        let batch = std::mem::replace(&mut self.buf, String::with_capacity(BATCH_BYTE_LIMIT));
        self.count = 0;
        tx.send(WriterMsg::DetailBatch(batch)).map_err(|_| ())
    }
}

struct SharedContext {
    root_display: String,
    absolute: bool,
    max_depth: Option<usize>,
    filter: ExcludeFilter,
    self_exclude: HashSet<String>,
    summary: Option<Mutex<SummaryAggregator>>,
    progress: Arc<Progress>,
    abort: Arc<AtomicBool>,
    cancel: Option<Arc<AtomicBool>>,
    event_tx: Option<mpsc::Sender<WalkEvent>>,
    emitted_errors: AtomicUsize,
    fatal_error: Mutex<Option<String>>,
}

impl SharedContext {
    fn is_cancelled(&self) -> bool {
        platform::is_interrupted()
            || self
                .cancel
                .as_ref()
                .is_some_and(|c| c.load(Ordering::Acquire))
    }

    fn is_aborted(&self) -> bool {
        self.abort.load(Ordering::Acquire) || self.is_cancelled()
    }

    fn emit_error(&self, path: &str, message: &str) {
        if let Some(tx) = &self.event_tx {
            if self.emitted_errors.fetch_add(1, Ordering::Relaxed) < MAX_EVENT_ERRORS {
                let _ = tx.send(WalkEvent::ErrorRecorded {
                    path: path.to_string(),
                    message: message.to_string(),
                });
            }
        }
    }

    fn set_fatal_error(&self, msg: String) {
        self.abort.store(true, Ordering::Release);
        let mut guard = self.fatal_error.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = Some(msg);
        }
    }

    fn take_fatal_error(&self) -> Option<String> {
        let mut guard = self.fatal_error.lock().unwrap_or_else(|e| e.into_inner());
        guard.take()
    }

    fn is_self_excluded(&self, child_rel_path: &str) -> bool {
        if self.self_exclude.is_empty() {
            return false;
        }
        let full = join_display_path(&self.root_display, child_rel_path, PATH_SEP);
        let norm = path_util::normalize_for_self_exclude(&full, cfg!(windows));
        self.self_exclude.contains(&norm)
    }

    fn format_display_path(&self, rel_path: &str) -> String {
        if self.absolute {
            join_display_path(&self.root_display, rel_path, PATH_SEP)
        } else if rel_path.is_empty() {
            ".".to_string()
        } else {
            rel_path.to_string()
        }
    }
}

fn snapshot_progress(progress: &Progress, start: Instant) -> ProgressSnapshot {
    let cur = progress
        .current_dir
        .lock()
        .map(|g| g.clone())
        .unwrap_or_else(|_| ".".to_string());
    ProgressSnapshot {
        files: progress.files.load(Ordering::Relaxed),
        dirs: progress.dirs.load(Ordering::Relaxed),
        links: progress.links.load(Ordering::Relaxed),
        total_bytes: progress.total_bytes.load(Ordering::Relaxed),
        errors: progress.errors.load(Ordering::Relaxed),
        excluded: progress.excluded.load(Ordering::Relaxed),
        current_dir: cur,
        elapsed: start.elapsed(),
    }
}

fn spawn_progress_thread(
    progress: Arc<Progress>,
    start: Instant,
    event_tx: Option<mpsc::Sender<WalkEvent>>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let interval = if event_tx.is_some() {
            Duration::from_millis(100)
        } else {
            Duration::from_secs(1)
        };
        let mut next_tick = Instant::now() + interval;
        let mut stopped = progress.stop.lock().unwrap_or_else(|e| e.into_inner());
        while !*stopped {
            let wait_dur = next_tick.saturating_duration_since(Instant::now());
            let (guard, _) = progress
                .stop_cvar
                .wait_timeout(stopped, wait_dur)
                .unwrap_or_else(|e| e.into_inner());
            stopped = guard;
            if *stopped {
                break;
            }
            if Instant::now() < next_tick {
                continue;
            }
            next_tick = Instant::now() + interval;
            drop(stopped);

            let snap = snapshot_progress(&progress, start);
            if let Some(tx) = &event_tx {
                let _ = tx.send(WalkEvent::Progress(snap));
            } else {
                let elapsed = snap.elapsed.as_secs_f64();
                let files = format_with_commas(snap.files);
                let dirs = format_with_commas(snap.dirs);
                let links = format_with_commas(snap.links);
                let errors = format_with_commas(snap.errors);
                eprintln!(
                    "[進捗] 経過: {:.1}s | ファイル: {} / フォルダ: {} / リンク: {} | エラー: {} | 現在: {}",
                    elapsed, files, dirs, links, errors, snap.current_dir
                );
            }

            stopped = progress.stop.lock().unwrap_or_else(|e| e.into_inner());
        }
    })
}

fn is_user_cancelled(cancel: &Option<Arc<AtomicBool>>) -> bool {
    platform::is_interrupted() || cancel.as_ref().is_some_and(|c| c.load(Ordering::Acquire))
}

pub fn run_walk(options: WalkOptions) -> Result<WalkStats, String> {
    let start = Instant::now();
    let cancel = options.cancel;
    let event_tx = options.event_tx;

    let emit_stage = |stage: WalkStage| {
        if let Some(tx) = &event_tx {
            let _ = tx.send(WalkEvent::StageChanged(stage));
        }
    };

    if is_user_cancelled(&cancel) {
        return Err("処理が中断されました".to_string());
    }

    // CSV出力が有効な場合のみ、探索開始前に明細一時ファイルを作成してヘッダーを書き込む
    let detail_writer_opt = match &options.output_paths {
        Some(paths) => Some(
            AtomicCsvWriter::create(
                paths.detail.clone(),
                paths.detail_tmp.clone(),
                &DETAIL_HEADER,
            )
            .map_err(|e| {
                format!(
                    "出力ファイル '{}' を作成できません: {}",
                    paths.detail.display(),
                    e
                )
            })?,
        ),
        None => None,
    };

    let root_summary_path = if options.absolute {
        options.root.display_path.clone()
    } else {
        ".".to_string()
    };

    let summary_opt = if options.no_summary {
        None
    } else {
        Some(Mutex::new(SummaryAggregator::new(root_summary_path)))
    };

    let progress = Arc::new(Progress::new());
    let abort = Arc::new(AtomicBool::new(false));

    let ctx = Arc::new(SharedContext {
        root_display: options.root.display_path.clone(),
        absolute: options.absolute,
        max_depth: options.max_depth,
        filter: options.filter,
        self_exclude: options.self_exclude,
        summary: summary_opt,
        progress: Arc::clone(&progress),
        abort: Arc::clone(&abort),
        cancel: cancel.clone(),
        event_tx: event_tx.clone(),
        emitted_errors: AtomicUsize::new(0),
        fatal_error: Mutex::new(None),
    });

    // WorkQueue は並列モード時のみ生成する
    let queue = if options.sort {
        None
    } else {
        Some(Arc::new(WorkQueue::new(WorkTask {
            open_path: options.root.open_path.clone(),
            rel_path: String::new(),
            depth: 0,
            dir_id: 0,
        })))
    };

    // CSV出力が有効な場合のみライタースレッドとチャネルを起動する
    let (tx_opt, writer_handle_opt) = if let (Some(detail_writer), Some(paths)) =
        (detail_writer_opt, options.output_paths.as_ref())
    {
        let (tx, rx) = mpsc::sync_channel::<WriterMsg>(CHANNEL_CAPACITY);
        let writer_abort = Arc::clone(&abort);
        let writer_cancel = cancel.clone();
        let writer_queue = queue.clone();
        let error_final = paths.error.clone();
        let error_tmp = paths.error_tmp.clone();
        let handle = thread::spawn(
            move || -> Result<(PendingCommit, Option<PendingCommit>), String> {
                let mut detail_writer = detail_writer;
                let mut error_writer: Option<AtomicCsvWriter> = None;

                while let Ok(msg) = rx.recv() {
                    if writer_abort.load(Ordering::Acquire) || is_user_cancelled(&writer_cancel) {
                        writer_abort.store(true, Ordering::Release);
                        if let Some(q) = &writer_queue {
                            q.close();
                        }
                        drop(rx);
                        return Err(if is_user_cancelled(&writer_cancel) {
                            "処理が中断されました".to_string()
                        } else {
                            "出力処理が中断されました".to_string()
                        });
                    }

                    let res = match msg {
                        WriterMsg::DetailBatch(batch) => detail_writer.write_raw(&batch),
                        WriterMsg::ErrorRow { path, message } => {
                            if error_writer.is_none() {
                                match AtomicCsvWriter::create(
                                    error_final.clone(),
                                    error_tmp.clone(),
                                    &ERROR_HEADER,
                                ) {
                                    Ok(mut w) => {
                                        let write_res = w.write_row(&[&path, &message]);
                                        error_writer = Some(w);
                                        write_res
                                    }
                                    Err(e) => Err(e),
                                }
                            } else if let Some(w) = error_writer.as_mut() {
                                w.write_row(&[&path, &message])
                            } else {
                                Ok(())
                            }
                        }
                    };

                    if let Err(e) = res {
                        writer_abort.store(true, Ordering::Release);
                        if let Some(q) = &writer_queue {
                            q.close();
                        }
                        // rx をここでドロップしてブロック中の送信側ワーカーを即解放する
                        drop(rx);
                        return Err(format!("CSV書き出し中にエラーが発生しました: {}", e));
                    }
                }

                if is_user_cancelled(&writer_cancel) {
                    return Err("処理が中断されました".to_string());
                }
                if writer_abort.load(Ordering::Acquire) {
                    return Err("出力処理が中断されました".to_string());
                }

                let detail_pending = detail_writer
                    .finish()
                    .map_err(|e| format!("明細CSVの書き出し完了に失敗しました: {}", e))?;

                let error_pending = match error_writer {
                    Some(ew) => Some(
                        ew.finish()
                            .map_err(|e| format!("エラーCSVの書き出し完了に失敗しました: {}", e))?,
                    ),
                    None => None,
                };

                Ok((detail_pending, error_pending))
            },
        );
        (Some(tx), Some(handle))
    } else {
        (None, None)
    };

    emit_stage(WalkStage::Walking);

    // 進捗スレッド起動
    let progress_handle = spawn_progress_thread(Arc::clone(&progress), start, event_tx.clone());

    // 探索実行
    let mut worker_panicked = false;
    if let Some(queue) = queue {
        let num_workers = options.jobs.max(1);
        let mut handles = Vec::with_capacity(num_workers);
        for _ in 0..num_workers {
            let w_ctx = Arc::clone(&ctx);
            let w_queue = Arc::clone(&queue);
            let w_tx = tx_opt.clone();
            handles.push(thread::spawn(move || {
                run_worker(&w_ctx, &w_queue, w_tx.as_ref());
            }));
        }
        for h in handles {
            if h.join().is_err() {
                worker_panicked = true;
                abort.store(true, Ordering::Release);
                queue.close();
            }
        }
        drop(tx_opt);
    } else {
        let sort_res = catch_unwind(AssertUnwindSafe(|| {
            run_sorted(&ctx, tx_opt.as_ref(), options.root.open_path)
        }));
        if sort_res.is_err() {
            worker_panicked = true;
            abort.store(true, Ordering::Release);
        }
        drop(tx_opt);
    }

    // 進捗スレッド停止
    progress.request_stop();
    let _ = progress_handle.join();

    // ライタースレッド完了待機
    let writer_res_opt = writer_handle_opt.map(|h| h.join());

    if worker_panicked {
        return Err("探索スレッドがパニックしたため処理を中断しました".to_string());
    }
    if let Some(fatal_msg) = ctx.take_fatal_error() {
        return Err(fatal_msg);
    }
    if is_user_cancelled(&cancel) {
        return Err("処理が中断されました".to_string());
    }

    let (detail_pending, error_pending) = match writer_res_opt {
        Some(Ok(res)) => {
            let (dp, ep) = res?;
            (Some(dp), ep)
        }
        Some(Err(_)) => return Err("ライタースレッドが予期せず終了しました".to_string()),
        None => (None, None),
    };

    if abort.load(Ordering::Acquire) {
        return Err("出力処理が中断されました".to_string());
    }

    emit_stage(WalkStage::Summarizing);

    // サマリー集計（CSV出力が有効な場合のみサマリーCSVも生成）
    let (summary_pending, summary_rows) = if let Ok(ctx_owned) = Arc::try_unwrap(ctx) {
        if let Some(summary_mutex) = ctx_owned.summary {
            let agg = summary_mutex
                .into_inner()
                .unwrap_or_else(|e| e.into_inner());
            let rows = agg.finalize();
            let pending = if let Some(paths) = options.output_paths {
                Some(
                    summary::write_summary_csv(&rows, paths.summary, paths.summary_tmp).map_err(
                        |e| format!("フォルダサマリーCSVの書き出しに失敗しました: {}", e),
                    )?,
                )
            } else {
                None
            };
            (pending, rows)
        } else {
            (None, Vec::new())
        }
    } else {
        return Err("内部エラー: 集計結果の回収に失敗しました".to_string());
    };

    if is_user_cancelled(&cancel) {
        return Err("処理が中断されました".to_string());
    }

    emit_stage(WalkStage::Committing);

    // 全一時ファイルの書き出し完了後にまとめてリネーム確定する
    let detail_csv_written = if let Some(dp) = detail_pending {
        dp.commit()
            .map_err(|e| format!("明細CSVの確定に失敗しました: {}", e))?;
        true
    } else {
        false
    };

    let error_csv_written = if let Some(ep) = error_pending {
        ep.commit()
            .map_err(|e| format!("エラーCSVの確定に失敗しました: {}", e))?;
        true
    } else {
        false
    };

    let summary_csv_written = if let Some(sp) = summary_pending {
        sp.commit()
            .map_err(|e| format!("フォルダサマリーCSVの確定に失敗しました: {}", e))?;
        true
    } else {
        false
    };

    if let Some(tx) = &event_tx {
        let _ = tx.send(WalkEvent::Progress(snapshot_progress(&progress, start)));
    }
    emit_stage(WalkStage::Completed);

    Ok(WalkStats {
        files: progress.files.load(Ordering::Relaxed),
        dirs: progress.dirs.load(Ordering::Relaxed),
        links: progress.links.load(Ordering::Relaxed),
        total_bytes: progress.total_bytes.load(Ordering::Relaxed),
        errors: progress.errors.load(Ordering::Relaxed),
        excluded: progress.excluded.load(Ordering::Relaxed),
        elapsed: start.elapsed(),
        detail_csv_written,
        error_csv_written,
        summary_csv_written,
        summary_rows,
    })
}

/// ディレクトリ列挙開始のエラーを処理する。
/// ルート（depth 0）の失敗は致命的エラーとして `Err(())` を返す。
fn handle_dir_open_error(
    ctx: &SharedContext,
    sender: &BatchSender<'_>,
    rel_path: &str,
    depth: usize,
    dir_id: usize,
    err_msg: String,
) -> Result<(), ()> {
    if depth == 0 {
        ctx.set_fatal_error(format!(
            "対象フォルダ '{}' の列挙に失敗しました: {}",
            ctx.root_display, err_msg
        ));
        return Err(());
    }
    ctx.progress.errors.fetch_add(1, Ordering::Relaxed);
    let err_path = ctx.format_display_path(rel_path);
    ctx.emit_error(&err_path, &err_msg);
    sender.send_error(err_path, err_msg)?;
    if let Some(summary_mutex) = &ctx.summary {
        let mut agg = summary_mutex.lock().unwrap_or_else(|e| e.into_inner());
        agg.record_direct_stats(
            dir_id,
            DirectStats {
                direct_errors: 1,
                ..DirectStats::default()
            },
        );
    }
    Ok(())
}

/// フォルダ列挙中の個別エラーを統計とエラーCSVへ記録する。
fn record_item_error(
    ctx: &SharedContext,
    sender: &BatchSender<'_>,
    dir_rel_path: &str,
    direct_stats: &mut DirectStats,
    entry_name_opt: Option<OsString>,
    err_msg: String,
) -> Result<(), ()> {
    ctx.progress.errors.fetch_add(1, Ordering::Relaxed);
    direct_stats.direct_errors += 1;
    let err_rel = match entry_name_opt {
        Some(name) => {
            let s = name.to_string_lossy();
            if dir_rel_path.is_empty() {
                s.into_owned()
            } else {
                format!("{}{}{}", dir_rel_path, PATH_SEP, s)
            }
        }
        None => dir_rel_path.to_string(),
    };
    let err_path = ctx.format_display_path(&err_rel);
    ctx.emit_error(&err_path, &err_msg);
    sender.send_error(err_path, err_msg)
}

fn run_worker(ctx: &SharedContext, queue: &WorkQueue, tx: Option<&mpsc::SyncSender<WriterMsg>>) {
    let mut panic_guard = WorkerPanicGuard::new(&ctx.abort, queue);
    let mut sender = BatchSender::new(tx);

    while !ctx.is_aborted() {
        let task = match queue.pop() {
            Some(t) => t,
            None => break,
        };
        let _active_guard = ActiveGuard(queue);

        if ctx.is_aborted() {
            ctx.abort.store(true, Ordering::Release);
            queue.close();
            return;
        }

        ctx.progress.set_current_dir(&task.rel_path);

        let mut direct_stats = DirectStats::default();
        // (open_path, rel_path, summary_display_path, depth, should_descend)
        let mut pending_dirs: Vec<(OsString, String, String, usize, bool)> = Vec::new();
        let child_depth = task.depth + 1;
        let mut stream_aborted = false;

        let read_res = platform::read_dir_streaming(&task.open_path, |item| {
            if ctx.is_aborted() {
                ctx.abort.store(true, Ordering::Release);
                queue.close();
                stream_aborted = true;
                return Err(());
            }

            match item {
                DirItem::Error {
                    entry_name,
                    message,
                } => {
                    if record_item_error(
                        ctx,
                        &sender,
                        &task.rel_path,
                        &mut direct_stats,
                        entry_name,
                        message,
                    )
                    .is_err()
                    {
                        ctx.abort.store(true, Ordering::Release);
                        queue.close();
                        stream_aborted = true;
                        return Err(());
                    }
                }
                DirItem::Entry(entry) => {
                    let name_str = entry.name.to_string_lossy();
                    let child_rel_path = if task.rel_path.is_empty() {
                        name_str.clone().into_owned()
                    } else {
                        format!("{}{}{}", task.rel_path, PATH_SEP, name_str)
                    };

                    if ctx.is_self_excluded(&child_rel_path) {
                        return Ok(());
                    }
                    if !ctx.filter.is_empty() && ctx.filter.is_excluded(&name_str, &child_rel_path)
                    {
                        ctx.progress.excluded.fetch_add(1, Ordering::Relaxed);
                        return Ok(());
                    }

                    let display_path = if ctx.absolute {
                        join_display_path(&ctx.root_display, &child_rel_path, PATH_SEP)
                    } else {
                        child_rel_path.clone()
                    };

                    if sender
                        .push_entry(&entry, &name_str, &display_path, child_depth)
                        .is_err()
                    {
                        ctx.abort.store(true, Ordering::Release);
                        queue.close();
                        stream_aborted = true;
                        return Err(());
                    }

                    match entry.kind {
                        EntryKind::File => {
                            ctx.progress.files.fetch_add(1, Ordering::Relaxed);
                            ctx.progress
                                .total_bytes
                                .fetch_add(entry.size, Ordering::Relaxed);
                            direct_stats.direct_files += 1;
                            direct_stats.direct_bytes =
                                direct_stats.direct_bytes.saturating_add(entry.size);
                            if let Some(mt) = entry.mtime {
                                direct_stats.direct_latest_mtime = Some(
                                    direct_stats
                                        .direct_latest_mtime
                                        .map_or(mt, |cur| cur.max(mt)),
                                );
                            }
                        }
                        EntryKind::Dir => {
                            ctx.progress.dirs.fetch_add(1, Ordering::Relaxed);
                            direct_stats.direct_dirs += 1;
                            let should_descend = match ctx.max_depth {
                                Some(md) => child_depth < md,
                                None => true,
                            };
                            let child_open = if should_descend {
                                join_open_path(&task.open_path, &entry.name)
                            } else {
                                OsString::new()
                            };
                            pending_dirs.push((
                                child_open,
                                child_rel_path,
                                display_path,
                                child_depth,
                                should_descend,
                            ));
                        }
                        EntryKind::Link => {
                            ctx.progress.links.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            }
            Ok(())
        });

        if let Err(err_msg) = read_res {
            if handle_dir_open_error(
                ctx,
                &sender,
                &task.rel_path,
                task.depth,
                task.dir_id,
                err_msg,
            )
            .is_err()
            {
                ctx.abort.store(true, Ordering::Release);
                queue.close();
                return;
            }
            continue;
        }

        if stream_aborted || ctx.is_aborted() {
            ctx.abort.store(true, Ordering::Release);
            queue.close();
            return;
        }

        // 1回のロックで直下統計記録と子フォルダID登録をまとめて実行
        let mut child_tasks: Vec<WorkTask> = Vec::new();
        if let Some(summary_mutex) = &ctx.summary {
            let mut agg = summary_mutex.lock().unwrap_or_else(|e| e.into_inner());
            agg.record_direct_stats(task.dir_id, direct_stats);
            for (child_open, child_rel, summary_display, depth, should_descend) in pending_dirs {
                let child_id = agg.register_dir(task.dir_id, summary_display, depth);
                if should_descend {
                    child_tasks.push(WorkTask {
                        open_path: child_open,
                        rel_path: child_rel,
                        depth,
                        dir_id: child_id,
                    });
                }
            }
        } else {
            for (child_open, child_rel, _summary_display, depth, should_descend) in pending_dirs {
                if should_descend {
                    child_tasks.push(WorkTask {
                        open_path: child_open,
                        rel_path: child_rel,
                        depth,
                        dir_id: 0,
                    });
                }
            }
        }

        // 必ず ActiveGuard が drop される前に子タスクを投入する
        queue.push_many(child_tasks);
    }

    if ctx.is_aborted() {
        ctx.abort.store(true, Ordering::Release);
        queue.close();
        return;
    }

    if sender.flush().is_err() {
        ctx.abort.store(true, Ordering::Release);
        queue.close();
        return;
    }

    panic_guard.disarm();
}

struct SortFrame {
    open_path: OsString,
    rel_path: String,
    depth: usize,
    dir_id: usize,
    entries: std::vec::IntoIter<DirEntryInfo>,
    direct_stats: DirectStats,
}

fn open_sort_frame(
    ctx: &SharedContext,
    sender: &BatchSender<'_>,
    open_path: OsString,
    rel_path: String,
    depth: usize,
    dir_id: usize,
) -> Result<Option<SortFrame>, ()> {
    if ctx.is_aborted() {
        ctx.abort.store(true, Ordering::Release);
        return Err(());
    }

    ctx.progress.set_current_dir(&rel_path);

    let mut read_out = match platform::read_dir_entries(&open_path) {
        Ok(out) => out,
        Err(err_msg) => {
            handle_dir_open_error(ctx, sender, &rel_path, depth, dir_id, err_msg)?;
            return Ok(None);
        }
    };

    let mut direct_stats = DirectStats::default();
    for (entry_name_opt, err_msg) in read_out.errors {
        if ctx.is_aborted() {
            ctx.abort.store(true, Ordering::Release);
            return Err(());
        }
        record_item_error(
            ctx,
            sender,
            &rel_path,
            &mut direct_stats,
            entry_name_opt,
            err_msg,
        )?;
    }

    // フォルダ内名前順（小文字化名昇順、同値は元の名前昇順）
    read_out.entries.sort_by_cached_key(|entry| {
        let orig = entry.name.to_string_lossy().into_owned();
        let lower = orig.to_lowercase();
        (lower, orig)
    });

    Ok(Some(SortFrame {
        open_path,
        rel_path,
        depth,
        dir_id,
        entries: read_out.entries.into_iter(),
        direct_stats,
    }))
}

fn run_sorted(
    ctx: &SharedContext,
    tx: Option<&mpsc::SyncSender<WriterMsg>>,
    root_open_path: OsString,
) -> Result<(), ()> {
    let mut sender = BatchSender::new(tx);
    let mut stack: Vec<SortFrame> = Vec::new();

    match open_sort_frame(ctx, &sender, root_open_path, String::new(), 0, 0) {
        Ok(Some(root_frame)) => stack.push(root_frame),
        Ok(None) => {}
        Err(()) => {
            ctx.abort.store(true, Ordering::Release);
            return Err(());
        }
    }

    while !stack.is_empty() {
        if ctx.is_aborted() {
            ctx.abort.store(true, Ordering::Release);
            return Err(());
        }

        let next_entry = {
            let frame = stack.last_mut().unwrap();
            frame.entries.next()
        };

        let entry = match next_entry {
            Some(e) => e,
            None => {
                let finished = stack.pop().unwrap();
                if let Some(summary_mutex) = &ctx.summary {
                    let mut agg = summary_mutex.lock().unwrap_or_else(|e| e.into_inner());
                    agg.record_direct_stats(finished.dir_id, finished.direct_stats);
                }
                continue;
            }
        };

        let child_to_open: Option<(OsString, String, usize, usize)> = {
            let frame = stack.last_mut().unwrap();

            let name_str = entry.name.to_string_lossy();
            let child_rel_path = if frame.rel_path.is_empty() {
                name_str.clone().into_owned()
            } else {
                format!("{}{}{}", frame.rel_path, PATH_SEP, name_str)
            };

            if ctx.is_self_excluded(&child_rel_path) {
                continue;
            }
            if !ctx.filter.is_empty() && ctx.filter.is_excluded(&name_str, &child_rel_path) {
                ctx.progress.excluded.fetch_add(1, Ordering::Relaxed);
                continue;
            }

            let child_depth = frame.depth + 1;
            let display_path = if ctx.absolute {
                join_display_path(&ctx.root_display, &child_rel_path, PATH_SEP)
            } else {
                child_rel_path.clone()
            };

            if sender
                .push_entry(&entry, &name_str, &display_path, child_depth)
                .is_err()
            {
                ctx.abort.store(true, Ordering::Release);
                return Err(());
            }

            match entry.kind {
                EntryKind::File => {
                    ctx.progress.files.fetch_add(1, Ordering::Relaxed);
                    ctx.progress
                        .total_bytes
                        .fetch_add(entry.size, Ordering::Relaxed);
                    frame.direct_stats.direct_files += 1;
                    frame.direct_stats.direct_bytes =
                        frame.direct_stats.direct_bytes.saturating_add(entry.size);
                    if let Some(mt) = entry.mtime {
                        frame.direct_stats.direct_latest_mtime = Some(
                            frame
                                .direct_stats
                                .direct_latest_mtime
                                .map_or(mt, |cur| cur.max(mt)),
                        );
                    }
                    None
                }
                EntryKind::Dir => {
                    ctx.progress.dirs.fetch_add(1, Ordering::Relaxed);
                    frame.direct_stats.direct_dirs += 1;

                    let parent_dir_id = frame.dir_id;
                    let child_id = if let Some(summary_mutex) = &ctx.summary {
                        let mut agg = summary_mutex.lock().unwrap_or_else(|e| e.into_inner());
                        agg.register_dir(parent_dir_id, display_path, child_depth)
                    } else {
                        0
                    };

                    let should_descend = match ctx.max_depth {
                        Some(md) => child_depth < md,
                        None => true,
                    };
                    if should_descend {
                        let child_open = join_open_path(&frame.open_path, &entry.name);
                        Some((child_open, child_rel_path, child_depth, child_id))
                    } else {
                        None
                    }
                }
                EntryKind::Link => {
                    ctx.progress.links.fetch_add(1, Ordering::Relaxed);
                    None
                }
            }
        };

        if let Some((child_open, child_rel_path, child_depth, child_id)) = child_to_open {
            match open_sort_frame(
                ctx,
                &sender,
                child_open,
                child_rel_path,
                child_depth,
                child_id,
            ) {
                Ok(Some(child_frame)) => stack.push(child_frame),
                Ok(None) => {}
                Err(()) => {
                    ctx.abort.store(true, Ordering::Release);
                    return Err(());
                }
            }
        }
    }

    if ctx.is_aborted() || sender.flush().is_err() {
        ctx.abort.store(true, Ordering::Release);
        return Err(());
    }
    Ok(())
}
