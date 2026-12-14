//! `fw current`: the build on the board, read in the flasher session with no
//! firmware running (docs/firmware-manager.md §6, docs/TODO.md §8-6).
//!
//! The firmware carries its build name and `<profile>/<variant>` in flash
//! (`ports/common/build/git.rs`): on the ESP chips in the app descriptor at
//! the start of the image, on the Pico family as picotool binary info.

use anyhow::{Context, Result, bail};
use std::path::PathBuf;
use std::process::Command;

use wasmicon_port::profile::{Flasher, Profile};

use super::ESP_IMAGE_AT;

/// Where the app descriptor sits in an ESP image: after the 24-byte image
/// header and the 8-byte header of the first segment.
const DESC_AT: usize = 0x20;
/// `ESP_APP_DESC_MAGIC_WORD`.
const DESC_MAGIC: u32 = 0xABCD_5432;
/// Offsets of `version` and `project_name` in the descriptor, 32 bytes each.
const VERSION_AT: usize = 16;
const PROJECT_AT: usize = 48;
/// Bytes read from flash: up to the end of `project_name`.
pub const ESP_HEAD_LEN: usize = DESC_AT + PROJECT_AT + 32;

/// A NUL-terminated string of a fixed-size field.
fn cstr(field: &[u8]) -> String {
    let end = field.iter().position(|b| *b == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

/// The build name and `<profile>/<variant>` from the first bytes of an ESP
/// image (as in flash at `ESP_IMAGE_AT`, or an `espflash save-image` file).
///
/// # Errors
/// When the bytes are not an image with an app descriptor.
pub fn parse_esp_head(head: &[u8]) -> Result<(String, String)> {
    if head.len() < ESP_HEAD_LEN || head[0] != 0xE9 {
        bail!("no firmware image at {ESP_IMAGE_AT:#x} (flash erased, or not an ESP image)");
    }
    let desc = &head[DESC_AT..];
    let magic = u32::from_le_bytes([desc[0], desc[1], desc[2], desc[3]]);
    if magic != DESC_MAGIC {
        bail!("the firmware image has no app descriptor");
    }
    Ok((
        cstr(&desc[VERSION_AT..VERSION_AT + 32]),
        cstr(&desc[PROJECT_AT..PROJECT_AT + 32]),
    ))
}

/// The build name and `<profile>/<variant>` from `picotool info` output
/// (its `name:` and `version:` lines).
///
/// # Errors
/// When either line is missing.
pub fn parse_picotool_info(text: &str) -> Result<(String, String)> {
    let field = |key: &str| {
        text.lines()
            .find_map(|l| l.trim().strip_prefix(key))
            .map(|v| v.trim().to_string())
    };
    let name = field("name:").context("picotool reports no program name")?;
    let version = field("version:").context("picotool reports no program version")?;
    Ok((version, name))
}

/// Joins what the firmware carries into its build ID, after checking that
/// it is one (a firmware from before the build ID carries the package name
/// and version instead).
///
/// # Errors
/// When the pair is not a wasmicon build ID.
pub fn build_id((version, id): (String, String)) -> Result<String> {
    let full = format!("{version}/{id}");
    super::parse_id(&full).with_context(|| {
        format!("the board's firmware does not name a build (`{full}`); it predates `fw`")
    })?;
    Ok(full)
}

/// What reading the board gave.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum BoardBuild {
    /// The build ID the firmware carries.
    Build(String),
    /// A firmware from before the build ID: what it carries instead.
    Predates(String),
    /// The flasher could not read it, or flash holds no firmware image.
    Unreadable(String),
}

impl BoardBuild {
    /// Sorts a pair the firmware carried into a build ID or a firmware from
    /// before it.
    #[must_use]
    pub fn of(pair: (String, String)) -> BoardBuild {
        let raw = format!("{}/{}", pair.0, pair.1);
        match build_id(pair) {
            Ok(id) => BoardBuild::Build(id),
            Err(_) => BoardBuild::Predates(raw),
        }
    }
}

/// Options of `fw current`.
pub struct Current {
    pub board: &'static Profile,
    pub port: Option<PathBuf>,
    pub ser: Option<String>,
    /// Leave an ESP chip in its bootloader after the read (`espflash
    /// --after no-reset`) instead of restarting the firmware: `deploy
    /// --monitor` reads the build before writing a new app, and a restart
    /// would run the old one first. The Pico's `picotool info -f` always
    /// reboots back into the firmware.
    pub halt: bool,
}

/// Reads the build ID of the firmware on the board.
///
/// # Errors
/// When the flasher cannot be run or fails, or the firmware names no build.
pub fn read(opts: &Current) -> Result<String> {
    match read_build(opts)? {
        BoardBuild::Build(id) => Ok(id),
        BoardBuild::Predates(raw) => {
            bail!("the board's firmware does not name a build (`{raw}`); it predates `fw`")
        }
        BoardBuild::Unreadable(why) => bail!("{why}"),
    }
}

/// `read`, telling a firmware from before the build ID apart from a board
/// that could not be read, which `deploy::gate` treats differently.
///
/// # Errors
/// Only for options that do not fit the board (`--ser` on an espflash
/// board, `--port` on a Pico) or a board with no firmware; what the board
/// gives is a `BoardBuild`.
pub fn read_build(opts: &Current) -> Result<BoardBuild> {
    let Some(slot) = opts.board.slot else {
        bail!("{} has no firmware", opts.board.name);
    };
    crate::deploy::check_ser(opts.ser.as_deref(), slot.flasher)?;
    match slot.flasher {
        Flasher::Espflash { .. } => {
            let dir = std::env::temp_dir().join(format!("wasmicon-current-{}", std::process::id()));
            std::fs::create_dir_all(&dir)?;
            let file = dir.join("head.bin");
            let mut cmd = Command::new("espflash");
            cmd.arg("read-flash");
            if opts.halt {
                cmd.args(["--after", "no-reset"]);
            }
            if let Some(p) = &opts.port {
                cmd.arg("--port").arg(p);
            }
            cmd.arg(format!("{ESP_IMAGE_AT:#x}"))
                .arg(ESP_HEAD_LEN.to_string())
                .arg(&file);
            let ok = cmd
                .stdout(crate::ui::child_stdout())
                .status()
                .is_ok_and(|s| s.success());
            let head = std::fs::read(&file).ok();
            let _ = std::fs::remove_dir_all(&dir);
            let Some(head) = head.filter(|_| ok) else {
                return Ok(BoardBuild::Unreadable(
                    "espflash could not read the board's flash".to_string(),
                ));
            };
            Ok(match parse_esp_head(&head) {
                Ok(pair) => BoardBuild::of(pair),
                Err(e) => BoardBuild::Unreadable(format!("{e:#}")),
            })
        }
        Flasher::Picotool => {
            if opts.port.is_some() {
                bail!("--port picks an espflash board; a Pico is picked with --ser");
            }
            // `-f` reboots a running wasmicon firmware into BOOTSEL and back.
            let mut cmd = Command::new("picotool");
            cmd.args(["info", "-f"]);
            if let Some(s) = &opts.ser {
                cmd.args(["--ser", s]);
            }
            let out = match cmd.output() {
                Ok(o) if o.status.success() => o,
                Ok(o) => {
                    return Ok(BoardBuild::Unreadable(format!(
                        "picotool could not read the board: {}",
                        String::from_utf8_lossy(&o.stderr).trim()
                    )));
                }
                Err(e) => {
                    return Ok(BoardBuild::Unreadable(format!(
                        "cannot start picotool: {e}"
                    )));
                }
            };
            Ok(
                match parse_picotool_info(&String::from_utf8_lossy(&out.stdout)) {
                    Ok(pair) => BoardBuild::of(pair),
                    // A firmware without binary info, as every one before the build ID.
                    Err(e) => BoardBuild::Predates(format!("{e:#}")),
                },
            )
        }
    }
}
