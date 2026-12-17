//! `grammar update`: replace the running binary with the latest GitHub release.
//!
//! The release workflow (.github/workflows/release.yml) publishes `grammar-<target>` and
//! `grammar-<target>.sha256` for every tag vX.Y.Z. The binary is checked against the checksum,
//! written next to the current one and renamed over it, so a failed download never leaves a
//! broken `grammar` behind.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use sha2::{Digest, Sha256};

const LATEST_RELEASE: &str =
    "https://api.github.com/repos/fabienpiette/languagetool-tui/releases/latest";

/// The release asset this build can run, or `None` on a platform no release is built for.
pub fn asset_name() -> Option<&'static str> {
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("grammar-x86_64-unknown-linux-musl")
    } else {
        None
    }
}

#[derive(Debug, Deserialize)]
pub struct Release {
    pub tag_name: String,
    pub assets: Vec<Asset>,
}

#[derive(Debug, Deserialize)]
pub struct Asset {
    pub name: String,
    pub browser_download_url: String,
}

/// `v1.2.3` or `1.2.3` -> (1, 2, 3). Anything else (a pre-release suffix included) is `None`.
pub fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let mut parts = s.strip_prefix('v').unwrap_or(s).split('.');
    let v = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    parts.next().is_none().then_some(v)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Plan {
    UpToDate {
        latest: String,
    },
    Newer {
        latest: String,
        binary_url: String,
        sha_url: String,
    },
}

/// Decide what to do from the current version and the latest release.
pub fn plan(current: &str, release: &Release, asset: &str) -> Result<Plan> {
    let cur = parse_version(current).with_context(|| format!("bad current version {current}"))?;
    let latest = parse_version(&release.tag_name)
        .with_context(|| format!("latest release has a bad tag {}", release.tag_name))?;
    let latest_str = format!("{}.{}.{}", latest.0, latest.1, latest.2);
    if latest <= cur {
        return Ok(Plan::UpToDate { latest: latest_str });
    }
    let url = |name: &str| {
        release
            .assets
            .iter()
            .find(|a| a.name == name)
            .map(|a| a.browser_download_url.clone())
            .with_context(|| format!("release {} has no {name}", release.tag_name))
    };
    Ok(Plan::Newer {
        latest: latest_str,
        binary_url: url(asset)?,
        sha_url: url(&format!("{asset}.sha256"))?,
    })
}

/// Check `bytes` against a `sha256sum` line (`<hex>  <name>`).
pub fn verify(bytes: &[u8], sha_file: &str) -> Result<()> {
    let expected = sha_file
        .split_whitespace()
        .next()
        .context("empty checksum file")?
        .to_ascii_lowercase();
    let actual: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if actual != expected {
        bail!("checksum mismatch: expected {expected}, got {actual}");
    }
    Ok(())
}

/// Write `bytes` next to `exe` and rename it over `exe`. Linux keeps the running program's old
/// inode alive, so replacing it while it runs is fine, and the rename is atomic.
pub fn replace_exe(exe: &Path, bytes: &[u8]) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = exe.parent().context("binary has no parent folder")?;
    let tmp = dir.join(format!(".grammar-update-{}", std::process::id()));
    let write = || -> std::io::Result<()> {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(bytes)?;
        // Explicit, so the umask can't leave the new binary unreadable for other users.
        f.set_permissions(fs::Permissions::from_mode(0o755))?;
        f.sync_all()?;
        fs::rename(&tmp, exe)
    };
    write().map_err(|e| {
        let _ = fs::remove_file(&tmp);
        anyhow::Error::new(e).context(format!("replacing {}", exe.display()))
    })
}

fn client() -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .user_agent(concat!("grammar/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(120))
        .build()?)
}

fn current_exe() -> Result<PathBuf> {
    let exe = std::env::current_exe().context("finding the running binary")?;
    Ok(fs::canonicalize(&exe).unwrap_or(exe))
}

