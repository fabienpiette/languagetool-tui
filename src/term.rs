//! Terminal setup and teardown.
//!
//! `check` and `edit` draw on stdout. `pipe` reads stdin and writes the result to stdout, so it
//! must draw on `/dev/tty` instead. Teardown must also run on panic, or the user's shell is left
//! in raw mode on the alternate screen.

use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

/// Where the TUI draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Stdout,
    Tty,
}

pub type Tui = Terminal<CrosstermBackend<Box<dyn std::io::Write + Send>>>;

/// Enter raw mode + alternate screen on `target` and install a panic hook that restores it.
pub fn init(target: Target) -> anyhow::Result<Tui> {
    let _ = target;
    todo!("step 3")
}

/// Leave raw mode and the alternate screen. Safe to call twice.
pub fn restore() -> anyhow::Result<()> {
    todo!("step 3")
}
