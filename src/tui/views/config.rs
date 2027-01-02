use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph, Wrap};
use ratatui::Frame;

use crate::tui::state::{ConfigField, ConfigFormState, TextField, ValidationReport};
use crate::tui::theme;
use crate::tui::views::{render_footer, render_header};

pub fn render(frame: &mut Frame, area: Rect, form: &ConfigFormState) {
    let report = &form.validation;

    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(14),
            Constraint::Length(1),
        ])
        .split(area);

    let (badge_label, badge_fg, badge_bg) = if report.is_valid() {
        ("READY", theme::BG_TITLEBAR, theme::ACCENT_GREEN)
    } else {
        ("CONFIG", theme::BG_TITLEBAR, theme::ACCENT_YELLOW)
    };
    render_header(
        frame,
        outer[0],
        "Inventory Configuration",
        badge_label,
        badge_fg,
        badge_bg,
        concat!("v", env!("CARGO_PKG_VERSION")),
    );

    let body = Layout::default()
        .direction(Direction::Horizontal)
        .spacing(1)
        .constraints([Constraint::Percentage(65), Constraint::Percentage(35)])
        .split(outer[1]);

    render_form_pane(frame, body[0], form, report);
    render_sidebar(frame, body[1], form, report);

    render_footer(
        frame,
        outer[2],
        "EDIT",
        theme::BG_TITLEBAR,
        theme::ACCENT_YELLOW,
        &[
            ("Tab/S-Tab", "Next/Prev"),
            ("Space", "Toggle"),
            ("F5/Ctrl+S", "Start Scan"),
            ("Ctrl+R", "Reset"),
            ("Esc", "Quit"),
        ],
        "Inventory Form",
    );
}

