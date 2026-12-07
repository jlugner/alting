use crate::tui::state::{
    channel_display_name, char_to_byte_idx, format_bytes, format_timestamp_hm, AddBotField,
    AddBotForm, AddBotModal, AddBotMode, AppState, AuthMode, ComposerState, ConnectionState,
    CreateChannelField, FocusPane, InspectorKind, InviteModal, LoginField, Modal, QuickItem,
    SidebarEntry, INSPECTOR_OVERLAY_COLS, SECRET_COPY_NOTE,
};
use alting_protocol::{
    ChannelKind, ChecklistStatus, MessageBlock, MessageView, PrincipalKind, TraceStatus,
};
use crate::self_update::{self, UpdatePhase};
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap},
    Frame,
};
use unicode_width::UnicodeWidthStr;

// Minimalist ANSI-adaptive palette (Color::Reset canvas inherits Omarchy/Ghostty transparency & theme).
const FG_PRIMARY: Color = Color::Reset;
const FG_MUTED: Color = Color::DarkGray;
const ACCENT: Color = Color::Cyan;
const ACCENT_SOFT: Color = Color::Blue;
const BOT_COLOR: Color = Color::Magenta;
const OK_COLOR: Color = Color::Green;
const WARN_COLOR: Color = Color::Yellow;
const ERR_COLOR: Color = Color::Red;

pub fn draw(frame: &mut Frame, state: &mut AppState) {
    let area = frame.area();
    state.update_terminal_size(area.width, area.height);

    // Reserve 1 line at bottom for subtle keybind / toast footer
    let root = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(5), Constraint::Length(1)])
        .split(area);

    let main_area = root[0];
    let footer_area = root[1];

    let show_inline_sidebar = state.sidebar_visible && !state.is_compact;
    let show_inspector = state.inspector.is_some();
    let inspector_overlay = show_inspector && area.width < INSPECTOR_OVERLAY_COLS;
    let show_inline_inspector = show_inspector && !inspector_overlay;

    let mut constraints = Vec::new();
    if show_inline_sidebar {
        constraints.push(Constraint::Length(24));
        constraints.push(Constraint::Length(1));
    }
    constraints.push(Constraint::Min(28));
    if show_inline_inspector {
        constraints.push(Constraint::Length(1));
        constraints.push(Constraint::Length(38.min(area.width / 3 + 6)));
    }

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints(constraints)
        .split(main_area);

    let mut col_idx = 0;
    if show_inline_sidebar {
        state.sidebar_rect = cols[col_idx];
        draw_sidebar(frame, state, cols[col_idx]);
        draw_vertical_hairline(frame, cols[col_idx + 1]);
        col_idx += 2;
    } else {
        state.sidebar_rect = Rect::default();
    }

    let center_rect = cols[col_idx];
    col_idx += 1;
    draw_center(frame, state, center_rect);

    if show_inline_inspector {
        draw_vertical_hairline(frame, cols[col_idx]);
        let insp_rect = cols[col_idx + 1];
        state.inspector_rect = insp_rect;
        draw_inspector(frame, state, insp_rect);
    } else {
        state.inspector_rect = Rect::default();
    }

    // Compact overlay sidebar (narrow Hyprland tiling split)
    if state.is_compact && state.sidebar_visible {
        let w = 26.min(main_area.width.saturating_sub(4));
        let overlay = Rect::new(main_area.x, main_area.y, w, main_area.height);
        frame.render_widget(Clear, overlay);
        state.sidebar_rect = overlay;
        let inner = Block::default()
            .borders(Borders::RIGHT)
            .border_style(Style::default().fg(FG_MUTED));
        let content = inner.inner(overlay);
        frame.render_widget(inner, overlay);
        draw_sidebar(frame, state, content);
    }

    // Compact overlay inspector
    if inspector_overlay {
        let w = 42.min(main_area.width.saturating_sub(4));
        let overlay = Rect::new(
            main_area.x + main_area.width.saturating_sub(w),
            main_area.y,
            w,
            main_area.height,
        );
        frame.render_widget(Clear, overlay);
        state.inspector_rect = overlay;
        let inner = Block::default()
            .borders(Borders::LEFT)
            .border_style(Style::default().fg(FG_MUTED));
        let content = inner.inner(overlay);
        frame.render_widget(inner, overlay);
        draw_inspector(frame, state, content);
    }

    draw_footer(frame, state, footer_area);

    // Modals always render on top
    if let Some(modal) = state.modal.clone() {
        draw_modal(frame, state, &modal, area);
    }
}

fn draw_vertical_hairline(frame: &mut Frame, rect: Rect) {
    let lines: Vec<Line> = (0..rect.height)
        .map(|_| Line::from(Span::styled("│", Style::default().fg(FG_MUTED))))
        .collect();
    frame.render_widget(Paragraph::new(lines), rect);
}

fn draw_horizontal_hairline(frame: &mut Frame, rect: Rect) {
    let line = "─".repeat(rect.width as usize);
    frame.render_widget(
        Paragraph::new(Span::styled(line, Style::default().fg(FG_MUTED))),
        rect,
    );
}

fn draw_sidebar(frame: &mut Frame, state: &AppState, area: Rect) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2), // Workspace header
            Constraint::Min(3),    // Channels + Direct
            Constraint::Length(1), // Profile handle
        ])
        .split(area);

    // Workspace header
    let dot_color = match state.connection {
        ConnectionState::Connected => OK_COLOR,
        ConnectionState::Connecting | ConnectionState::Reconnecting => WARN_COLOR,
        ConnectionState::Disconnected => ERR_COLOR,
    };
    let host = state
        .server_url
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    let header_line = Line::from(vec![
        Span::raw(" "),
        Span::styled("● ", Style::default().fg(dot_color)),
        Span::styled(
            "alting",
            Style::default()
                .fg(FG_PRIMARY)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("  {}", truncate_str(host, area.width.saturating_sub(11) as usize)),
            Style::default().fg(FG_MUTED),
        ),
    ]);
    frame.render_widget(Paragraph::new(vec![header_line, Line::from("")]), chunks[0]);

    // Flat Channels + Direct list
    let entries = state.sidebar_entries();
    let is_focused = state.focus == FocusPane::Sidebar;
    let mut lines: Vec<Line> = Vec::new();
    let mut shown_channels_hdr = false;
    let mut shown_direct_hdr = false;

    for (idx, entry) in entries.iter().enumerate() {
        if entry.is_channel() && !shown_channels_hdr {
            shown_channels_hdr = true;
            lines.push(Line::from(Span::styled(
                " Channels",
                Style::default().fg(FG_MUTED),
            )));
        } else if !entry.is_channel() && !shown_direct_hdr {
            shown_direct_hdr = true;
            if shown_channels_hdr {
                lines.push(Line::from(""));
            }
            lines.push(Line::from(Span::styled(
                " Direct",
                Style::default().fg(FG_MUTED),
            )));
        }

        let is_active_channel = entry.channel_id() == state.selected_channel_id.as_ref()
            && entry.channel_id().is_some();
        let is_cursor = is_focused && idx == state.sidebar_index;
        let unread = entry
            .channel_id()
            .and_then(|id| state.unread_counts.get(id).copied())
            .unwrap_or(0);

        let gutter = if is_cursor {
            Span::styled("▎", Style::default().fg(ACCENT))
        } else if is_active_channel {
            Span::styled("▎", Style::default().fg(FG_PRIMARY))
        } else {
            Span::raw(" ")
        };

        let (prefix, prefix_style, active_color) = match entry {
            SidebarEntry::Channel(ch) => {
                if ch.kind == ChannelKind::Private {
                    ("🔒 ", Style::default().fg(FG_MUTED), ACCENT)
                } else {
                    ("# ", Style::default().fg(FG_MUTED), ACCENT)
                }
            }
            SidebarEntry::Direct { agent, principal, .. } => {
                let is_bot = agent.is_some()
                    || principal
                        .as_ref()
                        .map(|p| p.kind == PrincipalKind::Agent)
                        .unwrap_or(false);
                if is_bot {
                    let active = agent.as_ref().map(|a| a.is_active).unwrap_or(true);
                    (
                        "✦ ",
                        Style::default().fg(if active { BOT_COLOR } else { FG_MUTED }),
                        BOT_COLOR,
                    )
                } else {
                    ("● ", Style::default().fg(ACCENT_SOFT), ACCENT_SOFT)
                }
            }
        };

        let badge = if unread > 0 {
            format!(" {unread}")
        } else {
            String::new()
        };

        let max_label = area
            .width
            .saturating_sub(4 + badge.len() as u16)
            .max(4) as usize;
        let label = truncate_str(&entry.label(), max_label);

        let mut text_style = Style::default().fg(FG_PRIMARY);
        if is_active_channel {
            text_style = Style::default().fg(active_color).add_modifier(Modifier::BOLD);
        } else if unread > 0 {
            text_style = text_style.add_modifier(Modifier::BOLD);
        }
        if is_cursor {
            text_style = Style::default().fg(active_color).add_modifier(Modifier::BOLD);
        } else if !is_active_channel && unread == 0 {
            text_style = Style::default().fg(Color::Gray);
        }

        let mut spans = vec![gutter, Span::styled(prefix, prefix_style), Span::styled(label, text_style)];
        if !badge.is_empty() {
            spans.push(Span::styled(
                badge,
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ));
        }
        lines.push(Line::from(spans));
    }

    frame.render_widget(Paragraph::new(lines), chunks[1]);

    // Quiet bottom handle
    let (me_text, me_color) = state
        .me
        .as_ref()
        .map(|m| (format!(" @{}", m.handle), OK_COLOR))
        .unwrap_or_else(|| (" signed out".to_string(), FG_MUTED));
    frame.render_widget(
        Paragraph::new(Span::styled(me_text, Style::default().fg(me_color))),
        chunks[2],
    );
}

