use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Cell, Gauge, Paragraph, Row, Scrollbar, ScrollbarOrientation, ScrollbarState, Table, TableState,
};
use ratatui::Frame;

use crate::path_util::format_with_commas;
use crate::platform;
use crate::tui::state::{ResultsState, ResultsTab};
use crate::tui::theme;
use crate::tui::views::{render_footer, render_header, usage};

pub fn render(frame: &mut Frame, area: Rect, state: &mut ResultsState) {
    let outer = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([
            Constraint::Length(3), // Header
            Constraint::Length(3), // Tabs + Filter Bar
            Constraint::Min(8),    // Data Grid
            Constraint::Length(5), // Inspector (Template A detail strip)
            Constraint::Length(1), // Footer
        ])
        .split(area);

    let (badge_label, badge_fg, badge_bg) = if state.stats.errors > 0 {
        ("DONE (ERRORS)", theme::BG_TITLEBAR, theme::ACCENT_YELLOW)
    } else {
        ("COMPLETED", theme::BG_TITLEBAR, theme::ACCENT_GREEN)
    };
    let summary_right = format!(
        "{} files · {} · {:.2}s",
        format_with_commas(state.stats.files),
        crate::format_human_bytes(state.stats.total_bytes),
        state.stats.elapsed.as_secs_f64()
    );
    render_header(
        frame,
        outer[0],
        &format!(
            "Results — {}",
            theme::truncate_path_left(
                &state.target_display,
                area.width.saturating_sub(56) as usize
            )
        ),
        badge_label,
        badge_fg,
        badge_bg,
        &summary_right,
    );

    render_toolbar(frame, outer[1], state);
    render_grid(frame, outer[2], state);
    render_inspector(frame, outer[3], state);

    if state.filter_active {
        render_footer(
            frame,
            outer[4],
            "FILTER",
            theme::BG_TITLEBAR,
            theme::ACCENT_PURPLE,
            &[("Enter", "Apply"), ("Esc", "Clear/Close")],
            "Results Explorer",
        );
    } else if state.tab == ResultsTab::Usage {
        render_footer(
            frame,
            outer[4],
            "USAGE",
            theme::BG_TITLEBAR,
            theme::ACCENT_CYAN,
            &[
                ("j/k", "Select"),
                ("Enter/l", "Open"),
                ("BS/h", "Up"),
                ("v", "Bar/Treemap"),
                ("/", "Filter"),
                ("1-4", "Tabs"),
                ("n", "New"),
                ("q", "Quit"),
            ],
            "Results Explorer",
        );
    } else {
        render_footer(
            frame,
            outer[4],
            "GRID",
            theme::BG_TITLEBAR,
            theme::ACCENT_BLUE,
            &[
                ("j/k", "Navigate"),
                ("Enter", "Usage"),
                ("/", "Filter"),
                ("s", "Sort"),
                ("1-4", "Tabs"),
                ("n", "New"),
                ("q", "Quit"),
            ],
            "Results Explorer",
        );
    }
}

