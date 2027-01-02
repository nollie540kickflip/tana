pub mod config;
pub mod results;
pub mod running;
pub mod usage;

use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};
use ratatui::Frame;

use crate::tui::state::{AppState, Screen};
use crate::tui::theme;

const MIN_WIDTH: u16 = 72;
const MIN_HEIGHT: u16 = 20;

pub fn render(frame: &mut Frame, state: &mut AppState) {
    let area = frame.area();
    // 全面を Tokyo Night ターミナル背景で塗る
    frame.render_widget(Block::default().style(theme::base_style()), area);

    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        render_too_small(frame, area);
        return;
    }

    match state.screen {
        Screen::Config => config::render(frame, area, &state.config_form),
        Screen::Running => {
            if let Some(running_state) = &state.running {
                running::render(frame, area, running_state);
            }
        }
        Screen::Results => {
            if let Some(results_state) = &mut state.results {
                results::render(frame, area, results_state);
            }
        }
    }
}

pub fn render_header(
    frame: &mut Frame,
    area: Rect,
    subtitle: &str,
    badge_text: &str,
    badge_fg: Color,
    badge_bg: Color,
    right_info: &str,
) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme::BORDER_DEFAULT))
        .style(theme::surface_style());
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(20), Constraint::Length(36)])
        .split(inner);

    let left = Line::from(vec![
        Span::styled(
            " ◆ tana ",
            Style::default()
                .fg(theme::ACCENT_BLUE)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("│ ", Style::default().fg(theme::BORDER_DEFAULT)),
        Span::styled(
            subtitle,
            Style::default()
                .fg(theme::FG_PRIMARY)
                .add_modifier(Modifier::BOLD),
        ),
    ]);
    frame.render_widget(Paragraph::new(left), chunks[0]);

    let mut right_spans = vec![theme::badge(badge_text, badge_fg, badge_bg)];
    if !right_info.is_empty() {
        right_spans.push(Span::styled(
            format!("  {} ", right_info),
            Style::default().fg(theme::FG_MUTED),
        ));
    }
    frame.render_widget(
        Paragraph::new(Line::from(right_spans)).alignment(Alignment::Right),
        chunks[1],
    );
}

pub fn render_footer(
    frame: &mut Frame,
    area: Rect,
    mode_label: &str,
    mode_fg: Color,
    mode_bg: Color,
    hints: &[(&str, &str)],
    right_label: &str,
) {
    let bg = Style::default().bg(theme::BG_TITLEBAR);
    frame.render_widget(Block::default().style(bg), area);

    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(20), Constraint::Length(24)])
        .split(area);

    let mut spans = vec![
        Span::raw(" "),
        theme::badge(mode_label, mode_fg, mode_bg),
        Span::raw("  "),
    ];
    for &(k, v) in hints {
        spans.extend(theme::key_hint(k, v));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)).style(bg), chunks[0]);

    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            format!("{} ", right_label),
            Style::default().fg(theme::FG_MUTED),
        )))
        .style(bg)
        .alignment(Alignment::Right),
        chunks[1],
    );
}

fn render_too_small(frame: &mut Frame, area: Rect) {
    let msg = vec![
        Line::from(Span::styled(
            "Terminal window is too small",
            Style::default()
                .fg(theme::ACCENT_YELLOW)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            format!(
                "Current: {}x{}  (Minimum: {}x{})",
                area.width, area.height, MIN_WIDTH, MIN_HEIGHT
            ),
            Style::default().fg(theme::FG_SECONDARY),
        )),
        Line::from(Span::styled(
            "Resize terminal or press [q] / [Ctrl+C] to quit.",
            Style::default().fg(theme::FG_MUTED),
        )),
    ];
    let p = Paragraph::new(msg)
        .alignment(Alignment::Center)
        .block(theme::panel_block("tana", true));
    frame.render_widget(p, area);
}
