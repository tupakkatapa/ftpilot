use ratatui::text::{Line, Span};

use super::theme::Theme;

/// Render a status line with automatic level detection based on content.
#[must_use]
pub fn status_line(text: &str, theme: &Theme) -> Line<'static> {
    let style = {
        let t = text.trim_start();
        if t.starts_with("Error:")
            || t.starts_with("Failed:")
            || t.starts_with("Invalid")
            || t.contains("failed")
        {
            theme.error()
        } else if t.starts_with("Warning:") {
            theme.warning()
        } else if t.starts_with("Cloned")
            || t.starts_with("Downloaded")
            || t.starts_with("Refreshed")
            || t.starts_with("Yanked")
            || t.starts_with("Scan complete")
        {
            theme.success()
        } else {
            theme.muted()
        }
    };

    Line::from(vec![Span::raw(" "), Span::styled(text.to_string(), style)])
}
