use std::io;

use crossterm::event::{self, Event, KeyEventKind};
use crossterm::execute;
use crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen, SetTitle};
use ratatui::Frame;
use ratatui::prelude::CrosstermBackend;

use super::keys::KeyHandler;

pub type AppResult<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub trait App {
    fn handle_action(&mut self, action: super::Action) -> AppResult<bool>;
    fn render(&mut self, frame: &mut Frame);

    fn tick(&mut self) -> AppResult<()> {
        Ok(())
    }

    fn input_mode(&self) -> bool {
        false
    }
}

/// Run the TUI event loop with the given app.
///
/// # Errors
/// Returns an error if terminal setup or event polling fails.
pub fn run(mut app: impl App) -> AppResult<()> {
    terminal::enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, SetTitle("ftpilot"))?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = ratatui::Terminal::new(backend)?;

    let result = run_loop(&mut terminal, &mut app);

    terminal::disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    result
}

fn run_loop(
    terminal: &mut ratatui::Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut impl App,
) -> AppResult<()> {
    loop {
        terminal.draw(|frame| app.render(frame))?;

        if event::poll(std::time::Duration::from_millis(100))?
            && let Event::Key(key) = event::read()?
        {
            if key.kind != KeyEventKind::Press {
                continue;
            }
            let action = if app.input_mode() {
                KeyHandler::parse_input_mode(key)
            } else {
                KeyHandler::parse(key)
            };
            if !app.handle_action(action)? {
                return Ok(());
            }
        }

        app.tick()?;
    }
}
