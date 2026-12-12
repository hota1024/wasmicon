//! Header layouts of the circuit boards, for the picture of a board in
//! Studio's pin diagram (`layouts/<wiring>.toml`).
//!
//! A layout is the order of the pins on the board's headers and the name the
//! board maker's pinout gives each, taken from that pinout (each file names
//! its sources). It is presentation: which pins a guest may open, and how
//! buses route, stay in the profiles. A board without a layout file gets the
//! plain GPIO grid; so does a board whose pin order no source settles (the
//! M5Stack Tab5's M5-Bus does not say which corner is pin 1). Every GPIO a
//! layout names is checked against the profile, so a layout cannot offer a
//! pin the firmware does not have.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

use wasmicon_port::profile::Profile;

/// The layout files, by the wiring table name they draw.
const FILES: &[(&str, &str)] = &[
    ("rp2350", include_str!("../layouts/rp2350.toml")),
    ("esp32s3", include_str!("../layouts/esp32s3.toml")),
    ("esp32s3-lcd2", include_str!("../layouts/esp32s3-lcd2.toml")),
    ("esp32c5", include_str!("../layouts/esp32c5.toml")),
];

#[derive(Deserialize, Serialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub title: String,
    /// Which side of the board the picture shows ("top view", "back view").
    pub view: String,
    pub sources: Vec<String>,
    /// What sits at the top and bottom edge of the picture, for orientation.
    pub top: String,
    pub bottom: String,
    pub headers: Vec<Header>,
}

#[derive(Deserialize, Serialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Header {
    pub name: String,
    /// `left` or `right`: every board here has its headers on the long edges.
    pub edge: String,
    /// Pins from the top of the picture to the bottom.
    pub pins: Vec<Pin>,
}

#[derive(Deserialize, Serialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    /// The pin's number on its header, as the source numbers it.
    pub number: u32,
    pub label: String,
    #[serde(default)]
    pub gpio: Option<u32>,
    /// `gpio` (the default with a GPIO), `power`, `ground` or `other`.
    #[serde(default)]
    pub kind: Option<String>,
}

/// The layout of the circuit board `p` reads its wiring from, checked
/// against `p`; `None` when there is no layout file for it.
///
/// # Errors
/// When the file does not parse or does not fit the profile.
pub fn for_profile(p: &Profile) -> Result<Option<Layout>> {
    let Some((_, text)) = FILES.iter().find(|(w, _)| *w == p.wiring) else {
        return Ok(None);
    };
    let mut layout: Layout =
        toml::from_str(text).with_context(|| format!("layouts/{}.toml", p.wiring))?;
    check(&mut layout, p).with_context(|| format!("layouts/{}.toml", p.wiring))?;
    Ok(Some(layout))
}

fn check(l: &mut Layout, p: &Profile) -> Result<()> {
    if l.sources.is_empty() {
        bail!("names no source");
    }
    let mut gpios = BTreeSet::new();
    for h in &mut l.headers {
        if !["left", "right"].contains(&h.edge.as_str()) {
            bail!("header `{}` is on edge `{}`", h.name, h.edge);
        }
        let mut numbers = BTreeSet::new();
        for pin in &mut h.pins {
            if !numbers.insert(pin.number) {
                bail!("header `{}` has pin {} twice", h.name, pin.number);
            }
            match (pin.gpio, pin.kind.as_deref()) {
                (Some(g), None | Some("gpio")) => {
                    if g >= p.gpio_count {
                        bail!(
                            "pin `{}` is GPIO {g}; {} has GPIO 0..{}",
                            pin.label,
                            p.name,
                            p.gpio_count
                        );
                    }
                    if !gpios.insert(g) {
                        bail!("GPIO {g} is on more than one pin");
                    }
                    pin.kind = Some("gpio".to_string());
                }
                (None, Some("power" | "ground" | "other")) => {}
                (gpio, kind) => bail!(
                    "pin `{}` has gpio {gpio:?} and kind {kind:?}: a GPIO pin has a number, \
                     the others a kind of power, ground or other",
                    pin.label
                ),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasmicon_port::profile::PROFILES;

    #[test]
    fn every_layout_fits_every_profile_that_reads_its_wiring() {
        for p in PROFILES.iter().filter(|p| p.slot.is_some()) {
            for_profile(p).unwrap();
        }
        for (w, _) in FILES {
            assert!(
                PROFILES.iter().any(|p| p.name == *w && p.wiring == *w),
                "layouts/{w}.toml names no circuit board"
            );
        }
    }

    #[test]
    fn a_pin_with_a_gpio_and_a_power_kind_is_refused() {
        let p = PROFILES.iter().find(|p| p.name == "rp2350").unwrap();
        let mut l: Layout = toml::from_str(
            r#"title = "t"
view = "top view"
sources = ["s"]
top = "USB"
bottom = ""
[[headers]]
name = "h"
edge = "left"
pins = [{ number = 1, label = "GP0", gpio = 0, kind = "power" }]
"#,
        )
        .unwrap();
        assert!(check(&mut l, p).is_err());
    }
}
