use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;
use ratatui::widgets::{Block, BorderType, Borders};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

// Penpot "Ratatui TUI Design Kit" — 01_Tokens & Colors (Tokyo Night)
pub const BG_TERMINAL: Color = Color::Rgb(26, 27, 38); // #1A1B26
pub const BG_SURFACE: Color = Color::Rgb(36, 40, 59); // #24283B
pub const BG_HIGHLIGHT: Color = Color::Rgb(47, 53, 73); // #2F3549
pub const BG_TITLEBAR: Color = Color::Rgb(22, 22, 30); // #16161E

pub const BORDER_DEFAULT: Color = Color::Rgb(65, 72, 104); // #414868
pub const BORDER_FOCUSED: Color = Color::Rgb(122, 162, 247); // #7AA2F7

pub const FG_PRIMARY: Color = Color::Rgb(192, 202, 245); // #C0CAF5
pub const FG_SECONDARY: Color = Color::Rgb(169, 177, 214); // #A9B1D6
pub const FG_MUTED: Color = Color::Rgb(86, 95, 137); // #565F89

pub const ACCENT_BLUE: Color = Color::Rgb(122, 162, 247); // #7AA2F7
pub const ACCENT_CYAN: Color = Color::Rgb(125, 207, 255); // #7DCFFF
pub const ACCENT_GREEN: Color = Color::Rgb(158, 206, 106); // #9ECE6A
pub const ACCENT_YELLOW: Color = Color::Rgb(224, 175, 104); // #E0AF68
pub const ACCENT_RED: Color = Color::Rgb(247, 118, 142); // #F7768E
pub const ACCENT_PURPLE: Color = Color::Rgb(187, 154, 247); // #BB9AF7

pub fn base_style() -> Style {
    Style::default().fg(FG_PRIMARY).bg(BG_TERMINAL)
}

pub fn surface_style() -> Style {
    Style::default().fg(FG_PRIMARY).bg(BG_SURFACE)
}

pub fn panel_block<'a>(title: impl Into<String>, focused: bool) -> Block<'a> {
    let border_color = if focused {
        BORDER_FOCUSED
    } else {
        BORDER_DEFAULT
    };
    let title_color = if focused { ACCENT_BLUE } else { FG_PRIMARY };
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border_color))
        .style(base_style())
        .title(Span::styled(
            format!(" {} ", title.into()),
            Style::default()
                .fg(title_color)
                .add_modifier(Modifier::BOLD),
        ))
}

pub fn card_block<'a>(title: impl Into<String>, border_color: Color) -> Block<'a> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border_color))
        .style(surface_style())
        .title(Span::styled(
            format!(" {} ", title.into()),
            Style::default()
                .fg(FG_MUTED)
                .add_modifier(Modifier::BOLD),
        ))
}

pub fn input_block<'a>(focused: bool, has_error: bool) -> Block<'a> {
    let border_color = if has_error {
        ACCENT_RED
    } else if focused {
        BORDER_FOCUSED
    } else {
        BORDER_DEFAULT
    };
    let bg = if focused { BG_SURFACE } else { BG_TERMINAL };
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border_color))
        .style(Style::default().fg(FG_PRIMARY).bg(bg))
}

pub fn badge<'a>(label: impl Into<String>, fg: Color, bg: Color) -> Span<'a> {
    Span::styled(
        format!(" {} ", label.into()),
        Style::default()
            .fg(fg)
            .bg(bg)
            .add_modifier(Modifier::BOLD),
    )
}

pub fn key_hint<'a>(key: &'a str, label: &'a str) -> Vec<Span<'a>> {
    vec![
        Span::styled(
            format!("[{}]", key),
            Style::default()
                .fg(ACCENT_BLUE)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!(" {}  ", label), Style::default().fg(FG_SECONDARY)),
    ]
}

/// 表示幅 `max_width` 以内に文字列を安全に切り詰める（超過時は末尾に `…` を付与）。
pub fn truncate_width(s: &str, max_width: usize) -> String {
    if max_width == 0 {
        return String::new();
    }
    if s.width() <= max_width {
        return s.to_string();
    }
    if max_width == 1 {
        return "…".to_string();
    }
    let mut out = String::new();
    let mut cur = 0usize;
    let limit = max_width - 1;
    for ch in s.chars() {
        let w = ch.width().unwrap_or(0);
        if cur + w > limit {
            break;
        }
        out.push(ch);
        cur += w;
    }
    out.push('…');
    out
}

/// パスを先頭省略 (`…/tail`) で `max_width` 以内に収める。
pub fn truncate_path_left(s: &str, max_width: usize) -> String {
    if max_width == 0 {
        return String::new();
    }
    if s.width() <= max_width {
        return s.to_string();
    }
    if max_width <= 2 {
        return truncate_width(s, max_width);
    }
    let limit = max_width - 1;
    let mut chars: Vec<char> = Vec::new();
    let mut cur = 0usize;
    for ch in s.chars().rev() {
        let w = ch.width().unwrap_or(0);
        if cur + w > limit {
            break;
        }
        chars.push(ch);
        cur += w;
    }
    chars.reverse();
    let mut out = String::from("…");
    for ch in chars {
        out.push(ch);
    }
    out
}
