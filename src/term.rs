//! Terminal setup and teardown.
//!
//! `check` and `edit` draw on stdout. `pipe` reads stdin and writes the result to stdout, so it
//! must draw on `/dev/tty` instead. Teardown must also run on panic, or the user's shell is left
//! in raw mode on the alternate screen.

use std::io::Write;
use std::sync::{Mutex, Once};

use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::ExecutableCommand;
use ratatui::crossterm::cursor::Show;
use ratatui::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};

/// Where the TUI draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Stdout,
    Tty,
}

pub type Tui = Terminal<CrosstermBackend<Box<dyn std::io::Write + Send>>>;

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

    let mut terminal = match Terminal::new(CrosstermBackend::new(writer)) {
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
    fn restore_is_harmless_without_init_and_when_repeated() {
        restore().expect("first restore without init");
        restore().expect("second restore without init");
    }
}
