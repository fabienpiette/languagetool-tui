//! `grammar update`: replace the running binary with the latest GitHub release.
//!
//! The release workflow (.github/workflows/release.yml) publishes `grammar-<target>` and its
//! minisign signature `grammar-<target>.minisig` for every tag vX.Y.Z. The signature is checked
//! against the public key compiled into this binary (`minisign.pub`), and its trusted comment
//! must name exactly that tag and file, so neither a tampered binary nor an older signed one can
//! be installed. The binary is then written next to the current one and renamed over it, so a
//! failed download never leaves a broken `grammar` behind.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use minisign_verify::{PublicKey, Signature};
use serde::Deserialize;

const LATEST_RELEASE: &str =
    "https://api.github.com/repos/fabienpiette/languagetool-tui/releases/latest";

/// The public half of the key the release workflow signs with.
const PUBLIC_KEY: &str = include_str!("../minisign.pub");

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
        tag: String,
        binary_url: String,
        sig_url: String,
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
        tag: release.tag_name.clone(),
        binary_url: url(asset)?,
        sig_url: url(&format!("{asset}.minisig"))?,
    })
}

/// Check that `sig` (a `.minisig` file) is a valid signature of `bytes` by `public_key`, and that
/// its trusted comment is `grammar <tag> <asset>`, as the release workflow writes it.
pub fn verify_signature(
    public_key: &str,
    bytes: &[u8],
    sig: &str,
    tag: &str,
    asset: &str,
) -> Result<()> {
    let key = PublicKey::decode(public_key).context("bad public key")?;
    let sig = Signature::decode(sig).context("bad signature file")?;
    key.verify(bytes, &sig, false)
        .context("the signature does not match: the download may have been tampered with")?;
    let expected = format!("grammar {tag} {asset}");
    if sig.trusted_comment() != expected {
        bail!(
            "the signature is for \"{}\", not \"{expected}\"",
            sig.trusted_comment()
        );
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
    let (latest, tag, binary_url, sig_url) = match plan(current, &release, asset)? {
        Plan::UpToDate { latest } => {
            println!("grammar {current} is up to date (latest release: {latest}).");
            return Ok(());
        }
        Plan::Newer {
            latest,
            tag,
            binary_url,
            sig_url,
        } => (latest, tag, binary_url, sig_url),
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
    let sig = String::from_utf8(get(&sig_url)?).context("signature file is not text")?;
    verify_signature(PUBLIC_KEY, &bytes, &sig, &tag, asset)?;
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
    const BOTH: &[&str] = &[A, "grammar-x86_64-unknown-linux-musl.minisig"];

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
                tag: "v0.10.0".into(),
                binary_url: format!("https://dl/{A}"),
                sig_url: format!("https://dl/{A}.minisig"),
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
    fn plan_refuses_a_release_without_binary_or_signature() {
        assert!(plan("0.1.0", &release("v0.2.0", &[A]), A).is_err());
        assert!(plan("0.1.0", &release("v0.2.0", &[]), A).is_err());
    }

    #[test]
    fn plan_refuses_a_release_signed_the_old_way() {
        // v0.2.0 and earlier published a .sha256 and no signature.
        let old = release("v0.2.0", &[A, "grammar-x86_64-unknown-linux-musl.sha256"]);
        let err = plan("0.1.0", &old, A).unwrap_err().to_string();
        assert!(err.contains(".minisig"), "{err}");
    }

    /// Made by the release workflow's command with the real key (`minisign.pub`): the bytes
    /// `fake binary\n`, signed for v0.2.1.
    const SIGNED: &[u8] = b"fake binary\n";
    const SIG: &str = "untrusted comment: signature from minisign secret key
RUQl2wl+QCPTHCRxswviJn85Sc/voxWui5kh0+pT9k9WzQ3sGL6LLE2fwIWj8NJBjk5y3RYsPK4B3qIlJDTVtkr5rp5YxOcZMww=
trusted comment: grammar v0.2.1 grammar-x86_64-unknown-linux-musl
W2IcDOuHPWQSEo0hGcu4ROVV5llUPK4zwQTpRf7BPDNJbLZozJFFF/unHIr87YF/087ZmJdBsZqjqiyeWUDzAA==
";

    #[test]
    fn signature_of_the_release_key_verifies() {
        verify_signature(PUBLIC_KEY, SIGNED, SIG, "v0.2.1", A).unwrap();
    }

    #[test]
    fn signature_rejects_tampered_bytes() {
        let err = verify_signature(PUBLIC_KEY, b"fake binarY\n", SIG, "v0.2.1", A).unwrap_err();
        assert!(err.to_string().contains("does not match"), "{err:#}");
    }

    #[test]
    fn signature_rejects_an_older_binary_served_as_a_newer_release() {
        let err = verify_signature(PUBLIC_KEY, SIGNED, SIG, "v0.3.0", A).unwrap_err();
        assert!(err.to_string().contains("not \"grammar v0.3.0"), "{err:#}");
        assert!(verify_signature(PUBLIC_KEY, SIGNED, SIG, "v0.2.1", "grammar-other").is_err());
    }

    #[test]
    fn signature_rejects_another_key_and_garbage() {
        // A valid key that did not sign SIG.
        let other = "untrusted comment: minisign public key\nRWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3\n";
        assert!(verify_signature(other, SIGNED, SIG, "v0.2.1", A).is_err());
        assert!(verify_signature(PUBLIC_KEY, SIGNED, "not a signature", "v0.2.1", A).is_err());
        // The comment is signed too: editing it breaks the signature.
        let edited = SIG.replace("v0.2.1", "v0.3.0");
        assert!(verify_signature(PUBLIC_KEY, SIGNED, &edited, "v0.3.0", A).is_err());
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
