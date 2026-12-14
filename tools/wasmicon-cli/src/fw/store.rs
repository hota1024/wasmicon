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
use std::process::{Command, Stdio};

use crate::ui;

use super::BuildJson;
use super::manifest::{Build, Manifest};

/// A build `fw install` installed, in its `--json` document.
#[derive(serde::Serialize)]
struct InstalledJson {
    #[serde(flatten)]
    build: BuildJson,
    /// Fetched by this run; `false` for one that was installed already.
    downloaded: bool,
    /// The file matched the manifest's SHA-256, a fetched one before it was
    /// kept and one installed already when it was looked at again. Always
    /// `true`: a file that does not match fails the command.
    verified: bool,
}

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
/// when `WASMICON_FW_SOURCE` names one, else over HTTPS with `curl`. `size`
/// (from the manifest) is the length of the progress bar on a terminal.
fn fetch(version: &str, name: &str, dest: &Path, size: Option<u64>) -> Result<()> {
    let source = std::env::var("WASMICON_FW_SOURCE").ok();
    if let Some(dir) = source.as_deref().filter(|s| !s.contains("://")) {
        std::fs::copy(Path::new(dir).join(name), dest)
            .with_context(|| format!("cannot copy `{name}` from `{dir}`"))?;
        return Ok(());
    }
    let base = source.as_deref().unwrap_or(RELEASES);
    let url = format!("{base}/v{version}/{name}");
    let progress = ui::progress(&format!("downloading {name}"), size);
    // curl's own message is taken, not passed through: on a terminal it
    // would be written into the progress line.
    let mut child = Command::new("curl")
        .args(["-fsSL", "--retry", "2", "-o"])
        .arg(dest)
        .arg(&url)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context("cannot start curl (run `wasmicon doctor`)")?;
    // What curl said is only for the error below. Read while it runs: a
    // pipe holds only so much, and curl writing more would wait on it
    // forever while this waits on curl.
    let said = child.stderr.take().map(|mut e| {
        std::thread::spawn(move || {
            let mut said = String::new();
            let _ = std::io::Read::read_to_string(&mut e, &mut said);
            said
        })
    });
    let status = loop {
        if let Some(status) = child.try_wait().context("cannot wait for curl")? {
            break status;
        }
        if progress.is_drawn() {
            progress.set(std::fs::metadata(dest).map_or(0, |m| m.len()));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    let said = said.and_then(|t| t.join().ok()).unwrap_or_default();
    drop(progress);
    if !status.success() {
        let said = said.trim();
        if said.is_empty() {
            bail!("cannot download `{url}`");
        }
        bail!("cannot download `{url}`: {said}");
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
    ui::record("version", version);
    check_version(version)?;
    let dir = root()?.join(version);
    std::fs::create_dir_all(&dir).with_context(|| format!("cannot create `{}`", dir.display()))?;
    // A release's manifest is replaced whole, not changed, so it needs no
    // lock; the `.part` names are this process's own.
    let tmp = part(&dir, "manifest.toml");
    fetch(version, "manifest.toml", &tmp, None)?;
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
    // Recorded again after each build, so a failure keeps the ones before.
    let mut done: Vec<InstalledJson> = Vec::new();
    let mut note = |b: &Build, downloaded: bool| {
        done.push(InstalledJson {
            build: BuildJson::of(&b.entry, &dir.join(&b.entry.file)),
            downloaded,
            verified: true,
        });
        ui::record("builds", &done);
    };
    for b in &chosen {
        if installed(version, b).ok().flatten().is_some() {
            note(b, false);
            continue;
        }
        let part = part(&dir, &b.entry.file);
        fetch(version, &b.entry.file, &part, Some(b.entry.size))?;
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
        note(b, true);
    }
    Ok(chosen)
}

/// A `.part` name for `name` in `dir` of this process alone, so two
/// processes writing the same file do not write into each other's.
#[must_use]
pub fn part(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.{}.part", std::process::id()))
}

/// The lock of one version's directory, held while its manifest is read,
/// changed and written: two processes adding to it at once would each
/// write back the manifest they read, and the later one drop the other's
/// build. Removed when dropped.
pub struct Lock(PathBuf);

impl Lock {
    /// Takes the lock of `dir`, waiting up to a minute for another process
    /// to let it go.
    ///
    /// # Errors
    /// When it is still held after that, or cannot be created.
    pub fn take(dir: &Path) -> Result<Lock> {
        let path = dir.join(".lock");
        let start = std::time::Instant::now();
        loop {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => return Ok(Lock(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    if start.elapsed() > std::time::Duration::from_secs(60) {
                        bail!(
                            "`{}` is held by another wasmicon; if none is running, remove it",
                            path.display()
                        );
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                Err(e) => {
                    return Err(e).with_context(|| format!("cannot create `{}`", path.display()));
                }
            }
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Adds a build made on this machine (`fw build`) to the store: copies
/// `file` in as the build's file, takes its SHA-256 and size from that
/// copy, and adds the build to the manifest of `version`. One version holds
/// every profile and variant built from the same commit and backends.
///
/// A build of the same ID already there with other bytes (another
/// toolchain) is refused unless `replace`: the board may run the old one,
/// and the RTT capture reads the stored ELF. The new manifest is written
/// and checked before either file is renamed into place, so a failure
/// before the renames leaves the store as it was. Returns the stored file,
/// its size and its SHA-256.
///
/// # Errors
/// When the store cannot be written, a manifest of `version` is there but
/// cannot be read or is of another version, or the build is there with
/// other bytes and `replace` is not set.
pub fn add(
    version: &str,
    mut b: Build,
    file: &Path,
    replace: bool,
) -> Result<(PathBuf, u64, String)> {
    check_version(version)?;
    let dir = root()?.join(version);
    std::fs::create_dir_all(&dir).with_context(|| format!("cannot create `{}`", dir.display()))?;
    let elf_part = part(&dir, &b.entry.file);
    std::fs::copy(file, &elf_part).with_context(|| format!("cannot copy `{}`", file.display()))?;
    let written = (|| {
        b.entry.sha256 = super::sha256_file(&elf_part)?;
        b.entry.size = std::fs::metadata(&elf_part)?.len();
        let _lock = Lock::take(&dir)?;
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
        if let Some(old) = m.find(&b.entry.id)
            && old.entry.sha256 != b.entry.sha256
            && dest.exists()
            && !replace
        {
            bail!(
                "`{}` is stored already with other bytes (sha256 {}, now {}): the toolchain or \
                 the build changed; pass --replace to replace it, and flash it again",
                b.entry.id,
                old.entry.sha256,
                b.entry.sha256
            );
        }
        let size = b.entry.size;
        let sha256 = b.entry.sha256.clone();
        m.builds.retain(|x| x.entry.id != b.entry.id);
        m.builds.push(b);
        m.builds.sort_by(|x, y| x.entry.id.cmp(&y.entry.id));
        let text = toml::to_string(&m)?;
        // Checked as a reader checks it before it replaces the old one.
        Manifest::parse(&text)?;
        let m_part = part(&dir, "manifest.toml");
        std::fs::write(&m_part, text)
            .with_context(|| format!("cannot write `{}`", m_part.display()))?;
        std::fs::rename(&elf_part, &dest)
            .with_context(|| format!("cannot write `{}`", dest.display()))?;
        std::fs::rename(&m_part, dir.join("manifest.toml"))
            .with_context(|| format!("cannot write the manifest in `{}`", dir.display()))?;
        Ok((dest, size, sha256))
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&elf_part);
        let _ = std::fs::remove_file(part(&dir, "manifest.toml"));
    }
    written
}

/// Every installed build, as `(version, build, file)`, sorted by ID; also
/// the `builds` of the `--json` document of `fw list`, its only caller.
///
/// # Errors
/// When the store cannot be read.
pub fn list() -> Result<Vec<(String, Build, PathBuf)>> {
    let root = root()?;
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(&root) else {
        ui::record("builds", &Vec::<BuildJson>::new());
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
    let listed: Vec<BuildJson> = out
        .iter()
        .map(|(_, b, path)| BuildJson::of(&b.entry, path))
        .collect();
    ui::record("builds", &listed);
    Ok(out)
}
