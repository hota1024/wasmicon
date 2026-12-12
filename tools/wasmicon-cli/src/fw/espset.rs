//! The flash set of an ESP firmware: the bootloader, the partition table and
//! the app image, each with the offset it is written at (docs/TODO.md §8-8).
//!
//! `espflash flash <ELF>` makes these three from the ELF and writes them.
//! A tool without espflash (Wasmicon Studio writes through esptool-js,
//! which has no ELF conversion and no bootloader) needs them as files. They
//! come from one `espflash save-image --merge --skip-padding` run, cut at
//! the offsets, so they are the bytes espflash would write; a merged image
//! is not shipped whole, because written from 0 it would also erase the
//! sectors between the partition table and the app (0x9000..0x10000).

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;

use wasmicon_port::profile::{Flasher, Profile};

use super::ESP_IMAGE_AT;

/// Where the partition table sits on every ESP chip espflash supports.
pub const PARTITION_TABLE_AT: u32 = 0x8000;
/// The partition table and the sectors after it up to the app, which the
/// set never writes (`nvs` and `phy_init` in espflash's default table).
const PARTITION_TABLE_END: u32 = 0x9000;
const SECTOR: u32 = 0x1000;

/// One file of a flash set, as a manifest lists it.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(deny_unknown_fields)]
pub struct FlashFile {
    /// `bootloader`, `partition-table` or `app`.
    pub what: String,
    /// Where in flash the file is written.
    pub offset: u32,
    pub file: String,
    pub sha256: String,
    pub size: u64,
}

/// One piece of a flash set before it is written to a file.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Piece {
    pub what: &'static str,
    pub offset: u32,
    pub bytes: Vec<u8>,
}

/// Where the second-stage bootloader starts on `chip`.
///
/// # Errors
/// For a chip no profile uses.
pub fn bootloader_at(chip: &str) -> Result<u32> {
    match chip {
        "esp32s3" => Ok(0x0),
        "esp32c5" | "esp32p4" => Ok(0x2000),
        _ => bail!("no flash layout is known for {chip}"),
    }
}

/// The flash size `p` is built for: where its assets slot ends, which is
/// the profile's flash (`profile::assets_after`). A larger chip runs the
/// set as well; the bootloader then uses the first part of its flash only.
///
/// # Errors
/// When `p` has no assets slot.
pub fn flash_size(p: &Profile) -> Result<u32> {
    let a = p
        .assets
        .with_context(|| format!("{} has no assets slot", p.name))?;
    Ok(a.offset + a.len)
}

/// `espflash save-image --flash-size` spelling of `bytes`.
fn size_arg(bytes: u32) -> Result<String> {
    if bytes < 1 << 20 || !bytes.is_power_of_two() {
        bail!("flash size {bytes} B is not one espflash takes");
    }
    Ok(format!("{}mb", bytes >> 20))
}

/// Cuts a merged image (`espflash save-image --merge --skip-padding`) into
/// the bootloader, the partition table and the app, and checks that the
/// app ends before `slot_at`.
///
/// The bootloader and the partition table are taken up to the end of the
/// sector holding their last byte, so the 0xff bytes cut off lie in a
/// sector the write erases anyway.
///
/// # Errors
/// When the image is not laid out as espflash lays it out, holds data
/// between the partition table and the app, or reaches `slot_at`.
pub fn split(merged: &[u8], boot_at: u32, slot_at: u32) -> Result<Vec<Piece>> {
    let len = u32::try_from(merged.len()).context("merged image too large")?;
    let app_at = ESP_IMAGE_AT;
    if len <= app_at {
        bail!("the merged image ends at {len:#x}, before the app at {app_at:#x}");
    }
    if len > slot_at {
        bail!(
            "the firmware image ends at {len:#x}; it reaches the app slot at {slot_at:#x} \
             (docs/firmware-manager.md §10)"
        );
    }
    let at = |o: u32| o as usize;
    if merged[..at(boot_at)].iter().any(|&b| b != 0xff) {
        bail!("the merged image holds data before the bootloader at {boot_at:#x}");
    }
    if merged[at(PARTITION_TABLE_END)..at(app_at)]
        .iter()
        .any(|&b| b != 0xff)
    {
        bail!(
            "the merged image holds data between {PARTITION_TABLE_END:#x} and the app at \
             {app_at:#x}"
        );
    }
    let used_until = |from: u32, to: u32| -> Result<u32> {
        let end = merged[at(from)..at(to)]
            .iter()
            .rposition(|&b| b != 0xff)
            .with_context(|| format!("the merged image is empty at {from:#x}"))?;
        let end = from + u32::try_from(end).unwrap_or(u32::MAX) + 1;
        Ok(end.div_ceil(SECTOR) * SECTOR)
    };
    let boot_end = used_until(boot_at, PARTITION_TABLE_AT)?;
    let table_end = used_until(PARTITION_TABLE_AT, PARTITION_TABLE_END)?;
    if merged[at(boot_at)] != 0xE9 || merged[at(app_at)] != 0xE9 {
        bail!("the merged image has no ESP image header at the bootloader or the app");
    }
    Ok(vec![
        Piece {
            what: "bootloader",
            offset: boot_at,
            bytes: merged[at(boot_at)..at(boot_end)].to_vec(),
        },
        Piece {
            what: "partition-table",
            offset: PARTITION_TABLE_AT,
            bytes: merged[at(PARTITION_TABLE_AT)..at(table_end)].to_vec(),
        },
        Piece {
            what: "app",
            offset: app_at,
            bytes: merged[at(app_at)..].to_vec(),
        },
    ])
}

