// stickynote — view / rendering logic.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph};

use crate::app::{App, EditFocus, MenuAction};
use crate::note::{
    Note, THEMES, Theme, char_idx_to_byte, char_len, color_name, parse_hex, parse_md,
};

/// Smallest terminal the card layout is drawn in.
const MIN_W: u16 = 20;
const MIN_H: u16 = 9;

// ── Main render entry point ───────────────────────────────────────────────────

/// Render the complete UI for the current application state into `frame`.
pub fn render(app: &App, frame: &mut Frame) {
    let area = frame.area();
    let w = area.width;
    let h = area.height;

    if w == 0 || h == 0 {
        return;
    }

    // Clear entire terminal before rendering — prevents ghosted characters
    // in the 1-grid-unit gutter around inset note cards.
    frame.render_widget(Clear, area);
    let theme = &THEMES[app.theme_idx];

    // The card layout assumes a few rows and columns.
    if w < MIN_W || h < MIN_H {
        frame.render_widget(Paragraph::new("Window too small"), area);
        return;
    }

    // Overlay mode replaces everything.
    if app.show_overlay && app.count() > 0 && app.selected < app.count() {
        render_overlay(app, frame, theme);
        return;
    }

    if app.count() == 0 && !app.show_help {
        render_welcome(frame, area, theme);
        render_footer(app, frame, theme, h);
        return;
    }

    // ── Tab bar (1 line) ───────────────────────────────────────────────────────
    let footer_h = 2u16;
    let inset_w = w.saturating_sub(2);
    let tab_h = 1u16;
    render_tabs(app, frame, theme, w);

    // ── Content area ──────────────────────────────────────────────────────────
    let content_h = h.saturating_sub(tab_h + footer_h);
    if content_h > 0 && app.count() > 0 {
        render_card(app, frame, theme, Rect::new(1, tab_h, inset_w, content_h));
    }

    // ── Overlays ──────────────────────────────────────────────────────────────
    if app.menu.visible {
        render_menu(app, frame, theme);
    }
    if app.show_help {
        render_help(frame, area, theme);
    }

    // ── Footer (2 lines) ──────────────────────────────────────────────────────
    render_footer(app, frame, theme, h);
}

// ── Tab bar ────────────────────────────────────────────────────────────────────

/// Build a tab label string for a note, truncated to fit `remaining` columns.
/// Format: " ● title " (untagged) or " # title " (tagged), truncated if needed.
/// Markdown syntax is stripped from content previews so tabs stay readable.
fn tab_label(note: &Note, remaining: u16) -> String {
    let raw: String = if !note.title.is_empty() {
        note.title.clone()
    } else {
        let first = note.first_line();
        if first.is_empty() {
            "empty".to_string()
        } else {
            crate::note::strip_md(first)
        }
    };
    let marker = if !note.tags.is_empty() { "#" } else { "●" };
    let label = format!(" {} {} ", marker, raw);
    if label.chars().count() as u16 > remaining {
        let max_title = remaining.saturating_sub(4) as usize;
        let truncated: String = raw.chars().take(max_title.max(1)).collect();
        format!(" {}… ", truncated)
    } else {
        label
    }
}

/// Tabs that fit in a terminal `width` wide, as (note index, x, label). The first
/// tabs scroll off when needed to keep the selected one on screen.
fn tab_layout(app: &App, width: u16) -> Vec<(usize, u16, String)> {
    let inset_w = width.saturating_sub(2);
    let visible = app.visible_note_indices();
    let selected = visible.iter().position(|&i| i == app.selected).unwrap_or(0);
    let widths: Vec<usize> = visible
        .iter()
        .take(selected + 1)
        .map(|&i| char_len(&tab_label(&app.notes[i], u16::MAX)) + 1) // +1 divider
        .collect();
    let mut start = 0;
    while start < selected && widths[start..].iter().sum::<usize>() > inset_w as usize {
        start += 1;
    }

    let mut tabs = Vec::new();
    let mut x = 1u16; // start at the inset column
    for &note_idx in visible.iter().skip(start) {
        if x >= inset_w {
            break;
        }
        let label = tab_label(&app.notes[note_idx], inset_w - x);
        let w = char_len(&label) as u16;
        tabs.push((note_idx, x, label));
        x = x.saturating_add(w + 1);
    }
    tabs
}

/// Render a single-line tab bar showing notes as colored tabs.
/// The active note's tab is highlighted with the theme's selection border color.
fn render_tabs(app: &App, frame: &mut Frame, theme: &Theme, width: u16) {
    let mut end = 1u16;
    for (note_idx, x, label) in tab_layout(app, width) {
        let style = if note_idx == app.selected {
            Style::new()
                .bg(theme.sel_border)
                .fg(Color::Rgb(0x1a, 0x1a, 0x1a))
        } else {
            Style::new().fg(parse_hex(&app.notes[note_idx].color))
        };
        let w = char_len(&label) as u16;
        render_par(frame, &label, style, Rect::new(x, 0, w, 1));
        end = x.saturating_add(w);
    }

    // How many notes the tag filter hides.
    let hidden = app.count() - app.visible_count();
    if hidden > 0 && end < width.saturating_sub(2) {
        let more = format!(" +{hidden}");
        render_par(
            frame,
            &more,
            Style::new().fg(Color::Rgb(0x88, 0x88, 0x88)),
            Rect::new(end, 0, char_len(&more) as u16, 1),
        );
    }
}

