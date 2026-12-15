//! The manifest of a set of firmware builds (docs/firmware-manager.md §7, §9).
//!
//! One `manifest.toml` per release (or local build) lists its files with
//! their SHA-256 and, per build, every compatibility axis of
//! docs/app-workflow.md §3.8 and the whole `Config` that `check` judges an
//! app against. `fw install` verifies files by it; `check` and `deploy` will
//! read the axes from it instead of the `Profile` constants (stage 4 of
//! docs/TODO.md §8).

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::Path;

use wasmicon_port::profile::{Flasher, Profile};

/// Version of this format. A reader refuses a newer one. Format 2 added the
/// ESP flash sets (`Entry::flash`).
pub const FORMAT: u32 = 2;

/// One build file, as `fw release-build` describes it next to the file.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// `<version>/<profile>/<variant>`.
    pub id: String,
    pub profile: String,
    pub variant: String,
    /// The file name, next to the manifest.
    pub file: String,
    pub sha256: String,
    pub size: u64,
    /// `git describe` of the source.
    pub git: String,
    /// On the ESP boards of a release: the bootloader, partition table and
    /// app image made from the ELF, for a tool that writes bytes at offsets
    /// instead of flashing the ELF with espflash (`fw::espset`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flash: Vec<super::espset::FlashFile>,
}

/// What a firmware of one profile reads and offers, from its `Profile`.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Facts {
    /// `wasmicon:hal@...`.
    pub abi: String,
    /// `wasmicon:device@...`, for a profile with a display or touch panel.
    pub device: Option<String>,
    /// `espflash:<chip>` or `picotool`.
    pub flasher: String,
    /// Format versions the firmware reads.
    pub slot_format: u32,
    pub roles_format: u32,
    pub assets_format: u32,
    pub interfaces: Vec<String>,
    pub display_drivers: Vec<String>,
    pub touch_drivers: Vec<String>,
    /// The runtime limits (`Config`) and the arena an app gets.
    pub max_memory_pages: u32,
    pub max_value_stack: u64,
    pub max_control_depth: u64,
    pub max_locals: u64,
    pub max_table_elems: u32,
    pub max_call_depth: u64,
    pub operand_stack_slots: u64,
    pub arena: u64,
    pub scratch: u64,
}

impl Facts {
    /// The facts of `p` as this CLI knows them.
    #[must_use]
    pub fn of(p: &Profile) -> Facts {
        let i = p.interfaces;
        let interfaces = [
            (i.gpio, "gpio"),
            (i.i2c, "i2c"),
            (i.spi, "spi"),
            (i.time, "time"),
            (i.console, "console"),
            (i.board, "board"),
            (i.assets, "assets"),
            (i.uart, "uart"),
            (i.display, "display"),
            (i.touch, "touch"),
        ]
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, n)| (*n).to_string())
        .collect();
        let flasher = match p.slot.map(|s| s.flasher) {
            Some(Flasher::Espflash { chip }) => format!("espflash:{chip}"),
            Some(Flasher::Picotool) => "picotool".to_string(),
            None => "none".to_string(),
        };
        let c = p.config;
        Facts {
            abi: wasmicon_core::generated::PACKAGE.to_string(),
            device: (i.display || i.touch)
                .then(|| wasmicon_core::generated::DEVICE_PACKAGE.to_string()),
            flasher,
            slot_format: u32::from(wasmicon_port::slot::FORMAT_VERSION),
            roles_format: u32::from(wasmicon_port::roles::FORMAT_VERSION),
            assets_format: u32::from(wasmicon_port::assets::FORMAT_VERSION),
            interfaces,
            display_drivers: i.display_drivers.iter().map(|s| (*s).to_string()).collect(),
            touch_drivers: i.touch_drivers.iter().map(|s| (*s).to_string()).collect(),
            max_memory_pages: c.max_memory_pages,
            max_value_stack: c.max_value_stack as u64,
            max_control_depth: c.max_control_depth as u64,
            max_locals: c.max_locals as u64,
            max_table_elems: c.max_table_elems,
            max_call_depth: c.max_call_depth as u64,
            operand_stack_slots: c.operand_stack_slots as u64,
            arena: p.arena as u64,
            scratch: p.scratch as u64,
        }
    }
}

/// One build in the manifest.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Build {
    pub entry: Entry,
    pub facts: Facts,
}

/// `manifest.toml`.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub format: u32,
    /// The build name every build carries (`0.3.1`, `0.3.1+local.<hash>`).
    pub version: String,
    #[serde(rename = "build")]
    pub builds: Vec<Build>,
}

impl Manifest {
    /// Reads and checks a manifest.
    ///
    /// # Errors
    /// When the text is not a manifest, its format is newer than this CLI
    /// reads, or a build does not carry the manifest's version.
    pub fn parse(text: &str) -> Result<Manifest> {
        let m: Manifest = toml::from_str(text).context("not a firmware manifest")?;
        if m.format > FORMAT {
            bail!(
                "the firmware manifest is format {}, newer than this wasmicon reads (up to {FORMAT})",
                m.format
            );
        }
        for b in &m.builds {
            if !b.entry.id.starts_with(&format!("{}/", m.version)) {
                bail!("build `{}` is not of version {}", b.entry.id, m.version);
            }
        }
        Ok(m)
    }

    /// The build with ID `id`.
    #[must_use]
    pub fn find(&self, id: &str) -> Option<&Build> {
        self.builds.iter().find(|b| b.entry.id == id)
    }
}

/// Gathers the fragments `fw release-build` wrote in `dir` into
/// `dir/manifest.toml`, adding each profile's facts.
///
/// # Errors
/// When a fragment cannot be read, names an unknown profile or another
/// version, or the manifest cannot be written.
pub fn write(dir: &Path, version: &str) -> Result<Manifest> {
    crate::ui::record("version", version);
    let mut builds = Vec::new();
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .with_context(|| format!("cannot read `{}`", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension().is_some_and(|x| x == "toml")
                && p.file_name().is_some_and(|n| n != "manifest.toml")
        })
        .collect();
    names.sort();
    for path in names {
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("cannot read `{}`", path.display()))?;
        let entry: Entry = toml::from_str(&text)
            .with_context(|| format!("`{}` is not a build entry", path.display()))?;
        let p = crate::pack::resolve_board(&entry.profile)?;
        builds.push(Build {
            entry,
            facts: Facts::of(p),
        });
    }
    if builds.is_empty() {
        bail!("no build entries in `{}`", dir.display());
    }
    let m = Manifest {
        format: FORMAT,
        version: version.to_string(),
        builds,
    };
    // Checks the version of every build the same way a reader does.
    let text = toml::to_string(&m)?;
    Manifest::parse(&text)?;
    let out = dir.join("manifest.toml");
    std::fs::write(&out, text).with_context(|| format!("cannot write `{}`", out.display()))?;
    crate::ui::record("manifest", &out.to_string_lossy());
    let listed: Vec<super::BuildJson> = m
        .builds
        .iter()
        .map(|b| super::BuildJson::of(&b.entry, &dir.join(&b.entry.file)))
        .collect();
    crate::ui::record("builds", &listed);
    Ok(m)
}
