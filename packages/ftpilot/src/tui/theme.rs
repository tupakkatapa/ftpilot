use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::BorderType;

pub struct Theme {
    pub fg: Color,
    pub accent: Color,
    pub accent_dim: Color,
    pub selected_bg: Color,
    pub selected_fg: Color,
    pub error: Color,
    pub warning: Color,
    pub success: Color,
    pub muted: Color,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            fg: Color::Rgb(220, 220, 220),
            accent: Color::Rgb(138, 180, 248),
            accent_dim: Color::Rgb(88, 88, 88),
            selected_bg: Color::Rgb(138, 180, 248),
            selected_fg: Color::Rgb(30, 30, 30),
            error: Color::Rgb(242, 139, 130),
            warning: Color::Rgb(253, 214, 99),
            success: Color::Rgb(129, 201, 149),
            muted: Color::Rgb(120, 120, 120),
        }
    }
}

impl Theme {
    pub const BORDER_TYPE: BorderType = BorderType::Rounded;

    #[must_use]
    pub fn normal(&self) -> Style {
        Style::default().fg(self.fg)
    }

    #[must_use]
    pub fn selected(&self) -> Style {
        Style::default()
            .fg(self.selected_fg)
            .bg(self.selected_bg)
            .add_modifier(Modifier::BOLD)
    }

    #[must_use]
    pub fn muted(&self) -> Style {
        Style::default().fg(self.muted)
    }

    #[must_use]
    pub fn success(&self) -> Style {
        Style::default().fg(self.success)
    }

    #[must_use]
    pub fn error(&self) -> Style {
        Style::default().fg(self.error)
    }

    #[must_use]
    pub fn warning(&self) -> Style {
        Style::default().fg(self.warning)
    }

    #[must_use]
    pub fn title(&self) -> Style {
        Style::default()
            .fg(self.accent)
            .add_modifier(Modifier::BOLD)
    }

    #[must_use]
    pub fn highlight(&self) -> Style {
        Style::default()
            .fg(self.accent)
            .add_modifier(Modifier::BOLD)
    }

    #[must_use]
    pub fn border(&self) -> Style {
        Style::default().fg(self.accent_dim)
    }

    #[must_use]
    pub fn border_focused(&self) -> Style {
        Style::default().fg(self.accent)
    }
}