fn render_toolbar(frame: &mut Frame, area: Rect, state: &ResultsState) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .spacing(1)
        .constraints([Constraint::Min(38), Constraint::Length(36)])
        .split(area);

    // Tabs
    let tab_spans = vec![
        tab_span(
            format!(
                "[1] Folders ({})",
                format_with_commas(state.stats.summary_rows.len() as u64)
            ),
            state.tab == ResultsTab::Summary,
        ),
        Span::styled(" │ ", Style::default().fg(theme::BORDER_DEFAULT)),
        tab_span("[2] Usage", state.tab == ResultsTab::Usage),
        Span::styled(" │ ", Style::default().fg(theme::BORDER_DEFAULT)),
        tab_span(
            format!("[3] Errors ({})", format_with_commas(state.stats.errors)),
            state.tab == ResultsTab::Errors,
        ),
        Span::styled(" │ ", Style::default().fg(theme::BORDER_DEFAULT)),
        tab_span("[4] Output CSVs", state.tab == ResultsTab::OutputFiles),
    ];
    frame.render_widget(
        Paragraph::new(Line::from(tab_spans)).block(theme::panel_block("View", false)),
        cols[0],
    );

    // Filter Box
    let filter_content = if state.filter_active {
        Line::from(vec![
            Span::styled(" / ", Style::default().fg(theme::ACCENT_CYAN)),
            Span::styled(
                state.filter_query.as_str(),
                Style::default().fg(theme::FG_PRIMARY),
            ),
            Span::styled(
                " ",
                Style::default()
                    .fg(theme::BG_TITLEBAR)
                    .bg(theme::ACCENT_CYAN),
            ),
        ])
    } else if state.filter_query.is_empty() {
        Line::from(Span::styled(
            " Press [/] to filter path...",
            Style::default().fg(theme::FG_MUTED),
        ))
    } else {
        Line::from(vec![
            Span::styled(" / ", Style::default().fg(theme::ACCENT_PURPLE)),
            Span::styled(
                state.filter_query.as_str(),
                Style::default().fg(theme::FG_PRIMARY),
            ),
        ])
    };
    frame.render_widget(
        Paragraph::new(filter_content).block(theme::input_block(state.filter_active, false)),
        cols[1],
    );
}

