//! `wasmicon fw`: the firmware manager (docs/firmware-manager.md,
//! docs/decisions.md A-15).
//!
//! This module names firmware builds, builds them from a source tree and
//! flashes them; `fw::manifest` describes a set of builds, `fw::store` keeps
//! the ones installed on this machine.
//!
//! A build is one board profile in one variant (`trace` / `notrace`, each
//! with or without `jit`). Its ID is `<version>/<profile>/<variant>`, the
//! same string the firmware carries in flash (`<profile>/<variant>` and the
//! build name, `ports/common/build/git.rs`).

pub mod current;
pub mod espset;
pub mod local;
pub mod manifest;
pub mod store;

use crate::ui;
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;

use wasmicon_port::profile::{self, Flasher, Profile};

/// The trace and JIT features of a build.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Variant {
    pub trace: bool,
    pub jit: bool,
}

impl Variant {
    /// Every variant a release ships (docs/TODO.md §8-11).
    pub const ALL: [Variant; 4] = [
        Variant {
            trace: true,
            jit: false,
        },
        Variant {
            trace: true,
            jit: true,
        },
        Variant {
            trace: false,
            jit: false,
        },
        Variant {
            trace: false,
            jit: true,
        },
    ];

    /// The variant `fw install` takes when none is named: no trace, which
    /// runs faster (docs/decisions.md A-20), with the JIT for a project
    /// that asks for it (`[runtime] jit`, docs/TODO.md §8-11). The same as
    /// a port built with its default features.
    #[must_use]
    pub fn default_for(jit: bool) -> Variant {
        Variant { trace: false, jit }
    }

    /// `trace`, `trace+jit`, `notrace` or `notrace+jit`: the form in build
    /// IDs and in the firmware's `WASMICON_ID`.
    #[must_use]
    pub fn name(self) -> String {
        let trace = if self.trace { "trace" } else { "notrace" };
        let jit = if self.jit { "+jit" } else { "" };
        format!("{trace}{jit}")
    }

    /// Reads `name`'s form.
    ///
    /// # Errors
    /// When `s` is not one of the four.
    pub fn parse(s: &str) -> Result<Variant> {
        Variant::ALL
            .into_iter()
            .find(|v| v.name() == s)
            .with_context(|| {
                format!("unknown variant `{s}` (trace, trace+jit, notrace or notrace+jit)")
            })
    }

    /// The port features that give this variant (with `--no-default-features`).
    #[must_use]
    pub fn features(self) -> Vec<&'static str> {
        let mut f = Vec::new();
        if self.trace {
            f.push("trace");
        }
        if self.jit {
            f.push("jit");
        }
        f
    }
}

/// Where a profile's firmware is built: the port directory under `ports/`
/// and the feature that selects the profile, if it is a variant of the
/// port's default one.
#[must_use]
pub fn port_of(p: &Profile) -> (&'static str, Option<&'static str>) {
    match p.name {
        "esp32s3-psram" => ("esp32s3", Some("psram")),
        "esp32s3-lcd2" => ("esp32s3", Some("lcd2")),
        "esp32p4-psram" => ("esp32p4", Some("psram")),
        name => (name, None),
    }
}

/// The command that builds `board`'s firmware with the port features
/// `features`, from the repository root, to print (`cargo_argv`).
#[must_use]
pub fn build_command(board: &Profile, features: &[&str]) -> String {
    let (cmd, args) = cargo_argv(board, features, None);
    if cmd == "sh" {
        format!("sh {}", args.join(" "))
    } else {
        format!("cd ports/{} && cargo {}", port_of(board).0, args.join(" "))
    }
}

/// `build_command` for variant `v`.
#[must_use]
pub fn variant_build_command(board: &Profile, v: Variant) -> String {
    build_command(board, &v.features())
}

/// Whether `board` is flashed with espflash: an ESP32 board, whose `trace`
/// build sends the trace over RTT and `trace-uart` on UART0
/// (docs/decisions.md A-16).
fn is_esp(board: &Profile) -> bool {
    matches!(
        board.slot.map(|s| s.flasher),
        Some(Flasher::Espflash { .. })
    )
}

