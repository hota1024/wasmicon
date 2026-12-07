//! The firmware installed on this machine (docs/firmware-manager.md §11,
//! docs/TODO.md §8-7): `~/.wasmicon/firmware/<version>/`, one directory per
//! release with its `manifest.toml` and the files installed from it.
//!
//! `WASMICON_HOME` replaces `~/.wasmicon`, and `WASMICON_FW_SOURCE` replaces
//! the GitHub release URL with another base URL or a local directory (a
//! release laid out flat, as `fw release-build` and `fw manifest` leave
//! it), so tests run without the network or the real home.

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::manifest::{Build, Manifest};

/// Where releases are downloaded from: `<base>/v<version>/<file>`.
pub const RELEASES: &str = "https://github.com/hota1024/wasmicon/releases/download";

/// The store root, `~/.wasmicon/firmware`.
///
/// # Errors
/// When neither `WASMICON_HOME` nor `HOME` is set.
pub fn root() -> Result<PathBuf> {
    if let Some(h) = std::env::var_os("WASMICON_HOME") {
        return Ok(PathBuf::from(h).join("firmware"));
    }
    let home = std::env::var_os("HOME").context("HOME is not set; set WASMICON_HOME")?;
    Ok(PathBuf::from(home).join(".wasmicon").join("firmware"))
}

/// Checks that a version can be a directory name and a release tag.
///
/// # Errors
/// When it holds anything but a build name's characters.
pub fn check_version(v: &str) -> Result<()> {
    if v.is_empty()
        || v.len() > 31
        || v.starts_with('.')
        || !v
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
    {
        bail!("`{v}` is not a firmware version (1 to 31 of A-Z a-z 0-9 + - .)");
    }
    Ok(())
}

/// Fetches `name` of release `version` into `dest`: from a local directory
/// when `WASMICON_FW_SOURCE` names one, else over HTTPS with `curl`.
fn fetch(version: &str, name: &str, dest: &Path) -> Result<()> {
    let source = std::env::var("WASMICON_FW_SOURCE").ok();
    if let Some(dir) = source.as_deref().filter(|s| !s.contains("://")) {
        std::fs::copy(Path::new(dir).join(name), dest)
            .with_context(|| format!("cannot copy `{name}` from `{dir}`"))?;
        return Ok(());
    }
    let base = source.as_deref().unwrap_or(RELEASES);
    let url = format!("{base}/v{version}/{name}");
    let ok = Command::new("curl")
        .args(["-fsSL", "--retry", "2", "-o"])
        .arg(dest)
        .arg(&url)
        .status()
        .context("cannot start curl (run `wasmicon doctor`)")?
        .success();
    if !ok {
        bail!("cannot download `{url}`");
    }
    Ok(())
}

/// The installed manifest of `version`, if any.
///
/// # Errors
/// When it exists but cannot be read.
pub fn manifest(version: &str) -> Result<Option<Manifest>> {
    let path = root()?.join(version).join("manifest.toml");
    if !path.exists() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("cannot read `{}`", path.display()))?;
    Manifest::parse(&text).map(Some)
}

/// The path of an installed build's file, if it is installed and its
/// SHA-256 still matches the manifest.
///
/// # Errors
/// When the file is there but differs from the manifest.
pub fn installed(version: &str, b: &Build) -> Result<Option<PathBuf>> {
    let path = root()?.join(version).join(&b.entry.file);
    if !path.exists() {
        return Ok(None);
    }
    let got = super::sha256_file(&path)?;
    if got != b.entry.sha256 {
        bail!(
            "`{}` does not match its manifest (sha256 {got}, want {}); install it again",
            path.display(),
            b.entry.sha256
        );
    }
    Ok(Some(path))
}