/// Given an x-coordinate, return the note index whose tab is at that position,
/// or `None` if no tab is at that x.
pub fn note_index_at_tab_x(app: &App, mx: u16) -> Option<usize> {
    tab_layout(app, app.width)
        .into_iter()
        .find(|(_, x, label)| mx >= *x && mx < x.saturating_add(char_len(label) as u16))
        .map(|(note_idx, _, _)| note_idx)
}

// ── Card hit-testing ──────────────────────────────────────────────────────────

/// What a mouse position hits on the card of the note being edited.
pub enum CardHit {
    Title(usize),
    Body { line: usize, col: usize },
    Tags,
}

/// Mirror of `render_full_note`'s layout for the editing (non-overlay) card,
/// which sits at (1, 1) and always has a border while editing.
pub fn card_hit(app: &App, mx: u16, my: u16) -> Option<CardHit> {
    let note = app.notes.get(app.selected)?;
    let inner_w = app.width.saturating_sub(4);
    let inner_h = app.height.saturating_sub(5);
    let (header_y, body_y) = (2u16, 4u16);
    let has_tags =
        !note.tags.is_empty() || app.edit_focus == EditFocus::Tags || !note.tag_input.is_empty();
    let body_h = inner_h.saturating_sub(if has_tags { 4 } else { 2 });
    // A focused section is drawn one column further in, and carries the cursor glyph
    // unless a selection is drawn instead.
    let column = |focus: EditFocus| {
        let focused = app.edit_focus == focus;
        (mx.saturating_sub(2 + u16::from(focused)) as usize, focused)
    };

    if my == header_y {
        let (col, focused) = column(EditFocus::Header);
        let len = char_len(&note.title);
        let width = inner_w.saturating_sub(if focused { 2 } else { 0 }) as usize;
        let glyph = focused && !note.has_title_selection();
        let pad = width.saturating_sub(len + usize::from(glyph)) / 2;
        let mut col = col.saturating_sub(pad);
        // A long title scrolls to keep the cursor in view.
        if focused && len + usize::from(glyph) > width && note.title_cursor >= width {
            col += note.title_cursor - width.saturating_sub(1);
        }
        if glyph && col > note.title_cursor {
            col -= 1;
        }
        Some(CardHit::Title(col.min(len)))
    } else if my >= body_y && my < body_y.saturating_add(body_h) {
        let mut col = column(EditFocus::Content).0;
        let line = (my - body_y) as usize;
        let (cursor_line, cursor_col) = note.cursor_pos();
        // The body shows its cursor glyph whenever the note is edited, focused or not.
        let glyph = !note.has_content_selection();
        if glyph && line == cursor_line && col > cursor_col {
            col -= 1;
        }
        Some(CardHit::Body { line, col })
    } else if has_tags && my == body_y.saturating_add(body_h + 1) {
        Some(CardHit::Tags)
    } else {
        None
    }
}

// ── Full note render ──────────────────────────────────────────────────────────

/// Draw the selected note's card with its current focus and tag suggestions.
fn render_card(app: &App, frame: &mut Frame, theme: &Theme, rect: Rect) {
    let note = &app.notes[app.selected];
    let header_focused = note.editing && app.edit_focus == EditFocus::Header;
    let tag_focused = note.editing && app.edit_focus == EditFocus::Tags;
    let tag_suggestions: Vec<&str> = if tag_focused && !note.tag_input.is_empty() {
        let input = note.tag_input.to_lowercase();
        app.all_tags
            .iter()
            .filter(|t| t.to_lowercase().contains(&input))
            .take(5)
            .map(|s| s.as_str())
            .collect()
    } else {
        Vec::new()
    };
    render_full_note(
        note,
        theme,
        header_focused,
        tag_focused,
        &tag_suggestions,
        rect,
        frame,
    );
}

