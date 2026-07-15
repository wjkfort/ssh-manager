use crate::app::{App, AppState};
use crate::app_transfer::{Panel, TransferPanel, TransferState};
use crate::models::FormField;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, Paragraph, Wrap};
use ratatui::Frame;

const HIGHLIGHT_BG: Color = Color::Rgb(60, 60, 80);
const DIM_FG: Color = Color::Rgb(120, 120, 140);
const ACCENT: Color = Color::Rgb(100, 180, 255);
const ERROR: Color = Color::Rgb(255, 80, 80);
const GREEN: Color = Color::Rgb(80, 200, 80);
const DIR_COLOR: Color = Color::Rgb(100, 180, 255);

pub fn render(frame: &mut Frame, app: &App) {
    let area = frame.area();
    let main_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(3), Constraint::Length(1)])
        .split(area);

    render_title_bar(frame, main_layout[0]);

    match &app.state {
        AppState::List => render_list_view(frame, main_layout[1], app),
        AppState::Form(form) => render_form_view(frame, main_layout[1], form),
        AppState::DeleteConfirm { index } => {
            render_list_view(frame, main_layout[1], app);
            render_delete_confirm(frame, app, *index);
        }
        AppState::Connecting { .. } | AppState::TransferConnecting { .. } => {
            render_list_view(frame, main_layout[1], app);
        }
        AppState::Transfer(ts) => {
            render_transfer_view(frame, main_layout[1], ts);
        }
    }

    render_status_bar(frame, main_layout[2], app);
}

fn render_title_bar(frame: &mut Frame, area: Rect) {
    let left = Span::styled(" SSH Server Manager ", Style::default().add_modifier(Modifier::BOLD));
    let right = Span::styled(" Ctrl+C 退出 ", Style::default().fg(DIM_FG));
    let line = Line::from(vec![left, right]);
    frame.render_widget(Paragraph::new(line), area);
}

fn render_list_view(frame: &mut Frame, area: Rect, app: &App) {
    let content = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(30), Constraint::Percentage(70)])
        .split(area);

    let items: Vec<ListItem> = app.servers.iter()
        .map(|s| ListItem::new(s.name.as_str()))
        .collect();

    let list = List::new(items)
        .block(Block::default().title(" 服务器列表 ").borders(Borders::ALL))
        .highlight_style(Style::default().bg(HIGHLIGHT_BG).add_modifier(Modifier::BOLD))
        .highlight_symbol("> ");

    frame.render_stateful_widget(list, content[0], &mut app.list_state.clone());

    render_detail_panel(frame, content[1], app);
}