/// Installs the builds of `version` that `pick` selects: fetches the
/// manifest, then each file, checking its SHA-256 before it is kept.
/// Returns the builds installed.
///
/// # Errors
/// When a download fails, a file does not match, or nothing is selected.
pub fn install(version: &str, pick: impl Fn(&Build) -> bool) -> Result<Vec<Build>> {
    check_version(version)?;
    let dir = root()?.join(version);
    std::fs::create_dir_all(&dir).with_context(|| format!("cannot create `{}`", dir.display()))?;
    let tmp = dir.join("manifest.toml.part");
    fetch(version, "manifest.toml", &tmp)?;
    let text = std::fs::read_to_string(&tmp)?;
    let m = Manifest::parse(&text)?;
    if m.version != version {
        bail!("the manifest of v{version} is for {}", m.version);
    }
    std::fs::rename(&tmp, dir.join("manifest.toml"))?;
    let chosen: Vec<Build> = m.builds.iter().filter(|b| pick(b)).cloned().collect();
    if chosen.is_empty() {
        bail!("release {version} has no build that matches");
    }
    for b in &chosen {
        if installed(version, b).ok().flatten().is_some() {
            continue;
        }
        let part = dir.join(format!("{}.part", b.entry.file));
        fetch(version, &b.entry.file, &part)?;
        let got = super::sha256_file(&part)?;
        if got != b.entry.sha256 {
            let _ = std::fs::remove_file(&part);
            bail!(
                "`{}` does not match the manifest (sha256 {got}, want {}); not installed",
                b.entry.file,
                b.entry.sha256
            );
        }
        std::fs::rename(&part, dir.join(&b.entry.file))?;
    }
    Ok(chosen)
}

/// Adds a build made on this machine (`fw build`) to the store: copies
/// `file` in as the build's file and adds the build to the manifest of
/// `version`, replacing a build of the same ID. One version holds every
/// profile and variant built from the same commit and backends. Both are
/// written to a `.part` file first and renamed, so a failure leaves the
/// store as it was. Returns the stored file.
///
/// # Errors
/// When the store cannot be written, or a manifest of `version` is there
/// but cannot be read or is of another version.
pub fn add(version: &str, b: Build, file: &Path) -> Result<PathBuf> {
    check_version(version)?;
    let dir = root()?.join(version);
    std::fs::create_dir_all(&dir).with_context(|| format!("cannot create `{}`", dir.display()))?;
    let mut m = match manifest(version)? {
        Some(m) if m.version != version => {
            bail!("the manifest in `{}` is for `{}`", dir.display(), m.version)
        }
        Some(m) => m,
        None => Manifest {
            format: super::manifest::FORMAT,
            version: version.to_string(),
            builds: Vec::new(),
        },
    };
    let dest = dir.join(&b.entry.file);
    let part = dir.join(format!("{}.part", b.entry.file));
    std::fs::copy(file, &part).with_context(|| format!("cannot copy `{}`", file.display()))?;
    std::fs::rename(&part, &dest)?;
    m.builds.retain(|x| x.entry.id != b.entry.id);
    m.builds.push(b);
    m.builds.sort_by(|x, y| x.entry.id.cmp(&y.entry.id));
    let text = toml::to_string(&m)?;
    // Checked as a reader checks it before it replaces the old one.
    Manifest::parse(&text)?;
    let part = dir.join("manifest.toml.part");
    std::fs::write(&part, text).with_context(|| format!("cannot write `{}`", part.display()))?;
    std::fs::rename(&part, dir.join("manifest.toml"))?;
    Ok(dest)
}

/// Every installed build, as `(version, build, file)`, sorted by ID.
///
/// # Errors
/// When the store cannot be read.
pub fn list() -> Result<Vec<(String, Build, PathBuf)>> {
    let root = root()?;
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(&root) else {
        return Ok(out);
    };
    for e in entries.flatten() {
        let version = e.file_name().to_string_lossy().into_owned();
        let Some(m) = manifest(&version)? else {
            continue;
        };
        for b in m.builds {
            let path = root.join(&version).join(&b.entry.file);
            if path.exists() {
                out.push((version.clone(), b, path));
            }
        }
    }
    out.sort_by(|a, b| a.1.entry.id.cmp(&b.1.entry.id));
    Ok(out)
}