#[allow(clippy::too_many_arguments)]
fn render_full_note(
    note: &Note,
    theme: &Theme,
    header_focused: bool,
    tag_focused: bool,
    tag_suggestions: &[&str],
    rect: Rect,
    frame: &mut Frame,
) {
    let bg = parse_hex(&note.color);
    let fg = Color::Rgb(0x1a, 0x1a, 0x1a);
    let base_style = Style::new().fg(fg);
    let dim_style = Style::new().fg(fg).dim();

    // ── Border config ───────────────────────────────────────────────────────────
    let border_type = match note.border_style.as_str() {
        "double" => BorderType::Double,
        "thick" => BorderType::Thick,
        "hidden" | "none" => BorderType::Plain,
        _ => BorderType::Rounded,
    };

    let border_fg = if note.editing {
        Color::Rgb(0, 0, 0)
    } else {
        fg
    };

    // ── Inner area ──────────────────────────────────────────────────────────────
    let has_border = note.border_style != "hidden" || note.editing;
    let (inner_x, inner_y, inner_w, inner_h) = if has_border {
        (
            rect.x + 1,
            rect.y + 1,
            rect.width.saturating_sub(2),
            rect.height.saturating_sub(2),
        )
    } else {
        (rect.x, rect.y, rect.width, rect.height)
    };
    let max_line = inner_w.saturating_sub(2); // 1-char padding inside

    // ── Header bar (1 line) — center-justified editable title ──────────────────
    let title_width = if header_focused {
        inner_w.saturating_sub(2)
    } else {
        inner_w
    };
    let has_title = !note.title.is_empty() || header_focused;
    let header_display = if has_title {
        let title_with_cursor = if header_focused {
            let mut t = note.title.clone();
            t.insert(char_idx_to_byte(&note.title, note.title_cursor), '█');
            t
        } else {
            note.title.clone()
        };
        let title_len = char_len(&title_with_cursor) as u16;
        if title_len <= title_width {
            // Center-justified within inner width.
            let pad = (title_width - title_len) / 2;
            format!("{:pad$}{}", "", title_with_cursor, pad = pad as usize)
        } else {
            // Too long — truncate with cursor priority.
            let max = title_width as usize;
            if header_focused && note.title_cursor >= max {
                // Cursor at/after cutoff — show end with cursor.
                let offset = note.title_cursor.saturating_sub(max.saturating_sub(1));
                let tail: String = note
                    .title
                    .chars()
                    .skip(offset)
                    .take(max.saturating_sub(1))
                    .collect();
                format!("{}█", tail)
            } else {
                let max_show = max.saturating_sub(1);
                let byte_show = char_idx_to_byte(&title_with_cursor, max_show);
                format!("{}…", &title_with_cursor[..byte_show])
            }
        }
    } else {
        // Fallback: show color + border info.
        let info = format!(" ● {}  [{}]", color_name(&note.color), note.border_style);
        if char_len(&info) as u16 > title_width {
            let max = title_width.saturating_sub(1) as usize;
            let byte_max = char_idx_to_byte(&info, max);
            format!("{}…", &info[..byte_max])
        } else {
            // Center-justified.
            let pad = (inner_w - char_len(&info) as u16) / 2;
            format!("{:pad$}{}", "", info, pad = pad as usize)
        }
    };
    // When there's a title selection, build styled spans with selection highlight.
    let header_line: Line = if note.has_title_selection() && header_focused {
        render_title_with_selection(note, title_width, theme)
    } else {
        let hdr_style = if header_focused {
            Style::new().fg(theme.sel_border)
        } else {
            Style::new().fg(fg).dim()
        };
        Line::from(Span::styled(header_display, hdr_style))
    };

    // ── Tags section visibility ──────────────────────────────────────────────────
    let has_tags_area =
        !note.tags.is_empty() || note.editing && (tag_focused || !note.tag_input.is_empty());

    // ── Layout with next_y tracking ─────────────────────────────────────────────
    let bg_style = Style::new().bg(bg);

    // Focused section gets a highlighted separator line in black.
    let focus_sep = Style::new().fg(Color::Rgb(0, 0, 0));
    let content_focused = note.editing && !header_focused && !tag_focused;
    let sep_header = if content_focused {
        focus_sep
    } else {
        dim_style
    };
    let sep_tags = if tag_focused { focus_sep } else { dim_style };

    // Separator lines with conditional styles.
    let header_sep_line = Span::styled("─".repeat(inner_w as usize), sep_header);
    let tags_sep_line = Span::styled("─".repeat(inner_w as usize), sep_tags);

    let mut next_y = inner_y;

    // 1. Header
    let header_rect = Rect::new(inner_x, next_y, inner_w, 1);
    next_y += 1;

    // 2. Header separator (─ line runs full inner width)
    let header_sep_y = next_y;
    next_y += 1;

    // Tags section at bottom: separator (1) + tags line (1)
    let tags_section_h = if has_tags_area && inner_y + inner_h > header_sep_y + 1 {
        2u16
    } else {
        0u16
    };
    let body_h = (inner_y + inner_h - next_y).saturating_sub(tags_section_h);

    // 3. Body (content area)
    let body_rect = Rect::new(inner_x, next_y, inner_w, body_h);
    next_y += body_h;

    // 4. Tags separator
    let tags_sep_y = next_y;
    next_y += 1; // only used if tags_section_h > 0

    // 5. Tags line
    let tags_rect = Rect::new(inner_x, next_y, inner_w, 1);

    // ── Focus bordered block (thick black border on all 4 sides) ─────────────
    // Single-line sections (header, tags) expand 1 row above & below so the
    // block has room for top/bottom borders. Separators are absorbed into the
    // border lines and skipped when adjacent sections are focused.
    let focus_border = Style::new().fg(Color::Rgb(0, 0, 0));
    let focus_block = || {
        Block::bordered()
            .border_type(BorderType::Thick)
            .border_style(focus_border)
            .style(bg_style)
    };
    let inset_w = inner_w.saturating_sub(2);
    let header_render = if header_focused {
        Rect::new(inner_x + 1, inner_y, inset_w, 1)
    } else {
        header_rect
    };
    let body_render = if content_focused {
        Rect::new(inner_x + 1, body_rect.y, inset_w, body_rect.height)
    } else {
        body_rect
    };
    let tags_render = if tag_focused {
        Rect::new(inner_x + 1, tags_rect.y, inset_w, 1)
    } else {
        tags_rect
    };
    let content_max_line = if content_focused {
        inset_w.saturating_sub(2)
    } else {
        max_line
    };

    // ── Content lines (with selection support) ──────────────────────────────
    let body_lines: Vec<Line> = if note.has_content_selection() {
        render_content_with_selection(note, content_max_line, base_style)
    } else {
        let raw = note.content_lines();
        raw.iter()
            .map(|l| {
                let display = if char_len(l) as u16 > content_max_line {
                    let max_chars = content_max_line as usize;
                    let truncated: String = l.chars().take(max_chars).collect();
                    format!("{}…", truncated)
                } else {
                    l.clone()
                };
                Line::from(parse_md(&display, base_style))
            })
            .collect()
    };

    // ── Render ──────────────────────────────────────────────────────────────────
    if has_border {
        let block = Block::bordered()
            .border_type(border_type)
            .border_style(Style::new().fg(border_fg))
            .style(bg_style);
        frame.render_widget(&block, rect);
    }

    // ── Header ───────
    if header_focused {
        frame.render_widget(
            focus_block(),
            Rect::new(inner_x, inner_y.saturating_sub(1), inner_w, 3),
        );
    }
    frame.render_widget(Paragraph::new(header_line).style(bg_style), header_render);
    // ── Header separator (skipped when adjacent section focused) ──
    if !header_focused && !content_focused {
        frame.render_widget(
            Paragraph::new(header_sep_line.clone()),
            Rect::new(inner_x, header_sep_y, inner_w, 1),
        );
    }
    // ── Body ───────
    if content_focused {
        frame.render_widget(
            focus_block(),
            Rect::new(inner_x, header_sep_y, inner_w, body_h + 2),
        );
    }
    frame.render_widget(Paragraph::new(body_lines).style(bg_style), body_render);
    // ── Tags ───────
    if tags_section_h > 0 {
        if !content_focused && !tag_focused {
            frame.render_widget(
                Paragraph::new(tags_sep_line.clone()),
                Rect::new(inner_x, tags_sep_y, inner_w, 1),
            );
        }
        if tag_focused {
            frame.render_widget(focus_block(), Rect::new(inner_x, tags_sep_y, inner_w, 3));
        }
        render_tags_chips(note, tag_focused, theme, bg_style, tags_render, frame);
    }

    // ── Autocomplete popup (above tags, overlaying content) ─────────────────────
    if tag_focused && !tag_suggestions.is_empty() && tags_section_h > 0 {
        // Each suggestion = 1 row, plus 2 for the border (top + bottom).
        let max_popup_h = tags_sep_y.saturating_sub(body_rect.y).min(6);
        let popup_h = ((tag_suggestions.len() as u16) + 2).min(max_popup_h);
        if popup_h >= 3 {
            let content_rows = (popup_h - 2) as usize;
            let popup_rect = Rect::new(inner_x, tags_sep_y - popup_h, inner_w, popup_h);
            let visible_suggestions = &tag_suggestions[..tag_suggestions.len().min(content_rows)];

            let suggestion_lines: Vec<Line> = visible_suggestions
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    let style = if i == 0 {
                        Style::new()
                            .fg(Color::White)
                            .bg(Color::Rgb(0x55, 0x55, 0x55))
                    } else {
                        Style::new().fg(Color::Rgb(0xcc, 0xcc, 0xcc))
                    };
                    Line::from(Span::styled(format!("  {}", s), style))
                })
                .collect();

            frame.render_widget(Clear, popup_rect);
            frame.render_widget(
                Paragraph::new(suggestion_lines)
                    .style(Style::new().bg(Color::Rgb(0x22, 0x22, 0x22)))
                    .block(
                        Block::bordered()
                            .border_type(BorderType::Plain)
                            .border_style(Style::new().fg(Color::Rgb(0x88, 0x88, 0x88))),
                    ),
                popup_rect,
            );
        }
    }
}