fn draw_center(frame: &mut Frame, state: &mut AppState, area: Rect) {
    let has_activity = state.active_channel_activity().is_some();
    let has_delete_confirm = state.pending_delete_id.is_some();
    let composer_height = composer_layout(
        &state.composer.text,
        state.composer.cursor,
        area.width.saturating_sub(2) as usize,
        composer_max_lines(area.height),
    )
    .height;

    let mut constraints = vec![
        Constraint::Length(1), // Header
        Constraint::Length(1), // Hairline
        Constraint::Min(4),    // Timeline
    ];
    if has_activity {
        constraints.push(Constraint::Length(1));
    }
    if has_delete_confirm {
        constraints.push(Constraint::Length(1));
    }
    constraints.push(Constraint::Length(composer_height));

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(area);

    draw_channel_header(frame, state, chunks[0]);
    draw_horizontal_hairline(frame, chunks[1]);

    state.timeline_rect = chunks[2];
    draw_timeline(frame, state, chunks[2]);

    let mut next_idx = 3;
    if let Some(activity) = state.active_channel_activity() {
        let line = Line::from(vec![
            Span::styled("  ✦ ", Style::default().fg(BOT_COLOR)),
            Span::styled(activity, Style::default().fg(FG_MUTED)),
        ]);
        frame.render_widget(Paragraph::new(line), chunks[next_idx]);
        next_idx += 1;
    }

    if has_delete_confirm {
        let confirm = Line::from(vec![
            Span::styled(
                "  Delete selected message? ",
                Style::default().fg(ERR_COLOR).add_modifier(Modifier::BOLD),
            ),
            Span::styled("d / Enter confirm  ·  Esc cancel", Style::default().fg(FG_MUTED)),
        ]);
        frame.render_widget(Paragraph::new(confirm), chunks[next_idx]);
        next_idx += 1;
    }

    let composer_area = chunks[next_idx];
    state.composer_rect = composer_area;
    let placeholder = if state.editing_message_id.is_some() {
        "Edit message (Enter save · Esc cancel)".to_string()
    } else if let Some(ch) = state.selected_channel() {
        let prefix = match ch.kind {
            ChannelKind::Public | ChannelKind::Private => "#",
            ChannelKind::Dm | ChannelKind::GroupDm => "",
        };
        format!("Message {prefix}{}", channel_display_name(ch))
    } else {
        "Select a channel…".to_string()
    };

    draw_composer(
        frame,
        &state.composer,
        &placeholder,
        state.focus == FocusPane::Composer,
        state.editing_message_id.is_some(),
        composer_area,
    );

    // Floating @mention autocomplete popup above composer
    if state.focus == FocusPane::Composer {
        if let Some((_, _, query)) = state.composer.active_mention() {
            let candidates = state.mention_candidates(&query);
            if !candidates.is_empty() {
                draw_mention_popup(frame, &candidates, state.composer.mention_index, composer_area);
            }
        }
    }
}

fn draw_channel_header(frame: &mut Frame, state: &AppState, area: Rect) {
    let mut left_spans = vec![Span::raw(" ")];
    if !state.sidebar_visible {
        left_spans.push(Span::styled("[☰] ", Style::default().fg(FG_MUTED)));
    }
    if let Some(ch) = state.selected_channel() {
        let (prefix, name, title_color, bot_owner) = match ch.kind {
            ChannelKind::Public => ("# ", channel_display_name(ch), ACCENT, None),
            ChannelKind::Private => ("🔒 ", channel_display_name(ch), ACCENT, None),
            ChannelKind::Dm => {
                if let Some(peer) = state.resolve_dm_peer(ch) {
                    let is_bot = peer.kind == PrincipalKind::Agent;
                    let owner = if is_bot {
                        Some(state.owner_handle_for_principal(&peer))
                    } else {
                        None
                    };
                    (
                        "@",
                        peer.handle,
                        if is_bot { BOT_COLOR } else { ACCENT_SOFT },
                        owner,
                    )
                } else {
                    ("", channel_display_name(ch), ACCENT_SOFT, None)
                }
            }
            ChannelKind::GroupDm => ("", channel_display_name(ch), ACCENT_SOFT, None),
        };
        left_spans.push(Span::styled(prefix, Style::default().fg(FG_MUTED)));
        left_spans.push(Span::styled(
            name,
            Style::default()
                .fg(title_color)
                .add_modifier(Modifier::BOLD),
        ));
        if let Some(maybe_owner) = bot_owner {
            let label = match maybe_owner {
                Some(owner) => format!("  BOT · owned by @{owner}"),
                None => "  BOT".to_string(),
            };
            left_spans.push(Span::styled(label, Style::default().fg(FG_MUTED)));
        }
        if !ch.topic.is_empty() {
            left_spans.push(Span::styled(
                format!("  {}", ch.topic),
                Style::default().fg(FG_MUTED),
            ));
        }
    } else {
        left_spans.push(Span::styled(
            "Alting",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ));
    }

    let pin_str = if state.pinned_ids.is_empty() {
        String::new()
    } else {
        format!("📌 {}  ", state.pinned_ids.len())
    };
    let right_text = format!("{pin_str}{} ", state.connection.label());
    let right_width = right_text.width() as u16;

    let header_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(10), Constraint::Length(right_width.min(area.width / 2))])
        .split(area);

    frame.render_widget(Paragraph::new(Line::from(left_spans)), header_chunks[0]);

    let status_color = match state.connection {
        ConnectionState::Connected => FG_MUTED,
        ConnectionState::Connecting | ConnectionState::Reconnecting => WARN_COLOR,
        ConnectionState::Disconnected => ERR_COLOR,
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            right_text,
            Style::default().fg(status_color),
        )))
        .alignment(ratatui::layout::Alignment::Right),
        header_chunks[1],
    );
}

fn draw_timeline(frame: &mut Frame, state: &AppState, area: Rect) {
    if state.messages.is_empty() {
        let logo_block = self_update::LOGO.len() as u16 + 2;
        let show_logo = self_update::logo_fits(state.terminal_width, state.terminal_height)
            && area.width as usize >= self_update::logo_width()
            && area.height >= logo_block;
        if show_logo {
            let mut lines = logo_lines(0, false, area.width);
            lines.push(Line::from(""));
            lines.push(centered_line(
                "No messages yet. Start typing to say hello.".to_string(),
                area.width,
                Style::default().fg(FG_MUTED),
            ));
            frame.render_widget(Paragraph::new(lines), area);
        } else {
            let empty = Paragraph::new(vec![
                Line::from(""),
                Line::from(Span::styled(
                    "  No messages yet. Start typing to say hello.",
                    Style::default().fg(FG_MUTED),
                )),
            ]);
            frame.render_widget(empty, area);
        }
        return;
    }

    let me_id = state.me.as_ref().map(|m| m.id.as_str());
    let content_width = area.width.saturating_sub(6).max(16) as usize;
    let is_timeline_focused = state.focus == FocusPane::Timeline;

    let mut all_lines: Vec<Line> = Vec::new();
    let mut selected_range: Option<(usize, usize)> = None;

    for (idx, msg) in state.messages.iter().enumerate() {
        let prev = idx.checked_sub(1).and_then(|i| state.messages.get(i));
        let grouped = prev
            .map(|p| p.author.id == msg.author.id && (msg.created_at - p.created_at).abs() < 300_000)
            .unwrap_or(false);
        let is_selected = is_timeline_focused && state.selected_message_idx == Some(idx);
        let is_pinned = state.pinned_ids.contains(&msg.id);

        if !grouped && idx > 0 {
            all_lines.push(Line::from(""));
        }

        let start_line = all_lines.len();
        render_message_lines(
            msg,
            grouped,
            is_selected,
            is_pinned,
            true,
            me_id,
            content_width,
            &mut all_lines,
        );
        let end_line = all_lines.len();
        if is_selected {
            selected_range = Some((start_line, end_line));
        }
    }

    let viewport = area.height as usize;
    let total = all_lines.len();
    let mut scroll_y = total.saturating_sub(viewport).saturating_sub(state.scroll_from_bottom);

    if let Some((start, end)) = selected_range {
        if start < scroll_y {
            scroll_y = start;
        } else if end > scroll_y + viewport {
            scroll_y = end.saturating_sub(viewport);
        }
    }

    let paragraph = Paragraph::new(all_lines).scroll((scroll_y.min(u16::MAX as usize) as u16, 0));
    frame.render_widget(paragraph, area);
}

