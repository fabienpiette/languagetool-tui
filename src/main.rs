use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

use grammar::api::{CheckOptions, CheckResponse, Client};
use grammar::config::{self, Config};
use grammar::term::{self, Target};
use grammar::ui::editor::{self, Editor};
use grammar::ui::review::{self, Outcome, ReviewState};
use grammar::worker::Worker;

/// Check text with a LanguageTool server, in the terminal.
#[derive(Debug, Parser)]
#[command(name = "grammar", version)]
struct Cli {
    /// LanguageTool API base URL [default: config file, then http://192.168.1.19:1279/v2]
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
    /// Internal: serve stdin on the clipboard until something else replaces it
    #[command(name = "__clip-serve", hide = true)]
    ClipServe,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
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
        Command::ClipServe => clip_serve(),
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
    result
}

fn cmd_pipe(cfg: &Config, clipboard: bool) -> Result<()> {
    let text = if clipboard {
        arboard::Clipboard::new()?
            .get_text()
            .context("reading the clipboard")?
    } else {
        let mut s = String::new();
        std::io::stdin()
            .read_to_string(&mut s)
            .context("reading stdin")?;
        s
    };
    // Whatever happens below, the original text must come out (a filter that prints nothing
    // would wipe the buffer in `:%!grammar pipe`).
    let output = match pipe_review(cfg, &text, clipboard) {
        Ok(out) => out,
        Err(e) => {
            eprintln!("grammar: {e:#}");
            text.clone()
        }
    };
    if clipboard {
        if output != text {
            spawn_clip_server(&output)?;
            eprintln!("Fixed text copied to the clipboard.");
        }
    } else {
        let mut out = std::io::stdout().lock();
        out.write_all(output.as_bytes())?;
        out.flush()?;
    }
    Ok(())
}

fn pipe_review(cfg: &Config, text: &str, clipboard: bool) -> Result<String> {
    let check = check_text(cfg, text)?;
    if check.matches.is_empty() {
        return Ok(text.to_string());
    }
    let title = if clipboard { "clipboard" } else { "stdin" };
    // Draw on /dev/tty when stdout is the data stream; the clipboard mode can use stdout.
    let target = if clipboard {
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

/// X11/Wayland clipboards are served by the process that set them, so the text would vanish when
/// `grammar` exits. Hand it to a detached copy of ourselves that serves it until replaced.
fn spawn_clip_server(text: &str) -> Result<()> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let mut child = Command::new(std::env::current_exe()?)
        .arg("__clip-serve")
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
        .write_all(text.as_bytes())?;
    Ok(())
}

fn clip_serve() -> Result<()> {
    use arboard::SetExtLinux;
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text)?;
    arboard::Clipboard::new()?.set().wait().text(text)?;
    Ok(())
}