fn render_detail_panel(frame: &mut Frame, area: Rect, app: &App) {
    let block = Block::default().title(" 服务器详情 ").borders(Borders::ALL);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if app.servers.is_empty() {
        frame.render_widget(
            Paragraph::new("按 n 新增一台服务器").style(Style::default().fg(DIM_FG)),
            inner,
        );
        return;
    }

    let server = &app.servers[app.selected_index()];
    let lines = vec![
        Line::from(vec![Span::styled("  名称: ", Style::default().fg(DIM_FG)), Span::raw(&server.name)]),
        Line::from(vec![Span::styled("  IP:   ", Style::default().fg(DIM_FG)), Span::raw(&server.ip)]),
        Line::from(vec![Span::styled("  端口: ", Style::default().fg(DIM_FG)), Span::raw(server.port.to_string())]),
        Line::from(vec![Span::styled("  用户: ", Style::default().fg(DIM_FG)), Span::raw(&server.username)]),
        Line::from(""),
        Line::from(Span::styled(" ── 快捷键 ──", Style::default().fg(DIM_FG))),
        Line::from("  Enter  连接"),
        Line::from("  e      编辑"),
        Line::from("  d      删除"),
        Line::from("  n      新增"),
        Line::from("  Ctrl+T 文件传输"),
    ];

    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn render_form_view(frame: &mut Frame, area: Rect, form: &crate::app::FormState) {
    let popup_width = 50u16;
    let popup_height = form.fields.len() as u16 * 2 + 3;
    let popup_area = center_rect(area, popup_width, popup_height);

    frame.render_widget(Clear, popup_area);

    let block = Block::default()
        .title(format!(" {} ", form.title))
        .borders(Borders::ALL)
        .style(Style::default().bg(Color::Rgb(30, 30, 40)));
    let inner = block.inner(popup_area);
    frame.render_widget(block, popup_area);

    let field_height = 2u16;
    let total_h = (form.fields.len() as u16) * field_height;
    let start_y = inner.y + inner.height.saturating_sub(total_h) / 2;

    for (i, field) in form.fields.iter().enumerate() {
        let y = start_y + (i as u16) * field_height;
        if y < inner.y + inner.height - 1 {
            render_form_field(frame, Rect::new(inner.x + 2, y, inner.width - 4, field_height), field, i == form.active_field);
        }
    }

    let hint_y = inner.y + inner.height - 1;
    if hint_y < inner.y + inner.height {
        frame.render_widget(
            Paragraph::new(Span::styled(" Tab: 切换字段  Enter: 保存  Esc: 取消 ", Style::default().fg(DIM_FG))),
            Rect::new(inner.x + 1, hint_y, inner.width - 2, 1),
        );
    }
}

fn render_form_field(frame: &mut Frame, area: Rect, field: &FormField, active: bool) {
    let label = Span::styled(
        format!("{}: ", field.label),
        if active { Style::default().fg(ACCENT) } else { Style::default().fg(DIM_FG) },
    );
    let value_style = if active {
        Style::default().bg(Color::Rgb(50, 50, 70))
    } else {
        Style::default()
    };
    let display = field.display();
    let line = Line::from(vec![label, Span::styled(&display, value_style)]);
    frame.render_widget(Paragraph::new(line), area);
}

fn render_delete_confirm(frame: &mut Frame, app: &App, index: usize) {
    let msg = format!(" 确定删除 '{}' 吗？ (y/N) ", app.servers[index].name);
    let width = (msg.len() as u16) + 4;
    let height = 3u16;
    let popup_area = center_rect(frame.area(), width, height);
    frame.render_widget(Clear, popup_area);

    let block = Block::default().borders(Borders::ALL).style(Style::default().bg(Color::Rgb(40, 40, 50)));
    frame.render_widget(block, popup_area);

    let inner = Rect::new(popup_area.x + 1, popup_area.y + 1, popup_area.width - 2, 1);
    frame.render_widget(Paragraph::new(Span::styled(&msg, Style::default().fg(ACCENT))), inner);
}

fn render_status_bar(frame: &mut Frame, area: Rect, app: &App) {
    let style = if app.status_message.contains("失败") || app.status_message.contains("错误") {
        Style::default().fg(ERROR)
    } else {
        Style::default().fg(DIM_FG)
    };
    let msg = if app.status_message.is_empty() {
        " 就绪 | ↑↓/jk 导航 | Enter 连接 | n 新增 | e 编辑 | d 删除 | Ctrl+T 传输 | Ctrl+C 退出 ".into()
    } else {
        format!(" {}", app.status_message)
    };
    frame.render_widget(Paragraph::new(Line::from(Span::styled(msg, style))), area);
}

// ------------------------------------------------------------------
// Transfer view
// ------------------------------------------------------------------

fn render_transfer_view(
    frame: &mut Frame,
    area: Rect,
    ts: &TransferState,
) {
    let vert = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(3),
        ])
        .split(area);

    // Title row — shows progress when a transfer is active, otherwise info bar
    if let Some(ref prog) = ts.progress {
        let pct = if prog.bytes_total > 0 {
            (prog.bytes_done as f64 / prog.bytes_total as f64).min(1.0)
        } else { 0.0 };
        let bar_width = (vert[0].width as usize).saturating_sub(20);
        let filled = if bar_width > 0 { (pct * bar_width as f64) as usize } else { 0 };
        let empty = bar_width.saturating_sub(filled);
        let line = format!(
            "→ {}: [{}{}] {:.0}%",
            prog.filename,
            "█".repeat(filled),
            "░".repeat(empty),
            pct * 100.0,
        );
        frame.render_widget(
            Paragraph::new(Span::styled(line, Style::default().fg(GREEN).add_modifier(Modifier::BOLD))),
            vert[0],
        );
    } else if let Some((_, ref path, _)) = ts.confirm_delete {
        frame.render_widget(
            Paragraph::new(Span::styled(
                format!(" 确认删除 '{}' 吗？ (y/N) ", path),
                Style::default().fg(ERROR),
            )),
            vert[0],
        );
    } else {
        let title = format!(
            " 文件传输: {} | 活跃面板: {} ",
            ts.server_name,
            match ts.active_panel {
                Panel::Local => "本地",
                Panel::Remote => "远程",
            }
        );
        frame.render_widget(
            Paragraph::new(Span::styled(title, Style::default().add_modifier(Modifier::BOLD))),
            vert[0],
        );
    }

    // Dual-pane
    let panes = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(vert[1]);

    render_file_panel(frame, panes[0], "本地", &ts.local, ts.active_panel == Panel::Local, ts.search_mode, &ts.filter);
    render_file_panel(frame, panes[1], "远程", &ts.remote, ts.active_panel == Panel::Remote, ts.search_mode, &ts.filter);
}

