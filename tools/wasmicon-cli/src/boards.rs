//! `wasmicon boards`: what each serial device on this machine is.
//!
//! The answer comes from the USB identity alone. No port is opened: opening
//! an ESP chip's USB-Serial-JTAG can reset the chip, and a listing must not
//! disturb a board that is running. No external tool runs either, so the
//! command answers the same with or without `picotool` or `espflash`.

use anstyle::{AnsiColor, Style};
use anyhow::Result;

use crate::monitor::{self, Own, PortInfo};
use crate::ui;

/// What a serial device is, as far as its USB identity tells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A port of the wasmicon firmware's own USB device, with the board
    /// named in its product string (`wasmicon rp2350` -> `rp2350`). The
    /// role is `None` where the OS does not report the interface number,
    /// which tells the console from the control port.
    Wasmicon { board: String, role: Option<Own> },
    /// An ESP chip's USB-Serial-JTAG, the board's console on the ESP ports.
    /// Espressif's identity is the same on every chip, so the S3, C5 and P4
    /// cannot be told apart here.
    EspUsb,
    /// Any other USB device: a USB-serial bridge, or a board whose firmware
    /// is not wasmicon. The product string, when the device gives one.
    Adapter { product: Option<String> },
    /// A port with no USB identity (a built-in UART, or an OS that does not
    /// report one).
    Unknown,
}

/// One line of the listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub path: String,
    pub kind: Kind,
    /// The USB VID and PID, when the port has a USB identity.
    pub id: Option<(u16, u16)>,
    /// The USB serial number: the chip id on the wasmicon firmware and on an
    /// ESP chip's USB-Serial-JTAG, which tells two boards of a kind apart
    /// (`--ser`).
    pub serial: Option<String>,
}

/// Classifies each port, in the order given (`monitor::ports` sorts them by
/// path).
#[must_use]
pub fn rows(ports: &[PortInfo]) -> Vec<Row> {
    ports.iter().map(row).collect()
}

fn row(port: &PortInfo) -> Row {
    let path = port.path.display().to_string();
    let Some(usb) = &port.usb else {
        return Row {
            path,
            kind: Kind::Unknown,
            id: None,
            serial: None,
        };
    };
    // The USB-Serial-JTAG first: `own` also calls its console `Console`, but
    // it carries no board name, and its single CDC pair is the board's own
    // USB whichever interface the OS reports.
    let kind = if port.is_usb_serial_jtag() {
        Kind::EspUsb
    } else {
        // `own` is `Some` only when the product string starts with
        // `monitor::OWN_PRODUCT`, so the rest of it is the board.
        let board = usb
            .product
            .as_deref()
            .and_then(|p| p.strip_prefix(crate::monitor::OWN_PRODUCT));
        // The product string alone says it is the firmware; only which of
        // its ports this is needs the interface number.
        match board {
            Some(board) if usb.vid == crate::monitor::OWN_VID => Kind::Wasmicon {
                board: board.to_string(),
                role: port.own(),
            },
            _ => Kind::Adapter {
                product: usb.product.clone(),
            },
        }
    };
    Row {
        path,
        kind,
        id: Some((usb.vid, usb.pid)),
        serial: usb.serial.clone(),
    }
}

/// The groups of the listing, in the order printed: what a reader looks for
/// first (a board running wasmicon) comes first. Each has a color for its
/// heading and its rows' facts, so the kinds read apart at a glance: green
/// for a board ready for `deploy`, none of the yellow and red that mean a
/// warning or a failure elsewhere (`ui`).
const GROUPS: [(&str, Style); 4] = [
    ("wasmicon firmware", ui::GOOD),
    (
        "ESP boards (their own USB; the S3, C5 and P4 look the same)",
        AnsiColor::Magenta.on_default(),
    ),
    ("USB-serial adapters", AnsiColor::Blue.on_default()),
    ("other serial ports", ui::EM),
];

fn group(kind: &Kind) -> usize {
    match kind {
        Kind::Wasmicon { .. } => 0,
        Kind::EspUsb => 1,
        Kind::Adapter { .. } => 2,
        Kind::Unknown => 3,
    }
}

/// What a row says after its path: the main fact, then the detail (dimmed).
fn columns(r: &Row) -> (String, String) {
    let serial = r
        .serial
        .as_deref()
        .map(|s| format!("serial {s}"))
        .unwrap_or_default();
    match &r.kind {
        Kind::Wasmicon { board, role } => {
            let what = match role {
                Some(Own::Console) => format!("{board} console"),
                Some(Own::Control) => format!("{board} control"),
                None => board.clone(),
            };
            (what, serial)
        }
        Kind::EspUsb => (String::new(), serial),
        Kind::Adapter { product } => (
            product
                .clone()
                .unwrap_or_else(|| "(no product name)".into()),
            r.id.map(|(vid, pid)| format!("{vid:04x}:{pid:04x}"))
                .unwrap_or_default(),
        ),
        Kind::Unknown => (String::new(), String::new()),
    }
}

