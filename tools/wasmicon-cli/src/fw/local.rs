//! Local builds: `wasmicon fw build` (docs/firmware-manager.md §8,
//! docs/TODO.md §8-9, §8-10, §8-14).
//!
//! - **Backends.** Every display driver of the board unless `--backends`
//!   names some; the touch drivers come with their display's
//!   (`backends::TOUCH_WITH`). `auto`, from the project, is not written yet.
//! - **Name.** `<version>+local.<hash>`, where the hash covers the commit
//!   (`git rev-parse HEAD`) and the backend set, so the same source and
//!   backends always give the same name, and a build of every backend named
//!   one by one is the same build as one without `--backends`.
//! - **Store.** The ELF and a manifest entry whose facts list only the
//!   drivers built in go to the store under that name (`store::add`), so
//!   `fw flash`, `fw list` and the checks of `deploy` find it.
//! - **Dirty trees** get no build ID (docs/TODO.md §8-10): they are built as
//!   a build by hand (`+dev`) and not stored. The tree is looked at again
//!   after the build, so a change saved while it ran is not stored under
//!   the commit's name either.
//! - **Version.** The facts of the manifest come from this CLI's profiles
//!   and formats, not from the source built, so only a source of the CLI's
//!   own version is stored; another version is built by its own CLI.

use crate::ui;
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;

use wasmicon_port::backends::TOUCH_WITH;
use wasmicon_port::profile::Profile;

use super::manifest::{Build, Entry, Facts};
use super::{Variant, store};

/// Where `fw build` fetches the source of a version from, unless
/// `WASMICON_FW_REPO` names another repository (a URL or a local path,
/// which tests use).
pub const REPO: &str = "https://github.com/hota1024/wasmicon";

/// The version of this CLI, the only one `fw build` stores.
pub const CLI_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The display drivers `--backends` names, in the profile's order:
/// every one without it, none for `none`.
///
/// # Errors
/// For `auto`, which is not written yet, an empty list, or a driver the
/// board has not.
pub fn parse_backends(p: &Profile, arg: Option<&str>) -> Result<Vec<String>> {
    let all = p.interfaces.display_drivers;
    let Some(arg) = arg else {
        return Ok(all.iter().map(|d| (*d).to_string()).collect());
    };
    match arg {
        "auto" => bail!(
            "`--backends auto` is not written yet (docs/TODO.md §8-14); name the drivers, \
             or `none`"
        ),
        "none" => return Ok(Vec::new()),
        _ => {}
    }
    let named: Vec<&str> = arg.split(',').map(str::trim).collect();
    if let Some(bad) = named.iter().find(|d| !all.contains(d)) {
        bail!(
            "`{bad}` is not a display driver of `{}` (it has: {}; or `none`)",
            p.name,
            if all.is_empty() {
                "none".to_string()
            } else {
                all.join(", ")
            }
        );
    }
    Ok(all
        .iter()
        .filter(|d| named.contains(d))
        .map(|d| (*d).to_string())
        .collect())
}

/// The build name of a local build: `<version>+local.<hash>`, the hash
/// the first 8 hex digits of the SHA-256 of the commit and the backends.
///
/// # Errors
/// When the name would not fit the 31 bytes the firmware holds.
pub fn build_name(version: &str, commit: &str, backends: &[String]) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut sorted = backends.to_vec();
    sorted.sort();
    sorted.dedup();
    let digest = Sha256::digest(format!("{commit}\n{}", sorted.join(",")).as_bytes());
    let hex = format!("{digest:x}");
    let name = format!("{version}+local.{}", &hex[..8]);
    store::check_version(&name)
        .with_context(|| format!("the build name of version `{version}` is too long"))?;
    Ok(name)
}