fn draw_inspector(frame: &mut Frame, state: &AppState, area: Rect) {
    let Some(kind) = state.inspector else {
        return;
    };

    let constraints = if kind == InspectorKind::Thread {
        let thread_height = composer_layout(
            &state.thread_composer.text,
            state.thread_composer.cursor,
            area.width.saturating_sub(2) as usize,
            composer_max_lines(area.height),
        )
        .height;
        vec![
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(3),
            Constraint::Length(thread_height),
        ]
    } else {
        vec![
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(3),
        ]
    };

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(area);

    let title = match kind {
        InspectorKind::Thread => format!(" Thread ({} replies)", state.thread_replies.len()),
        InspectorKind::Pins => format!(" Pinned ({})", state.pinned_messages.len()),
    };
    let header = Line::from(vec![
        Span::styled(title, Style::default().add_modifier(Modifier::BOLD)),
        Span::styled("  Esc", Style::default().fg(FG_MUTED)),
    ]);
    frame.render_widget(Paragraph::new(header), chunks[0]);
    draw_horizontal_hairline(frame, chunks[1]);

    let me_id = state.me.as_ref().map(|m| m.id.as_str());
    let content_width = chunks[2].width.saturating_sub(4).max(16) as usize;
    let mut lines: Vec<Line> = Vec::new();
    let mut selected_range: Option<(usize, usize)> = None;

    match kind {
        InspectorKind::Thread => {
            let list = state.thread_messages();
            if list.is_empty() {
                lines.push(Line::from(Span::styled(
                    "  No thread selected.",
                    Style::default().fg(FG_MUTED),
                )));
            } else {
                for (idx, msg) in list.iter().enumerate() {
                    if idx == 1 {
                        lines.push(Line::from(Span::styled(
                            format!("  ── {} replies ──", state.thread_replies.len()),
                            Style::default().fg(FG_MUTED),
                        )));
                    } else if idx > 1 {
                        lines.push(Line::from(""));
                    }
                    let is_sel =
                        state.focus == FocusPane::Inspector && state.thread_selected_idx == Some(idx);
                    let start = lines.len();
                    render_message_lines(
                        msg,
                        false,
                        is_sel,
                        state.pinned_ids.contains(&msg.id),
                        false,
                        me_id,
                        content_width,
                        &mut lines,
                    );
                    if is_sel {
                        selected_range = Some((start, lines.len()));
                    }
                }
            }
        }
        InspectorKind::Pins => {
            if state.pinned_messages.is_empty() {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(
                    "  No pinned messages yet.",
                    Style::default().fg(FG_MUTED),
                )));
            } else {
                for (idx, msg) in state.pinned_messages.iter().enumerate() {
                    if idx > 0 {
                        lines.push(Line::from(""));
                    }
                    let is_sel =
                        state.focus == FocusPane::Inspector && state.pins_selected_idx == Some(idx);
                    let start = lines.len();
                    render_message_lines(
                        msg,
                        false,
                        is_sel,
                        true,
                        true,
                        me_id,
                        content_width,
                        &mut lines,
                    );
                    if is_sel {
                        selected_range = Some((start, lines.len()));
                    }
                }
            }
        }
    }

    let viewport = chunks[2].height as usize;
    let total = lines.len();
    let mut scroll_y = total
        .saturating_sub(viewport)
        .saturating_sub(state.thread_scroll_from_bottom);
    if let Some((start, end)) = selected_range {
        if start < scroll_y {
            scroll_y = start;
        } else if end > scroll_y + viewport {
            scroll_y = end.saturating_sub(viewport);
        }
    }
    frame.render_widget(
        Paragraph::new(lines).scroll((scroll_y.min(u16::MAX as usize) as u16, 0)),
        chunks[2],
    );

    if kind == InspectorKind::Thread {
        draw_composer(
            frame,
            &state.thread_composer,
            "Reply in thread…",
            state.focus == FocusPane::InspectorComposer,
            false,
            chunks[3],
        );

        if state.focus == FocusPane::InspectorComposer {
            if let Some((_, _, query)) = state.thread_composer.active_mention() {
                let candidates = state.mention_candidates(&query);
                if !candidates.is_empty() {
                    draw_mention_popup(
                        frame,
                        &candidates,
                        state.thread_composer.mention_index,
                        chunks[3],
                    );
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_message_lines(
    msg: &MessageView,
    grouped: bool,
    is_selected: bool,
    is_pinned: bool,
    show_reply_count: bool,
    me_id: Option<&str>,
    max_width: usize,
    out: &mut Vec<Line<'static>>,
) {
    let gutter = if is_selected {
        Span::styled("▎ ", Style::default().fg(ACCENT))
    } else {
        Span::raw("  ")
    };

    if !grouped {
        let display = if msg.author.display_name.is_empty() {
            msg.author.handle.clone()
        } else {
            msg.author.display_name.clone()
        };
        let is_self = me_id == Some(msg.author.id.as_str());
        let author_color = match msg.author.kind {
            PrincipalKind::Agent => BOT_COLOR,
            PrincipalKind::System => FG_MUTED,
            PrincipalKind::Human if is_self => OK_COLOR,
            PrincipalKind::Human => ACCENT_SOFT,
        };
        let mut hdr = vec![
            gutter.clone(),
            Span::styled(
                display,
                Style::default()
                    .fg(author_color)
                    .add_modifier(Modifier::BOLD),
            ),
        ];
        if msg.author.kind == PrincipalKind::Agent {
            hdr.push(Span::styled(" BOT", Style::default().fg(FG_MUTED)));
        }
        hdr.push(Span::styled(
            format!("  {}", format_timestamp_hm(msg.created_at)),
            Style::default().fg(FG_MUTED),
        ));
        if msg.edited_at.is_some() {
            hdr.push(Span::styled(" (edited)", Style::default().fg(FG_MUTED)));
        }
        if is_pinned {
            hdr.push(Span::styled(" 📌", Style::default().fg(WARN_COLOR)));
        }
        out.push(Line::from(hdr));
    }

    if !msg.body.is_empty() {
        for raw_line in msg.body.lines() {
            for wrapped in wrap_text(raw_line, max_width) {
                let mut spans = vec![gutter.clone()];
                spans.extend(style_inline_markdown(&wrapped));
                out.push(Line::from(spans));
            }
        }
    }

    for block in &msg.blocks {
        render_block_lines(block, &gutter, max_width.saturating_sub(2), out);
    }

    if !msg.reactions.is_empty() {
        let mut spans = vec![gutter.clone()];
        for (i, group) in msg.reactions.iter().enumerate() {
            if i > 0 {
                spans.push(Span::raw("  "));
            }
            let mine = me_id
                .map(|id| group.principal_ids.iter().any(|p| p.as_str() == id))
                .unwrap_or(false);
            let style = if mine {
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(FG_MUTED)
            };
            spans.push(Span::styled(format!("{} {}", group.emoji, group.count), style));
        }
        out.push(Line::from(spans));
    }

    if show_reply_count && msg.reply_count > 0 {
        let label = if msg.reply_count == 1 {
            "↳ 1 reply".to_string()
        } else {
            format!("↳ {} replies", msg.reply_count)
        };
        out.push(Line::from(vec![
            gutter,
            Span::styled(label, Style::default().fg(ACCENT_SOFT)),
        ]));
    }
}

fn render_block_lines(
    block: &MessageBlock,
    gutter: &Span<'static>,
    max_width: usize,
    out: &mut Vec<Line<'static>>,
) {
    let bar = Span::styled("│ ", Style::default().fg(FG_MUTED));
    match block {
        MessageBlock::CodeArtifact {
            title,
            path,
            language,
            content,
            is_diff,
            ..
        } => {
            let label = title
                .as_deref()
                .or(path.as_deref())
                .or(language.as_deref())
                .unwrap_or(if *is_diff { "diff" } else { "code" });
            out.push(Line::from(vec![
                gutter.clone(),
                Span::styled("╭ ", Style::default().fg(FG_MUTED)),
                Span::styled(label.to_string(), Style::default().fg(FG_MUTED)),
            ]));
            for line in content.lines().take(24) {
                let color = if *is_diff {
                    if line.starts_with('+') && !line.starts_with("+++") {
                        OK_COLOR
                    } else if line.starts_with('-') && !line.starts_with("---") {
                        ERR_COLOR
                    } else if line.starts_with("@@") {
                        ACCENT
                    } else {
                        FG_PRIMARY
                    }
                } else {
                    FG_PRIMARY
                };
                out.push(Line::from(vec![
                    gutter.clone(),
                    bar.clone(),
                    Span::styled(
                        truncate_str(line, max_width),
                        Style::default().fg(color),
                    ),
                ]));
            }
            let total_lines = content.lines().count();
            if total_lines > 24 {
                out.push(Line::from(vec![
                    gutter.clone(),
                    bar,
                    Span::styled(
                        format!("… {} more lines", total_lines - 24),
                        Style::default().fg(FG_MUTED),
                    ),
                ]));
            }
        }
        MessageBlock::ToolTrace {
            title,
            status,
            steps,
        } => {
            let (sym, color) = match status {
                TraceStatus::Completed => ("✓", OK_COLOR),
                TraceStatus::Running => ("⟳", ACCENT),
                TraceStatus::Failed => ("✗", ERR_COLOR),
            };
            out.push(Line::from(vec![
                gutter.clone(),
                bar.clone(),
                Span::styled(format!("{sym} "), Style::default().fg(color)),
                Span::styled(title.clone(), Style::default().fg(FG_PRIMARY)),
                Span::styled(
                    format!(" ({} steps)", steps.len()),
                    Style::default().fg(FG_MUTED),
                ),
            ]));
            for step in steps.iter().take(4) {
                let dur = step
                    .duration_ms
                    .map(|ms| format!(" {ms}ms"))
                    .unwrap_or_default();
                out.push(Line::from(vec![
                    gutter.clone(),
                    bar.clone(),
                    Span::styled(
                        truncate_str(&format!("  {} — {}{dur}", step.name, step.summary), max_width),
                        Style::default().fg(FG_MUTED),
                    ),
                ]));
            }
        }
        MessageBlock::TaskChecklist { title, steps } => {
            let done = steps
                .iter()
                .filter(|s| s.status == ChecklistStatus::Done)
                .count();
            let heading = title.as_deref().unwrap_or("Checklist");
            out.push(Line::from(vec![
                gutter.clone(),
                bar.clone(),
                Span::styled(
                    format!("{heading} ({done}/{})", steps.len()),
                    Style::default().add_modifier(Modifier::BOLD),
                ),
            ]));
            for item in steps {
                let (sym, color) = match item.status {
                    ChecklistStatus::Done => ("[✓]", OK_COLOR),
                    ChecklistStatus::InProgress => ("[•]", ACCENT),
                    ChecklistStatus::Pending => ("[ ]", FG_MUTED),
                    ChecklistStatus::Failed => ("[✗]", ERR_COLOR),
                };
                out.push(Line::from(vec![
                    gutter.clone(),
                    bar.clone(),
                    Span::styled(format!("{sym} "), Style::default().fg(color)),
                    Span::styled(
                        truncate_str(&item.label, max_width.saturating_sub(4)),
                        Style::default().fg(if item.status == ChecklistStatus::Done {
                            FG_MUTED
                        } else {
                            FG_PRIMARY
                        }),
                    ),
                ]));
            }
        }
        MessageBlock::InteractivePrompt {
            question,
            options,
            resolution,
            ..
        } => {
            let status_span = if resolution.is_some() {
                Span::styled("✓ ", Style::default().fg(OK_COLOR))
            } else {
                Span::styled("? ", Style::default().fg(ACCENT))
            };
            out.push(Line::from(vec![
                gutter.clone(),
                bar.clone(),
                status_span,
                Span::styled(
                    truncate_str(question, max_width.saturating_sub(2)),
                    Style::default().add_modifier(Modifier::BOLD),
                ),
            ]));
            if let Some(res) = resolution {
                let labels: Vec<String> = res
                    .selected_options
                    .iter()
                    .map(|id| {
                        options
                            .iter()
                            .find(|o| &o.id == id)
                            .map(|o| o.label.clone())
                            .unwrap_or_else(|| id.clone())
                    })
                    .collect();
                out.push(Line::from(vec![
                    gutter.clone(),
                    bar,
                    Span::styled(
                        format!("Resolved: {}", labels.join(", ")),
                        Style::default().fg(OK_COLOR),
                    ),
                ]));
            } else {
                let opts: Vec<String> = options
                    .iter()
                    .enumerate()
                    .map(|(i, o)| format!("[{}] {}", i + 1, o.label))
                    .collect();
                out.push(Line::from(vec![
                    gutter.clone(),
                    bar,
                    Span::styled(
                        truncate_str(&format!("{}  (press a to resolve)", opts.join("  ")), max_width),
                        Style::default().fg(ACCENT),
                    ),
                ]));
            }
        }
        MessageBlock::AttachmentRef {
            filename,
            size_bytes,
            ..
        } => {
            out.push(Line::from(vec![
                gutter.clone(),
                bar,
                Span::styled(
                    format!("📎 {} ({})  ", filename, format_bytes(*size_bytes)),
                    Style::default().fg(ACCENT_SOFT),
                ),
                Span::styled("press o to open", Style::default().fg(FG_MUTED)),
            ]));
        }
    }
}

pub(crate) const COMPOSER_MAX_INNER_LINES: u16 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ComposerLayout {
    pub content_lines: u16,
    pub height: u16,
    pub scroll: u16,
    pub cursor_col: u16,
    pub cursor_row: u16,
}

pub(crate) fn composer_max_lines(pane_height: u16) -> u16 {
    (pane_height / 3).clamp(1, COMPOSER_MAX_INNER_LINES)
}

struct ComposerRow {
    start: usize,
    end: usize,
}

pub(crate) fn composer_layout(
    text: &str,
    cursor: usize,
    inner_width: usize,
    max_lines: u16,
) -> ComposerLayout {
    let rows = composer_rows(text, inner_width);
    layout_from_rows(text, cursor, inner_width, max_lines, &rows)
}

fn layout_from_rows(
    text: &str,
    cursor: usize,
    inner_width: usize,
    max_lines: u16,
    rows: &[ComposerRow],
) -> ComposerLayout {
    let byte = char_to_byte_idx(text, cursor);
    let (cursor_line, cursor_col) = cursor_in_rows(text, rows, byte, inner_width);
    let max_lines = usize::from(max_lines.max(1));
    let visible = rows.len().clamp(1, max_lines);
    let scroll = if cursor_line >= visible {
        cursor_line + 1 - visible
    } else {
        0
    };
    ComposerLayout {
        content_lines: u16::try_from(rows.len()).unwrap_or(u16::MAX),
        height: u16::try_from(visible).unwrap_or(u16::MAX).saturating_add(2),
        scroll: u16::try_from(scroll).unwrap_or(u16::MAX),
        cursor_col: u16::try_from(cursor_col).unwrap_or(u16::MAX),
        cursor_row: u16::try_from(cursor_line - scroll).unwrap_or(u16::MAX),
    }
}

fn cursor_in_rows(text: &str, rows: &[ComposerRow], byte: usize, width: usize) -> (usize, usize) {
    if rows.is_empty() {
        return (0, 0);
    }
    for (i, row) in rows.iter().enumerate() {
        let last = i + 1 == rows.len();
        let next_start = rows.get(i + 1).map(|next| next.start);
        let owns = byte < row.end || (byte == row.end && (last || next_start != Some(row.end)));
        if !owns {
            continue;
        }
        let slice_end = byte.min(row.end).max(row.start);
        let col = text[row.start..slice_end].width();
        let col = if width == 0 { 0 } else { col.min(width - 1) };
        return (i, col);
    }
    (rows.len() - 1, 0)
}

fn composer_rows(text: &str, width: usize) -> Vec<ComposerRow> {
    let mut rows = Vec::new();
    if text.is_empty() {
        rows.push(ComposerRow { start: 0, end: 0 });
        return rows;
    }
    let mut offset = 0;
    while offset <= text.len() {
        if offset == text.len() {
            rows.push(ComposerRow {
                start: offset,
                end: offset,
            });
            break;
        }
        let rest = &text[offset..];
        let hard_len = rest.find('\n').unwrap_or(rest.len());
        let has_nl = rest.as_bytes().get(hard_len) == Some(&b'\n');
        push_wrapped(&rest[..hard_len], offset, width, &mut rows);
        offset += hard_len;
        if !has_nl {
            break;
        }
        offset += 1;
    }
    if rows.is_empty() {
        rows.push(ComposerRow { start: 0, end: 0 });
    }
    rows
}

fn push_wrapped(hard: &str, base: usize, width: usize, rows: &mut Vec<ComposerRow>) {
    if hard.is_empty() || width == 0 {
        rows.push(ComposerRow {
            start: base,
            end: base + hard.len(),
        });
        return;
    }
    let mut row_start = 0usize;
    let mut i = 0usize;
    let mut col = 0usize;
    let mut break_at: Option<usize> = None;
    while i < hard.len() {
        let ch = hard[i..].chars().next().unwrap();
        let len = ch.len_utf8();
        let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        if cw > width && col == 0 {
            rows.push(ComposerRow {
                start: base + row_start,
                end: base + i + len,
            });
            i += len;
            row_start = i;
            col = 0;
            break_at = None;
            continue;
        }
        if cw > 0 && col + cw > width && i > row_start {
            if let Some(br) = break_at.filter(|&br| br > row_start && br <= i) {
                rows.push(ComposerRow {
                    start: base + row_start,
                    end: base + br,
                });
                row_start = br;
                col = 0;
                break_at = None;
                if br < i {
                    i = br;
                }
                continue;
            } else if ch == ' ' {
                rows.push(ComposerRow {
                    start: base + row_start,
                    end: base + i,
                });
                i += len;
                row_start = i;
            } else {
                rows.push(ComposerRow {
                    start: base + row_start,
                    end: base + i,
                });
                row_start = i;
            }
            col = 0;
            break_at = None;
            continue;
        }
        col += cw;
        if ch == ' ' {
            break_at = Some(i + len);
        }
        i += len;
    }
    if row_start < hard.len() {
        rows.push(ComposerRow {
            start: base + row_start,
            end: base + hard.len(),
        });
    }
}

fn draw_composer(
    frame: &mut Frame,
    composer: &ComposerState,
    placeholder: &str,
    is_focused: bool,
    is_editing: bool,
    area: Rect,
) {
    let border_color = if is_editing {
        WARN_COLOR
    } else if is_focused {
        ACCENT
    } else {
        FG_MUTED
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border_color));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let rows = composer_rows(&composer.text, inner.width as usize);
    let laid = layout_from_rows(
        &composer.text,
        composer.cursor,
        inner.width as usize,
        inner.height,
        &rows,
    );
    if composer.text.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(placeholder, Style::default().fg(FG_MUTED))),
            inner,
        );
    } else {
        let lines: Vec<Line> = rows
            .iter()
            .map(|row| Line::from(&composer.text[row.start..row.end]))
            .collect();
        frame.render_widget(Paragraph::new(lines).scroll((laid.scroll, 0)), inner);
    }

    if is_focused && inner.width > 0 && inner.height > 0 {
        let row = laid.cursor_row.min(inner.height.saturating_sub(1));
        let col = laid.cursor_col.min(inner.width.saturating_sub(1));
        frame.set_cursor_position((inner.x + col, inner.y + row));
    }
}