/// The command that builds `board`'s firmware with the trace, and the JIT
/// tier with `jit`. For a capture of UART0 (`uart`) an ESP32 board needs
/// `trace-uart`: its `trace` alone sends the trace over RTT.
#[must_use]
pub fn trace_build_command(board: &Profile, jit: bool, uart: bool) -> String {
    let mut features = Variant { trace: true, jit }.features();
    if uart && is_esp(board) {
        features[0] = "trace-uart";
    }
    build_command(board, &features)
}

/// `name` when it is a release installed on this machine (`fw install`).
/// A build name with a `+` is a local build (`+local.<hash>`) or a build by
/// hand (`+dev`), never a release. One without may still be a release this
/// machine has not installed: `fw flash` flashes only an installed build.
#[must_use]
pub fn installed_release(name: &str) -> Option<&str> {
    if name.contains('+') || store::check_version(name).is_err() {
        return None;
    }
    store::manifest(name).ok().flatten().map(|_| name)
}

/// What to do about a firmware that sends no trace, for a command that
/// needs one (`deploy --monitor`, `monitor`). The default build has none
/// (docs/decisions.md A-20).
///
/// - `release`: the release the board runs (`installed_release`). Then its
///   `trace` variant comes first; without one, a build of the port does.
/// - `jit`: the JIT tier the firmware had or the app asks for, so the fix
///   does not fail next on "the app asks for the JIT".
/// - `uart`: the capture reads UART0. An ESP32 board then needs a
///   `trace-uart` build, which no release ships, or the RTT capture.
#[must_use]
pub fn trace_fix(board: &Profile, release: Option<&str>, jit: bool, uart: bool) -> String {
    let n = Variant { trace: true, jit }.name();
    let b = board.name;
    let install = |version: &str| {
        format!(
            "`wasmicon fw install {version} --board {b} --variant {n}`,\n  \
             then `wasmicon fw flash {version}/{b}/{n}`"
        )
    };
    let cmd = trace_build_command(board, jit, uart);
    if uart && is_esp(board) {
        return format!(
            "build the port with `trace-uart`, which traces on UART0:\n  `{cmd}`;\n  \
             or read the trace over RTT (`wasmicon monitor --board {b}`, or deploy --monitor\n  \
             without --uart) from a trace build: {}",
            install(release.unwrap_or("<version>"))
        );
    }
    match release {
        Some(r) => format!(
            "install and flash its trace build: {};\n  or build the port with `trace`: `{cmd}`",
            install(r)
        ),
        None => format!(
            "build the port with `trace`: `{cmd}`;\n  \
             or install and flash a release's trace build: {}",
            install("<version>")
        ),
    }
}

/// The profiles that have a firmware (every one but the host mock).
pub fn firmware_profiles() -> impl Iterator<Item = &'static Profile> {
    profile::PROFILES
        .iter()
        .copied()
        .filter(|p| p.slot.is_some())
}

/// A build's ID: `<version>/<profile>/<variant>`.
#[must_use]
pub fn build_id(version: &str, p: &Profile, v: Variant) -> String {
    format!("{version}/{}/{}", p.name, v.name())
}

/// The file name a release gives a build. Release asset names keep to
/// `[A-Za-z0-9._-]`, so the variant's `+` becomes `-`.
#[must_use]
pub fn file_name(version: &str, p: &Profile, v: Variant) -> String {
    format!(
        "wasmicon-{}-{}-{version}.elf",
        p.name,
        v.name().replace('+', "-")
    )
}

/// The cargo invocation that builds `p` in variant `v` from the source tree
/// `source`, as an argv (`cargo_argv`, without the port's default
/// features).
#[must_use]
pub fn build_argv(p: &Profile, v: Variant) -> (String, Vec<String>) {
    let every: Vec<String> = p
        .interfaces
        .display_drivers
        .iter()
        .map(|d| (*d).to_string())
        .collect();
    cargo_argv(p, &v.features(), Some(&every))
}

