use std::time::Duration;

use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Gauge, Paragraph, Wrap};
use ratatui::Frame;

use crate::path_util::format_with_commas;
use crate::tui::state::{LogLevel, RunningState, StepStatus};
use crate::tui::theme;
use crate::tui::views::render_footer;
use crate::walker::WalkStage;

const SPINNER_FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub fn render(frame: &mut Frame, area: Rect, state: &RunningState) {
    let outer = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([
            Constraint::Length(6),  // Top Batch Status & Progress
            Constraint::Length(11), // Middle: Pipeline + Live Counters
            Constraint::Min(6),     // Bottom: Live Stream Output
            Constraint::Length(1),  // Footer
        ])
        .split(area);

    render_top_progress(frame, outer[0], state);

    let middle = Layout::default()
        .direction(Direction::Horizontal)
        .spacing(1)
        .constraints([Constraint::Percentage(56), Constraint::Percentage(44)])
        .split(outer[1]);

    render_pipeline(frame, middle[0], state);
    render_counters(frame, middle[1], state);
    render_logs(frame, outer[2], state);

    if state.fatal_error.is_some() {
        render_footer(
            frame,
            outer[3],
            if state.abort_requested {
                "ABORTED"
            } else {
                "FAILED"
            },
            theme::BG_TITLEBAR,
            theme::ACCENT_RED,
            &[
                ("Enter/Esc", "Back to Config"),
                ("f", "Filter Errors"),
                ("q", "Quit"),
            ],
            "Batch Progress",
        );
    } else {
        render_footer(
            frame,
            outer[3],
            "RUNNING",
            theme::BG_TITLEBAR,
            theme::ACCENT_CYAN,
            &[
                ("f", "Errors Only"),
                ("c/Ctrl+C", "Abort Scan"),
                ("q", "Quit"),
            ],
            "Batch Progress",
        );
    }
}

fn render_top_progress(frame: &mut Frame, area: Rect, state: &RunningState) {
    let spinner = if state.fatal_error.is_some() {
        "×"
    } else {
        SPINNER_FRAMES[state.spinner_tick % SPINNER_FRAMES.len()]
    };
    let elapsed_str = format_duration(state.snapshot.elapsed);
    let target_trim =
        theme::truncate_path_left(&state.target_label, area.width.saturating_sub(42) as usize);
    let title = format!("{} Running Inventory: {}", spinner, target_trim);

    let block = theme::panel_block(title, state.fatal_error.is_none()).title_top(
        Line::from(Span::styled(
            format!(" Elapsed: {} ", elapsed_str),
            Style::default()
                .fg(theme::ACCENT_CYAN)
                .add_modifier(Modifier::BOLD),
        ))
        .alignment(Alignment::Right),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(2),
        ])
        .split(inner);

    // 段階に応じた進捗率（探索フェーズ中は脈動バーで稼働感を表現）
    let ratio = match state.current_stage {
        WalkStage::Preparing => 0.12,
        WalkStage::Walking => {
            let phase = (state.spinner_tick % 40) as f64 / 40.0;
            0.25 + phase * 0.45
        }
        WalkStage::Summarizing => 0.85,
        WalkStage::Committing => 0.95,
        WalkStage::Completed => 1.0,
    };
    let gauge_color = if state.fatal_error.is_some() {
        theme::ACCENT_RED
    } else {
        theme::ACCENT_BLUE
    };
    let total_items = state.snapshot.files + state.snapshot.dirs + state.snapshot.links;
    let gauge_label = if let Some(err) = &state.fatal_error {
        format!(
            "Stopped: {}",
            theme::truncate_width(err, area.width.saturating_sub(14) as usize)
        )
    } else {
        format!(
            "{} items scanned  ({})",
            format_with_commas(total_items),
            crate::format_human_bytes(state.snapshot.total_bytes)
        )
    };
    let gauge = Gauge::default()
        .gauge_style(
            Style::default()
                .fg(gauge_color)
                .bg(theme::BG_SURFACE)
                .add_modifier(Modifier::BOLD),
        )
        .ratio(ratio.clamp(0.0, 1.0))
        .label(Span::styled(
            gauge_label,
            Style::default()
                .fg(theme::FG_PRIMARY)
                .add_modifier(Modifier::BOLD),
        ));
    frame.render_widget(gauge, rows[0]);

    let workers_str = if state.sort {
        "1 (sorted)".to_string()
    } else {
        format!("{} active", state.jobs)
    };
    let cur_max = area.width.saturating_sub(56) as usize;
    let cur_dir = theme::truncate_path_left(&state.snapshot.current_dir, cur_max);
    let metrics = Line::from(vec![
        Span::styled(" Throughput: ", Style::default().fg(theme::FG_MUTED)),
        Span::styled(
            format!("{:.0} items/s", state.throughput_per_sec()),
            Style::default().fg(theme::FG_PRIMARY),
        ),
        Span::styled("  │  Workers: ", Style::default().fg(theme::FG_MUTED)),
        Span::styled(workers_str, Style::default().fg(theme::FG_PRIMARY)),
        Span::styled("  │  Current: ", Style::default().fg(theme::FG_MUTED)),
        Span::styled(cur_dir, Style::default().fg(theme::ACCENT_CYAN)),
    ]);
    frame.render_widget(Paragraph::new(metrics), rows[2]);
}

