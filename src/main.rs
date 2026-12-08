use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};

use lt::config;

/// Check text with a LanguageTool server, in the terminal.
#[derive(Debug, Parser)]
#[command(name = "lt", version)]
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
    /// Review the errors in a file one by one and write the accepted fixes back
    Check { file: PathBuf },
    /// Read stdin (or the clipboard), review it, print the fixed text to stdout
    Pipe {
        /// Read from and write back to the clipboard instead of stdin/stdout
        #[arg(long)]
        clipboard: bool,
    },
    /// Edit text with live checking
    Edit { file: Option<PathBuf> },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let file_cfg = config::load_file(config::config_path())?;
    let cfg = config::merge(file_cfg, cli.server, cli.language, cli.level, cli.mother_tongue);
    match cli.command {
        Command::Check { file } => anyhow::bail!("check {} ({cfg:?}): not implemented yet", file.display()),
        Command::Pipe { clipboard } => anyhow::bail!("pipe clipboard={clipboard}: not implemented yet"),
        Command::Edit { file } => anyhow::bail!("edit {file:?}: not implemented yet"),
    }
}