fn draw_mention_popup(
    frame: &mut Frame,
    candidates: &[alting_protocol::PrincipalView],
    selected: usize,
    composer_area: Rect,
) {
    let height = (candidates.len() as u16) + 2;
    let width = 34.min(composer_area.width);
    let y = composer_area.y.saturating_sub(height);
    let popup = Rect::new(composer_area.x, y, width, height);
    frame.render_widget(Clear, popup);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(FG_MUTED))
        .title(Span::styled(" @mention ", Style::default().fg(FG_MUTED)));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let clamped = selected.min(candidates.len().saturating_sub(1));
    let lines: Vec<Line> = candidates
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let is_sel = i == clamped;
            let prefix = if is_sel { "▎" } else { " " };
            let tag = if p.kind == PrincipalKind::Agent {
                " BOT"
            } else {
                ""
            };
            let style = if is_sel {
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(FG_PRIMARY)
            };
            Line::from(vec![
                Span::styled(prefix, Style::default().fg(ACCENT)),
                Span::styled(format!("@{}", p.handle), style),
                Span::styled(tag, Style::default().fg(FG_MUTED)),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

fn draw_footer(frame: &mut Frame, state: &AppState, area: Rect) {
    if let Some((msg, is_error, _)) = &state.status_toast {
        let color = if *is_error { ERR_COLOR } else { OK_COLOR };
        frame.render_widget(
            Paragraph::new(Span::styled(format!(" {msg}"), Style::default().fg(color))),
            area,
        );
        return;
    }

    let hint = match state.focus {
        FocusPane::Composer | FocusPane::InspectorComposer => {
            " INSERT  ·  Enter send  ·  Alt+Enter newline  ·  Esc navigate  ·  Ctrl+K jump  ·  Ctrl+B sidebar  ·  Ctrl+C quit"
        }
        FocusPane::Sidebar => {
            " SIDEBAR  ·  j/k move  ·  Enter open  ·  c new channel  ·  l timeline  ·  Ctrl+B hide"
        }
        FocusPane::Timeline => {
            " NORMAL  ·  j/k select  ·  i compose  ·  r thread  ·  1-4 react  ·  p pin  ·  e edit  ·  d del  ·  ? help"
        }
        FocusPane::Inspector => {
            " INSPECTOR  ·  j/k select  ·  i reply  ·  1-4 react  ·  h timeline  ·  Esc close"
        }
    };
    if let Some(tag) = &state.available_update {
        let laid = layout_update_footer(hint, tag, area.width as usize);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(laid.hints, Style::default().fg(FG_MUTED)),
                Span::raw(laid.gap),
                Span::styled(laid.notice, Style::default().fg(amber())),
            ])),
            area,
        );
        return;
    }
    frame.render_widget(
        Paragraph::new(Span::styled(hint, Style::default().fg(FG_MUTED))),
        area,
    );
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UpdateFooter {
    pub hints: String,
    pub gap: String,
    pub notice: String,
}

