//! System clipboard.
//!
//! On X11 and Wayland the clipboard is served by the process that set it: the text vanishes when
//! that process exits, unless a clipboard manager took a copy. So [`copy`] hands the text to a
//! detached `grammar __clip-serve`, which serves it with arboard's `wait()` until something else
//! is copied, then exits. A later [`copy`] replaces the previous helper the same way.

use std::io::{Read, Write};

use anyhow::{Context, Result};

/// The hidden subcommand that runs [`serve_stdin`].
pub const SERVE_ARG: &str = "__clip-serve";

/// Put `text` on the clipboard so that it stays there after `grammar` exits.
pub fn copy(text: &str) -> Result<()> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    // Fail here, with a message, when there is no clipboard at all (no display, over SSH...):
    // the helper's own errors go nowhere.
    arboard::Clipboard::new().context("no clipboard available")?;
    let mut child = Command::new(std::env::current_exe()?)
        .arg(SERVE_ARG)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .context("starting the clipboard helper")?;
    child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(text.as_bytes())
        .context("sending the text to the clipboard helper")?;
    Ok(())
}

/// Read the clipboard's text.
pub fn paste() -> Result<String> {
    arboard::Clipboard::new()
        .context("no clipboard available")?
        .get_text()
        .context("reading the clipboard")
}

/// Body of `grammar __clip-serve`: serve stdin on the clipboard until replaced.
pub fn serve_stdin() -> Result<()> {
    use arboard::SetExtLinux;
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text)?;
    arboard::Clipboard::new()?.set().wait().text(text)?;
    Ok(())
}