/// The listing: a heading per kind of device, then one line per port. The
/// paths line up across the groups, and so do the facts within a group.
/// Only the headings, the facts and the details are styled (`Painted`
/// values pad their visible text), so the columns stay aligned with color
/// on.
#[must_use]
pub fn lines(rows: &[Row]) -> Vec<String> {
    let path_w = rows
        .iter()
        .map(|r| r.path.chars().count())
        .max()
        .unwrap_or(0);
    let mut out = Vec::new();
    for (g, &(heading, color)) in GROUPS.iter().enumerate() {
        let members: Vec<(&Row, (String, String))> = rows
            .iter()
            .filter(|r| group(&r.kind) == g)
            .map(|r| (r, columns(r)))
            .collect();
        if members.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(String::new());
        }
        out.push(ui::styled(color.bold(), heading).to_string());
        let what_w = members
            .iter()
            .map(|(_, (w, _))| w.chars().count())
            .max()
            .unwrap_or(0);
        for (r, (what, detail)) in members {
            let line = match (what.is_empty(), detail.is_empty()) {
                (true, true) => format!("  {}", r.path),
                (true, false) => format!("  {:<path_w$}  {}", r.path, ui::dim(&detail)),
                (false, true) => {
                    format!("  {:<path_w$}  {}", r.path, ui::styled(color, &what))
                }
                (false, false) => format!(
                    "  {:<path_w$}  {:<what_w$}  {}",
                    r.path,
                    ui::styled(color, &what),
                    ui::dim(&detail)
                ),
            };
            out.push(line);
        }
    }
    out
}

/// The line printed when no serial device is found.
pub const NONE_FOUND: &str = "no serial device found";

/// What the listing cannot show, and where to look instead.
pub const HINTS: &[&str] = &[
    "a Pico in BOOTSEL and a debug probe's SWD side are not serial ports, so they are not listed: `picotool info -a`",
    "the build a board runs: `wasmicon fw current --board <board>` (it resets the board)",
    "an ESP board behind a USB-serial bridge shows up as the adapter",
];

/// A hint dimmed, but for the commands in it (between backticks), which are
/// styled as commands to type. The backticks stay, so a pipe gets the same
/// text as before.
fn hint_line(hint: &str) -> String {
    hint.split('`')
        .enumerate()
        .filter(|(_, part)| !part.is_empty())
        .map(|(i, part)| {
            if i % 2 == 1 {
                ui::cmd(format_args!("`{part}`")).to_string()
            } else {
                ui::dim(part).to_string()
            }
        })
        .collect()
}

/// A device in the `--json` document: the facts of a `Row`, with the kind as
/// a word a program can match on.
#[derive(serde::Serialize)]
struct Device<'a> {
    path: &'a str,
    /// `wasmicon`, `esp_usb`, `adapter` or `unknown`.
    kind: &'static str,
    /// The board a wasmicon firmware names in its product string.
    board: Option<&'a str>,
    /// `console` or `control`, for a wasmicon firmware's port; `null` where
    /// the OS does not report the interface number that tells them apart.
    role: Option<&'static str>,
    /// An adapter's product string.
    product: Option<&'a str>,
    vid: Option<u16>,
    pid: Option<u16>,
    serial: Option<&'a str>,
}

impl<'a> Device<'a> {
    fn of(r: &'a Row) -> Self {
        let (kind, board, role, product) = match &r.kind {
            Kind::Wasmicon { board, role } => (
                "wasmicon",
                Some(board.as_str()),
                role.map(|r| match r {
                    Own::Console => "console",
                    Own::Control => "control",
                }),
                None,
            ),
            Kind::EspUsb => ("esp_usb", None, None, None),
            Kind::Adapter { product } => ("adapter", None, None, product.as_deref()),
            Kind::Unknown => ("unknown", None, None, None),
        };
        Self {
            path: &r.path,
            kind,
            board,
            role,
            product,
            vid: r.id.map(|(v, _)| v),
            pid: r.id.map(|(_, p)| p),
            serial: r.serial.as_deref(),
        }
    }
}