pub(crate) fn layout_update_footer(hints: &str, tag: &str, width: usize) -> UpdateFooter {
    let full = crate::update_check::update_available_hint(tag);
    let short = format!("U: update {tag}");
    let notice_src = if full.width() <= width { full } else { short };
    let notice = if notice_src.width() <= width {
        notice_src
    } else {
        truncate_str(&notice_src, width)
    };
    let hint_budget = width.saturating_sub(notice.width()).saturating_sub(1);
    let hints = truncate_str(hints, hint_budget);
    let gap_cols = width.saturating_sub(hints.width() + notice.width());
    UpdateFooter {
        hints,
        gap: " ".repeat(gap_cols),
        notice,
    }
}

fn draw_modal(frame: &mut Frame, state: &AppState, modal: &Modal, area: Rect) {
    match modal {
        Modal::Login(form) => {
            let base_h = match form.mode {
                AuthMode::SignIn => 15,
                AuthMode::CreateOwner | AuthMode::Register => 19,
            };
            let logo_rows = self_update::LOGO.len() as u16;
            let show_logo = self_update::logo_fits(area.width, area.height)
                && area.height.saturating_sub(2) >= base_h + logo_rows;
            let logo_rows = if show_logo { logo_rows } else { 0 };
            let modal_w = 72u16.min(area.width.saturating_sub(4)).max(36);
            let modal_h = base_h + logo_rows;
            let rect = centered_rect(modal_w, modal_h, area);
            frame.render_widget(Clear, rect);
            let title = match form.mode {
                AuthMode::SignIn => " Sign in to Alting ",
                AuthMode::CreateOwner => " Create owner ",
                AuthMode::Register => " Join Alting with Invite ",
            };
            let block = Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(ACCENT))
                .title(Span::styled(
                    title,
                    Style::default().add_modifier(Modifier::BOLD),
                ));
            let inner = block.inner(rect);
            frame.render_widget(block, rect);

            let mut constraints = Vec::new();
            if show_logo {
                constraints.push(Constraint::Length(logo_rows));
            }
            constraints.extend([
                Constraint::Length(2),
                Constraint::Min(5),
                Constraint::Length(3),
                Constraint::Length(1),
            ]);
            let sections = Layout::default()
                .direction(Direction::Vertical)
                .constraints(constraints)
                .split(inner);
            let mut section = 0;
            if show_logo {
                frame.render_widget(
                    Paragraph::new(logo_lines(0, false, sections[section].width)),
                    sections[section],
                );
                section += 1;
            }

            let tab = |label: &str, mode: AuthMode| {
                let active = form.mode == mode;
                let text = if active {
                    format!("[ {label} ]")
                } else {
                    format!("  {label}  ")
                };
                let style = if active {
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(FG_MUTED)
                };
                Span::styled(text, style)
            };
            let tabs = Line::from(vec![
                Span::raw(" "),
                tab("Sign In", AuthMode::SignIn),
                tab("Create owner", AuthMode::CreateOwner),
                tab("Invite", AuthMode::Register),
            ]);
            frame.render_widget(Paragraph::new(tabs), sections[section]);
            section += 1;

            // Fields — keep values cleanly clipped to single line with tail visible when active
            let value_max = sections[section].width.saturating_sub(14) as usize;
            let fit_val = |val: &str, active: bool| -> String {
                let chars: Vec<char> = val.chars().collect();
                if value_max == 0 || chars.len() <= value_max {
                    return val.to_string();
                }
                if active {
                    let tail: String = chars[chars.len() - value_max.saturating_sub(1)..]
                        .iter()
                        .collect();
                    format!("…{tail}")
                } else {
                    let head: String = chars[..value_max.saturating_sub(1)].iter().collect();
                    format!("{head}…")
                }
            };
            let field_line = |label: &str, value: &str, placeholder: &str, active: bool| {
                let marker = if active { "▎" } else { " " };
                let (display, style) = if value.is_empty() && !placeholder.is_empty() {
                    (placeholder.to_string(), Style::default().fg(FG_MUTED))
                } else if active {
                    (
                        fit_val(value, true),
                        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                    )
                } else {
                    (fit_val(value, false), Style::default().fg(FG_PRIMARY))
                };
                Line::from(vec![
                    Span::styled(marker, Style::default().fg(ACCENT)),
                    Span::styled(format!(" {label:<11}"), Style::default().fg(FG_MUTED)),
                    Span::styled(display, style),
                ])
            };

            let masked = "•".repeat(form.password.chars().count());
            let confirm_masked = "•".repeat(form.confirm_password.chars().count());
            let mut field_lines = vec![
                field_line(
                    "Server",
                    &form.url,
                    "https://... or paste invite link",
                    form.active_field == LoginField::Url,
                ),
                Line::from(""),
            ];
            if form.mode == AuthMode::Register {
                field_lines.push(field_line(
                    "Invite",
                    &form.invite_code,
                    "paste invite code",
                    form.active_field == LoginField::InviteCode,
                ));
                field_lines.push(Line::from(""));
            }
            field_lines.push(field_line(
                "Username",
                &form.username,
                "handle (lowercase)",
                form.active_field == LoginField::Username,
            ));
            field_lines.push(Line::from(""));
            if form.mode != AuthMode::SignIn {
                field_lines.push(field_line(
                    "Name",
                    &form.display_name,
                    "optional display name",
                    form.active_field == LoginField::DisplayName,
                ));
                field_lines.push(Line::from(""));
            }
            field_lines.push(field_line(
                "Password",
                &masked,
                "••••••••",
                form.active_field == LoginField::Password,
            ));
            if form.mode == AuthMode::CreateOwner {
                field_lines.push(Line::from(""));
                field_lines.push(field_line(
                    "Confirm",
                    &confirm_masked,
                    "••••••••",
                    form.active_field == LoginField::ConfirmPassword,
                ));
            }
            frame.render_widget(Paragraph::new(field_lines), sections[section]);
            section += 1;

            if form.submitting {
                let busy = match form.mode {
                    AuthMode::Register => " Creating account & signing in…",
                    AuthMode::CreateOwner => " Creating owner & signing in…",
                    AuthMode::SignIn => " Signing in…",
                };
                frame.render_widget(
                    Paragraph::new(Span::styled(busy, Style::default().fg(ACCENT))),
                    sections[section],
                );
            } else if let Some(ref err) = form.error {
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        format!(" {err}"),
                        Style::default().fg(ERR_COLOR),
                    ))
                    .wrap(Wrap { trim: true }),
                    sections[section],
                );
            } else if form.mode == AuthMode::SignIn && form.server_bootstrapped == Some(false) {
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        " This server has no owner yet.",
                        Style::default().fg(WARN_COLOR),
                    ))
                    .wrap(Wrap { trim: true }),
                    sections[section],
                );
            }

            let action = match form.mode {
                AuthMode::SignIn => "sign in",
                AuthMode::CreateOwner => "create owner",
                AuthMode::Register => "join",
            };
            frame.render_widget(
                Paragraph::new(Span::styled(
                    format!(" Tab next  ·  ←/→ mode  ·  Enter {action}  ·  Esc quit"),
                    Style::default().fg(FG_MUTED),
                )),
                sections[section + 1],
            );
        }
        Modal::QuickSwitcher(qs) => {
            let rect = centered_rect(64, 18, area);
            frame.render_widget(Clear, rect);
            let block = Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(ACCENT))
                .title(Span::styled(" Jump or Search (Ctrl+K) ", Style::default().add_modifier(Modifier::BOLD)));
            let inner = block.inner(rect);
            frame.render_widget(block, rect);

            let items = state.quick_switcher_items();
            let mut lines = vec![
                Line::from(vec![
                    Span::styled(" > ", Style::default().fg(ACCENT)),
                    Span::raw(qs.query.clone()),
                    if qs.searching {
                        Span::styled("  searching…", Style::default().fg(FG_MUTED))
                    } else {
                        Span::raw("")
                    },
                ]),
                Line::from(Span::styled(
                    "─".repeat(inner.width as usize),
                    Style::default().fg(FG_MUTED),
                )),
            ];

            let clamped = qs.selected.min(items.len().saturating_sub(1));
            for (idx, item) in items.iter().take(inner.height.saturating_sub(3) as usize).enumerate() {
                let is_sel = idx == clamped;
                let prefix = if is_sel { "▎" } else { " " };
                let style = if is_sel {
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(FG_PRIMARY)
                };
                match item {
                    QuickItem::Channel(ch) => {
                        lines.push(Line::from(vec![
                            Span::styled(prefix, Style::default().fg(ACCENT)),
                            Span::styled(format!("# {}", channel_display_name(ch)), style),
                            Span::styled(
                                if ch.topic.is_empty() {
                                    String::new()
                                } else {
                                    format!("  {}", truncate_str(&ch.topic, 28))
                                },
                                Style::default().fg(FG_MUTED),
                            ),
                        ]));
                    }
                    QuickItem::Direct { label, .. } => {
                        lines.push(Line::from(vec![
                            Span::styled(prefix, Style::default().fg(ACCENT)),
                            Span::styled(label.clone(), style),
                        ]));
                    }
                    QuickItem::SearchHit(hit) => {
                        let ch = hit.channel_name.as_deref().unwrap_or("msg");
                        let snippet = truncate_str(
                            &hit.message.body.replace('\n', " "),
                            inner.width.saturating_sub(24) as usize,
                        );
                        lines.push(Line::from(vec![
                            Span::styled(prefix, Style::default().fg(ACCENT)),
                            Span::styled(format!("#{ch} "), Style::default().fg(FG_MUTED)),
                            Span::styled(format!("@{}: ", hit.message.author.handle), style),
                            Span::raw(snippet),
                        ]));
                    }
                }
            }

            if items.is_empty() {
                lines.push(Line::from(Span::styled(
                    " No matches",
                    Style::default().fg(FG_MUTED),
                )));
            }

            frame.render_widget(Paragraph::new(lines), inner);
        }
        Modal::CreateChannel(form) => {
            let rect = centered_rect(50, 12, area);
            frame.render_widget(Clear, rect);
            let block = Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(ACCENT))
                .title(Span::styled(" Create Channel ", Style::default().add_modifier(Modifier::BOLD)));
            let inner = block.inner(rect);
            frame.render_widget(block, rect);

            let row = |label: &str, val: &str, active: bool| {
                Line::from(vec![
                    Span::styled(if active { "▎" } else { " " }, Style::default().fg(ACCENT)),
                    Span::styled(format!("{label:<10}"), Style::default().fg(FG_MUTED)),
                    Span::styled(
                        val.to_string(),
                        if active {
                            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
                        } else {
                            Style::default().fg(FG_PRIMARY)
                        },
                    ),
                ])
            };
            let mut lines = vec![
                Line::from(""),
                row("Name", &form.name, form.active_field == CreateChannelField::Name),
                Line::from(""),
                row("Topic", &form.topic, form.active_field == CreateChannelField::Topic),
                Line::from(""),
                row(
                    "Private",
                    if form.is_private { "[x] Yes (Space)" } else { "[ ] No (Space)" },
                    form.active_field == CreateChannelField::Private,
                ),
                Line::from(""),
            ];
            if let Some(ref err) = form.error {
                lines.push(Line::from(Span::styled(format!(" {err}"), Style::default().fg(ERR_COLOR))));
            } else {
                lines.push(Line::from(Span::styled(
                    " Tab next  ·  Enter create  ·  Esc cancel",
                    Style::default().fg(FG_MUTED),
                )));
            }
            frame.render_widget(Paragraph::new(lines), inner);
        }
        Modal::AddBot(modal) => draw_add_bot_modal(frame, state, modal, area),
        Modal::Invite(modal) => draw_invite_modal(frame, modal, area),
        Modal::PromptResolve(p) => {
            let h = (p.options.len() as u16 + 7).min(area.height.saturating_sub(4));
            let rect = centered_rect(58, h, area);
            frame.render_widget(Clear, rect);
            let block = Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(ACCENT))
                .title(Span::styled(" Resolve Prompt ", Style::default().add_modifier(Modifier::BOLD)));
            let inner = block.inner(rect);
            frame.render_widget(block, rect);

            let mut lines = vec![
                Line::from(Span::styled(
                    format!(" {}", p.question),
                    Style::default().add_modifier(Modifier::BOLD),
                )),
                Line::from(""),
            ];
            for (idx, opt) in p.options.iter().enumerate() {
                let is_cur = !p.editing_comment && idx == p.cursor;
                let checked = p.selected.contains(&opt.id);
                let marker = if is_cur { "▎" } else { " " };
                let box_str = if checked { "[x] " } else { "[ ] " };
                lines.push(Line::from(vec![
                    Span::styled(marker, Style::default().fg(ACCENT)),
                    Span::styled(box_str, Style::default().fg(if checked { OK_COLOR } else { FG_MUTED })),
                    Span::styled(
                        opt.label.clone(),
                        if is_cur {
                            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
                        } else {
                            Style::default().fg(FG_PRIMARY)
                        },
                    ),
                ]));
            }
            if p.allow_comment {
                lines.push(Line::from(""));
                lines.push(Line::from(vec![
                    Span::styled(if p.editing_comment { "▎" } else { " " }, Style::default().fg(ACCENT)),
                    Span::styled("Comment: ", Style::default().fg(FG_MUTED)),
                    Span::raw(p.comment.clone()),
                ]));
            }
            lines.push(Line::from(""));
            if let Some(ref err) = p.error {
                lines.push(Line::from(Span::styled(format!(" {err}"), Style::default().fg(ERR_COLOR))));
            } else {
                lines.push(Line::from(Span::styled(
                    " j/k move  ·  Space toggle  ·  Tab comment  ·  Enter submit  ·  Esc cancel",
                    Style::default().fg(FG_MUTED),
                )));
            }
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        }
        Modal::Update => draw_update_modal(frame, state, area),
        Modal::Help => {
            let rect = centered_rect(62, 28, area);
            frame.render_widget(Clear, rect);
            let block = Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(ACCENT))
                .title(Span::styled(" Alting TUI Shortcuts ", Style::default().add_modifier(Modifier::BOLD)));
            let inner = block.inner(rect);
            frame.render_widget(block, rect);

            let items = [
                ("Global", ""),
                ("  Ctrl+K / /", "Quick switcher & full-text search"),
                ("  Ctrl+B", "Toggle sidebar (auto-hides < 76 cols)"),
                ("  Alt+↑ / Alt+↓", "Previous / next channel"),
                ("  Ctrl+C / q", "Quit cleanly"),
                ("", ""),
                ("Composer (insert mode)", ""),
                ("  Alt/Shift+Enter", "New line (Option+Enter on Mac)"),
                ("  Ctrl+J", "New line in any terminal"),
                ("", ""),
                ("Navigation (Normal mode — press Esc from composer)", ""),
                ("  h / j / k / l", "Move across panes & messages"),
                ("  i / a", "Focus message composer"),
                ("  r / Enter", "Open thread & reply"),
                ("  1 2 3 4", "Quick react (👀 ✅ 👍 🚀)"),
                ("  p / P", "Pin message / toggle Pinned drawer"),
                ("  e / d", "Edit or delete your message"),
                ("  a (on prompt)", "Resolve interactive agent prompt"),
                ("  o", "Download & open attachment"),
                ("  c", "Create new channel"),
                ("  b", "Add a bot"),
                ("  n", "Invite a human"),
                ("  ctrl+u / U", "Update alting"),
                ("", ""),
                ("  Esc / ?", "Close help"),
            ];
            let lines: Vec<Line> = items
                .iter()
                .map(|(k, v)| {
                    if v.is_empty() {
                        Line::from(Span::styled(format!(" {k}"), Style::default().fg(FG_MUTED)))
                    } else {
                        Line::from(vec![
                            Span::styled(format!("{k:<18}"), Style::default().fg(ACCENT)),
                            Span::raw(*v),
                        ])
                    }
                })
                .collect();
            frame.render_widget(Paragraph::new(lines), inner);
        }
    }
}