fn render_form_pane(
    frame: &mut Frame,
    area: Rect,
    form: &ConfigFormState,
    report: &ValidationReport,
) {
    let block = theme::panel_block("Scan Properties", true).title_top(
        Line::from(Span::styled(
            " * Required Field ",
            Style::default().fg(theme::ACCENT_RED),
        ))
        .alignment(Alignment::Right),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(4), // Target Folder *
            Constraint::Length(4), // Output CSV
            Constraint::Length(4), // Jobs + Max Depth
            Constraint::Length(3), // Checkboxes
            Constraint::Min(4),    // Exclude Patterns + Exclude Files
            Constraint::Length(3), // Action Buttons
        ])
        .split(inner);

    // 1. Target Folder *
    render_single_input(
        frame,
        rows[0],
        "TARGET FOLDER *",
        &form.target,
        form.focused == ConfigField::Target,
        report.field_error(ConfigField::Target),
        "e.g. C:\\Work\\ShareData or ./data",
    );

    // 2. Output CSV
    let output_label = if form.export_csv {
        "OUTPUT CSV PATH (OPTIONAL)"
    } else {
        "OUTPUT CSV PATH (DISABLED — enable Export CSV below)"
    };
    let output_placeholder = if form.export_csv {
        "empty = ./inventory_YYYYMMDD_HHMMSS.csv"
    } else {
        "(CSV export is OFF — in-memory TUI scan only)"
    };
    render_single_input(
        frame,
        rows[1],
        output_label,
        &form.output,
        form.focused == ConfigField::Output,
        report.field_error(ConfigField::Output),
        output_placeholder,
    );

    // 3. Jobs + Max Depth
    let num_cols = Layout::default()
        .direction(Direction::Horizontal)
        .spacing(1)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(rows[2]);

    render_single_input(
        frame,
        num_cols[0],
        "WORKER JOBS (1-1024)",
        &form.jobs,
        form.focused == ConfigField::Jobs,
        report.field_error(ConfigField::Jobs),
        "4",
    );
    render_single_input(
        frame,
        num_cols[1],
        "MAX DEPTH (OPTIONAL)",
        &form.max_depth,
        form.focused == ConfigField::MaxDepth,
        report.field_error(ConfigField::MaxDepth),
        "unlimited",
    );

    // 4. Options Checkboxes (2x2)
    let opt_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(rows[3]);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "EXECUTION OPTIONS",
            Style::default()
                .fg(theme::FG_MUTED)
                .add_modifier(Modifier::BOLD),
        ))),
        opt_layout[0],
    );
    let cb_row1 = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(opt_layout[1]);
    let cb_row2 = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(opt_layout[2]);

    render_checkbox(
        frame,
        cb_row1[0],
        "Export CSV Files",
        form.export_csv,
        form.focused == ConfigField::ExportCsv,
    );
    render_checkbox(
        frame,
        cb_row1[1],
        "Deterministic Sort",
        form.sort,
        form.focused == ConfigField::Sort,
    );
    render_checkbox(
        frame,
        cb_row2[0],
        "Absolute Paths",
        form.absolute,
        form.focused == ConfigField::Absolute,
    );
    render_checkbox(
        frame,
        cb_row2[1],
        "No Summary CSV",
        form.no_summary,
        form.focused == ConfigField::NoSummary,
    );

    // 5. Exclude Patterns + Exclude Files (side by side)
    let ex_cols = Layout::default()
        .direction(Direction::Horizontal)
        .spacing(1)
        .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
        .split(rows[4]);

    render_multiline_input(
        frame,
        ex_cols[0],
        "EXCLUDE PATTERNS (1 PER LINE)",
        &form.exclude_patterns,
        form.focused == ConfigField::ExcludePatterns,
        None,
        "*.tmp\nnode_modules/",
    );
    render_multiline_input(
        frame,
        ex_cols[1],
        "EXCLUDE FILES (PATH PER LINE)",
        &form.exclude_files,
        form.focused == ConfigField::ExcludeFiles,
        report.field_error(ConfigField::ExcludeFiles),
        "./ignore.txt",
    );

    // 6. Action Buttons Row (Template E bottom bar)
    let btn_cols = Layout::default()
        .direction(Direction::Horizontal)
        .spacing(1)
        .constraints([
            Constraint::Min(10),
            Constraint::Length(18),
            Constraint::Length(24),
        ])
        .split(rows[5]);

    if let Some(notice) = &form.status_notice {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                notice.as_str(),
                Style::default().fg(theme::ACCENT_CYAN),
            )))
            .alignment(Alignment::Left),
            btn_cols[0],
        );
    }

    let reset_btn = Paragraph::new(Line::from(Span::styled(
        "[Ctrl+R] Reset",
        Style::default().fg(theme::FG_PRIMARY),
    )))
    .alignment(Alignment::Center)
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme::BORDER_DEFAULT))
            .style(theme::surface_style()),
    );
    frame.render_widget(reset_btn, btn_cols[1]);

    let (start_fg, start_bg, start_border) = if report.is_valid() {
        (theme::BG_TITLEBAR, theme::ACCENT_BLUE, theme::ACCENT_BLUE)
    } else {
        (theme::FG_MUTED, theme::BG_SURFACE, theme::BORDER_DEFAULT)
    };
    let start_btn = Paragraph::new(Line::from(Span::styled(
        "[F5 / Ctrl+S] Start",
        Style::default()
            .fg(start_fg)
            .bg(start_bg)
            .add_modifier(Modifier::BOLD),
    )))
    .alignment(Alignment::Center)
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(start_border))
            .style(Style::default().bg(start_bg)),
    );
    frame.render_widget(start_btn, btn_cols[2]);
}

