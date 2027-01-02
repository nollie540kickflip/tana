pub mod runner;
pub mod state;
pub mod theme;
pub mod views;

use std::io::{self, IsTerminal};
use std::sync::mpsc::TryRecvError;
use std::time::Duration;

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;

use crate::cli::TuiInitialConfig;
use crate::tui::runner::{spawn_scan, ScanHandle};
use crate::tui::state::{AppState, LogLevel, ResultsState, ResultsTab, RunningState, Screen};

struct TerminalGuard {
    terminal: Terminal<CrosstermBackend<io::Stdout>>,
}

impl TerminalGuard {
    fn enter() -> io::Result<Self> {
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        if let Err(e) = execute!(stdout, EnterAlternateScreen) {
            let _ = disable_raw_mode();
            return Err(e);
        }
        let backend = CrosstermBackend::new(stdout);
        let terminal = match Terminal::new(backend) {
            Ok(t) => t,
            Err(e) => {
                let mut out = io::stdout();
                let _ = execute!(out, LeaveAlternateScreen);
                let _ = disable_raw_mode();
                return Err(e);
            }
        };
        Ok(Self { terminal })
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(self.terminal.backend_mut(), LeaveAlternateScreen);
        let _ = self.terminal.show_cursor();
    }
}

fn install_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
        prev(info);
    }));
}

pub fn run_tui(initial: TuiInitialConfig) -> Result<(), String> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(
            "TUIモードは対話的ターミナル(TTY)上で実行してください（CLIモードは `tana <対象フォルダ>` を指定）"
                .to_string(),
        );
    }
    install_panic_hook();
    let mut guard =
        TerminalGuard::enter().map_err(|e| format!("TUI の初期化に失敗しました: {}", e))?;

    let mut state = AppState::new(initial);
    let mut active_scan: Option<ScanHandle> = None;
    let mut dirty = true;

    while !state.should_quit {
        // 1. バックグラウンドスキャンからのメッセージをドレイン
        if drain_scan_messages(&mut state, &mut active_scan) {
            dirty = true;
        }

        // 2. スキャン実行中のみスピナー・経過時間更新して再描画
        if state.screen == Screen::Running {
            if let Some(running) = &mut state.running {
                if running.fatal_error.is_none() {
                    running.tick();
                    dirty = true;
                }
            }
        }

        // 3. 変更があるときだけ描画（アイドル時の不要な再描画・CPU/I/O浪費を防止）
        if dirty {
            guard
                .terminal
                .draw(|frame| views::render(frame, &mut state))
                .map_err(|e| format!("画面描画に失敗しました: {}", e))?;
            dirty = false;
        }

        // 4. キー・リサイズイベント待機
        let poll_timeout = if state.screen == Screen::Running {
            Duration::from_millis(50)
        } else {
            Duration::from_millis(200)
        };
        if event::poll(poll_timeout).map_err(|e| format!("イベント待機に失敗しました: {}", e))?
        {
            match event::read().map_err(|e| format!("キー入力の読み取りに失敗しました: {}", e))?
            {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    handle_key(&mut state, &mut active_scan, key);
                    dirty = true;
                }
                Event::Resize(_, _) => {
                    dirty = true;
                }
                _ => {}
            }
        }
    }

    // 終了時に実行中スキャンがあればキャンセルしてクリーンに回収
    if let Some(handle) = active_scan.take() {
        handle.cancel();
        drop(handle);
    }

    Ok(())
}

