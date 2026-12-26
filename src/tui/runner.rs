use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;

use crate::cli::Config;
use crate::filter::ExcludeFilter;
use crate::path_util::{derive_output_paths, OutputPaths};
use crate::platform;
use crate::walker::{self, WalkEvent, WalkOptions, WalkStage, WalkStats};

#[derive(Debug, Clone)]
pub struct ScanOutcome {
    pub stats: WalkStats,
    pub output_paths: OutputPaths,
    pub target_display: String,
}

#[derive(Debug)]
pub enum ScanMessage {
    Walk(WalkEvent),
    Finished(Result<ScanOutcome, String>),
}

pub struct ScanHandle {
    pub rx: mpsc::Receiver<ScanMessage>,
    cancel: Arc<AtomicBool>,
    join_handle: Option<thread::JoinHandle<()>>,
}

impl ScanHandle {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl Drop for ScanHandle {
    fn drop(&mut self) {
        self.cancel();
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

pub fn spawn_scan(config: Config) -> ScanHandle {
    let (tx, rx) = mpsc::channel::<ScanMessage>();
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_worker = Arc::clone(&cancel);

    let join_handle = thread::spawn(move || {
        let res = run_scan_job(config, cancel_worker, &tx);
        let _ = tx.send(ScanMessage::Finished(res));
    });

    ScanHandle {
        rx,
        cancel,
        join_handle: Some(join_handle),
    }
}

fn run_scan_job(
    config: Config,
    cancel: Arc<AtomicBool>,
    msg_tx: &mpsc::Sender<ScanMessage>,
) -> Result<ScanOutcome, String> {
    let _ = msg_tx.send(ScanMessage::Walk(WalkEvent::StageChanged(
        WalkStage::Preparing,
    )));

    if cancel.load(Ordering::Acquire) {
        return Err("処理が中断されました".to_string());
    }

    let filter =
        ExcludeFilter::from_patterns_and_files(&config.exclude_patterns, &config.exclude_files)?;
    let root = platform::resolve_and_validate_root(&config.target)?;
    let output_csv = config
        .output
        .unwrap_or_else(|| PathBuf::from(platform::default_output_filename()));
    crate::validate_output_path(&output_csv)?;

    let output_paths = derive_output_paths(&output_csv, std::process::id());
    let self_exclude = crate::build_self_exclude_set(&root.display_path, &output_paths)?;

    let target_display = root.display_path.clone();
    let output_paths_return = output_paths.clone();

    let (walk_tx, walk_rx) = mpsc::channel::<WalkEvent>();
    let forward_tx = msg_tx.clone();
    let forwarder = thread::spawn(move || {
        while let Ok(ev) = walk_rx.recv() {
            if forward_tx.send(ScanMessage::Walk(ev)).is_err() {
                break;
            }
        }
    });

    let walk_res = walker::run_walk(WalkOptions {
        root,
        output_paths,
        jobs: config.jobs,
        sort: config.sort,
        absolute: config.absolute,
        max_depth: config.max_depth,
        filter,
        self_exclude,
        no_summary: config.no_summary,
        cancel: Some(cancel),
        event_tx: Some(walk_tx),
    });

    let _ = forwarder.join();

    let stats = walk_res?;
    Ok(ScanOutcome {
        stats,
        output_paths: output_paths_return,
        target_display,
    })
}