fn draw_add_bot_modal(frame: &mut Frame, state: &AppState, modal: &AddBotModal, area: Rect) {
    match modal {
        AddBotModal::Token {
            handle,
            token,
            webhook_error,
        } => {
            let height = if webhook_error.is_some() { 16 } else { 12 };
            let rect = centered_rect(68, height, area);
            let inner = open_modal(frame, rect, " Bot token ");
            let mut lines = vec![
                Line::from(Span::styled(
                    format!(" Created @{handle}"),
                    Style::default().add_modifier(Modifier::BOLD),
                )),
                Line::from(""),
                Line::from(Span::styled(
                    format!(" {token}"),
                    Style::default().fg(ACCENT),
                )),
                Line::from(""),
                Line::from(Span::styled(
                    format!(" {SECRET_COPY_NOTE}"),
                    Style::default().fg(WARN_COLOR),
                )),
            ];
            if let Some(err) = webhook_error {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(
                    format!(" Webhook was not saved: {err}"),
                    Style::default().fg(ERR_COLOR),
                )));
            }
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                " Enter or Esc closes this. The token is not shown again.",
                Style::default().fg(FG_MUTED),
            )));
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        }
        AddBotModal::Form(form) => {
            let height = if form.mode == AddBotMode::AddExisting {
                16
            } else {
                18
            };
            let rect = centered_rect(64, height, area);
            let inner = open_modal(frame, rect, " Add bot ");
            let sections = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(2),
                    Constraint::Min(4),
                    Constraint::Length(3),
                ])
                .split(inner);
            frame.render_widget(Paragraph::new(add_bot_tabs(form)), sections[0]);
            let body = match form.mode {
                AddBotMode::Create => create_bot_lines(form, sections[1].width),
                AddBotMode::AddExisting => existing_bot_lines(state, form),
            };
            frame.render_widget(Paragraph::new(body).wrap(Wrap { trim: false }), sections[1]);
            let status = if let Some(err) = &form.error {
                Line::from(Span::styled(
                    format!(" {err}"),
                    Style::default().fg(ERR_COLOR),
                ))
            } else if form.submitting {
                Line::from(Span::styled(" Working…", Style::default().fg(FG_MUTED)))
            } else if form.mode == AddBotMode::Create {
                Line::from(Span::styled(
                    " Tab next  ·  Space policy  ·  Enter create  ·  Esc cancel",
                    Style::default().fg(FG_MUTED),
                ))
            } else {
                Line::from(Span::styled(
                    " j/k choose  ·  Enter add to channel  ·  Esc cancel",
                    Style::default().fg(FG_MUTED),
                ))
            };
            frame.render_widget(
                Paragraph::new(status).wrap(Wrap { trim: false }),
                sections[2],
            );
        }
    }
}

