use std::collections::BTreeSet;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, HighlightSpacing, List, ListItem, ListState, Paragraph};

use super::theme::Theme;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SearchDirection {
    Forward,
    #[allow(dead_code)]
    Backward,
}

pub struct SelectableList<T> {
    items: Vec<T>,
    state: ListState,
    display_fn: fn(&T) -> String,
    search_query: String,
    search_matches: Vec<usize>,
    current_match: Option<usize>,
    page_size: usize,
    marked: BTreeSet<usize>,
}

impl<T> SelectableList<T> {
    pub fn new(items: Vec<T>, display_fn: fn(&T) -> String) -> Self {
        let mut state = ListState::default();
        if !items.is_empty() {
            state.select(Some(0));
        }
        Self {
            items,
            state,
            display_fn,
            search_query: String::new(),
            search_matches: Vec::new(),
            current_match: None,
            page_size: 10,
            marked: BTreeSet::new(),
        }
    }

    pub fn items(&self) -> &[T] {
        &self.items
    }

    /// Append an item without resetting selection or search.
    pub fn push(&mut self, item: T) {
        let was_empty = self.items.is_empty();
        self.items.push(item);
        if was_empty {
            self.state.select(Some(0));
        }
    }

    /// Mutate an item in place by index. Does not reset selection or search.
    pub fn mutate(&mut self, index: usize, f: impl FnOnce(&mut T)) {
        if let Some(item) = self.items.get_mut(index) {
            f(item);
        }
    }

    /// Find the index of an item matching a predicate.
    pub fn find_index(&self, predicate: impl Fn(&T) -> bool) -> Option<usize> {
        self.items.iter().position(predicate)
    }

    pub fn selected(&self) -> Option<&T> {
        self.state.selected().and_then(|i| self.items.get(i))
    }

    // Navigation

    pub fn next(&mut self) {
        if self.items.is_empty() {
            return;
        }
        let i = self
            .state
            .selected()
            .map_or(0, |i| (i + 1) % self.items.len());
        self.state.select(Some(i));
    }

    pub fn previous(&mut self) {
        if self.items.is_empty() {
            return;
        }
        let i = self
            .state
            .selected()
            .map_or(0, |i| if i == 0 { self.items.len() - 1 } else { i - 1 });
        self.state.select(Some(i));
    }

    pub fn first(&mut self) {
        if !self.items.is_empty() {
            self.state.select(Some(0));
        }
    }

    pub fn last(&mut self) {
        if !self.items.is_empty() {
            self.state.select(Some(self.items.len() - 1));
        }
    }

    pub fn half_page_down(&mut self) {
        if self.items.is_empty() {
            return;
        }
        let half = self.page_size / 2;
        let i = self
            .state
            .selected()
            .map_or(0, |i| (i + half).min(self.items.len() - 1));
        self.state.select(Some(i));
    }

    pub fn half_page_up(&mut self) {
        if self.items.is_empty() {
            return;
        }
        let half = self.page_size / 2;
        let i = self.state.selected().map_or(0, |i| i.saturating_sub(half));
        self.state.select(Some(i));
    }

    pub fn page_down(&mut self) {
        if self.items.is_empty() {
            return;
        }
        let i = self
            .state
            .selected()
            .map_or(0, |i| (i + self.page_size).min(self.items.len() - 1));
        self.state.select(Some(i));
    }

    pub fn page_up(&mut self) {
        if self.items.is_empty() {
            return;
        }
        let i = self
            .state
            .selected()
            .map_or(0, |i| i.saturating_sub(self.page_size));
        self.state.select(Some(i));
    }

    // Search

    pub fn start_search(&mut self, _direction: SearchDirection) {
        self.search_query.clear();
        self.search_matches.clear();
        self.current_match = None;
    }

    pub fn search_query(&self) -> &str {
        &self.search_query
    }

    pub fn search_push(&mut self, c: char) {
        self.search_query.push(c);
        self.update_search_matches();
    }

    pub fn search_pop(&mut self) {
        self.search_query.pop();
        self.update_search_matches();
    }

    pub fn clear_search(&mut self) {
        self.search_query.clear();
        self.search_matches.clear();
        self.current_match = None;
        self.marked.clear();
    }

    pub fn match_info(&self) -> Option<(usize, usize)> {
        if self.search_matches.is_empty() {
            None
        } else {
            Some((
                self.current_match.map_or(0, |m| m + 1),
                self.search_matches.len(),
            ))
        }
    }

    pub fn next_match(&mut self) {
        if self.search_matches.is_empty() {
            return;
        }
        let next = self.current_match.map_or(0, |m| {
            if m + 1 >= self.search_matches.len() {
                0
            } else {
                m + 1
            }
        });
        self.current_match = Some(next);
        self.state.select(Some(self.search_matches[next]));
    }

    pub fn prev_match(&mut self) {
        if self.search_matches.is_empty() {
            return;
        }
        let prev = self.current_match.map_or(0, |m| {
            if m == 0 {
                self.search_matches.len() - 1
            } else {
                m - 1
            }
        });
        self.current_match = Some(prev);
        self.state.select(Some(self.search_matches[prev]));
    }

    fn update_search_matches(&mut self) {
        let query = self.search_query.to_lowercase();
        self.search_matches = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| (self.display_fn)(item).to_lowercase().contains(&query))
            .map(|(i, _)| i)
            .collect();

