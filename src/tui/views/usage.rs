use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};
use ratatui::Frame;
use unicode_width::UnicodeWidthStr;

use crate::tui::state::{ResultsState, UsageEntry, UsageItemKind};
use crate::tui::theme;

const SUB_BLOCKS: [char; 9] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉', '█'];

const CATEGORY_COLORS: [Color; 6] = [
    theme::ACCENT_BLUE,
    theme::ACCENT_CYAN,
    theme::ACCENT_PURPLE,
    theme::ACCENT_GREEN,
    theme::ACCENT_YELLOW,
    theme::ACCENT_RED,
];

pub fn entry_color(index: usize, kind: UsageItemKind) -> Color {
    match kind {
        UsageItemKind::DirectFiles => theme::FG_SECONDARY,
        UsageItemKind::Folder { .. } => CATEGORY_COLORS[index % CATEGORY_COLORS.len()],
    }
}

/// 割合 (0.0..=1.0) を指定文字幅の滑らかなバー文字列 `(filled, empty)` に変換する。
pub fn smooth_bar_parts(ratio: f64, width: usize) -> (String, String) {
    if width == 0 {
        return (String::new(), String::new());
    }
    let clamped = ratio.clamp(0.0, 1.0);
    let total_eighths = (clamped * (width as f64) * 8.0).round() as usize;
    let full = (total_eighths / 8).min(width);
    let rem = total_eighths % 8;

    let mut filled = String::with_capacity(width * 3);
    for _ in 0..full {
        filled.push('█');
    }
    let mut used = full;
    if rem > 0 && used < width {
        filled.push(SUB_BLOCKS[rem]);
        used += 1;
    } else if clamped > 0.0 && used == 0 {
        // 0% 超だが極小のときも視覚的に最小1ドット分を見せる
        filled.push(SUB_BLOCKS[1]);
        used = 1;
    }

    let empty = "░".repeat(width.saturating_sub(used));
    (filled, empty)
}

pub fn render_usage_view(frame: &mut Frame, area: Rect, state: &mut ResultsState) {
    let total_entries = state.usage_entries.len();
    let title = format!("Disk Usage Treemap ({} items)", total_entries);
    let right_title = " [Enter/l] Open │ [BS/h] Up ";

    let block = theme::panel_block(title, !state.filter_active).title_top(
        Line::from(Span::styled(
            right_title,
            Style::default().fg(theme::ACCENT_CYAN),
        ))
        .alignment(Alignment::Right),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if state.stats.summary_rows.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "フォルダサマリーがありません（--no-summary 指定時は図表を表示できません）。",
                Style::default().fg(theme::FG_MUTED),
            )))
            .alignment(Alignment::Center),
            inner,
        );
        return;
    }

    if inner.height < 3 || inner.width < 20 {
        return;
    }

    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // Breadcrumb + Current Dir Summary
            Constraint::Length(1), // Subtle divider
            Constraint::Min(1),    // Treemap
        ])
        .split(inner);

    render_breadcrumb_header(frame, sections[0], state);

    let divider = "─".repeat(sections[1].width as usize);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            divider,
            Style::default().fg(theme::BORDER_DEFAULT),
        ))),
        sections[1],
    );

    if state.usage_entries.is_empty() {
        let msg = if !state.filter_query.is_empty() {
            "フィルタ条件に一致する項目がありません。"
        } else {
            "このディレクトリは空です（[BS] / [h] で親へ戻れます）。"
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                msg,
                Style::default().fg(theme::FG_MUTED),
            )))
            .alignment(Alignment::Center),
            sections[2],
        );
        return;
    }

    render_treemap(frame, sections[2], state);
}

fn render_breadcrumb_header(frame: &mut Frame, area: Rect, state: &ResultsState) {
    let cur = state.usage_current_row();
    let cur_bytes = cur.map(|r| r.total_bytes).unwrap_or(0);
    let root_bytes = state
        .root_row_idx
        .and_then(|i| state.stats.summary_rows.get(i))
        .map(|r| r.total_bytes)
        .unwrap_or(state.stats.total_bytes)
        .max(cur_bytes);
    let root_share = if root_bytes == 0 {
        0.0
    } else {
        (cur_bytes as f64 / root_bytes as f64) * 100.0
    };
    let right_summary = format!(
        "{} ({:.1}% of total)",
        crate::format_human_bytes(cur_bytes),
        root_share
    );
    let right_w = (right_summary.width() + 2).min(area.width as usize) as u16;
    let hdr_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(10), Constraint::Length(right_w)])
        .split(area);

    let crumbs = state.usage_breadcrumbs();
    let joined = if crumbs.is_empty() {
        ".".to_string()
    } else {
        crumbs.join(" › ")
    };
    let crumb_trimmed =
        theme::truncate_path_left(&joined, hdr_cols[0].width.saturating_sub(2) as usize);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(" ", Style::default()),
            Span::styled(
                crumb_trimmed,
                Style::default()
                    .fg(theme::FG_PRIMARY)
                    .add_modifier(Modifier::BOLD),
            ),
        ])),
        hdr_cols[0],
    );
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            format!("{} ", right_summary),
            Style::default().fg(theme::ACCENT_CYAN),
        )))
        .alignment(Alignment::Right),
        hdr_cols[1],
    );
}