/// The cargo invocation that builds `p` in variant `v` with the display
/// drivers `backends` only (`fw build`, docs/firmware-manager.md §8).
#[must_use]
pub fn local_argv(p: &Profile, v: Variant, backends: &[String]) -> (String, Vec<String>) {
    cargo_argv(p, &v.features(), Some(backends))
}

/// The port features of `p`'s display backends, one per driver of its
/// profile (`backend-ili9341`, ...; docs/firmware-manager.md §8). A release
/// carries every one; the XPT2046 and the Tab5's touch panel come with their
/// display's.
#[must_use]
pub fn backend_features(p: &Profile) -> Vec<String> {
    p.interfaces
        .display_drivers
        .iter()
        .map(|d| format!("backend-{d}"))
        .collect()
}

/// The cargo invocation that builds `p` with the port features `features`,
/// as an argv: `cargo` in the port's directory, or the ESP32-S3's wrapper
/// from the repository root (docs/decisions.md P-10). A profile that is a
/// firmware variant adds the port's feature for it after them
/// (`esp32s3-psram` is `ports/esp32s3` with `psram`). With `backends`, the
/// display drivers to build, it turns the default features off and names
/// those drivers' features, since the backends are the default features;
/// without it the port keeps its defaults, every backend. The builds the
/// CLI names (with `backends`) are `--locked`: a lock file cargo would
/// rewrite is a build of other dependencies than the commit's, and would
/// leave the tree dirty for the next one.
fn cargo_argv(
    p: &Profile,
    features: &[&str],
    backends: Option<&[String]>,
) -> (String, Vec<String>) {
    let (dir, feature) = port_of(p);
    let mut features: Vec<String> = features.iter().map(|f| (*f).to_string()).collect();
    features.extend(feature.map(str::to_string));
    let mut args = vec!["build".to_string(), "--release".to_string()];
    if let Some(backends) = backends {
        args.push("--locked".to_string());
        args.push("--no-default-features".to_string());
        features.extend(backends.iter().map(|d| format!("backend-{d}")));
    }
    if !features.is_empty() {
        args.push("--features".to_string());
        args.push(features.join(","));
    }
    if dir == "esp32s3" {
        let mut argv = vec!["ports/esp32s3/build.sh".to_string()];
        argv.extend(args);
        ("sh".to_string(), argv)
    } else {
        ("cargo".to_string(), args)
    }
}

/// The ELF a port's build leaves, from the target in its
/// `.cargo/config.toml`.
///
/// # Errors
/// When the config cannot be read or names no target.
pub fn elf_path(source: &Path, p: &Profile) -> Result<PathBuf> {
    let (dir, _) = port_of(p);
    let port = source.join("ports").join(dir);
    let config = std::fs::read_to_string(port.join(".cargo/config.toml"))
        .with_context(|| format!("cannot read ports/{dir}/.cargo/config.toml"))?;
    let target = config
        .lines()
        .find_map(|l| l.trim().strip_prefix("target = \""))
        .map(|t| t.trim_end_matches('"'))
        .with_context(|| format!("ports/{dir}/.cargo/config.toml names no target"))?;
    Ok(port
        .join("target")
        .join(target)
        .join("release")
        .join(format!("wasmicon-{dir}")))
}

/// The package version of a port, from its `Cargo.toml`.
///
/// # Errors
/// When the file cannot be read or has no version.
pub fn port_version(source: &Path, p: &Profile) -> Result<String> {
    let (dir, _) = port_of(p);
    let text = std::fs::read_to_string(source.join("ports").join(dir).join("Cargo.toml"))
        .with_context(|| format!("cannot read ports/{dir}/Cargo.toml"))?;
    text.lines()
        .find_map(|l| l.strip_prefix("version = \""))
        .map(|v| v.trim_end_matches('"').to_string())
        .with_context(|| format!("ports/{dir}/Cargo.toml has no version"))
}