fn render_single_input(
    frame: &mut Frame,
    area: Rect,
    label: &str,
    field: &TextField,
    focused: bool,
    error: Option<&str>,
    placeholder: &str,
) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Length(3)])
        .split(area);

    let label_color = if error.is_some() {
        theme::ACCENT_RED
    } else if focused {
        theme::ACCENT_CYAN
    } else {
        theme::FG_MUTED
    };
    let mut header_spans = vec![Span::styled(
        label,
        Style::default()
            .fg(label_color)
            .add_modifier(Modifier::BOLD),
    )];
    if let Some(err) = error {
        header_spans.push(Span::styled(
            format!("  × {}", err),
            Style::default().fg(theme::ACCENT_RED),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(header_spans)), chunks[0]);

    let mut h_scroll: u16 = 0;
    let content = if field.value.is_empty() && !focused {
        Line::from(Span::styled(
            placeholder,
            Style::default().fg(theme::FG_MUTED),
        ))
    } else if focused {
        let before = field.text_before_cursor();
        let after = field.text_after_cursor();
        let mut chars = after.chars();
        let cursor_char = chars
            .next()
            .map(|c| c.to_string())
            .unwrap_or_else(|| " ".to_string());
        let rest: String = chars.collect();

        let inner_w = chunks[1].width.saturating_sub(2) as usize;
        let cursor_x = unicode_width::UnicodeWidthStr::width(before);
        let cursor_w = unicode_width::UnicodeWidthStr::width(cursor_char.as_str()).max(1);
        if inner_w > 0 && cursor_x + cursor_w > inner_w {
            h_scroll = (cursor_x + cursor_w - inner_w).min(u16::MAX as usize) as u16;
        }

        Line::from(vec![
            Span::styled(before, Style::default().fg(theme::FG_PRIMARY)),
            Span::styled(
                cursor_char,
                Style::default()
                    .fg(theme::BG_TITLEBAR)
                    .bg(theme::ACCENT_CYAN),
            ),
            Span::styled(rest, Style::default().fg(theme::FG_PRIMARY)),
        ])
    } else {
        Line::from(Span::styled(
            field.value.as_str(),
            Style::default().fg(theme::FG_PRIMARY),
        ))
    };

    let input = Paragraph::new(content)
        .scroll((0, h_scroll))
        .block(theme::input_block(focused, error.is_some()));
    frame.render_widget(input, chunks[1]);
}

fn render_multiline_input(
    frame: &mut Frame,
    area: Rect,
    label: &str,
    field: &TextField,
    focused: bool,
    error: Option<&str>,
    placeholder: &str,
) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(3)])
        .split(area);

    let label_color = if error.is_some() {
        theme::ACCENT_RED
    } else if focused {
        theme::ACCENT_CYAN
    } else {
        theme::FG_MUTED
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            label,
            Style::default()
                .fg(label_color)
                .add_modifier(Modifier::BOLD),
        ))),
        chunks[0],
    );

    let display_text = if field.value.is_empty() && !focused {
        vec![Line::from(Span::styled(
            placeholder,
            Style::default().fg(theme::FG_MUTED),
        ))]
    } else if focused {
        let mut lines = Vec::new();
        let before = field.text_before_cursor();
        let after = field.text_after_cursor();
        let combined = format!("{}█{}", before, after);
        for line in combined.split('\n') {
            lines.push(Line::from(Span::styled(
                line.to_string(),
                Style::default().fg(theme::FG_PRIMARY),
            )));
        }
        lines
    } else {
        field
            .value
            .split('\n')
            .map(|l| {
                Line::from(Span::styled(
                    l.to_string(),
                    Style::default().fg(theme::FG_PRIMARY),
                ))
            })
            .collect()
    };

    let widget = Paragraph::new(display_text)
        .wrap(Wrap { trim: false })
        .block(theme::input_block(focused, error.is_some()));
    frame.render_widget(widget, chunks[1]);
}

fn render_checkbox(frame: &mut Frame, area: Rect, label: &str, checked: bool, focused: bool) {
    let box_str = if checked { "[x]" } else { "[ ]" };
    let color = if focused {
        theme::ACCENT_CYAN
    } else if checked {
        theme::ACCENT_BLUE
    } else {
        theme::FG_SECONDARY
    };
    let bg = if focused {
        theme::BG_HIGHLIGHT
    } else {
        theme::BG_TERMINAL
    };
    let line = Line::from(vec![
        Span::styled(
            format!(" {} ", box_str),
            Style::default()
                .fg(color)
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!("{} ", label), Style::default().fg(color).bg(bg)),
    ]);
    frame.render_widget(Paragraph::new(line), area);
}

