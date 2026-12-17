use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::Deserialize;

/// LanguageTool's standard self-hosted port. Point `server` in the config file elsewhere.
pub const DEFAULT_SERVER: &str = "http://localhost:8081/v2";

/// Settings from `~/.config/grammar/config.toml`. Every field is optional; CLI flags win.
#[derive(Debug, Default, Clone, Deserialize, PartialEq)]
#[serde(default, rename_all = "snake_case")]
pub struct FileConfig {
    pub server: Option<String>,
    pub language: Option<String>,
    pub level: Option<String>,
    pub mother_tongue: Option<String>,
    pub disabled_rules: Vec<String>,
    /// Copy the editor's text to the clipboard on quit (default: true).
    pub copy_on_quit: Option<bool>,
}

/// The effective settings after merging the file with CLI flags.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub server: String,
    pub language: String,
    pub level: Option<String>,
    pub mother_tongue: Option<String>,
    pub disabled_rules: Vec<String>,
    pub copy_on_quit: bool,
}

pub fn config_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "grammar").map(|d| d.config_dir().join("config.toml"))
}

pub fn load_file(path: Option<PathBuf>) -> Result<FileConfig> {
    let Some(path) = path else {
        return Ok(FileConfig::default());
    };
    match std::fs::read_to_string(&path) {
        Ok(s) => toml::from_str(&s).with_context(|| format!("parsing {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(FileConfig::default()),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// CLI values override file values; then built-in defaults apply.
pub fn merge(
    file: FileConfig,
    server: Option<String>,
    language: Option<String>,
    level: Option<String>,
    mother_tongue: Option<String>,
) -> Config {
    Config {
        server: server
            .or(file.server)
            .unwrap_or_else(|| DEFAULT_SERVER.to_string())
            .trim_end_matches('/')
            .to_string(),
        language: language
            .or(file.language)
            .unwrap_or_else(|| "auto".to_string()),
        level: level.or(file.level),
        mother_tongue: mother_tongue.or(file.mother_tongue),
        disabled_rules: file.disabled_rules,
        copy_on_quit: file.copy_on_quit.unwrap_or(true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_overrides_file_and_defaults_apply() {
        let file: FileConfig = toml::from_str(
            "server = \"http://h/v2/\"\nlanguage = \"fr\"\ndisabled_rules = [\"X\"]",
        )
        .unwrap();
        let c = merge(file.clone(), None, Some("de-DE".into()), None, None);
        assert_eq!(c.server, "http://h/v2");
        assert_eq!(c.language, "de-DE");
        assert_eq!(c.disabled_rules, vec!["X".to_string()]);

        let d = merge(FileConfig::default(), None, None, None, None);
        assert_eq!(d.server, DEFAULT_SERVER);
        assert_eq!(d.language, "auto");
        assert!(d.copy_on_quit, "copy on quit is on by default");
        let off: FileConfig = toml::from_str("copy_on_quit = false").unwrap();
        assert!(!merge(off, None, None, None, None).copy_on_quit);
    }

    #[test]
    fn missing_file_is_default() {
        let c = load_file(Some(PathBuf::from("/nonexistent/grammar/config.toml"))).unwrap();
        assert_eq!(c, FileConfig::default());
    }
}