fn tab_span<'a>(label: impl Into<String>, active: bool) -> Span<'a> {
    if active {
        Span::styled(
            format!(" {} ", label.into()),
            Style::default()
                .fg(theme::ACCENT_BLUE)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(
            format!(" {} ", label.into()),
            Style::default().fg(theme::FG_SECONDARY),
        )
    }
}

fn render_grid(frame: &mut Frame, area: Rect, state: &mut ResultsState) {
    match state.tab {
        ResultsTab::Summary => render_summary_table(frame, area, state),
        ResultsTab::Usage => usage::render_usage_view(frame, area, state),
        ResultsTab::Errors => render_errors_table(frame, area, state),
        ResultsTab::OutputFiles => render_outputs_table(frame, area, state),
    }
}

fn render_summary_table(frame: &mut Frame, area: Rect, state: &mut ResultsState) {
    let total = state.filtered_summary_indices.len();
    let title = format!("Folder Summary ({} rows)", format_with_commas(total as u64));
    let right_title = format!(
        " Row {}/{} │ Sort: {} ",
        if total == 0 {
            0
        } else {
            state.selected_index + 1
        },
        total,
        state.sort.label()
    );
    let block = theme::panel_block(title, !state.filter_active).title_top(
        Line::from(Span::styled(
            right_title,
            Style::default().fg(theme::ACCENT_CYAN),
        ))
        .alignment(Alignment::Right),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if total == 0 {
        let msg = if state.stats.summary_rows.is_empty() {
            "フォルダサマリーは生成されていません（--no-summary 指定）。"
        } else {
            "フィルタ条件に一致するフォルダがありません。"
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                msg,
                Style::default().fg(theme::FG_MUTED),
            )))
            .alignment(Alignment::Center),
            inner,
        );
        return;
    }

    let show_share = inner.width >= 96;
    let fixed_cols = if show_share { 84 } else { 68 };
    let path_col_w = inner.width.saturating_sub(fixed_cols).max(16) as usize;
    let mut header_cells = vec![
        Cell::from("  PATH"),
        Cell::from("DEPTH"),
        Cell::from("TOTAL SIZE"),
    ];
    if show_share {
        header_cells.push(Cell::from("SHARE"));
    }
    header_cells.extend([
        Cell::from("DIRECT"),
        Cell::from("FILES"),
        Cell::from("DIRS"),
        Cell::from("LATEST MODIFIED"),
        Cell::from("ERR"),
    ]);
    let header = Row::new(header_cells).style(
        Style::default()
            .fg(theme::ACCENT_BLUE)
            .bg(theme::BG_SURFACE)
            .add_modifier(Modifier::BOLD),
    );

    let visible_rows = inner.height.saturating_sub(1) as usize;
    state.sync_scroll(visible_rows);
    let start = state.scroll_offset;
    let end = (start + visible_rows.max(1)).min(total);
    let root_bytes = state
        .root_row_idx
        .and_then(|ri| state.stats.summary_rows.get(ri))
        .map(|r| r.total_bytes)
        .unwrap_or(state.stats.total_bytes);

    let rows: Vec<Row> = state.filtered_summary_indices[start..end]
        .iter()
        .enumerate()
        .map(|(offset_idx, &row_idx)| {
            let vis_idx = start + offset_idx;
            let r = &state.stats.summary_rows[row_idx];
            let is_sel = vis_idx == state.selected_index;
            let prefix = if is_sel { "▸ " } else { "  " };
            let path_display = format!(
                "{}{}",
                prefix,
                theme::truncate_path_left(&r.display_path, path_col_w)
            );
            let mtime_str = r
                .latest_mtime
                .map(platform::format_timestamp)
                .unwrap_or_else(|| "—".to_string());
            let err_style = if r.total_errors > 0 {
                Style::default().fg(theme::ACCENT_RED)
            } else {
                Style::default().fg(theme::FG_MUTED)
            };

            let row_style = if is_sel {
                Style::default()
                    .fg(theme::FG_PRIMARY)
                    .bg(theme::BG_HIGHLIGHT)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme::FG_PRIMARY)
            };

            let mut cells = vec![
                Cell::from(path_display),
                Cell::from(format!("{:>5}", r.depth)).style(Style::default().fg(theme::FG_MUTED)),
                Cell::from(format!("{:>10}", crate::format_human_bytes(r.total_bytes)))
                    .style(Style::default().fg(theme::ACCENT_CYAN)),
            ];
            if show_share {
                let share = if root_bytes == 0 {
                    0.0
                } else {
                    (r.total_bytes as f64 / root_bytes as f64).clamp(0.0, 1.0)
                };
                let (filled, empty) = usage::smooth_bar_parts(share, 8);
                cells.push(Cell::from(Line::from(vec![
                    Span::styled(filled, Style::default().fg(theme::ACCENT_PURPLE)),
                    Span::styled(empty, Style::default().fg(theme::BG_SURFACE)),
                    Span::styled(
                        format!(" {:>5.1}%", share * 100.0),
                        Style::default().fg(theme::FG_SECONDARY),
                    ),
                ])));
            }
            cells.extend([
                Cell::from(format!("{:>10}", crate::format_human_bytes(r.direct_bytes)))
                    .style(Style::default().fg(theme::FG_SECONDARY)),
                Cell::from(format!("{:>8}", format_with_commas(r.total_files))),
                Cell::from(format!("{:>6}", format_with_commas(r.total_dirs)))
                    .style(Style::default().fg(theme::FG_SECONDARY)),
                Cell::from(mtime_str).style(Style::default().fg(theme::FG_MUTED)),
                Cell::from(format!("{:>4}", r.total_errors)).style(err_style),
            ]);

            Row::new(cells).style(row_style)
        })
        .collect();

    let mut widths = vec![
        Constraint::Min(18),
        Constraint::Length(5),
        Constraint::Length(11),
    ];
    if show_share {
        widths.push(Constraint::Length(15));
    }
    widths.extend([
        Constraint::Length(11),
        Constraint::Length(9),
        Constraint::Length(7),
        Constraint::Length(19),
        Constraint::Length(5),
    ]);

    let rel_sel = state.selected_index.saturating_sub(start);
    let mut table_state = TableState::default().with_selected(Some(rel_sel));
    let table = Table::new(rows, widths).header(header).column_spacing(1);
    frame.render_stateful_widget(table, inner, &mut table_state);

    let mut sb_state = ScrollbarState::new(total).position(state.selected_index);
    frame.render_stateful_widget(
        Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .thumb_style(Style::default().fg(theme::ACCENT_BLUE))
            .track_style(Style::default().fg(theme::BG_SURFACE)),
        inner,
        &mut sb_state,
    );
}