fn render_sidebar(
    frame: &mut Frame,
    area: Rect,
    form: &ConfigFormState,
    report: &ValidationReport,
) {
    let panes = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([Constraint::Percentage(48), Constraint::Percentage(52)])
        .split(area);

    // Top: Output Preview (Template E Audit Trail style)
    let preview = form.preview_output_paths();
    let mode_text = if form.sort {
        "Sorted (1 thread)".to_string()
    } else {
        let j = if form.jobs.value.trim().is_empty() {
            "4"
        } else {
            form.jobs.value.trim()
        };
        format!("Parallel ({} workers)", j)
    };
    let path_mode = if form.absolute {
        "Absolute"
    } else {
        "Relative"
    };
    let max_w = panes[0].width.saturating_sub(14) as usize;
    let preview_lines = if !form.export_csv {
        vec![
            kv_line("Mode", &mode_text, theme::ACCENT_CYAN),
            kv_line("Path", path_mode, theme::FG_PRIMARY),
            kv_line("CSV", "Disabled (TUI view only)", theme::ACCENT_YELLOW),
            kv_line("Summary", "In-memory (Usage charts)", theme::ACCENT_GREEN),
            kv_line(
                "Excludes",
                &format!(
                    "{} pattern(s), {} file(s)",
                    form.parse_exclude_patterns().len(),
                    form.parse_exclude_files().len()
                ),
                theme::ACCENT_PURPLE,
            ),
        ]
    } else {
        let detail_preview = theme::truncate_path_left(&preview.detail.to_string_lossy(), max_w);
        let summary_preview = if form.no_summary {
            "(disabled)".to_string()
        } else {
            theme::truncate_path_left(&preview.summary.to_string_lossy(), max_w)
        };
        let error_preview = theme::truncate_path_left(&preview.error.to_string_lossy(), max_w);
        vec![
            kv_line("Mode", &mode_text, theme::ACCENT_CYAN),
            kv_line("Path", path_mode, theme::FG_PRIMARY),
            kv_line("Detail", &detail_preview, theme::FG_PRIMARY),
            kv_line(
                "Summary",
                &summary_preview,
                if form.no_summary {
                    theme::FG_MUTED
                } else {
                    theme::FG_SECONDARY
                },
            ),
            kv_line("Errors", &error_preview, theme::FG_MUTED),
            kv_line(
                "Excludes",
                &format!(
                    "{} pattern(s), {} file(s)",
                    form.parse_exclude_patterns().len(),
                    form.parse_exclude_files().len()
                ),
                theme::ACCENT_PURPLE,
            ),
        ]
    };
    frame.render_widget(
        Paragraph::new(preview_lines)
            .wrap(Wrap { trim: false })
            .block(theme::panel_block("Output Preview", false)),
        panes[0],
    );

    // Bottom: Live Validation Panel (Template E Validation style)
    let err_count = report.error_count();
    let val_title = if err_count == 0 {
        "Validation (All OK)".to_string()
    } else {
        format!(
            "Validation ({} Error{})",
            err_count,
            if err_count == 1 { "" } else { "s" }
        )
    };
    let val_border = if err_count == 0 {
        theme::ACCENT_GREEN
    } else {
        theme::ACCENT_RED
    };
    let val_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(val_border))
        .style(theme::base_style())
        .title(Span::styled(
            format!(" {} ", val_title),
            Style::default().fg(val_border).add_modifier(Modifier::BOLD),
        ));

    let mut val_lines = Vec::new();
    for check in &report.checks {
        if let Some(err) = &check.error {
            val_lines.push(Line::from(vec![
                Span::styled(
                    " × ",
                    Style::default()
                        .fg(theme::ACCENT_RED)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("{}: ", check.label),
                    Style::default()
                        .fg(theme::ACCENT_RED)
                        .add_modifier(Modifier::BOLD),
                ),
            ]));
            val_lines.push(Line::from(Span::styled(
                format!("   {}", err),
                Style::default().fg(theme::FG_SECONDARY),
            )));
        } else {
            val_lines.push(Line::from(vec![
                Span::styled(
                    " ✓ ",
                    Style::default()
                        .fg(theme::ACCENT_GREEN)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("{}: OK", check.label),
                    Style::default().fg(theme::ACCENT_GREEN),
                ),
            ]));
        }
    }
    frame.render_widget(
        Paragraph::new(val_lines)
            .wrap(Wrap { trim: false })
            .block(val_block),
        panes[1],
    );
}

fn kv_line<'a>(key: &'a str, val: &str, val_color: ratatui::style::Color) -> Line<'a> {
    Line::from(vec![
        Span::styled(
            format!(" {:<8} : ", key),
            Style::default().fg(theme::FG_MUTED),
        ),
        Span::styled(val.to_string(), Style::default().fg(val_color)),
    ])
}