fn render_pipeline(frame: &mut Frame, area: Rect, state: &RunningState) {
    let title = format!("Execution Pipeline ({}/4)", state.completed_step_count());
    let block = theme::panel_block(title, false);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let spinner = SPINNER_FRAMES[state.spinner_tick % SPINNER_FRAMES.len()];
    let mut lines = Vec::new();
    for (idx, step) in state.steps.iter().enumerate() {
        let (icon, status_text, color, row_bg) = match step.status {
            StepStatus::Done(d) => (
                "✓",
                format!("{:>6}  DONE   ", format_short_dur(d)),
                theme::ACCENT_GREEN,
                theme::BG_TERMINAL,
            ),
            StepStatus::Running => {
                let dur = step
                    .started_at
                    .map(|s| s.elapsed())
                    .unwrap_or(Duration::ZERO);
                (
                    spinner,
                    format!("{:>6}  RUNNING", format_short_dur(dur)),
                    theme::ACCENT_CYAN,
                    theme::BG_HIGHLIGHT,
                )
            }
            StepStatus::Queued => (
                "○",
                "     —  QUEUED ".to_string(),
                theme::FG_MUTED,
                theme::BG_TERMINAL,
            ),
            StepStatus::Failed => (
                "×",
                "     —  FAILED ".to_string(),
                theme::ACCENT_RED,
                theme::BG_TERMINAL,
            ),
            StepStatus::Aborted => (
                "×",
                "     —  ABORTED".to_string(),
                theme::ACCENT_YELLOW,
                theme::BG_TERMINAL,
            ),
        };

        let label_max = inner.width.saturating_sub(24) as usize;
        let label = theme::truncate_width(&format!("{}. {}", idx + 1, step.title), label_max);
        let pad = label_max.saturating_sub(unicode_width::UnicodeWidthStr::width(label.as_str()));

        lines.push(Line::from(vec![
            Span::styled(format!(" {} ", icon), Style::default().fg(color).bg(row_bg)),
            Span::styled(
                label,
                Style::default()
                    .fg(if matches!(step.status, StepStatus::Queued) {
                        theme::FG_MUTED
                    } else {
                        theme::FG_PRIMARY
                    })
                    .bg(row_bg)
                    .add_modifier(if matches!(step.status, StepStatus::Running) {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    }),
            ),
            Span::styled(" ".repeat(pad + 1), Style::default().bg(row_bg)),
            Span::styled(
                status_text,
                Style::default()
                    .fg(color)
                    .bg(row_bg)
                    .add_modifier(Modifier::BOLD),
            ),
        ]));
        lines.push(Line::from(""));
    }

    frame.render_widget(Paragraph::new(lines), inner);
}

