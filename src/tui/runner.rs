use std::collections::HashSet;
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
    pub output_paths: Option<OutputPaths>,
    pub target_display: String,
}

pub struct ScanHandle {
    pub walk_rx: mpsc::Receiver<WalkEvent>,
    pub result_rx: mpsc::Receiver<Result<ScanOutcome, String>>,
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
    let (walk_tx, walk_rx) = mpsc::channel::<WalkEvent>();
    let (result_tx, result_rx) = mpsc::channel::<Result<ScanOutcome, String>>();
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_worker = Arc::clone(&cancel);

    let join_handle = thread::spawn(move || {
        let res = run_scan_job(config, cancel_worker, walk_tx);
        let _ = result_tx.send(res);
    });

    ScanHandle {
        walk_rx,
        result_rx,
        cancel,
        join_handle: Some(join_handle),
    }
}

fn run_scan_job(
    config: Config,
    cancel: Arc<AtomicBool>,
    walk_tx: mpsc::Sender<WalkEvent>,
) -> Result<ScanOutcome, String> {
    let _ = walk_tx.send(WalkEvent::StageChanged(WalkStage::Preparing));

    if cancel.load(Ordering::Acquire) {
        return Err("処理が中断されました".to_string());
    }

    let filter =
        ExcludeFilter::from_patterns_and_files(&config.exclude_patterns, &config.exclude_files)?;
    let root = platform::resolve_and_validate_root(&config.target)?;
    let (output_paths, self_exclude, output_paths_return) = if config.no_csv {
        (None, HashSet::new(), None)
    } else {
        let output_csv = config
            .output
            .unwrap_or_else(|| PathBuf::from(platform::default_output_filename()));
        crate::validate_output_path(&output_csv)?;
        let paths = derive_output_paths(&output_csv, std::process::id());
        let self_exclude = crate::build_self_exclude_set(&root.display_path, &paths)?;
        let ret = paths.clone();
        (Some(paths), self_exclude, Some(ret))
    };

    let target_display = root.display_path.clone();

    let stats = walker::run_walk(WalkOptions {
        root,
        output_paths,
        jobs: config.jobs,
        sort: config.sort,
        absolute: config.absolute,
        max_depth: config.max_depth,
        filter,
        self_exclude,
        no_summary: if config.no_csv {
            false
        } else {
            config.no_summary
        },
        cancel: Some(cancel),
        event_tx: Some(walk_tx),
    })?;

    Ok(ScanOutcome {
        stats,
        output_paths: output_paths_return,
        target_display,
    })
}