/// Where a firmware image starts in flash on the ESP chips, the start of the
/// `factory` partition (docs/firmware-manager.md §10).
pub const ESP_IMAGE_AT: u32 = 0x1_0000;

/// The size of the image espflash writes for `elf`, from `espflash
/// save-image`, as `tools/flash-esp.sh` measures it.
///
/// # Errors
/// When espflash cannot be run or fails.
pub fn esp_image_len(chip: &str, elf: &Path) -> Result<u64> {
    let dir = std::env::temp_dir().join(format!("wasmicon-fw-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let bin = dir.join("app.bin");
    let out = Command::new("espflash")
        .args(["save-image", "--chip", chip])
        .arg(elf)
        .arg(&bin)
        .output()
        .context("cannot start espflash (run `wasmicon doctor`)")?;
    if !out.status.success() {
        bail!(
            "espflash save-image failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let len = std::fs::metadata(&bin)?.len();
    let _ = std::fs::remove_dir_all(&dir);
    Ok(len)
}

/// Refuses a firmware that would reach the app slot
/// (docs/firmware-manager.md §10). The Pico ports fail at link time
/// already; on the ESP chips the image espflash writes is measured.
///
/// # Errors
/// When the image does not fit, or espflash cannot measure it.
pub fn check_fits(p: &Profile, elf: &Path) -> Result<()> {
    let Some(slot) = p.slot else {
        bail!("{} has no firmware", p.name);
    };
    if let Flasher::Espflash { chip } = slot.flasher {
        let len = esp_image_len(chip, elf)?;
        let room = u64::from(slot.offset - ESP_IMAGE_AT);
        if len > room {
            bail!(
                "the {} firmware image is {len} B; from {ESP_IMAGE_AT:#x} it reaches the app slot \
                 at {:#x} (at most {room} B fit)",
                p.name,
                slot.offset
            );
        }
    }
    Ok(())
}

/// `git describe` of the source tree, as the firmware embeds it.
#[must_use]
pub fn git_describe(source: &Path) -> String {
    Command::new("git")
        .args(["describe", "--always", "--dirty", "--abbrev=7"])
        .current_dir(source)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map_or_else(
            || "unknown".to_string(),
            |o| String::from_utf8_lossy(&o.stdout).trim().to_string(),
        )
}

/// A build in a `--json` document (`ui::record`), in the same shape for
/// every `fw` command. Paths are strings, lossily, so a path that is not
/// UTF-8 does not turn the whole value into `null`.
#[derive(serde::Serialize, Clone, Debug)]
pub struct BuildJson {
    pub id: String,
    pub version: String,
    pub board: String,
    pub variant: String,
    /// `release`, or `local` for a version with a `+` (a local build or a
    /// build by hand), as `fw list` prints it.
    pub kind: &'static str,
    /// Where the file is.
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

impl BuildJson {
    /// The build `e` describes, its file at `path`.
    #[must_use]
    pub fn of(e: &manifest::Entry, path: &Path) -> BuildJson {
        let version = e.id.split('/').next().unwrap_or_default().to_string();
        BuildJson {
            kind: if version.contains('+') {
                "local"
            } else {
                "release"
            },
            id: e.id.clone(),
            version,
            board: e.profile.clone(),
            variant: e.variant.clone(),
            path: path.to_string_lossy().into_owned(),
            size: e.size,
            sha256: e.sha256.clone(),
        }
    }
}

/// The hex SHA-256 of a file.
///
/// # Errors
/// When the file cannot be read.
pub fn sha256_file(path: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(path).with_context(|| format!("cannot read `{}`", path.display()))?;
    Ok(format!("{:x}", Sha256::digest(&bytes)))
}

/// Options of `fw release-build`.
pub struct ReleaseBuild {
    /// The release version; every port's package version must equal it.
    pub version: String,
    /// The profiles to build (`None` = every one with a firmware).
    pub board: Option<String>,
    /// The repository to build from.
    pub source: PathBuf,
    /// Where the files and their manifest entries go.
    pub out: PathBuf,
}

/// One build `fw release-build` wrote, in its `--json` document.
#[derive(serde::Serialize)]
struct ReleaseOutput {
    #[serde(flatten)]
    build: BuildJson,
    /// The manifest fragment that `fw manifest` gathers.
    entry: String,
    /// The ESP flash set made from the ELF; empty on the other boards.
    flash: Vec<FlashJson>,
}

/// One file of an ESP flash set (`espset::FlashFile`), with its path.
#[derive(serde::Serialize)]
struct FlashJson {
    what: String,
    offset: u32,
    path: String,
    size: u64,
    sha256: String,
}

/// Builds the release files of one profile, or of every profile: four
/// variants each, with the release version as the build name, each checked
/// against the app slot and described by a fragment that `fw manifest`
/// gathers (`<file>.toml`).
///
/// # Errors
/// When a port's version differs from the release's, a build fails, or an
/// image does not fit.
pub fn release_build(opts: &ReleaseBuild) -> Result<bool> {
    let profiles: Vec<&'static Profile> = match &opts.board {
        Some(name) => vec![crate::pack::resolve_board(name)?],
        None => firmware_profiles().collect(),
    };
    ui::record("version", &opts.version);
    ui::record("source", &opts.source.to_string_lossy());
    ui::record("out", &opts.out.to_string_lossy());
    std::fs::create_dir_all(&opts.out)
        .with_context(|| format!("cannot create `{}`", opts.out.display()))?;
    let git = git_describe(&opts.source);
    // Recorded again after each build, so a failure keeps the ones before.
    let mut outputs: Vec<ReleaseOutput> = Vec::new();
    for p in profiles {
        let have = port_version(&opts.source, p)?;
        if have != opts.version {
            bail!(
                "ports/{}/Cargo.toml is version {have}, not the release's {} \
                 (one version for every port, docs/TODO.md §8-3)",
                port_of(p).0,
                opts.version
            );
        }
        for v in Variant::ALL {
            let id = build_id(&opts.version, p, v);
            let name = file_name(&opts.version, p, v);
            let dest = opts.out.join(&name);
            run_build(
                &opts.source,
                p,
                &id,
                &opts.version,
                build_argv(p, v),
                Some(&dest),
            )?;
            // The ESP boards also get the files espflash would write, for
            // Studio (docs/TODO.md §8-8).
            let flash = if is_esp(p) {
                espset::write(&opts.out, &name, &espset::make(p, &dest)?)?
            } else {
                Vec::new()
            };
            let entry = manifest::Entry {
                id,
                profile: p.name.to_string(),
                variant: v.name(),
                file: name.clone(),
                sha256: sha256_file(&dest)?,
                size: std::fs::metadata(&dest)?.len(),
                git: git.clone(),
                flash,
            };
            let frag = opts.out.join(format!("{name}.toml"));
            std::fs::write(&frag, toml::to_string(&entry)?)
                .with_context(|| format!("cannot write `{}`", frag.display()))?;
            outputs.push(ReleaseOutput {
                flash: entry
                    .flash
                    .iter()
                    .map(|f| FlashJson {
                        what: f.what.clone(),
                        offset: f.offset,
                        path: opts.out.join(&f.file).to_string_lossy().into_owned(),
                        size: f.size,
                        sha256: f.sha256.clone(),
                    })
                    .collect(),
                build: BuildJson::of(&entry, &dest),
                entry: frag.to_string_lossy().into_owned(),
            });
            ui::record("builds", &outputs);
        }
    }
    Ok(true)
}

/// Runs the build `(cmd, args)` of profile `p` in the source tree `source`
/// with the build name `name`, and returns the ELF, checked to end before
/// the app slot. `id` names the build in what is printed. With `copy`, the
/// ELF is copied there as soon as the build ends and the copy is checked
/// and returned: another build in the same tree may write the port's ELF
/// again after this one.
///
/// # Errors
/// When the build cannot be started or fails, or the image does not fit.
pub fn run_build(
    source: &Path,
    p: &Profile,
    id: &str,
    name: &str,
    (cmd, args): (String, Vec<String>),
    copy: Option<&Path>,
) -> Result<PathBuf> {
    let dir = if cmd == "sh" {
        source.to_path_buf()
    } else {
        source.join("ports").join(port_of(p).0)
    };
    ui::errln!(
        "{} {}: {cmd} {}",
        ui::step("->"),
        ui::em(id),
        args.join(" ")
    );
    // `cargo run` hands its toolchain down in RUSTUP_TOOLCHAIN, which
    // would override the port's own rust-toolchain.toml (as
    // verify/differential/tests/agree.rs notes for the guests).
    let ok = Command::new(&cmd)
        .args(&args)
        .current_dir(&dir)
        .env_remove("RUSTUP_TOOLCHAIN")
        .env("WASMICON_BUILD", name)
        .stdout(ui::child_stdout())
        .status()
        .with_context(|| format!("cannot start {cmd}"))?
        .success();
    if !ok {
        bail!("the build of {id} failed");
    }
    let mut elf = elf_path(source, p)?;
    if let Some(dest) = copy {
        std::fs::copy(&elf, dest).with_context(|| format!("cannot copy `{}`", elf.display()))?;
        elf = dest.to_path_buf();
    }
    check_fits(p, &elf)?;
    Ok(elf)
}

/// Splits a build ID into `(version, profile, variant)`.
///
/// # Errors
/// When `id` is not `<version>/<profile>/<variant>` with a known profile and
/// variant.
pub fn parse_id(id: &str) -> Result<(String, &'static Profile, Variant)> {
    let mut parts = id.split('/');
    let (Some(version), Some(board), Some(variant), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        bail!("`{id}` is not a build ID (<version>/<board>/<variant>, as `fw list` prints it)");
    };
    store::check_version(version)?;
    let p = crate::pack::resolve_board(board)?;
    if p.slot.is_none() {
        bail!("{} has no firmware", p.name);
    }
    Ok((version.to_string(), p, Variant::parse(variant)?))
}

/// Options of `fw flash`.
pub struct Flash {
    /// The build ID, as `fw list` prints it.
    pub id: String,
    /// `--port`: the serial port of an espflash board.
    pub port: Option<PathBuf>,
    /// `--ser`: the USB serial number of a Pico.
    pub ser: Option<String>,
}

/// An installed build (`fw install`), its file checked against its manifest.
pub struct Installed {
    /// The board profile the build is for.
    pub profile: &'static Profile,
    /// The path of the file in the store. On the ESP chips it is the
    /// firmware's ELF, which the RTT capture reads the control block's
    /// address from.
    pub path: PathBuf,
    /// The file's name, as the manifest gives it.
    pub file: String,
}

/// Finds an installed build by its ID.
///
/// # Errors
/// When `id` is not a build ID, the build is not installed, or its file
/// differs from the manifest.
pub fn installed_build(id: &str) -> Result<Installed> {
    let (version, p, variant) = parse_id(id)?;
    // `--variant` always: without it `fw install` takes the default
    // variant, which may not be this one.
    let m = store::manifest(&version)?;
    let not_installed = || match version.split_once('+') {
        // A local build or a build by hand: no release to fetch. The
        // backends from the manifest, when it is still there, so the same
        // commit gives the same ID again.
        Some((release, _)) => format!(
            "`{id}` is not installed, and it is not a release, which `fw install` fetches: \
             a build by hand is passed with --elf, a local build is made again from its \
             commit with `wasmicon fw build --board {0} --variant {1}{2} --source <dir>` and \
             flashed by the ID it prints; or flash the release it was made from, \
             `wasmicon fw install {release} --board {0} --variant {1}`",
            p.name,
            variant.name(),
            m.as_ref()
                .and_then(|m| m.find(id))
                .map(|b| format!(
                    " --backends {}",
                    if b.facts.display_drivers.is_empty() {
                        "none".to_string()
                    } else {
                        b.facts.display_drivers.join(",")
                    }
                ))
                .unwrap_or_default()
        ),
        None => format!(
            "`{id}` is not installed; run `wasmicon fw install {version} --board {} --variant {}`",
            p.name,
            variant.name()
        ),
    };
    let m = m.as_ref().with_context(not_installed)?;
    let b = m.find(id).with_context(not_installed)?;
    let path = store::installed(&version, b)?.with_context(not_installed)?;
    Ok(Installed {
        profile: p,
        path,
        file: b.entry.file.clone(),
    })
}

/// The facts of build `id` from its manifest on this machine: a release
/// installed with `fw install`. `None` for a build this machine has no
/// manifest of, as a build by hand (docs/firmware-manager.md §7).
///
/// # Errors
/// When `id` names no version, or its manifest is there but cannot be
/// read (unreadable, not a manifest, or a format newer than this CLI).
pub fn build_facts(id: &str) -> Result<Option<manifest::Facts>> {
    let version = id.split('/').next().unwrap_or(id);
    store::check_version(version)?;
    Ok(store::manifest(version)?.and_then(|m| m.find(id).map(|b| b.facts.clone())))
}

/// The file of an installed build (`installed_build`).
///
/// # Errors
/// As `installed_build`.
pub fn installed_elf(id: &str) -> Result<PathBuf> {
    installed_build(id).map(|b| b.path)
}

/// Flashes an installed build: the only command that writes firmware
/// (docs/decisions.md A-15). The file is checked against its manifest and,
/// on the ESP chips, against the app slot first.
///
/// # Errors
/// When the build is not installed or does not match, does not fit, or the
/// flasher cannot be started. A flasher that runs and fails is `Ok(false)`.
pub fn flash(opts: &Flash) -> Result<bool> {
    ui::record("id", &opts.id);
    let Installed {
        profile: p,
        path: elf,
        file: name,
    } = installed_build(&opts.id)?;
    ui::record("board", p.name);
    ui::record("path", &elf.to_string_lossy());
    let Some(slot) = p.slot else {
        bail!("{} has no firmware", p.name);
    };
    crate::deploy::check_ser(opts.ser.as_deref(), slot.flasher)?;
    check_fits(p, &elf)?;
    let file = elf.to_string_lossy().into_owned();
    let (cmd, args) = match slot.flasher {
        Flasher::Espflash { chip } => {
            let mut args = vec!["flash".to_string(), "--chip".to_string(), chip.to_string()];
            if let Some(port) = &opts.port {
                args.extend(["--port".to_string(), port.to_string_lossy().into_owned()]);
            }
            args.push(file);
            ("espflash", args)
        }
        Flasher::Picotool => {
            if opts.port.is_some() {
                bail!("--port picks an espflash board; a Pico is picked with --ser");
            }
            // `-f` reboots a running wasmicon firmware into BOOTSEL through its
            // reset interface, `-x` starts the new one.
            let mut args: Vec<String> = ["load", file.as_str(), "-t", "elf", "-f", "-x"]
                .map(str::to_string)
                .to_vec();
            if let Some(s) = &opts.ser {
                args.extend(["--ser".to_string(), s.clone()]);
            }
            ("picotool", args)
        }
    };
    ui::record("flasher", cmd);
    ui::outln!(
        "{} flashing {} {}",
        ui::step("->"),
        ui::em(&opts.id),
        ui::dim(format_args!("({name})"))
    );
    if matches!(slot.flasher, Flasher::Picotool) {
        // docs/TODO.md §8, stage (2).
        ui::outln!(
            "{}",
            ui::warn(
                "  note: whether `picotool load` of a firmware keeps the app, config and assets\n  \
                 slots of a Pico has not been checked on a board yet"
            )
        );
    }
    let ok = Command::new(cmd)
        .args(&args)
        .stdout(ui::child_stdout())
        .status()
        .with_context(|| format!("cannot start {cmd} (run `wasmicon doctor`)"))?
        .success();
    ui::record("flashed", &ok);
    if ok {
        ui::outln!("{} {} runs {}", ui::good("->"), p.name, opts.id);
    }
    Ok(ok)
}

/// The profile `check` and `deploy` judge an app against on `board`.
///
/// With a `[firmware]` pin whose manifest is installed, the pinned build's
/// own limits (`Config`, arena, scratch) replace the CLI's constants, and
/// its facts come along for the format checks (docs/firmware-manager.md §7).
/// Otherwise the constants, as before; the note says which was used when a
/// pin exists.
///
/// # Errors
/// When the installed manifest cannot be read, or the pinned build speaks
/// another ABI than this CLI.
pub fn judged_profile(
    project: Option<&crate::manifest::Manifest>,
    board: &'static Profile,
) -> Result<(&'static Profile, Option<manifest::Facts>, Option<String>)> {
    judged_profile_from(project, board, store::manifest)
}

/// `judged_profile` with the installed manifests looked up by `installed`.
/// Wasmicon Studio has no firmware store and passes a lookup that finds
/// none, so a pin is judged against the built-in profile, as for a pin
/// that is not installed.
///
/// # Errors
/// As `judged_profile`.
pub fn judged_profile_from(
    project: Option<&crate::manifest::Manifest>,
    board: &'static Profile,
    installed: impl Fn(&str) -> Result<Option<manifest::Manifest>>,
) -> Result<(&'static Profile, Option<manifest::Facts>, Option<String>)> {
    let Some(id) = project.and_then(|m| m.pinned_build(board)) else {
        return Ok((board, None, None));
    };
    let version = id.split('/').next().unwrap_or_default();
    let Some(build) = installed(version)?.and_then(|m| m.find(&id).cloned()) else {
        return Ok((
            board,
            None,
            Some(format!(
                "the pinned {id} is not installed; judged against this wasmicon's built-in \
                 {} profile (wasmicon fw install {version} --board {})",
                board.name, board.name
            )),
        ));
    };
    let f = build.facts;
    if f.abi != wasmicon_core::generated::PACKAGE {
        bail!(
            "the pinned {id} implements {}, but this wasmicon writes apps for {}",
            f.abi,
            wasmicon_core::generated::PACKAGE
        );
    }
    let to_usize = |n: u64| usize::try_from(n).unwrap_or(usize::MAX);
    let mut p = *board;
    p.config.max_memory_pages = f.max_memory_pages;
    p.config.max_value_stack = to_usize(f.max_value_stack);
    p.config.max_control_depth = to_usize(f.max_control_depth);
    p.config.max_locals = to_usize(f.max_locals);
    p.config.max_table_elems = f.max_table_elems;
    p.config.max_call_depth = to_usize(f.max_call_depth);
    p.config.operand_stack_slots = to_usize(f.operand_stack_slots);
    p.arena = to_usize(f.arena);
    p.scratch = to_usize(f.scratch);
    // One profile per board and command run; the CLI exits soon after.
    let p: &'static Profile = Box::leak(Box::new(p));
    Ok((
        p,
        Some(f),
        Some(format!("judged against {id} (its installed manifest)")),
    ))
}

/// Refuses a deploy whose config slot or app slot is newer than the pinned
/// build reads: it would refuse the table, roles included
/// (docs/firmware-manager.md §7).
///
/// # Errors
/// When a format is newer than the build's.
pub fn check_formats(f: &manifest::Facts, roles_version: u16) -> Result<()> {
    if u32::from(roles_version) > f.roles_format {
        bail!(
            "this deploy writes config slot format {roles_version}, but the pinned build reads \
             up to {}; use a newer release or drop what needs the newer format",
            f.roles_format
        );
    }
    if u32::from(wasmicon_port::slot::FORMAT_VERSION) > f.slot_format {
        bail!(
            "this wasmicon writes app slot format {}, but the pinned build reads {}",
            wasmicon_port::slot::FORMAT_VERSION,
            f.slot_format
        );
    }
    Ok(())
}
