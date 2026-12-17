use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

use grammar::api::{CheckOptions, CheckResponse, Client};
use grammar::clipboard;
use grammar::config::{self, Config};
use grammar::term::{self, Target};
use grammar::ui::editor::{self, Editor};
use grammar::ui::review::{self, Outcome, ReviewState};
use grammar::worker::Worker;

/// Check text with a LanguageTool server, in the terminal.
#[derive(Debug, Parser)]
#[command(name = "grammar", version)]
struct Cli {
    /// LanguageTool API base URL [default: config file, then http://localhost:8081/v2]
    #[arg(long, global = true, env = "LT_SERVER")]
    server: Option<String>,
    /// Language code (e.g. en-US, fr) or "auto" [default: auto]
    #[arg(short, long, global = true)]
    language: Option<String>,
    /// Rule level: "default" or "picky"
    #[arg(long, global = true)]
    level: Option<String>,
    /// Native language code, enables false-friend rules
    #[arg(long, global = true)]
    mother_tongue: Option<String>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Review the errors in a file one by one and write the accepted fixes back (keeps FILE.bak)
    Check { file: PathBuf },
    /// Read stdin (or the clipboard), review it, print the fixed text to stdout
    Pipe {
        /// Read from and write back to the clipboard instead of stdin/stdout
        #[arg(long)]
        clipboard: bool,
    },
    /// Edit text with live checking
    Edit { file: Option<PathBuf> },
    /// Replace this binary with the latest GitHub release
    Update {
        /// Only say whether a newer release exists
        #[arg(long)]
        check: bool,
    },
    /// Internal: serve stdin on the clipboard until something else replaces it
    #[command(name = "__clip-serve", hide = true)]
    ClipServe,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    // Before the config is read: a broken config file must not stop an update.
    match cli.command {
        Command::Update { check } => return grammar::update::run(check),
        Command::ClipServe => return clipboard::serve_stdin(),
        _ => {}
    }
    let file_cfg = config::load_file(config::config_path())?;
    let cfg = config::merge(
        file_cfg,
        cli.server,
        cli.language,
        cli.level,
        cli.mother_tongue,
    );
    match cli.command {
        Command::Check { file } => cmd_check(&cfg, &file),
        Command::Pipe { clipboard } => cmd_pipe(&cfg, clipboard),
        Command::Edit { file } => cmd_edit(&cfg, file),
        Command::Update { .. } | Command::ClipServe => unreachable!("handled above"),
    }
}

fn options(cfg: &Config) -> CheckOptions {
    CheckOptions {
        language: cfg.language.clone(),
        level: cfg.level.clone(),
        mother_tongue: cfg.mother_tongue.clone(),
        disabled_rules: cfg.disabled_rules.clone(),
    }
}

fn check_text(cfg: &Config, text: &str) -> Result<CheckResponse> {
    Client::new(cfg.server.clone())
        .check(text, &options(cfg))
        .with_context(|| format!("checking with {}", cfg.server))
}

/// Run the review screen on `target`, always restoring the terminal.
fn review_on(target: Target, state: ReviewState) -> Result<Outcome> {
    let mut tui = term::init(target)?;
    let outcome = review::run(&mut tui, state);
    term::restore()?;
    outcome
}

fn cmd_check(cfg: &Config, file: &Path) -> Result<()> {
    let text =
        std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    eprintln!("Checking {} with {}…", file.display(), cfg.server);
    let check = check_text(cfg, &text)?;
    if check.matches.is_empty() {
        eprintln!("No issues found.");
        return Ok(());
    }
    let title = file.display().to_string();
    match review_on(Target::Stdout, ReviewState::new(title, text.clone(), check))? {
        Outcome::Apply(new) if new != text => {
            let mut bak = file.as_os_str().to_owned();
            bak.push(".bak");
            std::fs::copy(file, &bak)
                .with_context(|| format!("backing up to {}", Path::new(&bak).display()))?;
            std::fs::write(file, &new).with_context(|| format!("writing {}", file.display()))?;
            eprintln!(
                "Wrote {} (backup: {}).",
                file.display(),
                Path::new(&bak).display()
            );
        }
        Outcome::Apply(_) => eprintln!("No fixes accepted; {} unchanged.", file.display()),
        Outcome::Cancel => eprintln!("Cancelled; {} unchanged.", file.display()),
    }
    Ok(())
}

fn cmd_edit(cfg: &Config, file: Option<PathBuf>) -> Result<()> {
    let text = match &file {
        Some(p) if p.exists() => {
            std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display()))?
        }
        _ => String::new(),
    };
    let worker = Worker::spawn(Client::new(cfg.server.clone()), options(cfg));
    let mut tui = term::init(Target::Stdout)?;
    let result = editor::run(&mut tui, Editor::new(&text, file), &worker);
    term::restore()?;
    let text = result?;
    // Copy what was on screen, saved or not, so nothing typed is lost. Never an error exit.
    if cfg.copy_on_quit && !text.is_empty() {
        match clipboard::copy(&text) {
            Ok(()) => eprintln!("Text copied to the clipboard."),
            Err(e) => eprintln!("grammar: could not copy the text: {e:#}"),
        }
    }
    Ok(())
}

fn cmd_pipe(cfg: &Config, use_clipboard: bool) -> Result<()> {
    let text = if use_clipboard {
        clipboard::paste()?
    } else {
        let mut s = String::new();
        std::io::stdin()
            .read_to_string(&mut s)
            .context("reading stdin")?;
        s
    };
    // Whatever happens below, the original text must come out (a filter that prints nothing
    // would wipe the buffer in `:%!grammar pipe`).
    let output = match pipe_review(cfg, &text, use_clipboard) {
        Ok(out) => out,
        Err(e) => {
            eprintln!("grammar: {e:#}");
            text.clone()
        }
    };
    if use_clipboard {
        if output != text {
            clipboard::copy(&output)?;
            eprintln!("Fixed text copied to the clipboard.");
        }
    } else {
        let mut out = std::io::stdout().lock();
        out.write_all(output.as_bytes())?;
        out.flush()?;
    }
    Ok(())
}

fn pipe_review(cfg: &Config, text: &str, use_clipboard: bool) -> Result<String> {
    let check = check_text(cfg, text)?;
    if check.matches.is_empty() {
        return Ok(text.to_string());
    }
    let title = if use_clipboard { "clipboard" } else { "stdin" };
    // Draw on /dev/tty when stdout is the data stream; the clipboard mode can use stdout.
    let target = if use_clipboard {
        Target::Stdout
    } else {
        Target::Tty
    };
    Ok(
        match review_on(target, ReviewState::new(title, text.to_string(), check))? {
            Outcome::Apply(new) => new,
            Outcome::Cancel => text.to_string(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn clipboard_helper_subcommand_exists() {
        // clipboard::copy re-runs this binary with SERVE_ARG; the name in #[command] must match.
        assert!(
            Cli::command()
                .find_subcommand(clipboard::SERVE_ARG)
                .is_some()
        );
    }
}