fn drain_scan_messages(state: &mut AppState, active_scan: &mut Option<ScanHandle>) -> bool {
    let mut changed = false;
    let mut finished_result = None;
    let mut disconnected = false;

    if let Some(handle) = active_scan.as_ref() {
        while let Ok(ev) = handle.walk_rx.try_recv() {
            if let Some(running) = &mut state.running {
                running.apply_event(ev);
                changed = true;
            }
        }
        match handle.result_rx.try_recv() {
            Ok(res) => {
                // 完了前に積まれた残余イベントも回収
                while let Ok(ev) = handle.walk_rx.try_recv() {
                    if let Some(running) = &mut state.running {
                        running.apply_event(ev);
                    }
                }
                finished_result = Some(res);
                changed = true;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                disconnected = true;
                changed = true;
            }
        }
    }

    if let Some(res) = finished_result {
        let _ = active_scan.take();
        match res {
            Ok(outcome) => {
                let (errors, overflow) = state
                    .running
                    .take()
                    .map(|r| (r.collected_errors, r.error_overflow))
                    .unwrap_or_default();
                state.results = Some(ResultsState::new(
                    outcome.stats,
                    outcome.output_paths,
                    outcome.target_display,
                    errors,
                    overflow,
                ));
                state.screen = Screen::Results;
            }
            Err(err) => {
                if let Some(running) = &mut state.running {
                    running.mark_failed(err);
                }
            }
        }
    } else if disconnected {
        let _ = active_scan.take();
        if let Some(running) = &mut state.running {
            if running.fatal_error.is_none() {
                running.mark_failed("スキャンスレッドが予期せず終了しました".to_string());
            }
        }
    }

    changed
}

fn handle_key(state: &mut AppState, active_scan: &mut Option<ScanHandle>, key: KeyEvent) {
    match state.screen {
        Screen::Config => handle_config_key(state, active_scan, key),
        Screen::Running => handle_running_key(state, active_scan, key),
        Screen::Results => handle_results_key(state, key),
    }
}

fn handle_config_key(state: &mut AppState, active_scan: &mut Option<ScanHandle>, key: KeyEvent) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Char('c') if ctrl => {
            state.should_quit = true;
            return;
        }
        KeyCode::Esc => {
            state.should_quit = true;
            return;
        }
        KeyCode::Char('r') if ctrl => {
            state.config_form.reset();
            return;
        }
        KeyCode::F(5) => {
            start_scan_from_form(state, active_scan);
            return;
        }
        KeyCode::Char('s') if ctrl => {
            start_scan_from_form(state, active_scan);
            return;
        }
        KeyCode::Tab => {
            state.config_form.focused = state.config_form.focused.next();
            return;
        }
        KeyCode::BackTab => {
            state.config_form.focused = state.config_form.focused.prev();
            return;
        }
        KeyCode::Down if !state.config_form.focused.is_multiline() => {
            state.config_form.focused = state.config_form.focused.next();
            return;
        }
        KeyCode::Up if !state.config_form.focused.is_multiline() => {
            state.config_form.focused = state.config_form.focused.prev();
            return;
        }
        _ => {}
    }

    state.config_form.status_notice = None;

    if state.config_form.focused.is_checkbox() {
        match key.code {
            KeyCode::Char(' ') | KeyCode::Enter => {
                state.config_form.toggle_focused_checkbox();
                state.config_form.refresh_validation();
            }
            KeyCode::Char('q') => state.should_quit = true,
            _ => {}
        }
        return;
    }

    if state.config_form.focused.is_text() {
        let multiline = state.config_form.focused.is_multiline();
        let mut modified = false;
        match key.code {
            KeyCode::Enter => {
                if multiline {
                    if let Some(f) = state.config_form.active_text_field_mut() {
                        f.insert_char('\n');
                        modified = true;
                    }
                } else {
                    state.config_form.focused = state.config_form.focused.next();
                }
            }
            KeyCode::Backspace => {
                if let Some(f) = state.config_form.active_text_field_mut() {
                    f.backspace();
                    modified = true;
                }
            }
            KeyCode::Delete => {
                if let Some(f) = state.config_form.active_text_field_mut() {
                    f.delete();
                    modified = true;
                }
            }
            KeyCode::Left => {
                if let Some(f) = state.config_form.active_text_field_mut() {
                    f.move_left();
                }
            }
            KeyCode::Right => {
                if let Some(f) = state.config_form.active_text_field_mut() {
                    f.move_right();
                }
            }
            KeyCode::Home => {
                if let Some(f) = state.config_form.active_text_field_mut() {
                    f.home();
                }
            }
            KeyCode::End => {
                if let Some(f) = state.config_form.active_text_field_mut() {
                    f.end();
                }
            }
            KeyCode::Char(ch) if !ctrl => {
                if let Some(f) = state.config_form.active_text_field_mut() {
                    f.insert_char(ch);
                    modified = true;
                }
            }
            _ => {}
        }
        if modified {
            state.config_form.refresh_validation();
        }
    }
}