/// The facts of `p` built with the display drivers `backends` only: the
/// touch drivers that come with them, and without `display` / `touch` in
/// the interfaces when none is left, as the firmware's identity line says
/// (docs/verification-report.md §82).
#[must_use]
pub fn facts(p: &Profile, backends: &[String]) -> Facts {
    let mut f = Facts::of(p);
    f.display_drivers.retain(|d| backends.contains(d));
    f.touch_drivers.retain(|t| {
        TOUCH_WITH
            .iter()
            .any(|(touch, display)| touch == t && backends.iter().any(|b| b == display))
    });
    if f.display_drivers.is_empty() {
        f.interfaces.retain(|i| i != "display");
    }
    if f.touch_drivers.is_empty() {
        f.interfaces.retain(|i| i != "touch");
    }
    if f.display_drivers.is_empty() && f.touch_drivers.is_empty() {
        f.device = None;
    }
    f
}

/// Runs git in `source` and returns its output.
fn git(source: &Path, args: &[&str]) -> Result<String> {
    let o = Command::new("git")
        .args(args)
        .current_dir(source)
        .output()
        .context("cannot start git")?;
    if !o.status.success() {
        bail!(
            "`git {}` failed in `{}`: {}",
            args.join(" "),
            source.display(),
            String::from_utf8_lossy(&o.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// The commit `source` is at.
///
/// # Errors
/// When `source` is not a git working tree.
pub fn commit(source: &Path) -> Result<String> {
    git(source, &["rev-parse", "HEAD"])
}

/// Whether `source` has changes, untracked files included, in what goes
/// into a firmware: the ports, the runtime, the WIT, and the root
/// `Cargo.toml` they inherit their version and dependencies from. `git
/// describe --dirty` misses untracked files, which a build would still
/// compile; `--untracked-files=all` overrides a `status.showUntrackedFiles`
/// of the user's that would hide them.
///
/// # Errors
/// When `source` is not a git working tree.
pub fn is_dirty(source: &Path) -> Result<bool> {
    Ok(!git(
        source,
        &[
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--",
            "ports",
            "runtime",
            "wit",
            "Cargo.toml",
        ],
    )?
    .is_empty())
}

/// The source of release `version`: the tag `v<version>` of the
/// repository, cloned once into `~/.wasmicon/src/v<version>`. A clone
/// there is used again only when it is of the same repository and at the
/// tag's commit.
///
/// # Errors
/// When the clone fails (no such tag, no network), or the directory holds
/// something else.
pub fn fetch_source(version: &str) -> Result<PathBuf> {
    store::check_version(version)?;
    let root = store::root()?;
    let src = root
        .parent()
        .context("the store has no parent directory")?
        .join("src");
    let dir = src.join(format!("v{version}"));
    let repo = std::env::var("WASMICON_FW_REPO").unwrap_or_else(|_| REPO.to_string());
    let tag = format!("v{version}");
    let check = |dir: &Path| -> Result<PathBuf> {
        let origin = git(dir, &["config", "--get", "remote.origin.url"]).unwrap_or_default();
        let head = git(dir, &["rev-parse", "HEAD"])?;
        let at = git(dir, &["rev-parse", &format!("{tag}^{{commit}}")]).unwrap_or_default();
        if origin != repo || head != at {
            bail!(
                "`{}` is not the tag `{tag}` of `{repo}` (a clone of `{origin}` at `{head}`); \
                 remove it to fetch again",
                dir.display()
            );
        }
        Ok(dir.to_path_buf())
    };
    if dir.exists() {
        return check(&dir);
    }
    std::fs::create_dir_all(&src).with_context(|| format!("cannot create `{}`", src.display()))?;
    let part = store::part(&src, &tag);
    let _ = std::fs::remove_dir_all(&part);
    ui::errln!("{} fetching {} from {repo}", ui::step("->"), ui::em(&tag));
    let out = {
        // Nothing counts bytes here, so the time taken, not a byte count.
        let _progress = ui::busy(&format!("cloning {tag}"));
        // git's message is taken, not passed through, so that it is not
        // written into the progress line; and git may not ask for a
        // password, which would be hidden under it.
        Command::new("git")
            .args(["clone", "--quiet", "--depth", "1", "--branch", &tag])
            .arg(&repo)
            .arg(&part)
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(std::process::Stdio::null())
            .output()
            .context("cannot start git")?
    };
    if !out.status.success() {
        let _ = std::fs::remove_dir_all(&part);
        let said = String::from_utf8_lossy(&out.stderr);
        let said = said.trim();
        if said.is_empty() {
            bail!("cannot fetch the tag `{tag}` of `{repo}`");
        }
        bail!("cannot fetch the tag `{tag}` of `{repo}`: {said}");
    }
    if let Err(e) = std::fs::rename(&part, &dir) {
        let _ = std::fs::remove_dir_all(&part);
        // Another wasmicon fetched it at the same time.
        if !dir.exists() {
            return Err(e).with_context(|| format!("cannot move the clone to `{}`", dir.display()));
        }
    }
    check(&dir)
}

/// Options of `fw build`.
pub struct Options {
    pub board: &'static Profile,
    pub variant: Variant,
    /// The display drivers to build (`parse_backends`).
    pub backends: Vec<String>,
    /// The source tree to build from.
    pub source: PathBuf,
    /// The version asked for: the port's must equal it.
    pub version: Option<String>,
    /// Replace a stored build of the same ID with other bytes.
    pub replace: bool,
}

/// What `fw build` made.
#[derive(Debug)]
pub enum Outcome {
    /// A build with an ID, in the store.
    Stored {
        id: String,
        file: PathBuf,
        size: u64,
    },
    /// A build of a tree with uncommitted changes: named `+dev`, not
    /// stored; the ELF where the port's build left it.
    Dirty { id: String, elf: PathBuf },
}

/// Builds one local firmware (`fw build`).
///
/// # Errors
/// When the port's version is not the one asked for, the source is not a
/// git working tree, the build fails or does not fit, or the store cannot
/// be written.
pub fn build(opts: &Options) -> Result<Outcome> {
    let p = opts.board;
    ui::record("board", p.name);
    ui::record("variant", &opts.variant.name());
    ui::record("backends", &opts.backends);
    ui::record("source", &opts.source.to_string_lossy());
    let dir = super::port_of(p).0;
    let have = super::port_version(&opts.source, p)?;
    if let Some(want) = &opts.version
        && *want != have
    {
        bail!(
            "`{}` holds version `{have}` of `ports/{dir}`, not `{want}`",
            opts.source.display()
        );
    }
    let state =
        || -> Result<(bool, String)> { Ok((is_dirty(&opts.source)?, commit(&opts.source)?)) };
    let before = state()?;
    let (dirty, head) = &before;
    if *dirty {
        let name = format!("{have}+dev");
        let id = super::build_id(&name, p, opts.variant);
        ui::record("id", &id);
        ui::record("stored", &false);
        let argv = super::local_argv(p, opts.variant, &opts.backends);
        let elf = super::run_build(&opts.source, p, &id, &name, argv, None)?;
        ui::record("elf", &elf.to_string_lossy());
        return Ok(Outcome::Dirty { id, elf });
    }
    if have != CLI_VERSION {
        bail!(
            "`{}` holds version `{have}` of `ports/{dir}`, but this wasmicon is `{CLI_VERSION}`, \
             and the facts it stores of a build are its own; build it with the wasmicon of \
             that version (`cargo run -p wasmicon-cli -- fw build ...` in that tree)",
            opts.source.display()
        );
    }
    let name = build_name(&have, head, &opts.backends)?;
    let id = super::build_id(&name, p, opts.variant);
    ui::record("id", &id);
    ui::record("stored", &false);
    let file = super::file_name(&name, p, opts.variant);
    // The ELF is copied out of the port's target as soon as cargo ends,
    // and stored from that copy (`run_build`).
    let stage_dir = store::root()?.join(&name);
    std::fs::create_dir_all(&stage_dir)
        .with_context(|| format!("cannot create `{}`", stage_dir.display()))?;
    let stage = store::part(&stage_dir, &format!("{file}.build"));
    let stored = (|| {
        let argv = super::local_argv(p, opts.variant, &opts.backends);
        super::run_build(&opts.source, p, &id, &name, argv, Some(&stage))?;
        if state()? != before {
            bail!(
                "`{}` changed while it was built (a file saved, or another commit checked \
                 out), so the build is not the commit's; build it again",
                opts.source.display()
            );
        }
        let mut entry = Entry {
            id: id.clone(),
            profile: p.name.to_string(),
            variant: opts.variant.name(),
            file,
            // `store::add` takes them from its copy.
            sha256: String::new(),
            size: 0,
            git: super::git_describe(&opts.source),
            flash: Vec::new(),
        };
        let (path, size, sha256) = store::add(
            &name,
            Build {
                entry: entry.clone(),
                facts: facts(p, &opts.backends),
            },
            &stage,
            opts.replace,
        )?;
        entry.size = size;
        entry.sha256 = sha256;
        ui::record("stored", &true);
        ui::record("build", &super::BuildJson::of(&entry, &path));
        Ok((path, size))
    })();
    let _ = std::fs::remove_file(&stage);
    if stored.is_err() {
        // Only when empty: a directory this build made and nothing else.
        let _ = std::fs::remove_dir(&stage_dir);
    }
    let (file, size) = stored?;
    Ok(Outcome::Stored { id, file, size })
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasmicon_port::profile;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn backends_are_the_board_s_drivers_in_its_order() {
        let p = &profile::ESP32S3;
        assert_eq!(
            parse_backends(p, None).expect("every"),
            names(&["ili9341", "st7789"])
        );
        assert_eq!(
            parse_backends(p, Some("st7789,ili9341")).expect("both"),
            names(&["ili9341", "st7789"])
        );
        assert_eq!(parse_backends(p, Some("none")).expect("none"), names(&[]));
        let e = format!(
            "{:#}",
            parse_backends(p, Some("tab5")).expect_err("not on the S3")
        );
        assert!(
            e.contains("`tab5` is not a display driver of `esp32s3`"),
            "{e}"
        );
        let e = format!(
            "{:#}",
            parse_backends(p, Some("auto")).expect_err("not yet")
        );
        assert!(e.contains("not written yet"), "{e}");
        // A board with no display takes no driver.
        let e = format!(
            "{:#}",
            parse_backends(&profile::RP2040, Some("ili9341")).expect_err("no display")
        );
        assert!(e.contains("it has: none"), "{e}");
    }

    #[test]
    fn the_name_covers_the_commit_and_the_backend_set_only() {
        let a = build_name("0.3.1", "c0ffee", &names(&["ili9341", "st7789"])).expect("name");
        assert!(
            a.starts_with("0.3.1+local.") && a.len() == "0.3.1+local.".len() + 8,
            "{a}"
        );
        // The order and repeats of the list do not count.
        assert_eq!(
            build_name("0.3.1", "c0ffee", &names(&["st7789", "ili9341", "st7789"])).expect("name"),
            a
        );
        assert_ne!(
            build_name("0.3.1", "c0ffee", &names(&["st7789"])).expect("name"),
            a
        );
        assert_ne!(
            build_name("0.3.1", "decaf0", &names(&["ili9341", "st7789"])).expect("name"),
            a
        );
        assert_ne!(
            build_name("0.3.1", "c0ffee", &names(&[])).expect("name"),
            build_name("0.3.1", "c0ffee", &names(&["st7789"])).expect("name")
        );
        // The firmware holds 31 bytes.
        assert!(build_name("0.3.1-a-very-long-pre", "c0ffee", &[]).is_err());
    }

    #[test]
    fn the_facts_list_only_what_is_built_in() {
        let s3 = &profile::ESP32S3;
        let every = facts(s3, &parse_backends(s3, None).expect("every"));
        assert_eq!(every, Facts::of(s3));

        let st = facts(s3, &names(&["st7789"]));
        assert_eq!(st.display_drivers, names(&["st7789"]));
        assert!(
            st.touch_drivers.is_empty(),
            "the XPT2046 comes with the ILI9341"
        );
        assert!(st.interfaces.contains(&"display".to_string()));
        assert!(!st.interfaces.contains(&"touch".to_string()));
        assert!(st.device.is_some());

        let none = facts(s3, &[]);
        assert!(none.display_drivers.is_empty() && none.touch_drivers.is_empty());
        assert!(
            !none
                .interfaces
                .iter()
                .any(|i| i == "display" || i == "touch")
        );
        assert_eq!(none.device, None);

        let p4 = facts(&profile::ESP32P4, &names(&["tab5"]));
        assert_eq!(p4.touch_drivers, names(&["tab5"]));
    }
}
