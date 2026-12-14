//! `wasmicon boards`: what each serial device on this machine is.
//!
//! The answer comes from the USB identity alone. No port is opened: opening
//! an ESP chip's USB-Serial-JTAG can reset the chip, and a listing must not
//! disturb a board that is running. No external tool runs either, so the
//! command answers the same with or without `picotool` or `espflash`.

use anyhow::Result;

use crate::monitor::{self, Own, PortInfo};
use crate::ui;

/// What a serial device is, as far as its USB identity tells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A port of the wasmicon firmware's own USB device, with the board
    /// named in its product string (`wasmicon rp2350` -> `rp2350`).
    Wasmicon { board: String, role: Own },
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

impl Kind {
    /// The text of the kind column.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Wasmicon { board, role } => {
                let role = match role {
                    Own::Console => "console",
                    Own::Control => "control",
                };
                format!("wasmicon {board} {role}")
            }
            Self::EspUsb => "ESP board's own USB (USB-Serial-JTAG)".to_string(),
            Self::Adapter { product: Some(p) } => format!("USB-serial adapter: {p}"),
            Self::Adapter { product: None } => "USB-serial adapter".to_string(),
            Self::Unknown => String::new(),
        }
    }
}

/// One line of the listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub path: String,
    pub kind: Kind,
    /// The USB VID and PID, when the port has a USB identity.
    pub id: Option<(u16, u16)>,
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
        match (port.own(), board) {
            (Some(role), Some(board)) => Kind::Wasmicon {
                board: board.to_string(),
                role,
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
    }
}

/// The table, one line per row. The columns are padded from the data, and
/// only the kind is styled (`ui::em` pads its visible text, so the columns
/// stay aligned with color on). The paths and ids stay plain for scripts.
#[must_use]
pub fn lines(rows: &[Row]) -> Vec<String> {
    let labels: Vec<String> = rows.iter().map(|r| r.kind.label()).collect();
    let path_w = rows.iter().map(|r| r.path.len()).max().unwrap_or(0);
    let kind_w = labels.iter().map(String::len).max().unwrap_or(0);
    rows.iter()
        .zip(&labels)
        .map(|(r, label)| match r.id {
            Some((vid, pid)) => format!(
                "{:<path_w$}  {:<kind_w$}  ({vid:04x}:{pid:04x})",
                r.path,
                ui::em(label)
            ),
            // No USB identity: the path is all there is to say.
            None => r.path.clone(),
        })
        .collect()
}

/// The line printed when no serial device is found.
pub const NONE_FOUND: &str = "no serial device found";

/// What the listing cannot show, and where to look instead.
pub const HINTS: &[&str] = &[
    "a Pico in BOOTSEL and a debug probe's SWD side are not serial ports, so they are not listed: `picotool info -a`",
    "the build a board runs: `wasmicon fw current --board <board>` (it resets the board)",
    "an ESP board behind a USB-serial bridge shows up as the adapter",
];

/// Lists the serial devices and what each one is. Finding none is not a
/// failure: it is the answer.
///
/// # Errors
/// None today; the `Result` matches the other commands for `dispatch`.
pub fn run() -> Result<bool> {
    let found = rows(&monitor::ports());
    if found.is_empty() {
        ui::outln!("{NONE_FOUND}");
    } else {
        for line in lines(&found) {
            ui::outln!("{line}");
        }
    }
    // Indented like every other hint the CLI prints under its result.
    for hint in HINTS {
        ui::outln!("{}", ui::dim(format_args!("  {hint}")));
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
            usb(
                "/dev/cu.usbmodem2101",
                0x303A,
                0x1001,
                Some("USB JTAG/serial debug unit"),
                Some(0),
            ),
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
                    role: Own::Console
                },
                Kind::Wasmicon {
                    board: "rp2350".into(),
                    role: Own::Control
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
    fn the_table_is_aligned_and_plain() {
        let got = lines(&rows(&sample()));
        let want = [
            "/dev/cu.usbmodem1101  wasmicon rp2350 console                (2e8a:0009)",
            "/dev/cu.usbmodem1103  wasmicon rp2350 control                (2e8a:0009)",
            "/dev/cu.usbmodem2101  ESP board's own USB (USB-Serial-JTAG)  (303a:1001)",
            "/dev/cu.usbserial-10  USB-serial adapter: USB Single Serial  (1a86:55d3)",
            "/dev/ttyUSB0          USB-serial adapter                     (10c4:ea60)",
            "/dev/ttyACM9",
        ];
        assert_eq!(got, want);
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
    fn nothing_found_is_an_empty_table() {
        assert!(rows(&[]).is_empty());
        assert!(lines(&[]).is_empty());
    }
}