fn render_file_panel(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    panel: &TransferPanel,
    active: bool,
    search_mode: bool,
    filter: &str,
) {
    let border_style = if active {
        Style::default().fg(ACCENT)
    } else {
        Style::default().fg(DIM_FG)
    };

    let block = Block::default()
        .title(format!(" {} {} ", title, panel.path))
        .borders(Borders::ALL)
        .border_style(border_style);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    // Reserve bottom row for search bar when active panel has filter/search active
    let show_search = active && (search_mode || !filter.is_empty());
    let (list_area, search_area) = if show_search {
        let parts = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(1), Constraint::Length(1)])
            .split(inner);
        (parts[0], Some(parts[1]))
    } else {
        (inner, None)
    };

    // Search bar
    if let Some(sa) = search_area {
        let cursor = if search_mode { "█" } else { "" };
        let line = format!("/{}{}", filter, cursor);
        let style = if search_mode {
            Style::default().fg(ACCENT)
        } else {
            Style::default().fg(DIM_FG)
        };
        frame.render_widget(Paragraph::new(Span::styled(line, style)), sa);
    }

    // Only show entries that fit
    let max_rows = list_area.height as usize;
    if panel.entries.is_empty() {
        let msg = if show_search && !filter.is_empty() {
            " (无匹配)"
        } else {
            " (空)"
        };
        frame.render_widget(
            Paragraph::new(msg).style(Style::default().fg(DIM_FG)),
            list_area,
        );
        return;
    }

    let start = if panel.selected >= max_rows {
        panel.selected - max_rows + 1
    } else {
        0
    };
    let visible = &panel.entries[start..panel.entries.len().min(start + max_rows)];

    // Fixed columns: name (flex) | size (right) | mtime (fixed width)
    // Layout: "  " + name + " " + size + " " + time
    const SIZE_W: usize = 10; // e.g. "123.4 MB", "<DIR>"
    const TIME_W: usize = 16; // "YYYY-MM-DD HH:MM"
    let total_w = list_area.width as usize;
    let name_w = total_w
        .saturating_sub(2 /* prefix */)
        .saturating_sub(1 /* gap */)
        .saturating_sub(SIZE_W)
        .saturating_sub(1 /* gap */)
        .saturating_sub(TIME_W)
        .max(4);

    let lines: Vec<Line> = visible
        .iter()
        .enumerate()
        .map(|(i, entry)| {
            let idx = start + i;
            let is_selected = idx == panel.selected && active;
            let prefix = if is_selected { "> " } else { "  " };

            let name_style = if entry.is_dir {
                Style::default().fg(DIR_COLOR)
            } else {
                Style::default()
            };

            let base = if is_selected {
                Style::default().bg(HIGHLIGHT_BG)
            } else {
                Style::default()
            };

            let name = truncate_pad(&entry.name, name_w);
            let size = format!("{:>width$}", entry.display_size(), width = SIZE_W);
            let time = {
                let t = entry.display_time();
                if t.is_empty() {
                    format!("{:width$}", "", width = TIME_W)
                } else {
                    format!("{:<width$}", t, width = TIME_W)
                }
            };

            Line::from(vec![
                Span::styled(prefix, base),
                Span::styled(name, base.patch(name_style)),
                Span::styled(format!(" {size} {time}"), base.fg(DIM_FG)),
            ])
        })
        .collect();

    frame.render_widget(Paragraph::new(lines), list_area);
}

/// Truncate to `width` display cells and left-pad/right-pad with spaces.
/// Uses char count as a simple width proxy (ASCII-heavy filenames).
fn truncate_pad(s: &str, width: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= width {
        let mut out: String = chars.into_iter().collect();
        out.push_str(&" ".repeat(width - out.chars().count()));
        out
    } else if width <= 1 {
        "…".chars().take(width).collect()
    } else {
        let mut out: String = chars.into_iter().take(width - 1).collect();
        out.push('…');
        out
    }
}

fn center_rect(area: Rect, width: u16, height: u16) -> Rect {
    let x = area.x + (area.width.saturating_sub(width)) / 2;
    let y = area.y + (area.height.saturating_sub(height)) / 2;
    Rect::new(x, y, width.min(area.width), height.min(area.height))
}