/// `grammar update [--check]`.
pub fn run(check_only: bool) -> Result<()> {
    let current = env!("CARGO_PKG_VERSION");
    let asset = asset_name().context("no release is built for this platform; use make install")?;
    let http = client()?;
    let resp = http
        .get(LATEST_RELEASE)
        .header("Accept", "application/vnd.github+json")
        .send()
        .context("asking GitHub for the latest release")?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        bail!("no release is published yet");
    }
    let release: Release = resp
        .error_for_status()
        .context("asking GitHub for the latest release")?
        .json()
        .context("reading the latest release")?;
    let (latest, binary_url, sha_url) = match plan(current, &release, asset)? {
        Plan::UpToDate { latest } => {
            println!("grammar {current} is up to date (latest release: {latest}).");
            return Ok(());
        }
        Plan::Newer {
            latest,
            binary_url,
            sha_url,
        } => (latest, binary_url, sha_url),
    };
    if check_only {
        println!("grammar {latest} is available (you have {current}). Run `grammar update`.");
        return Ok(());
    }
    let exe = current_exe()?;
    eprintln!("Downloading grammar {latest}…");
    let get = |url: &str| -> Result<Vec<u8>> {
        Ok(http
            .get(url)
            .send()
            .and_then(|r| r.error_for_status())
            .with_context(|| format!("downloading {url}"))?
            .bytes()?
            .to_vec())
    };
    let bytes = get(&binary_url)?;
    let sha = String::from_utf8(get(&sha_url)?).context("checksum file is not text")?;
    verify(&bytes, &sha)?;
    replace_exe(&exe, &bytes)?;
    println!("Updated {} from {current} to {latest}.", exe.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, names: &[&str]) -> Release {
        Release {
            tag_name: tag.into(),
            assets: names
                .iter()
                .map(|n| Asset {
                    name: n.to_string(),
                    browser_download_url: format!("https://dl/{n}"),
                })
                .collect(),
        }
    }

    const A: &str = "grammar-x86_64-unknown-linux-musl";
    const BOTH: &[&str] = &[A, "grammar-x86_64-unknown-linux-musl.sha256"];

    #[test]
    fn versions_compare_as_numbers() {
        assert_eq!(parse_version("v0.10.0"), Some((0, 10, 0)));
        assert_eq!(parse_version("1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version("v1.2"), None);
        assert_eq!(parse_version("v1.2.3-rc1"), None);
        assert_eq!(parse_version("v1.2.3.4"), None);
        assert!(parse_version("v0.10.0") > parse_version("v0.9.9"));
    }

    #[test]
    fn plan_updates_only_to_a_newer_release() {
        let p = plan("0.9.0", &release("v0.10.0", BOTH), A).unwrap();
        assert_eq!(
            p,
            Plan::Newer {
                latest: "0.10.0".into(),
                binary_url: format!("https://dl/{A}"),
                sha_url: format!("https://dl/{A}.sha256"),
            }
        );
        let same = plan("0.10.0", &release("v0.10.0", BOTH), A).unwrap();
        assert_eq!(
            same,
            Plan::UpToDate {
                latest: "0.10.0".into()
            }
        );
        let older = plan("0.11.0", &release("v0.10.0", BOTH), A).unwrap();
        assert_eq!(
            older,
            Plan::UpToDate {
                latest: "0.10.0".into()
            }
        );
    }

    #[test]
    fn plan_refuses_a_release_without_binary_or_checksum() {
        assert!(plan("0.1.0", &release("v0.2.0", &[A]), A).is_err());
        assert!(plan("0.1.0", &release("v0.2.0", &[]), A).is_err());
    }

    #[test]
    fn verify_accepts_the_matching_sha256sum_line_only() {
        // sha256("hello")
        let line = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824  grammar-x\n";
        verify(b"hello", line).unwrap();
        assert!(verify(b"hellO", line).is_err());
        assert!(verify(b"hello", "").is_err());
    }

    #[test]
    fn replace_exe_swaps_the_file_and_leaves_no_temp_file() {
        let dir = std::env::temp_dir().join(format!("grammar-upd-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("grammar");
        fs::write(&exe, b"old").unwrap();
        replace_exe(&exe, b"new").unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&exe).unwrap().permissions().mode() & 0o777,
            0o755
        );
        let names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("grammar")]);
        fs::remove_dir_all(&dir).unwrap();
    }
}