/// Lists the serial devices and what each one is. Finding none is not a
/// failure: it is the answer.
///
/// # Errors
/// None today; the `Result` matches the other commands for `dispatch`.
pub fn run() -> Result<bool> {
    let found = rows(&monitor::ports());
    ui::record("devices", &found.iter().map(Device::of).collect::<Vec<_>>());
    if found.is_empty() {
        ui::outln!("{NONE_FOUND}");
    } else {
        for line in lines(&found) {
            ui::outln!("{line}");
        }
    }
    // Indented like every other hint the CLI prints under its result.
    ui::outln!();
    for hint in HINTS {
        ui::outln!("  {}", hint_line(hint));
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::monitor::Usb;

    fn usb(
        path: &str,
        vid: u16,
        pid: u16,
        product: Option<&str>,
        interface: Option<u8>,
    ) -> PortInfo {
        PortInfo {
            path: PathBuf::from(path),
            usb: Some(Usb {
                vid,
                pid,
                product: product.map(str::to_string),
                serial: None,
                interface,
            }),
        }
    }

    fn sample() -> Vec<PortInfo> {
        vec![
            usb(
                "/dev/cu.usbmodem1101",
                0x2E8A,
                0x0009,
                Some("wasmicon rp2350"),
                Some(1),
            ),
            usb(
                "/dev/cu.usbmodem1103",
                0x2E8A,
                0x0009,
                Some("wasmicon rp2350"),
                Some(3),
            ),
            {
                let mut p = usb(
                    "/dev/cu.usbmodem2101",
                    0x303A,
                    0x1001,
                    Some("USB JTAG/serial debug unit"),
                    Some(0),
                );
                p.usb.as_mut().unwrap().serial = Some("30:ED:A0:E2:9D:0A".into());
                p
            },
            usb(
                "/dev/cu.usbserial-10",
                0x1A86,
                0x55D3,
                Some("USB Single Serial"),
                Some(0),
            ),
            usb("/dev/ttyUSB0", 0x10C4, 0xEA60, None, Some(0)),
            PortInfo {
                path: PathBuf::from("/dev/ttyACM9"),
                usb: None,
            },
        ]
    }

    #[test]
    fn each_kind_is_told_from_the_usb_identity() {
        let kinds: Vec<Kind> = rows(&sample()).into_iter().map(|r| r.kind).collect();
        assert_eq!(
            kinds,
            vec![
                Kind::Wasmicon {
                    board: "rp2350".into(),
                    role: Some(Own::Console)
                },
                Kind::Wasmicon {
                    board: "rp2350".into(),
                    role: Some(Own::Control)
                },
                Kind::EspUsb,
                Kind::Adapter {
                    product: Some("USB Single Serial".into())
                },
                Kind::Adapter { product: None },
                Kind::Unknown,
            ]
        );
    }

    #[test]
    fn the_listing_is_grouped_aligned_and_plain() {
        let got = lines(&rows(&sample()));
        let want = [
            "wasmicon firmware",
            "  /dev/cu.usbmodem1101  rp2350 console",
            "  /dev/cu.usbmodem1103  rp2350 control",
            "",
            "ESP boards (their own USB; the S3, C5 and P4 look the same)",
            "  /dev/cu.usbmodem2101  serial 30:ED:A0:E2:9D:0A",
            "",
            "USB-serial adapters",
            "  /dev/cu.usbserial-10  USB Single Serial  1a86:55d3",
            "  /dev/ttyUSB0          (no product name)  10c4:ea60",
            "",
            "other serial ports",
            "  /dev/ttyACM9",
        ];
        assert_eq!(got, want);
    }

    #[test]
    fn a_hint_keeps_its_text_without_color() {
        for hint in HINTS {
            assert_eq!(&hint_line(hint), hint);
        }
    }

    #[test]
    fn the_jtag_is_the_esp_board_on_any_interface() {
        let p = usb("/dev/ttyACM0", 0x303A, 0x1001, None, Some(2));
        assert_eq!(rows(&[p])[0].kind, Kind::EspUsb);
    }

    #[test]
    fn the_raspberry_pi_vid_alone_is_not_wasmicon() {
        // Same VID as the firmware, another product: a Pico running something
        // else, or a debug probe's UART.
        let p = usb(
            "/dev/ttyACM0",
            0x2E8A,
            0x000C,
            Some("Debugprobe on Pico (CMSIS-DAP)"),
            Some(1),
        );
        assert_eq!(
            rows(&[p])[0].kind,
            Kind::Adapter {
                product: Some("Debugprobe on Pico (CMSIS-DAP)".into())
            }
        );
    }

    #[test]
    fn the_firmware_without_an_interface_number_is_still_wasmicon() {
        // Some OSes report no interface number: the port is still the
        // firmware's, only not which of its two.
        let p = usb(
            "/dev/ttyACM0",
            0x2E8A,
            0x0009,
            Some("wasmicon rp2350"),
            None,
        );
        let r = rows(&[p]);
        assert_eq!(
            r[0].kind,
            Kind::Wasmicon {
                board: "rp2350".into(),
                role: None
            }
        );
        assert_eq!(columns(&r[0]).0, "rp2350");
    }

    #[test]
    fn widths_count_characters_not_bytes() {
        let rows = rows(&[
            usb("/dev/a", 0x1A86, 0x55D3, Some("Périphérique"), Some(0)),
            usb("/dev/b", 0x1A86, 0x55D3, Some("serial"), Some(0)),
        ]);
        let got = lines(&rows);
        // The detail column starts at the same character in both rows.
        let at = |l: &str| l.chars().position(|c| c == '1').unwrap();
        assert_eq!(at(&got[1]), at(&got[2]), "{got:?}");
    }

    #[test]
    fn nothing_found_is_an_empty_table() {
        assert!(rows(&[]).is_empty());
        assert!(lines(&[]).is_empty());
    }
}