fn add_bot_tabs(form: &AddBotForm) -> Line<'static> {
    let create = form.mode == AddBotMode::Create;
    let tab = |active: bool, label: &'static str| {
        let style = if active {
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(FG_MUTED)
        };
        let text = if active {
            format!("[ {label} ]")
        } else {
            format!("  {label}  ")
        };
        Span::styled(text, style)
    };
    Line::from(vec![
        Span::raw(" "),
        tab(create, "Create bot"),
        Span::raw("   "),
        tab(!create, "Add existing"),
    ])
}

fn create_bot_lines(form: &AddBotForm, width: u16) -> Vec<Line<'static>> {
    let value_max = width.saturating_sub(16) as usize;
    let fit = |value: &str| -> String {
        let chars: Vec<char> = value.chars().collect();
        if value_max == 0 || chars.len() <= value_max {
            return value.to_string();
        }
        let tail: String = chars[chars.len().saturating_sub(value_max.saturating_sub(1))..]
            .iter()
            .collect();
        format!("…{tail}")
    };
    let row = |label: &str, value: String, active: bool| {
        Line::from(vec![
            Span::styled(if active { "▎" } else { " " }, Style::default().fg(ACCENT)),
            Span::styled(format!(" {label:<12}"), Style::default().fg(FG_MUTED)),
            Span::styled(
                value,
                if active {
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(FG_PRIMARY)
                },
            ),
        ])
    };
    let secret = "•".repeat(form.webhook_secret.chars().count());
    vec![
        row(
            "Handle",
            fit(&form.handle),
            form.active_field == AddBotField::Handle,
        ),
        Line::from(""),
        row(
            "Display name",
            fit(&form.display_name),
            form.active_field == AddBotField::DisplayName,
        ),
        Line::from(""),
        row(
            "Invoke",
            format!("{} (Space)", form.invoke_policy.as_str()),
            form.active_field == AddBotField::InvokePolicy,
        ),
        Line::from(""),
        row(
            "Webhook URL",
            fit(&form.webhook_url),
            form.active_field == AddBotField::WebhookUrl,
        ),
        Line::from(""),
        row(
            "Webhook secret",
            fit(&secret),
            form.active_field == AddBotField::WebhookSecret,
        ),
    ]
}

fn existing_bot_lines(state: &AppState, form: &AddBotForm) -> Vec<Line<'static>> {
    let mut lines = vec![Line::from(Span::styled(
        " Add a bot you already created to the current channel.",
        Style::default().fg(FG_MUTED),
    ))];
    if state.agents.is_empty() {
        lines.push(Line::from(""));
        lines.push(Line::from(" No bots yet. Switch left to create one."));
        return lines;
    }
    let selected = form.existing_index.min(state.agents.len() - 1);
    for (idx, agent) in state.agents.iter().enumerate().take(8) {
        let active = idx == selected;
        lines.push(Line::from(vec![
            Span::styled(if active { "▎" } else { " " }, Style::default().fg(ACCENT)),
            Span::styled(
                format!(" @{}", agent.principal.handle),
                if active {
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(FG_PRIMARY)
                },
            ),
        ]));
    }
    lines
}

fn draw_invite_modal(frame: &mut Frame, modal: &InviteModal, area: Rect) {
    match modal {
        InviteModal::Working => {
            let rect = centered_rect(52, 7, area);
            let inner = open_modal(frame, rect, " Invite a human ");
            frame.render_widget(
                Paragraph::new(vec![
                    Line::from(""),
                    Line::from(" Creating an invite link…"),
                    Line::from(""),
                    Line::from(Span::styled(" Esc cancel", Style::default().fg(FG_MUTED))),
                ]),
                inner,
            );
        }
        InviteModal::Link { url } => {
            let rect = centered_rect(68, 10, area);
            let inner = open_modal(frame, rect, " Invite link ");
            frame.render_widget(
                Paragraph::new(vec![
                    Line::from(""),
                    Line::from(Span::styled(format!(" {url}"), Style::default().fg(ACCENT))),
                    Line::from(""),
                    Line::from(Span::styled(
                        format!(" {SECRET_COPY_NOTE}"),
                        Style::default().fg(WARN_COLOR),
                    )),
                    Line::from(""),
                    Line::from(Span::styled(
                        " c copy  ·  Enter or Esc close",
                        Style::default().fg(FG_MUTED),
                    )),
                ])
                .wrap(Wrap { trim: false }),
                inner,
            );
        }
        InviteModal::Failed { message } => {
            let rect = centered_rect(64, 9, area);
            let inner = open_modal(frame, rect, " Invite a human ");
            frame.render_widget(
                Paragraph::new(vec![
                    Line::from(""),
                    Line::from(Span::styled(
                        format!(" {message}"),
                        Style::default().fg(ERR_COLOR),
                    )),
                    Line::from(""),
                    Line::from(Span::styled(
                        " Enter retry  ·  Esc cancel",
                        Style::default().fg(FG_MUTED),
                    )),
                ])
                .wrap(Wrap { trim: false }),
                inner,
            );
        }
    }
}

fn draw_update_modal(frame: &mut Frame, state: &AppState, area: Rect) {
    let session = state.update.as_ref();
    let failed = matches!(session.map(|item| &item.phase), Some(UpdatePhase::Failed { .. }));
    let show_logo = self_update::logo_fits(area.width, area.height);
    let logo_rows = if show_logo {
        self_update::LOGO.len() as u16
    } else {
        0
    };
    let tail_rows = if failed { 8 } else { 0 };
    let modal_h = logo_rows + 8 + tail_rows;
    let rect = centered_rect(56, modal_h, area);
    let inner = open_modal(frame, rect, " Update ");
    let frame_tick = session.map(|item| item.frame).unwrap_or(0);
    let width = inner.width;
    let mut lines = Vec::new();
    if show_logo {
        let shimmer = matches!(
            session.map(|item| &item.phase),
            Some(UpdatePhase::Running { .. } | UpdatePhase::Succeeded { .. })
        );
        lines.extend(logo_lines(frame_tick, shimmer, width));
        lines.push(Line::from(""));
    }
    match session.map(|item| &item.phase) {
        Some(UpdatePhase::Running { step }) => {
            lines.push(centered_line(
                format!("{}  Updating", self_update::spinner_frame(frame_tick)),
                width,
                Style::default().fg(ACCENT),
            ));
            lines.push(centered_line(
                self_update::indeterminate_bar(frame_tick, 18),
                width,
                Style::default().fg(amber()),
            ));
            lines.push(centered_line(
                step.clone(),
                width,
                Style::default().fg(FG_MUTED),
            ));
        }
        Some(UpdatePhase::Succeeded { version, .. }) => {
            lines.push(centered_line(
                self_update::reloading_message(version.as_deref()),
                width,
                Style::default().fg(OK_COLOR),
            ));
        }
        Some(UpdatePhase::Failed { message, tail }) => {
            lines.push(centered_line(
                message.clone(),
                width,
                Style::default().fg(ERR_COLOR),
            ));
            for line in tail {
                lines.push(Line::from(Span::styled(
                    format!(" {line}"),
                    Style::default().fg(FG_MUTED),
                )));
            }
            lines.push(Line::from(""));
            lines.push(centered_line(
                "Esc close".to_string(),
                width,
                Style::default().fg(FG_MUTED),
            ));
        }
        None => {
            lines.push(centered_line(
                "Update failed to start".to_string(),
                width,
                Style::default().fg(ERR_COLOR),
            ));
        }
    }
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn logo_lines(frame: u16, shimmer: bool, width: u16) -> Vec<Line<'static>> {
    let pad = (width as usize).saturating_sub(self_update::logo_width()) / 2;
    let prefix = " ".repeat(pad);
    self_update::LOGO
        .iter()
        .enumerate()
        .map(|(index, text)| {
            let color = if shimmer {
                gold_shade(index, frame)
            } else {
                amber()
            };
            Line::from(vec![
                Span::raw(prefix.clone()),
                Span::styled((*text).to_string(), Style::default().fg(color)),
            ])
        })
        .collect()
}