/// Render tags as `[bracketed]` chips, right-aligned within `rect`.
/// Highlights the selected tag when `tag_focused` is true.
fn render_tags_chips(
    note: &Note,
    tag_focused: bool,
    theme: &Theme,
    bg_style: Style,
    rect: Rect,
    frame: &mut Frame,
) {
    let inner_w = rect.width;
    let fg = Color::Rgb(0x1a, 0x1a, 0x1a);

    // No tags and not focused → dim placeholder, right-aligned.
    if note.tags.is_empty() && note.tag_input.is_empty() && !tag_focused {
        let placeholder = format!("{:>width$}", "(no tags)", width = inner_w as usize);
        let line = Line::from(Span::styled(placeholder, Style::new().fg(fg).dim()));
        frame.render_widget(Paragraph::new(line).style(bg_style), rect);
        return;
    }

    let mut spans: Vec<Span> = Vec::new();

    // Render existing tags as [bracketed] chips.
    for (i, tag) in note.tags.iter().enumerate() {
        let is_selected = tag_focused && note.tag_cursor == Some(i);
        let tag_style = if is_selected {
            Style::new().fg(theme.sel_border)
        } else {
            Style::new().fg(fg)
        };
        spans.push(Span::styled(format!("[{}]", tag), tag_style));
        spans.push(Span::styled(" ", Style::new()));
    }

    // Tag input area (typed-but-not-yet-committed text).
    if tag_focused || !note.tag_input.is_empty() {
        let show_cursor = tag_focused && note.tag_cursor.is_none();
        let input_text = if show_cursor {
            format!("{}█", note.tag_input)
        } else {
            note.tag_input.clone()
        };
        spans.push(Span::styled(input_text, Style::new().fg(fg)));
    }

    let line = Line::from(spans);
    let line_w = line.width() as u16;

    // Right-align by prepending spaces.
    let display = if line_w < inner_w {
        let pad = (inner_w - line_w) as usize;
        let mut padded = vec![Span::styled(" ".repeat(pad), Style::new())];
        padded.extend(line.spans);
        Line::from(padded)
    } else {
        line
    };

    frame.render_widget(Paragraph::new(display).style(bg_style), rect);
}