fn start_scan_from_form(state: &mut AppState, active_scan: &mut Option<ScanHandle>) {
    match state.config_form.to_config() {
        Ok(cfg) => {
            state.running = Some(RunningState::new(&cfg));
            *active_scan = Some(spawn_scan(cfg));
            state.screen = Screen::Running;
        }
        Err(err) => {
            state.config_form.status_notice = Some(format!("入力エラー: {}", err));
        }
    }
}

fn handle_running_key(state: &mut AppState, active_scan: &mut Option<ScanHandle>, key: KeyEvent) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let Some(running) = &mut state.running else {
        return;
    };

    match key.code {
        KeyCode::Char('f') => {
            running.errors_only = !running.errors_only;
        }
        KeyCode::Char('c') if ctrl => {
            if running.fatal_error.is_some() {
                state.should_quit = true;
            } else if !running.abort_requested {
                running.abort_requested = true;
                running.push_log(
                    LogLevel::Warn,
                    "中断リクエストを送信しました...".to_string(),
                );
                if let Some(handle) = active_scan.as_ref() {
                    handle.cancel();
                }
            }
        }
        KeyCode::Char('c') => {
            if running.fatal_error.is_none() && !running.abort_requested {
                running.abort_requested = true;
                running.push_log(
                    LogLevel::Warn,
                    "中断リクエストを送信しました...".to_string(),
                );
                if let Some(handle) = active_scan.as_ref() {
                    handle.cancel();
                }
            }
        }
        KeyCode::Enter | KeyCode::Esc if running.fatal_error.is_some() => {
            state.running = None;
            state.screen = Screen::Config;
        }
        KeyCode::Char('q') => {
            if let Some(handle) = active_scan.as_ref() {
                handle.cancel();
            }
            state.should_quit = true;
        }
        _ => {}
    }
}