        if let Some(first) = self.search_matches.first() {
            self.current_match = Some(0);
            self.state.select(Some(*first));
        } else {
            self.current_match = None;
        }
    }

    // Marks

    /// Toggle mark on current item and move down.
    pub fn toggle_mark(&mut self) {
        if let Some(i) = self.state.selected() {
            if !self.marked.remove(&i) {
                self.marked.insert(i);
            }
            self.next();
        }
    }

    /// Toggle all marks: if any are marked, clear all; otherwise mark all.
    pub fn toggle_mark_all(&mut self) {
        if self.marked.is_empty() {
            for i in 0..self.items.len() {
                self.marked.insert(i);
            }
        } else {
            self.marked.clear();
        }
    }

    pub fn marked_indices(&self) -> &BTreeSet<usize> {
        &self.marked
    }

    pub fn marked_items(&self) -> Vec<&T> {
        self.marked
            .iter()
            .filter_map(|&i| self.items.get(i))
            .collect()
    }

    pub fn clear_marks(&mut self) {
        self.marked.clear();
    }

    // Rendering

    /// Render just the list body (no header). Caller handles the header.
    pub fn render_body(&mut self, frame: &mut Frame, area: Rect, theme: &Theme, focused: bool) {
        // -2 for top+bottom borders
        self.page_size = area.height.saturating_sub(2) as usize;

        let query_lower = self.search_query.to_lowercase();
        let list_items: Vec<ListItem> = self
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let text = (self.display_fn)(item);
                let is_marked = self.marked.contains(&i);
                let prefix = if is_marked { "* " } else { "  " };
                let display = format!("{prefix}{text}");
                let style = if is_marked {
                    theme.normal().add_modifier(Modifier::BOLD)
                } else {
                    theme.normal()
                };
                if query_lower.is_empty() {
                    ListItem::new(Span::styled(display, style))
                } else {
                    let line = highlight_search(&display, &query_lower, theme, is_marked);
                    ListItem::new(line)
                }
            })
            .collect();

        let border_style = if focused {
            theme.border_focused()
        } else {
            theme.border()
        };

        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(Theme::BORDER_TYPE)
            .border_style(border_style);

        let list = List::new(list_items)
            .block(block)
            .highlight_style(theme.selected())
            .highlight_symbol("> ")
            .highlight_spacing(HighlightSpacing::Always);

        frame.render_stateful_widget(list, area, &mut self.state);
    }
}

/// Render a tab header line above a bordered block.
///
/// Layout: ` ┌─ Scan ─┬─ Browse ─┐  ...  ftpilot v0.1 ─┐ `
///
/// Active tab label uses `theme.highlight()`, inactive uses
/// `theme.muted()`. Brand has right-side decoration only.
/// All box-drawing chars use `theme.border()` (dim).
pub fn render_header(
    frame: &mut Frame,
    area: Rect,
    tabs: &[(&str, bool)],
    brand: &str,
    theme: &Theme,
) {
    let dim = theme.border();
    let mut spans: Vec<Span> = Vec::new();
    let mut used_width: usize = 0;

    // Leading space + opening: " ┌─ "
    spans.push(Span::raw(" "));
    spans.push(Span::styled("\u{250C}\u{2500} ", dim));
    used_width += 4;

    for (i, &(label, active)) in tabs.iter().enumerate() {
        if i > 0 {
            // T-junction between tabs: " ─┬─ "
            spans.push(Span::styled(" \u{2500}\u{252C}\u{2500} ", dim));
            used_width += 5;
        }

        let label_style = if active {
            theme.highlight()
        } else {
            theme.muted()
        };
        spans.push(Span::styled(label.to_string(), label_style));
        used_width += label.chars().count();
    }

    // Closing: " ─┐"
    spans.push(Span::styled(" \u{2500}\u{2510}", dim));
    used_width += 3;

    // Brand with right-side decoration only: "brand ─┐ " (trailing space)
    let brand_width = if brand.is_empty() {
        0
    } else {
        brand.chars().count() + 4 // brand + " ─┐" + trailing space
    };

    let total = area.width as usize;
    let fill = total.saturating_sub(used_width).saturating_sub(brand_width);

    if fill > 0 {
        spans.push(Span::raw(" ".repeat(fill)));
    }

    if !brand.is_empty() {
        spans.push(Span::styled(brand.to_string(), theme.muted()));
        spans.push(Span::styled(" \u{2500}\u{2510}", dim));
        spans.push(Span::raw(" "));
    }

    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn highlight_search<'a>(text: &str, query: &str, theme: &Theme, bold: bool) -> Line<'a> {
    let text_lower = text.to_lowercase();
    let mut spans = Vec::new();
    let mut last = 0;

    let base_style = if bold {
        theme.normal().add_modifier(Modifier::BOLD)
    } else {
        theme.normal()
    };

    for (start, _) in text_lower.match_indices(query) {
        if start > last {
            spans.push(Span::styled(text[last..start].to_string(), base_style));
        }
        spans.push(Span::styled(
            text[start..start + query.len()].to_string(),
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::UNDERLINED),
        ));
        last = start + query.len();
    }

    if last < text.len() {
        spans.push(Span::styled(text[last..].to_string(), base_style));
    }

    Line::from(spans)
}