// ── Overlay (full-screen editing) ─────────────────────────────────────────────

fn render_overlay(app: &App, frame: &mut Frame, theme: &Theme) {
    let area = frame.area();
    let w = area.width;
    let h = area.height;

    if app.count() == 0 || app.selected >= app.count() {
        return;
    }

    // Centre the note vertically with a small top margin.
    let render_h = (h as f64 * 0.6) as u16;
    let render_y = (h - render_h) / 3;
    let note_rect = Rect::new(1, render_y, w.saturating_sub(2), render_h);

    render_card(app, frame, theme, note_rect);

    // Footer with overlay-specific hints.
    render_par(
        frame,
        " Esc:close  │  full-screen overlay",
        Style::new().bg(theme.status_bg).fg(theme.status_fg),
        Rect::new(0, h - 2, w, 1),
    );
    render_par(
        frame,
        " Tab:focus  Enter:newline  Backspace:delete  ←/→:move cursor",
        Style::new().bg(theme.hint_bg).fg(theme.hint_fg),
        Rect::new(0, h - 1, w, 1),
    );
}

// ── Welcome screen ────────────────────────────────────────────────────────────

fn render_welcome(frame: &mut Frame, area: Rect, theme: &Theme) {
    let w = area.width;
    let h = area.height;

    let lines = [
        "  Stickynote Board  ",
        "",
        "  n   new note         d  delete note",
        "  e   toggle edit      c  cycle color",
        "  b   cycle border    ^d  duplicate",
        "  t   add tag          T  filter by tag",
        "  /   search tags      O  overlay view",
        "  ←/→ navigate tabs   ^R  cycle theme",
        "",
        "  Click a tab to select, double-click to edit",
        "  Right-click a tab for options",
        "  Middle-click a tab to delete",
    ];
    let content = lines.join("\n");

    // Widest line plus borders and padding.
    let box_w = lines.iter().map(|l| char_len(l)).max().unwrap_or(0) as u16 + 6;
    let box_h = lines.len() as u16 + 4; // padding + borders
    let start_x = (w.saturating_sub(box_w)) / 2;
    let start_y = (h.saturating_sub(box_h)) / 3;

    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(theme.status_fg).dim())
        .style(Style::new().bg(theme.hint_bg))
        .padding(ratatui::widgets::Padding::horizontal(2));

    let par = Paragraph::new(content)
        .block(block)
        .style(Style::new().fg(theme.status_fg));
    let rect = Rect::new(start_x, start_y, box_w, box_h).intersection(area);
    frame.render_widget(par, rect);
}

// ── Context menu ──────────────────────────────────────────────────────────────

fn render_menu(app: &App, frame: &mut Frame, theme: &Theme) {
    let labels: Vec<&str> = app
        .menu
        .items
        .iter()
        .map(|a| match a {
            MenuAction::Edit => "Edit",
            MenuAction::Color => "Color",
            MenuAction::Border => "Border",
            MenuAction::Tag => "Tag",
            MenuAction::Delete => "Delete",
            MenuAction::NewNote => "New note",
            MenuAction::Close => "Close",
        })
        .collect();

    let inner_w = 14u16;
    let menu_h = labels.len() as u16 + 2; // border top/bottom
    let menu_w = inner_w + 2; // border left/right

    let mut items = Vec::new();
    for (i, label) in labels.iter().enumerate() {
        let is_selected = i == app.menu.selected;
        let item_style = if is_selected {
            Style::new().bg(theme.sel_border).fg(theme.status_bg)
        } else {
            Style::new().bg(theme.hint_bg).fg(theme.status_fg)
        };
        items.push(Line::from(Span::styled(
            format!("{label: <width$}", width = inner_w as usize),
            item_style,
        )));
    }

    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(theme.sel_border))
        .style(Style::new().bg(theme.hint_bg));

    let par = Paragraph::new(items).block(block);
    let menu_rect = Rect::new(app.menu.x, app.menu.y, menu_w, menu_h).intersection(frame.area());
    frame.render_widget(par, menu_rect);
}