/// Makes the flash set of the ESP firmware `elf` of profile `p` with
/// espflash.
///
/// # Errors
/// When `p` is not an ESP profile, espflash cannot be run or fails, or the
/// image does not fit before the app slot.
pub fn make(p: &Profile, elf: &Path) -> Result<Vec<Piece>> {
    let Some(slot) = p.slot else {
        bail!("{} has no firmware", p.name);
    };
    let Flasher::Espflash { chip } = slot.flasher else {
        bail!("{} is not an ESP board", p.name);
    };
    let dir = std::env::temp_dir().join(format!("wasmicon-espset-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let bin = dir.join("merged.bin");
    let out = Command::new("espflash")
        .args(["save-image", "--chip", chip, "--merge", "--skip-padding"])
        .args(["--flash-size", &size_arg(flash_size(p)?)?])
        .arg(elf)
        .arg(&bin)
        .output()
        .context("cannot start espflash (run `wasmicon doctor`)")?;
    if !out.status.success() {
        let _ = std::fs::remove_dir_all(&dir);
        bail!(
            "espflash save-image failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let merged = std::fs::read(&bin);
    let _ = std::fs::remove_dir_all(&dir);
    split(&merged?, bootloader_at(chip)?, slot.offset)
}

/// The file of piece `what` next to the ELF named `elf_name`.
#[must_use]
pub fn file_name(elf_name: &str, what: &str) -> String {
    let stem = elf_name.strip_suffix(".elf").unwrap_or(elf_name);
    format!("{stem}.{what}.bin")
}

/// Writes the pieces next to the ELF `elf_name` in `dir` and describes them.
///
/// # Errors
/// When a file cannot be written.
pub fn write(dir: &Path, elf_name: &str, pieces: &[Piece]) -> Result<Vec<FlashFile>> {
    use sha2::{Digest, Sha256};
    pieces
        .iter()
        .map(|piece| {
            let file = file_name(elf_name, piece.what);
            let path = dir.join(&file);
            std::fs::write(&path, &piece.bytes)
                .with_context(|| format!("cannot write `{}`", path.display()))?;
            Ok(FlashFile {
                what: piece.what.to_string(),
                offset: piece.offset,
                file,
                sha256: format!("{:x}", Sha256::digest(&piece.bytes)),
                size: piece.bytes.len() as u64,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A merged image shaped as espflash writes it: 0xff up to the
    /// bootloader, then the bootloader, the table at 0x8000 and the app at
    /// 0x10000.
    fn merged(boot_at: u32, boot_len: usize, table_len: usize, app_len: usize) -> Vec<u8> {
        let mut m = vec![0xff; 0x10000 + app_len];
        let b = boot_at as usize;
        m[b..b + boot_len].fill(0x11);
        m[b] = 0xE9;
        m[0x8000..0x8000 + table_len].fill(0x22);
        m[0x10000..].fill(0x33);
        m[0x10000] = 0xE9;
        m
    }

    #[test]
    fn pieces_sit_at_their_offsets_and_end_on_a_sector() {
        let m = merged(0x2000, 0x5241, 0x80, 0x3_0001);
        let p = split(&m, 0x2000, 0x10_0000).unwrap();
        assert_eq!(
            p.iter().map(|p| (p.what, p.offset)).collect::<Vec<_>>(),
            [
                ("bootloader", 0x2000),
                ("partition-table", 0x8000),
                ("app", 0x1_0000)
            ]
        );
        assert_eq!(p[0].bytes.len(), 0x6000);
        assert_eq!(p[1].bytes.len(), 0x1000);
        assert_eq!(p[2].bytes.len(), 0x3_0001);
        // Every piece is the merged image's own bytes at its offset.
        for piece in &p {
            let o = piece.offset as usize;
            assert_eq!(piece.bytes, m[o..o + piece.bytes.len()]);
        }
    }

    #[test]
    fn data_between_the_table_and_the_app_is_refused() {
        let mut m = merged(0, 0x5000, 0x80, 0x100);
        m[0x9000] = 0;
        assert!(split(&m, 0, 0x10_0000).is_err());
    }

    #[test]
    fn an_image_reaching_the_slot_is_refused() {
        let m = merged(0, 0x5000, 0x80, 0xF_0001);
        let e = split(&m, 0, 0x10_0000).unwrap_err().to_string();
        assert!(e.contains("app slot"), "{e}");
    }

    #[test]
    fn the_flash_size_is_the_profile_s() {
        let p = crate::pack::resolve_board("esp32s3").unwrap();
        assert_eq!(size_arg(flash_size(p).unwrap()).unwrap(), "8mb");
        let p = crate::pack::resolve_board("esp32c5").unwrap();
        assert_eq!(size_arg(flash_size(p).unwrap()).unwrap(), "16mb");
    }

    #[test]
    fn files_are_named_after_the_elf() {
        assert_eq!(
            file_name("wasmicon-esp32s3-notrace-0.1.0.elf", "app"),
            "wasmicon-esp32s3-notrace-0.1.0.app.bin"
        );
    }

    /// The pieces of a real build equal what espflash makes for the app
    /// alone. Skipped without espflash or without a built ESP32-S3 port.
    #[test]
    fn a_real_build_splits_into_espflash_s_app_image() {
        let elf = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../ports/esp32s3/target/xtensa-esp32s3-none-elf/release/wasmicon-esp32s3");
        if !elf.exists() || Command::new("espflash").arg("--version").output().is_err() {
            return;
        }
        let p = crate::pack::resolve_board("esp32s3").unwrap();
        let pieces = make(p, &elf).unwrap();
        let dir = std::env::temp_dir().join(format!("wasmicon-espset-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let app = dir.join("app.bin");
        let ok = Command::new("espflash")
            .args(["save-image", "--chip", "esp32s3", "--flash-size", "8mb"])
            .arg(&elf)
            .arg(&app)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        assert_eq!(pieces[2].bytes, std::fs::read(&app).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
