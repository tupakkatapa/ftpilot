use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Quit,
    Up,
    Down,
    Select,
    Back,
    BackAll,
    Top,
    Bottom,
    PageUp,
    PageDown,
    FullPageUp,
    FullPageDown,
    Search,
    SearchNext,
    SearchPrev,
    Yank,
    Help,
    Refresh,
    Download,
    Open,
    ToggleScan,
    ToggleMark,
    ToggleMarkAll,
    Char(char),
    None,
}

pub struct KeyHandler;

impl KeyHandler {
    #[must_use]
    pub fn parse(key: KeyEvent) -> Action {
        match (key.code, key.modifiers) {
            (KeyCode::Char('c'), KeyModifiers::CONTROL) | (KeyCode::Char('q'), _) => Action::Quit,

            // Navigation
            (KeyCode::Char('j') | KeyCode::Down, _) => Action::Down,
            (KeyCode::Char('k') | KeyCode::Up, _) => Action::Up,
            (KeyCode::Char('l') | KeyCode::Enter | KeyCode::Right, _) => Action::Select,
            (KeyCode::Char('h') | KeyCode::Left, _) => Action::Back,
            (KeyCode::Esc | KeyCode::Backspace, _) => Action::BackAll,

            // Jump
            (KeyCode::Char('g') | KeyCode::Home, _) => Action::Top,
            (KeyCode::Char('G') | KeyCode::End, _) => Action::Bottom,
            (KeyCode::Char('u'), KeyModifiers::CONTROL) => Action::PageUp,
            (KeyCode::Char('d'), KeyModifiers::CONTROL) => Action::PageDown,
            (KeyCode::Char('b'), KeyModifiers::CONTROL) | (KeyCode::PageUp, _) => {
                Action::FullPageUp
            }
            (KeyCode::Char('f'), KeyModifiers::CONTROL) | (KeyCode::PageDown, _) => {
                Action::FullPageDown
            }

            // Search
            (KeyCode::Char('/'), _) => Action::Search,
            (KeyCode::Char('n'), _) => Action::SearchNext,
            (KeyCode::Char('N'), _) => Action::SearchPrev,

            // Marks
            (KeyCode::Char('v'), _) => Action::ToggleMark,
            (KeyCode::Char('V'), _) => Action::ToggleMarkAll,

            // Actions
            (KeyCode::Char('y'), _) => Action::Yank,
            (KeyCode::Char('?'), _) => Action::Help,
            (KeyCode::Char('r'), _) => Action::Refresh,
            (KeyCode::Char('s' | ' '), _) => Action::ToggleScan,
            (KeyCode::Char('D'), _) => Action::Download,
            (KeyCode::Char('o'), _) => Action::Open,

            // Pass-through
            (KeyCode::Char(c), _) => Action::Char(c),
            _ => Action::None,
        }
    }

    #[must_use]
    pub fn parse_input_mode(key: KeyEvent) -> Action {
        match (key.code, key.modifiers) {
            (KeyCode::Char('c'), KeyModifiers::CONTROL) => Action::Quit,
            (KeyCode::Esc | KeyCode::Backspace, _) => Action::Back,
            (KeyCode::Enter, _) => Action::Select,
            (KeyCode::Char(c), _) => Action::Char(c),
            _ => Action::None,
        }
    }
}