// ── Help overlay ──────────────────────────────────────────────────────────────

fn render_help(frame: &mut Frame, area: Rect, theme: &Theme) {
    let w = area.width;

    let lines = [
        "  Stickynote  --  Key Bindings  ",
        "",
        "  n        New note",
        "  ^d       Duplicate note",
        "  e/enter  Toggle edit mode",
        "  d        Delete (confirm)",
        "  c        Cycle colour",
        "  b        Cycle border style",
        "  t        Add tag",
        "  ^t       Clear all tags (confirm)",
        "  T        Toggle tag filter",
        "  /        Filter by tag",
        "  ←/→      Tags: select tag to delete",
        "",
        "  Inline editing (Tab cycles focus):",
        "  Header   Edit note title",
        "  Content  Edit note body",
        "  Tags     Type + Enter to add | ←/→ select | Del",
        "",
        "  Text selection (Header / Content):",
        "  ^a       Select all",
        "  ^c       Copy selected text",
        "  ^x       Cut selected text",
        "  ^v       Paste from clipboard",
        "  Shift+←/→ Extend selection left/right",
        "  Shift+↑/↓ Extend selection up/down",
        "  Mouse    Click to position, drag to select",
        "",
        "  ←/→      Navigate tabs",
        "  ?        Toggle this help",
        "  ^R       Cycle theme",
        "  esc      Cancel / close",
        "  q        Quit",
        "",
        "  Click tab       Select note",
        "  Double-click    Select + edit",
        "  Right-click     Context menu",
        "  Middle-click    Delete note",
        "  Scroll wheel    Navigate tabs",
        "",
        "  Press any key or click to close",
    ];
    let content = lines.join("\n");

    let box_h = lines.len() as u16 + 2;
    let box_w = 56u16.min(w.saturating_sub(4));

    let start_x = (w.saturating_sub(box_w)) / 2;
    let start_y = (area.height.saturating_sub(box_h)) / 4;
    let help_rect = Rect::new(start_x, start_y, box_w, box_h).intersection(area);

    // Clear the area behind the help overlay so underlying content doesn't bleed through.
    frame.render_widget(Clear, help_rect);

    let block = Block::bordered()
        .border_type(BorderType::Double)
        .border_style(Style::new().fg(theme.sel_border))
        .style(Style::new().bg(theme.hint_bg))
        .padding(ratatui::widgets::Padding::horizontal(2));

    let par = Paragraph::new(content)
        .block(block)
        .style(Style::new().fg(theme.status_fg));
    frame.render_widget(par, help_rect);
}

// ── Footer ────────────────────────────────────────────────────────────────────

