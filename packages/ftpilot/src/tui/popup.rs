use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};

use super::theme::Theme;

pub struct HelpPopup;

impl HelpPopup {
    pub fn render(frame: &mut Frame, bindings: &[(&str, &str)], theme: &Theme) {
        let area = centered_rect_percent(60, 70, frame.area());

        frame.render_widget(Clear, area);

        let lines: Vec<Line> = bindings
            .iter()
            .map(|(key, desc)| {
                Line::from(vec![
                    Span::styled(format!("{key:>12}"), theme.highlight()),
                    Span::raw("  "),
                    Span::styled(*desc, theme.normal()),
                ])
            })
            .collect();

        let help = Paragraph::new(lines).block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(Theme::BORDER_TYPE)
                .border_style(theme.border_focused())
                .title(" ? Help ")
                .title_style(theme.title()),
        );

        frame.render_widget(help, area);
    }
}

pub struct WelcomePopup;

impl WelcomePopup {
    pub fn render(frame: &mut Frame, theme: &Theme) {
        let area = centered_rect(60, 14, frame.area());
        frame.render_widget(Clear, area);

        let lines = vec![
            Line::from(""),
            Line::from(Span::styled(
                "  Internet-wide FTP scanner and browser.",
                theme.normal(),
            )),
            Line::from(""),
            Line::from(Span::styled("  This will:", theme.normal())),
            Line::from(Span::styled(
                "    - Scan the internet for open FTP servers (port 21)",
                theme.muted(),
            )),
            Line::from(Span::styled(
                "    - Probe discovered hosts with anonymous login",
                theme.muted(),
            )),
            Line::from(Span::styled(
                "    - List directory contents of accessible servers",
                theme.muted(),
            )),
            Line::from(""),
            Line::from(Span::styled(
                "  Masscan generates significant network traffic.",
                theme.warning(),
            )),
            Line::from(""),
            Line::from(vec![
                Span::styled("  Press ", theme.muted()),
                Span::styled("Enter", theme.highlight()),
                Span::styled(" to start, ", theme.muted()),
                Span::styled("?", theme.highlight()),
                Span::styled(" for keybindings, ", theme.muted()),
                Span::styled("q", theme.highlight()),
                Span::styled(" to quit.", theme.muted()),
            ]),
            Line::from(""),
        ];

        let popup = Paragraph::new(lines).block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(Theme::BORDER_TYPE)
                .border_style(theme.border_focused())
                .title(" ftpilot ")
                .title_style(theme.title()),
        );

        frame.render_widget(popup, area);
    }
}

pub struct SearchPopup;

impl SearchPopup {
    pub fn render(
        frame: &mut Frame,
        title: &str,
        query: &str,
        match_info: Option<(usize, usize)>,
        theme: &Theme,
    ) {
        let area = centered_rect(50, 5, frame.area());
        frame.render_widget(Clear, area);

        let block = Block::default()
            .title(title)
            .title_style(theme.title())
            .borders(Borders::ALL)
            .border_type(Theme::BORDER_TYPE)
            .border_style(theme.border_focused());

        let match_str = match_info
            .map(|(c, t)| format!(" ({c}/{t})"))
            .unwrap_or_default();

        let content = vec![
            Line::from(""),
            Line::from(vec![
                Span::raw("  /"),
                Span::raw(query),
                Span::styled("_", Style::default().add_modifier(Modifier::SLOW_BLINK)),
                Span::styled(match_str, theme.muted()),
            ]),
        ];

        let popup = Paragraph::new(content).block(block);
        frame.render_widget(popup, area);
    }
}

fn centered_rect_percent(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
}

fn centered_rect(width: u16, height: u16, r: Rect) -> Rect {
    let x = r.x.saturating_add((r.width.saturating_sub(width)) / 2);
    let y = r.y.saturating_add((r.height.saturating_sub(height)) / 2);
    Rect::new(x, y, width.min(r.width), height.min(r.height))
}