fn render_errors_table(frame: &mut Frame, area: Rect, state: &mut ResultsState) {
    let total = state.filtered_error_indices.len();
    let title = if state.error_overflow {
        format!("Errors ({} shown, capped; see _errors.csv for all)", total)
    } else {
        format!("Errors ({} rows)", total)
    };
    let block = theme::panel_block(title, !state.filter_active);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if total == 0 {
        let msg = if state.errors.is_empty() {
            "エラーはありませんでした。"
        } else {
            "フィルタ条件に一致するエラーがありません。"
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                msg,
                Style::default().fg(theme::ACCENT_GREEN),
            )))
            .alignment(Alignment::Center),
            inner,
        );
        return;
    }

    let header = Row::new(vec![Cell::from("  PATH"), Cell::from("ERROR MESSAGE")]).style(
        Style::default()
            .fg(theme::ACCENT_RED)
            .bg(theme::BG_SURFACE)
            .add_modifier(Modifier::BOLD),
    );

    let visible_rows = inner.height.saturating_sub(1) as usize;
    state.sync_scroll(visible_rows);
    let start = state.scroll_offset;
    let end = (start + visible_rows.max(1)).min(total);

    let rows: Vec<Row> = state.filtered_error_indices[start..end]
        .iter()
        .enumerate()
        .map(|(offset_idx, &idx)| {
            let vis_idx = start + offset_idx;
            let rec = &state.errors[idx];
            let is_sel = vis_idx == state.selected_index;
            let prefix = if is_sel { "▸ " } else { "  " };
            let style = if is_sel {
                Style::default()
                    .fg(theme::FG_PRIMARY)
                    .bg(theme::BG_HIGHLIGHT)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme::FG_PRIMARY)
            };
            Row::new(vec![
                Cell::from(format!("{}{}", prefix, rec.path)),
                Cell::from(rec.message.as_str()).style(Style::default().fg(theme::ACCENT_RED)),
            ])
            .style(style)
        })
        .collect();

    let rel_sel = state.selected_index.saturating_sub(start);
    let mut table_state = TableState::default().with_selected(Some(rel_sel));
    let table = Table::new(
        rows,
        [Constraint::Percentage(55), Constraint::Percentage(45)],
    )
    .header(header)
    .column_spacing(1);
    frame.render_stateful_widget(table, inner, &mut table_state);

    let mut sb_state = ScrollbarState::new(total).position(state.selected_index);
    frame.render_stateful_widget(
        Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .thumb_style(Style::default().fg(theme::ACCENT_RED))
            .track_style(Style::default().fg(theme::BG_SURFACE)),
        inner,
        &mut sb_state,
    );
}

fn render_outputs_table(frame: &mut Frame, area: Rect, state: &ResultsState) {
    let block = theme::panel_block("Generated CSV Files", !state.filter_active);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let Some(paths) = &state.output_paths else {
        let lines = vec![
            Line::from(""),
            Line::from(Span::styled(
                "CSV 出力は無効に設定されています（インメモリスキャン）。",
                Style::default()
                    .fg(theme::ACCENT_YELLOW)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                "CSV を保存したい場合は [n] で設定画面に戻り、[Export CSV Files] を有効にして再スキャンしてください。",
                Style::default().fg(theme::FG_SECONDARY),
            )),
        ];
        frame.render_widget(Paragraph::new(lines).alignment(Alignment::Center), inner);
        return;
    };

    let mut entries: Vec<(&str, String, &str)> = Vec::new();
    if state.stats.detail_csv_written {
        entries.push((
            "Detail CSV",
            paths.detail.display().to_string(),
            "全ファイル・フォルダ・リンクの一覧（UTF-8 BOM / CRLF）",
        ));
    }
    if state.stats.summary_csv_written {
        entries.push((
            "Summary CSV",
            paths.summary.display().to_string(),
            "フォルダ別容量・件数・最新更新日時サマリー",
        ));
    }
    if state.stats.error_csv_written {
        entries.push((
            "Error CSV",
            paths.error.display().to_string(),
            "アクセス拒否・列挙エラーの一覧",
        ));
    }

    let header = Row::new(vec![
        Cell::from("  TYPE"),
        Cell::from("PATH"),
        Cell::from("DESCRIPTION"),
    ])
    .style(
        Style::default()
            .fg(theme::ACCENT_BLUE)
            .bg(theme::BG_SURFACE)
            .add_modifier(Modifier::BOLD),
    );

    let rows: Vec<Row> = entries
        .into_iter()
        .enumerate()
        .map(|(i, (kind, path, desc))| {
            let is_sel = i == state.selected_index;
            let prefix = if is_sel { "▸ " } else { "  " };
            let style = if is_sel {
                Style::default()
                    .fg(theme::FG_PRIMARY)
                    .bg(theme::BG_HIGHLIGHT)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme::FG_PRIMARY)
            };
            Row::new(vec![
                Cell::from(format!("{}{}", prefix, kind))
                    .style(Style::default().fg(theme::ACCENT_GREEN)),
                Cell::from(path).style(Style::default().fg(theme::ACCENT_CYAN)),
                Cell::from(desc).style(Style::default().fg(theme::FG_SECONDARY)),
            ])
            .style(style)
        })
        .collect();

    let mut table_state = TableState::default().with_selected(Some(state.selected_index));
    let table = Table::new(
        rows,
        [
            Constraint::Length(16),
            Constraint::Percentage(45),
            Constraint::Percentage(40),
        ],
    )
    .header(header)
    .column_spacing(1);
    frame.render_stateful_widget(table, inner, &mut table_state);
}