fn render_footer(app: &App, frame: &mut Frame, theme: &Theme, h: u16) {
    let w = frame.area().width;

    // Status bar (line h-1).
    if h >= 2 {
        render_par(
            frame,
            &app.status_text(),
            Style::new().bg(theme.status_bg).fg(theme.status_fg),
            Rect::new(0, h - 2, w, 1),
        );
    }

    // Hint bar (line h).
    if h >= 1 {
        render_par(
            frame,
            app.hint_bar(),
            Style::new().bg(theme.hint_bg).fg(theme.hint_fg),
            Rect::new(0, h - 1, w, 1),
        );
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Render a single line of styled text, clipped to the frame.
fn render_par(frame: &mut Frame, text: &str, style: Style, rect: Rect) {
    let rect = rect.intersection(frame.area());
    frame.render_widget(Paragraph::new(text).style(style), rect);
}

// ── Selection rendering ──────────────────────────────────────────────────────

/// Selection highlight style — medium gray bg, white fg.
fn selection_style() -> Style {
    Style::new()
        .bg(Color::Rgb(0x55, 0x55, 0x55))
        .fg(Color::White)
}

/// Build content lines with the selected range highlighted.
fn render_content_with_selection(note: &Note, max_line: u16, base_style: Style) -> Vec<Line<'_>> {
    let Some((sel_s, sel_e)) = note.content_selection_range() else {
        return Vec::new();
    };
    let sel_style = selection_style();
    let mut lines = Vec::new();
    let mut char_pos = 0usize;

    for line_str in note.content.split('\n') {
        let line_chars = char_len(line_str);
        let line_start = char_pos;
        let line_end = char_pos + line_chars;

        // Truncate line to max_line chars for display.
        let truncated: String = if line_chars as u16 > max_line {
            line_str.chars().take(max_line as usize).collect()
        } else {
            line_str.to_string()
        };

        let line = if sel_s < line_end && sel_e > line_start {
            let mut spans: Vec<Span> = Vec::new();

            let local_s = sel_s.saturating_sub(line_start).min(char_len(&truncated));
            let local_e = sel_e.saturating_sub(line_start).min(char_len(&truncated));

            let byte_s = char_idx_to_byte(&truncated, local_s);
            let byte_e = char_idx_to_byte(&truncated, local_e);

            if byte_s > 0 {
                spans.extend(parse_md(&truncated[..byte_s], base_style));
            }
            if byte_s < byte_e {
                spans.push(Span::styled(
                    truncated[byte_s..byte_e].to_string(),
                    sel_style,
                ));
            }
            if byte_e < truncated.len() {
                spans.extend(parse_md(&truncated[byte_e..], base_style));
            }
            Line::from(spans)
        } else {
            Line::from(parse_md(&truncated, base_style))
        };

        lines.push(line);
        char_pos = line_end + 1; // +1 for the '\n' separator
    }

    lines
}

/// Build a title Line with the selected range highlighted.
/// Includes cursor marker only at the active end of the selection.
fn render_title_with_selection<'a>(note: &'a Note, title_width: u16, theme: &'a Theme) -> Line<'a> {
    let Some((ts, te)) = note.title_selection_range() else {
        return Line::from(Span::styled(
            note.title.clone(),
            Style::new().fg(theme.sel_border),
        ));
    };
    let sel_style = selection_style();
    let raw = &note.title;

    // Show cursor at the active end (sel_end tracks the moving end).
    let display = raw.to_string();
    let cursor_idx = note.title_cursor.min(char_len(&display));
    // Cursor is shown after the selection active end; if cursor has moved past
    // the start, insert marker. Only show cursor at the active end.
    let cursor_shown = note.editing && note.title_cursor == note.title_sel_end.unwrap_or(0);

    // Build the display: truncate + center-justify, then split into spans.
    let title_len = char_len(&display) as u16;
    let (padded, pad_start_chars) = if title_len <= title_width {
        let pad = (title_width - title_len) / 2;
        (
            format!("{:pad$}{}", "", display, pad = pad as usize),
            pad as usize,
        )
    } else {
        // Truncate
        let max = title_width as usize;
        if cursor_shown && cursor_idx >= max {
            let offset = cursor_idx.saturating_sub(max.saturating_sub(1));
            let tail: String = raw
                .chars()
                .skip(offset)
                .take(max.saturating_sub(1))
                .collect();
            (format!("{}█", tail), 0usize)
        } else {
            let max_show = max.saturating_sub(1);
            let byte_show = char_idx_to_byte(&display, max_show);
            (format!("{}…", &display[..byte_show]), 0usize)
        }
    };

    // Map selection range onto padded display (char-indices throughout).
    let padded_chars = char_len(&padded);
    let sel_start_display = ts + pad_start_chars;
    let sel_end_display = te + pad_start_chars;

    let line_style = Style::new().fg(theme.sel_border);

    if sel_start_display < padded_chars {
        let mut spans: Vec<Span> = Vec::new();
        let byte_start = char_idx_to_byte(&padded, sel_start_display);
        if byte_start > 0 {
            spans.push(Span::styled(padded[..byte_start].to_string(), line_style));
        }
        let sel_end = sel_end_display.min(padded_chars);
        let byte_end = char_idx_to_byte(&padded, sel_end);
        if byte_start < byte_end {
            spans.push(Span::styled(
                padded[byte_start..byte_end].to_string(),
                sel_style,
            ));
        }
        if byte_end < padded.len() {
            spans.push(Span::styled(padded[byte_end..].to_string(), line_style));
        }
        Line::from(spans)
    } else {
        Line::from(Span::styled(padded, line_style))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::SaveData;
    use crossterm::event::{
        KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use ratatui::{Terminal, backend::TestBackend, buffer::Buffer};

    /// One empty note, 80x24. `dirty` is never flushed, so nothing touches disk.
    fn app() -> App {
        let mut app = App::new(SaveData {
            notes: Vec::new(),
            theme_idx: 0,
        });
        (app.width, app.height) = (80, 24);
        app.add_note();
        app
    }

    fn key(app: &mut App, code: KeyCode) {
        app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn type_text(app: &mut App, text: &str) {
        text.chars().for_each(|c| key(app, KeyCode::Char(c)));
    }

    fn mouse(app: &mut App, kind: MouseEventKind, column: u16, row: u16) {
        app.handle_mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        });
    }

    fn draw(app: &mut App, w: u16, h: u16) -> Buffer {
        (app.width, app.height) = (w, h);
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        terminal.draw(|f| render(app, f)).unwrap();
        terminal.backend().buffer().clone()
    }

    fn find(buf: &Buffer, symbol: &str) -> (u16, u16) {
        let area = *buf.area();
        (0..area.height)
            .flat_map(|y| (0..area.width).map(move |x| (x, y)))
            .find(|&(x, y)| buf[(x, y)].symbol() == symbol)
            .unwrap()
    }

    #[test]
    fn test_no_panic_at_any_size() {
        for w in 1..60 {
            for h in 1..30 {
                let mut a = app();
                draw(&mut a, w, h);
                key(&mut a, KeyCode::Char('?'));
                draw(&mut a, w, h);
                key(&mut a, KeyCode::Char('?'));
                mouse(
                    &mut a,
                    MouseEventKind::Down(MouseButton::Right),
                    w - 1,
                    h / 2,
                );
                draw(&mut a, w, h);
                key(&mut a, KeyCode::Esc);
                key(&mut a, KeyCode::Char('e'));
                for _ in 0..3 {
                    type_text(&mut a, "ab");
                    draw(&mut a, w, h);
                    key(&mut a, KeyCode::Tab);
                }
                key(&mut a, KeyCode::Esc);
                key(&mut a, KeyCode::Char('O'));
                draw(&mut a, w, h);
                a.notes.clear();
                a.show_overlay = false;
                draw(&mut a, w, h);
            }
        }
    }

    #[test]
    fn test_non_ascii_title_renders() {
        let mut a = app();
        key(&mut a, KeyCode::Char('e'));
        type_text(&mut a, "Ää");
        key(&mut a, KeyCode::Left);
        draw(&mut a, 80, 24);
    }

    #[test]
    fn test_named_keys_do_not_type() {
        let mut a = app();
        key(&mut a, KeyCode::Char('e'));
        key(&mut a, KeyCode::Up);
        key(&mut a, KeyCode::Tab);
        key(&mut a, KeyCode::Delete);
        a.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
        assert_eq!(a.notes[0].title, "");
        assert_eq!(a.notes[0].content, "");
        type_text(&mut a, "xy");
        key(&mut a, KeyCode::Left);
        key(&mut a, KeyCode::Delete);
        assert_eq!(a.notes[0].content, "x");
    }

    #[test]
    fn test_overlay_types_into_content() {
        let mut a = app();
        key(&mut a, KeyCode::Char('e'));
        key(&mut a, KeyCode::Esc);
        key(&mut a, KeyCode::Char('O'));
        type_text(&mut a, "q");
        assert!(!a.should_quit);
        assert_eq!(a.notes[0].content, "q");
    }

    #[test]
    fn test_filter_never_selects_hidden_note() {
        let mut a = app();
        a.add_note();
        a.notes[1].tags.push("x".into());
        a.refresh_all_tags();
        key(&mut a, KeyCode::Char('T'));
        assert_eq!(a.selected, 1);
        key(&mut a, KeyCode::Right);
        assert_eq!(a.selected, 1);
        key(&mut a, KeyCode::Char('n'));
        assert!(a.filter_tag.is_empty());
    }

    #[test]
    fn test_selected_tab_stays_on_screen() {
        let mut a = app();
        (0..30).for_each(|_| a.add_note());
        a.selected = 30;
        let tabs = tab_layout(&a, 80);
        assert!(tabs.iter().any(|t| t.0 == 30));
    }

    #[test]
    fn test_scroll_cannot_change_delete_target() {
        let mut a = app();
        a.add_note();
        key(&mut a, KeyCode::Char('d'));
        mouse(&mut a, MouseEventKind::ScrollDown, 5, 5);
        assert_eq!(a.selected, 0);
    }

    #[test]
    fn test_double_click_on_scrolled_tabs_edits_the_clicked_note() {
        let mut a = app();
        (0..30).for_each(|_| a.add_note());
        a.selected = 30;
        let click = MouseEventKind::Down(MouseButton::Left);
        mouse(&mut a, click, 2, 0);
        let first = a.selected;
        mouse(&mut a, click, 2, 0);
        assert_eq!(a.selected, first);
        assert!(a.notes[first].editing);
    }

    #[test]
    fn test_click_with_a_selection_is_not_off_by_one() {
        let mut a = app();
        key(&mut a, KeyCode::Char('e'));
        key(&mut a, KeyCode::Tab);
        type_text(&mut a, "abcdef");
        key(&mut a, KeyCode::Home);
        a.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
        // Row 4 is the first body row; the tab above it shows the same text.
        let buf = draw(&mut a, 80, 24);
        let x = (0..80).find(|&x| buf[(x, 4)].symbol() == "d").unwrap();
        mouse(&mut a, MouseEventKind::Down(MouseButton::Left), x, 4);
        assert_eq!(a.notes[0].cursor, 3);

        // The same from the header, where the body still shows its cursor glyph.
        key(&mut a, KeyCode::Home);
        key(&mut a, KeyCode::BackTab);
        let buf = draw(&mut a, 80, 24);
        let x = (0..80).find(|&x| buf[(x, 4)].symbol() == "d").unwrap();
        mouse(&mut a, MouseEventKind::Down(MouseButton::Left), x, 4);
        assert_eq!(a.notes[0].cursor, 3);
    }

    #[test]
    fn test_click_lands_on_the_clicked_character() {
        let mut a = app();
        key(&mut a, KeyCode::Char('e'));
        type_text(&mut a, "title");
        key(&mut a, KeyCode::Tab);
        type_text(&mut a, "abc");
        // "c" appears nowhere else before the card body in row order.
        let (x, y) = find(&draw(&mut a, 80, 24), "c");
        mouse(&mut a, MouseEventKind::Down(MouseButton::Left), x, y);
        assert_eq!(a.notes[0].cursor, 2);
        let buf = draw(&mut a, 80, 24);
        let x = (0..80).find(|&x| buf[(x, 2)].symbol() == "l").unwrap();
        mouse(&mut a, MouseEventKind::Down(MouseButton::Left), x, 2);
        assert_eq!(a.notes[0].title_cursor, 3);
    }
}