fn handle_results_key(state: &mut AppState, key: KeyEvent) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    if ctrl && key.code == KeyCode::Char('c') {
        state.should_quit = true;
        return;
    }

    let Some(res) = &mut state.results else {
        return;
    };

    if res.filter_active {
        match key.code {
            KeyCode::Enter => {
                res.filter_active = false;
            }
            KeyCode::Esc => {
                res.filter_active = false;
                res.filter_query.clear();
                res.rebuild_views();
            }
            KeyCode::Backspace => {
                res.filter_query.pop();
                res.rebuild_views();
            }
            KeyCode::Char(ch) if !ctrl => {
                res.filter_query.push(ch);
                res.rebuild_views();
            }
            _ => {}
        }
        return;
    }

    match key.code {
        KeyCode::Char('q') => state.should_quit = true,
        KeyCode::Char('n') => {
            state.screen = Screen::Config;
        }
        KeyCode::Char('/') => {
            res.filter_active = true;
        }
        KeyCode::Esc => {
            if !res.filter_query.is_empty() {
                res.filter_query.clear();
                res.rebuild_views();
            }
        }
        KeyCode::Char('s') => {
            if res.tab == ResultsTab::Summary {
                res.cycle_sort();
            }
        }
        KeyCode::Char('v') => {
            if res.tab == ResultsTab::Usage {
                res.toggle_usage_mode();
            }
        }
        KeyCode::Enter => match res.tab {
            ResultsTab::Usage => {
                res.drill_down_usage();
            }
            ResultsTab::Summary => {
                res.open_selected_folder_in_usage();
            }
            _ => {}
        },
        KeyCode::Char('l') | KeyCode::Right => {
            if res.tab == ResultsTab::Usage {
                res.drill_down_usage();
            }
        }
        KeyCode::Backspace | KeyCode::Char('h') | KeyCode::Left => {
            if res.tab == ResultsTab::Usage {
                res.drill_up_usage();
            }
        }
        KeyCode::Char('1') => res.select_tab(ResultsTab::Summary),
        KeyCode::Char('2') => res.select_tab(ResultsTab::Usage),
        KeyCode::Char('3') => res.select_tab(ResultsTab::Errors),
        KeyCode::Char('4') => res.select_tab(ResultsTab::OutputFiles),
        KeyCode::Char('j') | KeyCode::Down => res.move_selection(1),
        KeyCode::Char('k') | KeyCode::Up => res.move_selection(-1),
        KeyCode::PageDown => res.move_selection(10),
        KeyCode::PageUp => res.move_selection(-10),
        KeyCode::Home | KeyCode::Char('g') => res.selected_index = 0,
        KeyCode::End | KeyCode::Char('G') => {
            let len = res.current_len();
            res.selected_index = len.saturating_sub(1);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    use super::*;
    use crate::cli::Config;
    use crate::path_util::derive_output_paths;
    use crate::summary::FolderSummaryRow;
    use crate::tui::state::ErrorRecord;
    use crate::walker::WalkStats;

    fn render_to_string(state: &mut AppState, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| views::render(f, state)).unwrap();
        let buf = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..height {
            for x in 0..width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn renders_all_three_screens_without_panic() {
        // 1. Config screen (120x36 & 80x24)
        let mut state = AppState::new(TuiInitialConfig::default());
        let cfg_screen = render_to_string(&mut state, 120, 36);
        assert!(cfg_screen.contains("Inventory Configuration"));
        assert!(cfg_screen.contains("Scan Properties"));
        assert!(cfg_screen.contains("Validation"));
        let _small = render_to_string(&mut state, 80, 24);
        let tiny = render_to_string(&mut state, 50, 12);
        assert!(tiny.contains("too small"));

        // 2. Running screen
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
        state.running = Some(RunningState::new(&cfg));
        state.screen = Screen::Running;
        let run_screen = render_to_string(&mut state, 120, 36);
        assert!(run_screen.contains("Execution Pipeline"));
        assert!(run_screen.contains("Live Counters"));
        assert!(run_screen.contains("Live Stream Output"));

        // 3. Results screen (Summary, Usage Bars, Usage Treemap, Output CSVs disabled)
        let stats = WalkStats {
            files: 42,
            dirs: 5,
            links: 1,
            total_bytes: 1024 * 1024,
            errors: 1,
            excluded: 3,
            elapsed: Duration::from_millis(520),
            detail_csv_written: false,
            error_csv_written: false,
            summary_csv_written: false,
            summary_rows: vec![
                FolderSummaryRow {
                    id: 0,
                    parent_id: None,
                    display_path: ".".to_string(),
                    depth: 0,
                    total_bytes: 1024 * 1024,
                    direct_bytes: 256 * 1024,
                    total_files: 42,
                    total_dirs: 5,
                    latest_mtime: None,
                    total_errors: 1,
                },
                FolderSummaryRow {
                    id: 1,
                    parent_id: Some(0),
                    display_path: "assets".to_string(),
                    depth: 1,
                    total_bytes: 768 * 1024,
                    direct_bytes: 768 * 1024,
                    total_files: 30,
                    total_dirs: 2,
                    latest_mtime: None,
                    total_errors: 0,
                },
            ],
        };
        state.results = Some(ResultsState::new(
            stats,
            None,
            "/work/sample".to_string(),
            vec![ErrorRecord {
                path: "secret".to_string(),
                message: "Permission denied".to_string(),
            }],
            false,
        ));
        state.screen = Screen::Results;
        let res_screen = render_to_string(&mut state, 120, 36);
        assert!(res_screen.contains("Folder Summary"));
        assert!(res_screen.contains("Selection Metadata"));
        assert!(res_screen.contains("1.00 MB"));

        // Usage tab (Bars & Treemap, 120x36 & minimum 72x20)
        state
            .results
            .as_mut()
            .unwrap()
            .select_tab(ResultsTab::Usage);
        let usage_bars = render_to_string(&mut state, 120, 36);
        assert!(usage_bars.contains("Disk Usage"));
        assert!(usage_bars.contains("assets"));
        let _usage_small = render_to_string(&mut state, 72, 20);

        state.results.as_mut().unwrap().toggle_usage_mode();
        let usage_treemap = render_to_string(&mut state, 120, 36);
        assert!(usage_treemap.contains("TREEMAP"));
        let _treemap_small = render_to_string(&mut state, 72, 20);

        // Output CSVs tab when CSV export is disabled
        state
            .results
            .as_mut()
            .unwrap()
            .select_tab(ResultsTab::OutputFiles);
        let no_csv_tab = render_to_string(&mut state, 120, 36);
        assert!(no_csv_tab.contains("CSV"));

        // Output paths with Some still works cleanly
        let _out_paths = derive_output_paths(&PathBuf::from("out.csv"), 1);
    }
}