fn render_inspector(frame: &mut Frame, area: Rect, state: &ResultsState) {
    let block = theme::panel_block("Selection Metadata", false);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    match state.tab {
        ResultsTab::Summary => {
            if let Some(row) = state.selected_summary_row() {
                let rows = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([
                        Constraint::Length(1),
                        Constraint::Length(1),
                        Constraint::Length(1),
                    ])
                    .split(inner);

                frame.render_widget(
                    Paragraph::new(Line::from(vec![
                        Span::styled(" Path   : ", Style::default().fg(theme::FG_MUTED)),
                        Span::styled(
                            row.display_path.as_str(),
                            Style::default()
                                .fg(theme::FG_PRIMARY)
                                .add_modifier(Modifier::BOLD),
                        ),
                    ])),
                    rows[0],
                );

                let mtime = row
                    .latest_mtime
                    .map(platform::format_timestamp)
                    .unwrap_or_else(|| "—".to_string());
                frame.render_widget(
                    Paragraph::new(Line::from(vec![
                        Span::styled(" Size   : ", Style::default().fg(theme::FG_MUTED)),
                        Span::styled(
                            format!(
                                "{} ({} B)  │  Direct: {}  │  Files: {}  │  Dirs: {}  │  Latest: {}",
                                crate::format_human_bytes(row.total_bytes),
                                format_with_commas(row.total_bytes),
                                crate::format_human_bytes(row.direct_bytes),
                                format_with_commas(row.total_files),
                                format_with_commas(row.total_dirs),
                                mtime
                            ),
                            Style::default().fg(theme::FG_SECONDARY),
                        ),
                    ])),
                    rows[1],
                );

                let share = if state.stats.total_bytes == 0 {
                    0.0
                } else {
                    (row.total_bytes as f64 / state.stats.total_bytes as f64).clamp(0.0, 1.0)
                };
                let gauge = Gauge::default()
                    .gauge_style(
                        Style::default()
                            .fg(theme::ACCENT_PURPLE)
                            .bg(theme::BG_SURFACE),
                    )
                    .ratio(share)
                    .label(Span::styled(
                        format!("Share of total size: {:.1}%", share * 100.0),
                        Style::default().fg(theme::FG_PRIMARY),
                    ));
                frame.render_widget(gauge, rows[2]);
            } else {
                frame.render_widget(
                    Paragraph::new(Line::from(Span::styled(
                        " No folder selected.",
                        Style::default().fg(theme::FG_MUTED),
                    ))),
                    inner,
                );
            }
        }
        ResultsTab::Usage => {
            if let Some(entry) = state.selected_usage_entry() {
                let rows = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([
                        Constraint::Length(1),
                        Constraint::Length(1),
                        Constraint::Length(1),
                    ])
                    .split(inner);

                frame.render_widget(
                    Paragraph::new(Line::from(vec![
                        Span::styled(" Item   : ", Style::default().fg(theme::FG_MUTED)),
                        Span::styled(
                            entry.full_path.as_str(),
                            Style::default()
                                .fg(theme::FG_PRIMARY)
                                .add_modifier(Modifier::BOLD),
                        ),
                    ])),
                    rows[0],
                );

                let mtime = entry
                    .latest_mtime
                    .map(platform::format_timestamp)
                    .unwrap_or_else(|| "—".to_string());
                frame.render_widget(
                    Paragraph::new(Line::from(vec![
                        Span::styled(" Stats  : ", Style::default().fg(theme::FG_MUTED)),
                        Span::styled(
                            format!(
                                "{} ({} B)  │  Files: {}  │  Dirs: {}  │  Errors: {}  │  Latest: {}",
                                crate::format_human_bytes(entry.bytes),
                                format_with_commas(entry.bytes),
                                format_with_commas(entry.files),
                                format_with_commas(entry.dirs),
                                format_with_commas(entry.errors),
                                mtime
                            ),
                            Style::default().fg(theme::FG_SECONDARY),
                        ),
                    ])),
                    rows[1],
                );

                let gauge = Gauge::default()
                    .gauge_style(
                        Style::default()
                            .fg(theme::ACCENT_CYAN)
                            .bg(theme::BG_SURFACE),
                    )
                    .ratio(entry.share_of_parent.clamp(0.0, 1.0))
                    .label(Span::styled(
                        format!(
                            "In current dir: {:.1}%  │  Of total scan: {:.1}%",
                            entry.share_of_parent * 100.0,
                            entry.share_of_root * 100.0
                        ),
                        Style::default().fg(theme::FG_PRIMARY),
                    ));
                frame.render_widget(gauge, rows[2]);
            } else {
                frame.render_widget(
                    Paragraph::new(Line::from(Span::styled(
                        " No item selected.",
                        Style::default().fg(theme::FG_MUTED),
                    ))),
                    inner,
                );
            }
        }
        ResultsTab::Errors => {
            if let Some(rec) = state.selected_error_record() {
                let lines = vec![
                    Line::from(vec![
                        Span::styled(" Path  : ", Style::default().fg(theme::FG_MUTED)),
                        Span::styled(rec.path.as_str(), Style::default().fg(theme::FG_PRIMARY)),
                    ]),
                    Line::from(vec![
                        Span::styled(" Error : ", Style::default().fg(theme::FG_MUTED)),
                        Span::styled(rec.message.as_str(), Style::default().fg(theme::ACCENT_RED)),
                    ]),
                ];
                frame.render_widget(Paragraph::new(lines), inner);
            } else {
                frame.render_widget(
                    Paragraph::new(Line::from(Span::styled(
                        " No error selected.",
                        Style::default().fg(theme::FG_MUTED),
                    ))),
                    inner,
                );
            }
        }
        ResultsTab::OutputFiles => {
            if let Some(paths) = &state.output_paths {
                let lines = vec![
                    Line::from(vec![
                        Span::styled(" Detail CSV  : ", Style::default().fg(theme::FG_MUTED)),
                        Span::styled(
                            paths.detail.display().to_string(),
                            Style::default().fg(theme::ACCENT_CYAN),
                        ),
                    ]),
                    Line::from(vec![
                        Span::styled(" Summary CSV : ", Style::default().fg(theme::FG_MUTED)),
                        Span::styled(
                            if state.stats.summary_csv_written {
                                paths.summary.display().to_string()
                            } else {
                                "(not written)".to_string()
                            },
                            Style::default().fg(theme::FG_SECONDARY),
                        ),
                    ]),
                ];
                frame.render_widget(Paragraph::new(lines), inner);
            } else {
                frame.render_widget(
                    Paragraph::new(Line::from(Span::styled(
                        " CSV export disabled for this scan (in-memory only).",
                        Style::default().fg(theme::FG_MUTED),
                    ))),
                    inner,
                );
            }
        }
    }
}