fn render_counters(frame: &mut Frame, area: Rect, state: &RunningState) {
    let block = theme::panel_block("Live Counters", false);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(4),
            Constraint::Length(4),
            Constraint::Min(1),
        ])
        .split(inner);

    let top_cols = Layout::default()
        .direction(Direction::Horizontal)
        .spacing(1)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(rows[0]);
    let bot_cols = Layout::default()
        .direction(Direction::Horizontal)
        .spacing(1)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(rows[1]);

    render_counter_card(
        frame,
        top_cols[0],
        "FILES",
        &format_with_commas(state.snapshot.files),
        &format!("links: {}", format_with_commas(state.snapshot.links)),
        theme::ACCENT_BLUE,
    );
    render_counter_card(
        frame,
        top_cols[1],
        "FOLDERS",
        &format_with_commas(state.snapshot.dirs),
        &format!("excluded: {}", format_with_commas(state.snapshot.excluded)),
        theme::ACCENT_GREEN,
    );
    render_counter_card(
        frame,
        bot_cols[0],
        "TOTAL SIZE",
        &crate::format_human_bytes(state.snapshot.total_bytes),
        &format!("{} B", format_with_commas(state.snapshot.total_bytes)),
        theme::ACCENT_CYAN,
    );
    render_counter_card(
        frame,
        bot_cols[1],
        "ERRORS",
        &format_with_commas(state.snapshot.errors),
        if state.snapshot.errors > 0 {
            if state.export_csv {
                "written to _errors.csv"
            } else {
                "in-memory only"
            }
        } else {
            "no errors"
        },
        if state.snapshot.errors > 0 {
            theme::ACCENT_RED
        } else {
            theme::FG_MUTED
        },
    );

    let out_note = theme::truncate_path_left(
        &state.output_label,
        rows[2].width.saturating_sub(10) as usize,
    );
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(" Output: ", Style::default().fg(theme::FG_MUTED)),
            Span::styled(out_note, Style::default().fg(theme::FG_SECONDARY)),
        ])),
        rows[2],
    );
}

fn render_counter_card(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    big_value: &str,
    subtext: &str,
    accent: ratatui::style::Color,
) {
    let block = theme::card_block(title, theme::BORDER_DEFAULT);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let lines = vec![
        Line::from(Span::styled(
            format!(" {}", big_value),
            Style::default().fg(accent).add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            format!(" {}", subtext),
            Style::default().fg(theme::FG_MUTED),
        )),
    ];
    frame.render_widget(Paragraph::new(lines), inner);
}

fn render_logs(frame: &mut Frame, area: Rect, state: &RunningState) {
    let filter_label = if state.errors_only {
        " Filter: ERRORS ONLY │ [f] Show All "
    } else {
        " Tail: ON │ [f] Filter Errors "
    };
    let block = theme::panel_block("Live Stream Output", false).title_top(
        Line::from(Span::styled(
            filter_label,
            Style::default().fg(if state.errors_only {
                theme::ACCENT_YELLOW
            } else {
                theme::ACCENT_GREEN
            }),
        ))
        .alignment(Alignment::Right),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let visible_height = inner.height as usize;
    let filtered: Vec<_> = state
        .logs
        .iter()
        .filter(|e| !state.errors_only || e.level == LogLevel::Error)
        .collect();
    let start_idx = filtered.len().saturating_sub(visible_height);

    let mut lines = Vec::new();
    for entry in &filtered[start_idx..] {
        let (lvl_str, lvl_color) = match entry.level {
            LogLevel::Info => ("INFO ", theme::ACCENT_CYAN),
            LogLevel::Warn => ("WARN ", theme::ACCENT_YELLOW),
            LogLevel::Error => ("ERROR", theme::ACCENT_RED),
        };
        lines.push(Line::from(vec![
            Span::styled(
                format!(" {} ", format_duration_ms(entry.elapsed)),
                Style::default().fg(theme::FG_MUTED),
            ),
            Span::styled(
                format!("{} ", lvl_str),
                Style::default().fg(lvl_color).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                entry.message.as_str(),
                Style::default().fg(theme::FG_PRIMARY),
            ),
        ]));
    }

    if lines.is_empty() {
        lines.push(Line::from(Span::styled(
            " No log entries matching filter.",
            Style::default().fg(theme::FG_MUTED),
        )));
    }

    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn format_duration(d: Duration) -> String {
    let total_secs = d.as_secs();
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    format!("{:02}:{:02}:{:02}", h, m, s)
}

fn format_duration_ms(d: Duration) -> String {
    let total_secs = d.as_secs();
    let m = total_secs / 60;
    let s = total_secs % 60;
    let ms = d.subsec_millis();
    format!("{:02}:{:02}.{:03}", m, s, ms)
}

fn format_short_dur(d: Duration) -> String {
    let secs = d.as_secs_f64();
    if secs < 60.0 {
        format!("{:.1}s", secs)
    } else {
        let m = d.as_secs() / 60;
        let s = d.as_secs() % 60;
        format!("{}m{:02}s", m, s)
    }
}