fn render_treemap(frame: &mut Frame, area: Rect, state: &ResultsState) {
    if area.width < 4 || area.height < 2 {
        return;
    }

    // 0バイトのエントリは面積0だが、すべて0バイトの場合は均等ウェイトで描画
    let has_positive = state.usage_entries.iter().any(|e| e.bytes > 0);
    let weights: Vec<u64> = state
        .usage_entries
        .iter()
        .map(|e| if has_positive { e.bytes } else { 1 })
        .collect();

    let rects = compute_treemap(area, &weights);
    for (idx, (&rect, entry)) in rects.iter().zip(state.usage_entries.iter()).enumerate() {
        if rect.width < 2 || rect.height < 1 {
            continue;
        }
        render_treemap_tile(frame, rect, entry, idx, idx == state.selected_index);
    }
}

fn render_treemap_tile(
    frame: &mut Frame,
    rect: Rect,
    entry: &UsageEntry,
    index: usize,
    selected: bool,
) {
    let col = entry_color(index, entry.kind);
    let bg = if selected {
        theme::BG_HIGHLIGHT
    } else {
        theme::BG_SURFACE
    };
    let border_col = if selected { theme::FG_PRIMARY } else { col };

    if rect.width < 4 || rect.height < 3 {
        // 極小タイルは枠なしで色付きブロック＋短縮名のみ描画
        let label = theme::truncate_width(&entry.label, rect.width as usize);
        let style = if selected {
            Style::default()
                .fg(theme::BG_TITLEBAR)
                .bg(col)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(col).bg(bg)
        };
        frame.render_widget(Paragraph::new(Line::from(Span::styled(label, style))), rect);
        return;
    }

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(if selected {
            BorderType::Double
        } else {
            BorderType::Rounded
        })
        .border_style(Style::default().fg(border_col))
        .style(Style::default().bg(bg));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);

    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let max_w = inner.width as usize;
    let mut lines = Vec::new();
    let title = theme::truncate_width(&entry.label, max_w);
    lines.push(Line::from(Span::styled(
        title,
        Style::default()
            .fg(if selected { theme::FG_PRIMARY } else { col })
            .add_modifier(Modifier::BOLD),
    )));

    if inner.height >= 2 {
        let stat = format!(
            "{} ({:.1}%)",
            crate::format_human_bytes(entry.bytes),
            entry.share_of_parent * 100.0
        );
        lines.push(Line::from(Span::styled(
            theme::truncate_width(&stat, max_w),
            Style::default().fg(theme::FG_SECONDARY),
        )));
    }

    if inner.height >= 3 && matches!(entry.kind, UsageItemKind::Folder { .. }) {
        let sub = format!("{} files", entry.files);
        lines.push(Line::from(Span::styled(
            theme::truncate_width(&sub, max_w),
            Style::default().fg(theme::FG_MUTED),
        )));
    }

    frame.render_widget(Paragraph::new(lines), inner);
}

