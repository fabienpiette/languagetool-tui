//! Terminal setup and teardown.
//!
//! `check` and `edit` draw on stdout. `pipe` reads stdin and writes the result to stdout, so it
//! must draw on `/dev/tty` instead. Teardown must also run on panic, or the user's shell is left
//! in raw mode on the alternate screen.

use std::io::Write;
use std::sync::{Mutex, Once};

use ratatui::Terminal;
use ratatui::backend::{Backend, ClearType, CrosstermBackend, WindowSize};
use ratatui::buffer::Cell;
use ratatui::crossterm::ExecutableCommand;
use ratatui::crossterm::cursor::Show;
use ratatui::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::layout::{Position, Size};

/// Where the TUI draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Stdout,
    Tty,
}

pub type Tui = Terminal<NoCursorQuery<CrosstermBackend<Box<dyn std::io::Write + Send>>>>;

/// Backend wrapper that never asks the terminal where the cursor is.
///
/// `crossterm::cursor::position()` always writes its `ESC[6n` query to **stdout**, whatever
/// writer the backend draws on. In `grammar pipe`, stdout is the data stream, so the query would end
/// up in the output (and the answer never arrives). ratatui asks in `Terminal::clear`, which also
/// runs on every resize. On a fullscreen alternate screen the origin is a correct answer.
pub struct NoCursorQuery<B>(pub B);

impl<B: Backend> Backend for NoCursorQuery<B> {
    type Error = B::Error;

    fn draw<'a, I>(&mut self, content: I) -> Result<(), Self::Error>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        self.0.draw(content)
    }
    fn hide_cursor(&mut self) -> Result<(), Self::Error> {
        self.0.hide_cursor()
    }
    fn show_cursor(&mut self) -> Result<(), Self::Error> {
        self.0.show_cursor()
    }
    fn get_cursor_position(&mut self) -> Result<Position, Self::Error> {
        Ok(Position::ORIGIN)
    }
    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> Result<(), Self::Error> {
        self.0.set_cursor_position(position)
    }
    fn clear(&mut self) -> Result<(), Self::Error> {
        self.0.clear()
    }
    fn clear_region(&mut self, clear_type: ClearType) -> Result<(), Self::Error> {
        self.0.clear_region(clear_type)
    }
    fn size(&self) -> Result<Size, Self::Error> {
        self.0.size()
    }
    fn window_size(&mut self) -> Result<WindowSize, Self::Error> {
        self.0.window_size()
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.0.flush()
    }
}

/// The target set by the last successful [`init`], used by [`restore`]. Cleared by `restore`.
static TARGET: Mutex<Option<Target>> = Mutex::new(None);
static HOOK: Once = Once::new();

fn open_writer(target: Target) -> std::io::Result<Box<dyn Write + Send>> {
    Ok(match target {
        Target::Stdout => Box::new(std::io::stdout()),
        Target::Tty => Box::new(
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open("/dev/tty")?,
        ),
    })
}

fn lock_target() -> std::sync::MutexGuard<'static, Option<Target>> {
    TARGET
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Enter raw mode + alternate screen on `target` and install a panic hook that restores it.
pub fn init(target: Target) -> anyhow::Result<Tui> {
    HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let _ = restore();
            previous(info);
        }));
    });

    let mut writer = open_writer(target)?;
    enable_raw_mode()?;
    if let Err(e) = writer.execute(EnterAlternateScreen) {
        let _ = restore();
        return Err(e.into());
    }
    *lock_target() = Some(target);

    let mut terminal = match Terminal::new(NoCursorQuery(CrosstermBackend::new(writer))) {
        Ok(t) => t,
        Err(e) => {
            let _ = restore();
            return Err(e.into());
        }
    };
    if let Err(e) = terminal.clear() {
        let _ = restore();
        return Err(e.into());
    }
    Ok(terminal)
}

/// Leave raw mode and the alternate screen. Safe to call twice.
///
/// Raw mode is always disabled (a no-op when it is not enabled). The alternate screen is left on
/// the writer that [`init`] used, and only once: the target is cleared afterwards. Errors from
/// leaving the alternate screen are ignored, so the raw-mode result is what gets reported.
pub fn restore() -> anyhow::Result<()> {
    let raw = disable_raw_mode();
    let target = lock_target().take();
    if let Some(Ok(mut writer)) = target.map(open_writer) {
        let _ = writer.execute(LeaveAlternateScreen);
        let _ = writer.execute(Show);
        let _ = writer.flush();
    }
    raw?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_and_resize_never_query_the_real_cursor() {
        use ratatui::backend::TestBackend;
        let mut inner = TestBackend::new(10, 4);
        inner.set_cursor_position(Position::new(7, 3)).unwrap();
        let mut term = Terminal::new(NoCursorQuery(inner)).unwrap();
        // Both paths call get_cursor_position; the wrapper answers without asking the backend.
        term.clear().unwrap();
        term.resize(ratatui::layout::Rect::new(0, 0, 8, 3)).unwrap();
        assert_eq!(term.get_cursor_position().unwrap(), Position::ORIGIN);
    }

    #[test]
    fn restore_is_harmless_without_init_and_when_repeated() {
        restore().expect("first restore without init");
        restore().expect("second restore without init");
    }
}