fn centered_line(text: String, width: u16, style: Style) -> Line<'static> {
    let pad = (width as usize).saturating_sub(text.width()) / 2;
    Line::from(Span::styled(
        format!("{}{text}", " ".repeat(pad)),
        style,
    ))
}

fn amber() -> Color {
    if self_update::supports_truecolor(std::env::var("COLORTERM").ok().as_deref()) {
        let (red, green, blue) = self_update::AMBER;
        Color::Rgb(red, green, blue)
    } else {
        Color::Yellow
    }
}

fn gold_shade(line: usize, frame: u16) -> Color {
    let slot = (line + (frame as usize / 2)) % 4;
    if !self_update::supports_truecolor(std::env::var("COLORTERM").ok().as_deref()) {
        return if slot % 2 == 0 {
            Color::Yellow
        } else {
            Color::LightYellow
        };
    }
    const SHADES: [(u8, u8, u8); 4] = [
        (184, 124, 48),
        (232, 170, 80),
        (255, 214, 140),
        (210, 148, 62),
    ];
    let (red, green, blue) = SHADES[slot];
    Color::Rgb(red, green, blue)
}

fn open_modal(frame: &mut Frame, rect: Rect, title: &str) -> Rect {
    frame.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(ACCENT))
        .title(Span::styled(
            title.to_string(),
            Style::default().add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    inner
}

fn centered_rect(width: u16, height: u16, area: Rect) -> Rect {
    let w = width.min(area.width.saturating_sub(2)).max(16);
    let h = height.min(area.height.saturating_sub(2)).max(6);
    let x = area.x + (area.width.saturating_sub(w)) / 2;
    let y = area.y + (area.height.saturating_sub(h)) / 2;
    Rect::new(x, y, w, h)
}

fn truncate_str(s: &str, max_cols: usize) -> String {
    if max_cols == 0 {
        return String::new();
    }
    if s.width() <= max_cols {
        return s.to_string();
    }
    let mut out = String::new();
    let mut w = 0;
    for ch in s.chars() {
        let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        if w + cw + 1 > max_cols {
            out.push('…');
            break;
        }
        out.push(ch);
        w += cw;
    }
    out
}

fn wrap_text(line: &str, max_width: usize) -> Vec<String> {
    if line.is_empty() || max_width == 0 {
        return vec![String::new()];
    }
    let mut out = Vec::new();
    let mut current = String::new();
    let mut current_w = 0;

    for word in line.split_inclusive(' ') {
        let ww = word.width();
        if current_w > 0 && current_w + ww > max_width {
            out.push(current.trim_end().to_string());
            current.clear();
            current_w = 0;
        }
        if ww > max_width && current.is_empty() {
            for ch in word.chars() {
                let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
                if current_w + cw > max_width && !current.is_empty() {
                    out.push(current);
                    current = String::new();
                    current_w = 0;
                }
                current.push(ch);
                current_w += cw;
            }
        } else {
            current.push_str(word);
            current_w += ww;
        }
    }
    if !current.is_empty() || out.is_empty() {
        out.push(current.trim_end().to_string());
    }
    out
}

fn style_inline_markdown(text: &str) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let mut buf = String::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;

    let flush_buf = |buf: &mut String, spans: &mut Vec<Span<'static>>| {
        if !buf.is_empty() {
            spans.push(Span::raw(std::mem::take(buf)));
        }
    };

    while i < chars.len() {
        // Inline code: `...`
        if chars[i] == '`' {
            if let Some(end) = (i + 1..chars.len()).find(|&j| chars[j] == '`') {
                flush_buf(&mut buf, &mut spans);
                let code: String = chars[i + 1..end].iter().collect();
                spans.push(Span::styled(code, Style::default().fg(WARN_COLOR)));
                i = end + 1;
                continue;
            }
        }
        // Bold: **...**
        if i + 1 < chars.len() && chars[i] == '*' && chars[i + 1] == '*' {
            if let Some(end) = (i + 2..chars.len().saturating_sub(1))
                .find(|&j| chars[j] == '*' && chars[j + 1] == '*')
            {
                flush_buf(&mut buf, &mut spans);
                let bold: String = chars[i + 2..end].iter().collect();
                spans.push(Span::styled(
                    bold,
                    Style::default().add_modifier(Modifier::BOLD),
                ));
                i = end + 2;
                continue;
            }
        }
        // @mention highlight
        if chars[i] == '@'
            && (i == 0 || !chars[i - 1].is_alphanumeric())
            && i + 1 < chars.len()
            && (chars[i + 1].is_alphanumeric() || chars[i + 1] == '_')
        {
            flush_buf(&mut buf, &mut spans);
            let mut end = i + 1;
            while end < chars.len()
                && (chars[end].is_alphanumeric() || chars[end] == '_' || chars[end] == '-')
            {
                end += 1;
            }
            let mention: String = chars[i..end].iter().collect();
            spans.push(Span::styled(
                mention,
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ));
            i = end;
            continue;
        }
        buf.push(chars[i]);
        i += 1;
    }
    flush_buf(&mut buf, &mut spans);
    spans
}

#[cfg(test)]
mod tests {
    use super::{composer_layout, composer_max_lines};

    #[test]
    fn composer_layout_grows_then_scrolls_the_cursor_line_into_view() {
        let short = composer_layout("hi", 2, 10, 8);
        assert_eq!(
            (
                short.content_lines,
                short.height,
                short.scroll,
                short.cursor_row,
                short.cursor_col
            ),
            (1, 3, 0, 0, 2)
        );

        let lines = composer_layout("one\ntwo\nthree", 13, 20, 8);
        assert_eq!(
            (
                lines.content_lines,
                lines.height,
                lines.scroll,
                lines.cursor_row,
                lines.cursor_col
            ),
            (3, 5, 0, 2, 5)
        );

        let trailing = composer_layout("ab\n", 3, 10, 8);
        assert_eq!(
            (
                trailing.content_lines,
                trailing.height,
                trailing.scroll,
                trailing.cursor_row,
                trailing.cursor_col
            ),
            (2, 4, 0, 1, 0)
        );

        let wrapped = composer_layout("abcdefghij", 10, 4, 8);
        assert_eq!(
            (
                wrapped.content_lines,
                wrapped.height,
                wrapped.scroll,
                wrapped.cursor_row,
                wrapped.cursor_col
            ),
            (3, 5, 0, 2, 2)
        );

        let words = composer_layout("hello world", 11, 8, 8);
        assert_eq!(
            (
                words.content_lines,
                words.height,
                words.scroll,
                words.cursor_row,
                words.cursor_col
            ),
            (2, 4, 0, 1, 5)
        );

        let spaced = composer_layout("abcd efgh", 9, 4, 8);
        assert_eq!(spaced.content_lines, 2);
        assert_eq!(spaced.height, 4);
        assert_eq!(spaced.cursor_row, 1);
        assert_eq!(spaced.cursor_col, 3);

        let mut draft = Vec::new();
        for i in 0..12 {
            draft.push(format!("l{i:02}"));
        }
        let text = draft.join("\n");
        let end = text.chars().count();
        let tall = composer_layout(&text, end, 20, 8);
        assert_eq!(
            (
                tall.content_lines,
                tall.height,
                tall.scroll,
                tall.cursor_row,
                tall.cursor_col
            ),
            (12, 10, 4, 7, 3)
        );

        let top = composer_layout(&text, 0, 20, 8);
        assert_eq!(
            (top.scroll, top.cursor_row, top.cursor_col, top.height),
            (0, 0, 0, 10)
        );

        let at = text.find("l10").unwrap();
        let mid_cursor = text[..at].chars().count();
        let mid = composer_layout(&text, mid_cursor, 20, 8);
        assert_eq!((mid.scroll, mid.cursor_row, mid.cursor_col), (3, 7, 0));

        let narrow = composer_layout("abcd", 4, 0, 8);
        assert_eq!(
            (narrow.content_lines, narrow.height, narrow.cursor_col),
            (1, 3, 0)
        );

        assert_eq!(composer_max_lines(31), 8);
        assert_eq!(composer_max_lines(9), 3);
        assert_eq!(composer_max_lines(0), 1);
    }
}