/// Squarified Treemap アルゴリズムにより、各ウェイトに対応する矩形配列を算出する。
/// `weights` は降順を推奨。0 のウェイトには面積 0 の矩形を返す。
pub fn compute_treemap(area: Rect, weights: &[u64]) -> Vec<Rect> {
    let mut out = vec![Rect::default(); weights.len()];
    if area.width == 0 || area.height == 0 || weights.is_empty() {
        return out;
    }

    let positive: Vec<(usize, f64)> = weights
        .iter()
        .enumerate()
        .filter(|(_, &w)| w > 0)
        .map(|(i, &w)| (i, w as f64))
        .collect();
    if positive.is_empty() {
        return out;
    }

    let total_weight: f64 = positive.iter().map(|(_, w)| *w).sum();
    if total_weight <= 0.0 {
        return out;
    }

    let mut rem_area = area;
    let mut rem_weight = total_weight;
    let mut cursor = 0usize;

    while cursor < positive.len() && rem_area.width > 0 && rem_area.height > 0 {
        if cursor + 1 == positive.len() {
            out[positive[cursor].0] = rem_area;
            break;
        }

        let horizontal = rem_area.width >= rem_area.height;
        let short_side = if horizontal {
            rem_area.height as f64
        } else {
            rem_area.width as f64
        };
        let area_scale = (rem_area.width as f64 * rem_area.height as f64) / rem_weight;

        // 1 行（または 1 列）に詰める要素集合を、最悪アスペクト比が改善する限り拡張する
        let mut row_end = cursor + 1;
        let mut row_sum = positive[cursor].1 * area_scale;
        let mut best_worst =
            worst_aspect_ratio(&positive[cursor..row_end], row_sum, short_side, area_scale);

        while row_end < positive.len() {
            let next_sum = row_sum + positive[row_end].1 * area_scale;
            let cand_worst = worst_aspect_ratio(
                &positive[cursor..=row_end],
                next_sum,
                short_side,
                area_scale,
            );
            if cand_worst <= best_worst {
                best_worst = cand_worst;
                row_sum = next_sum;
                row_end += 1;
            } else {
                break;
            }
        }

        let strip_weight: f64 = positive[cursor..row_end].iter().map(|(_, w)| *w).sum();
        let strip_ratio = (strip_weight / rem_weight).clamp(0.0, 1.0);

        if horizontal {
            let strip_w = if row_end == positive.len() {
                rem_area.width
            } else {
                ((rem_area.width as f64 * strip_ratio).round() as u16).clamp(1, rem_area.width)
            };
            let mut y = rem_area.y;
            let bottom = rem_area.y + rem_area.height;
            for (k, &(orig_idx, w)) in positive[cursor..row_end].iter().enumerate() {
                let h = if k + 1 == row_end - cursor {
                    bottom.saturating_sub(y)
                } else {
                    let frac = w / strip_weight;
                    let raw = (rem_area.height as f64 * frac).round() as u16;
                    raw.min(bottom.saturating_sub(y))
                };
                out[orig_idx] = Rect::new(rem_area.x, y, strip_w, h);
                y = y.saturating_add(h);
            }
            rem_area = Rect::new(
                rem_area.x.saturating_add(strip_w),
                rem_area.y,
                rem_area.width.saturating_sub(strip_w),
                rem_area.height,
            );
        } else {
            let strip_h = if row_end == positive.len() {
                rem_area.height
            } else {
                ((rem_area.height as f64 * strip_ratio).round() as u16).clamp(1, rem_area.height)
            };
            let mut x = rem_area.x;
            let right = rem_area.x + rem_area.width;
            for (k, &(orig_idx, w)) in positive[cursor..row_end].iter().enumerate() {
                let w_cells = if k + 1 == row_end - cursor {
                    right.saturating_sub(x)
                } else {
                    let frac = w / strip_weight;
                    let raw = (rem_area.width as f64 * frac).round() as u16;
                    raw.min(right.saturating_sub(x))
                };
                out[orig_idx] = Rect::new(x, rem_area.y, w_cells, strip_h);
                x = x.saturating_add(w_cells);
            }
            rem_area = Rect::new(
                rem_area.x,
                rem_area.y.saturating_add(strip_h),
                rem_area.width,
                rem_area.height.saturating_sub(strip_h),
            );
        }

        rem_weight = (rem_weight - strip_weight).max(0.0);
        cursor = row_end;
    }

    out
}

fn worst_aspect_ratio(
    items: &[(usize, f64)],
    row_area_sum: f64,
    short_side: f64,
    area_scale: f64,
) -> f64 {
    if items.is_empty() || row_area_sum <= 0.0 || short_side <= 0.0 {
        return f64::INFINITY;
    }
    let s2 = short_side * short_side;
    let sum2 = row_area_sum * row_area_sum;
    let mut worst = 0.0_f64;
    for &(_, w) in items {
        let a = (w * area_scale).max(1e-9);
        let r = (s2 * a / sum2).max(sum2 / (s2 * a));
        if r > worst {
            worst = r;
        }
    }
    worst
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smooth_bar_respects_width_and_bounds() {
        let (f0, e0) = smooth_bar_parts(0.0, 10);
        assert_eq!(f0.chars().count(), 0);
        assert_eq!(e0.chars().count(), 10);

        let (f1, e1) = smooth_bar_parts(1.0, 10);
        assert_eq!(f1, "██████████");
        assert_eq!(e1, "");

        let (fh, eh) = smooth_bar_parts(0.5, 10);
        assert_eq!(fh.chars().count() + eh.chars().count(), 10);

        // 極小でも0%超なら最小1文字分表示
        let (ft, et) = smooth_bar_parts(0.0001, 10);
        assert_eq!(ft.chars().count(), 1);
        assert_eq!(ft.chars().count() + et.chars().count(), 10);
    }

    #[test]
    fn treemap_tiles_stay_within_bounds_and_cover_area() {
        let area = Rect::new(2, 3, 80, 20);
        let weights = [500, 300, 120, 50, 30, 0];
        let rects = compute_treemap(area, &weights);
        assert_eq!(rects.len(), weights.len());

        let mut total_cells: u64 = 0;
        for (i, r) in rects.iter().enumerate() {
            if weights[i] == 0 {
                assert_eq!(r.width, 0);
                assert_eq!(r.height, 0);
                continue;
            }
            assert!(r.x >= area.x);
            assert!(r.y >= area.y);
            assert!(r.x + r.width <= area.x + area.width);
            assert!(r.y + r.height <= area.y + area.height);
            total_cells += u64::from(r.width) * u64::from(r.height);
        }
        assert_eq!(total_cells, u64::from(area.width) * u64::from(area.height));
    }

    #[test]
    fn treemap_handles_empty_and_zero_areas() {
        assert!(compute_treemap(Rect::new(0, 0, 0, 0), &[10, 20])
            .iter()
            .all(|r| r.width == 0));
        assert!(compute_treemap(Rect::new(0, 0, 40, 10), &[]).is_empty());
        assert!(compute_treemap(Rect::new(0, 0, 40, 10), &[0, 0])
            .iter()
            .all(|r| r.width == 0));
    }
}
