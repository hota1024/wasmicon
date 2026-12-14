//! Styles for the lines the CLI writes for a person to read.
//!
//! Output is of two kinds, and the split is by what a line is, not by the
//! stream it goes to:
//!
//! - Status: the plan, `-> ...` steps, reports, hints and errors. Printed with
//!   `ui::out!` / `ui::outln!` (stdout) and `ui::err!` / `ui::errln!`
//!   (stderr), which go through `anstream` and keep the styles only when that
//!   stream is a terminal and `--color`, `NO_COLOR` and `CLICOLOR_FORCE` allow
//!   it. A closed pipe (`wasmicon check app.wasm | head`) ends the output
//!   quietly instead of panicking.
//! - Data: a trace on stdout, the bytes relayed from a board, a replay file.
//!   Other tools and the trace-equality tests read these
//!   (docs/abi-spec.md §9), so they are written raw with `data` or a plain
//!   `std::io::Write`, never styled and never passed through `anstream`:
//!   its stripping would delete escapes that a guest app printed itself.
//!
//! `clippy.toml` disallows the `std` print macros in this crate, so a status
//! line cannot reach a stream without the stripping by accident. (Not
//! `anstream::println!` either: it expands to `std::println!` under
//! `cfg(test)`, which the lint would flag at every call.)
//!
//! The library is also Wasmicon Studio's (`tools/studio-pack`), which shows
//! the strings `check::report` and `deploy` build. Painting is off until
//! `init` turns it on, and only the `wasmicon` binary calls `init`, so every
//! string the library builds for Studio and for unit tests is plain.

use std::fmt;
use std::io::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};

use anstyle::{AnsiColor, Effects, Style};

/// Whether `Painted` writes escapes. Off for library callers (see the module
/// docs).
static ENABLED: AtomicBool = AtomicBool::new(false);

/// The `--color` option.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// Style a stream only when it is a terminal and the environment allows.
    Auto,
    /// Style even when the stream is a file or a pipe.
    Always,
    /// Never style.
    Never,
}

impl Choice {
    pub fn parse(s: &str) -> anyhow::Result<Self> {
        match s {
            "auto" => Ok(Self::Auto),
            "always" => Ok(Self::Always),
            "never" => Ok(Self::Never),
            other => anyhow::bail!("`--color` takes `auto`, `always` or `never`, not `{other}`"),
        }
    }
}

/// Turns painting on for this process. The `wasmicon` binary calls it once,
/// before anything is printed.
pub fn init(choice: Choice) {
    anstream::ColorChoice::write_global(match choice {
        Choice::Auto => anstream::ColorChoice::Auto,
        Choice::Always => anstream::ColorChoice::AlwaysAnsi,
        Choice::Never => anstream::ColorChoice::Never,
    });
    ENABLED.store(choice != Choice::Never, Ordering::Relaxed);
}

/// Removes every `--color <when>` / `--color=<when>` from `args` and returns
/// the last one given (`Auto` when there is none). Taken out before the
/// subcommand parsers see the arguments, so the option is accepted in any
/// position and no parser has to know it.
pub fn take_color(args: &mut Vec<String>) -> anyhow::Result<Choice> {
    let mut choice = Choice::Auto;
    let mut i = 0;
    while i < args.len() {
        if let Some(v) = args[i].strip_prefix("--color=") {
            choice = Choice::parse(v)?;
            args.remove(i);
        } else if args[i] == "--color" {
            let Some(v) = args.get(i + 1) else {
                anyhow::bail!("`--color` needs a value: `auto`, `always` or `never`");
            };
            choice = Choice::parse(v)?;
            args.drain(i..i + 2);
        } else {
            i += 1;
        }
    }
    Ok(choice)
}

/// A value written with a style when painting is on, and as itself when not.
/// Width and alignment (`{:<10}`) apply to the value, so padding counts only
/// the visible characters. Do not pad a `String` that already holds a
/// `Painted` value: its escapes would count as characters.
pub struct Painted<T> {
    style: Style,
    value: T,
}

impl<T: fmt::Display> fmt::Display for Painted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if ENABLED.load(Ordering::Relaxed) {
            write!(f, "{}", self.style.render())?;
            self.value.fmt(f)?;
            write!(f, "{}", self.style.render_reset())
        } else {
            self.value.fmt(f)
        }
    }
}

fn paint<T>(style: Style, value: T) -> Painted<T> {
    Painted { style, value }
}

/// The style of `good`. The binary also gives clap these styles, so its help
/// and usage errors look like the rest of the output.
pub const GOOD: Style = AnsiColor::Green.on_default().effects(Effects::BOLD);
/// The style of `bad`.
pub const BAD: Style = AnsiColor::Red.on_default().effects(Effects::BOLD);
/// The style of `warn`.
pub const WARN: Style = AnsiColor::Yellow.on_default().effects(Effects::BOLD);
/// The style of `step`.
pub const STEP: Style = AnsiColor::Cyan.on_default().effects(Effects::BOLD);
/// The style of `cmd`.
pub const CMD: Style = AnsiColor::Cyan.on_default();
/// The style of `em`.
pub const EM: Style = Style::new().effects(Effects::BOLD);
/// The style of `dim`.
pub const DIM: Style = Style::new().effects(Effects::DIMMED);

/// A result that went well: `-> pass`, `-> written`, `match: N lines`, `ok`.
pub fn good<T>(value: T) -> Painted<T> {
    paint(GOOD, value)
}

/// A failure: `-> fail`, the `wasmicon:` of an error, a rejected import.
pub fn bad<T>(value: T) -> Painted<T> {
    paint(BAD, value)
}

/// Something to look at that is not a failure: `note:`, a missing tool, a
/// board left in its bootloader.
pub fn warn<T>(value: T) -> Painted<T> {
    paint(WARN, value)
}

/// A step under way or a heading: the `->` of a step, `[esp32s3]`, `Next:`.
pub fn step<T>(value: T) -> Painted<T> {
    paint(STEP, value)
}

/// A command for the reader to type.
pub fn cmd<T>(value: T) -> Painted<T> {
    paint(CMD, value)
}

/// A name the line is about: a board, a file, a firmware id.
pub fn em<T>(value: T) -> Painted<T> {
    paint(EM, value)
}

/// Side remarks: `(stops after 30 s of silence)`, sizes, how-to lines.
pub fn dim<T>(value: T) -> Painted<T> {
    paint(DIM, value)
}

/// Writes a status line to stdout through `anstream` (see the module docs).
#[macro_export]
#[doc(hidden)]
macro_rules! __ui_out {
    ($($arg:tt)*) => { $crate::ui::write_out(format_args!($($arg)*)) };
}

/// `out!` with a newline.
#[macro_export]
#[doc(hidden)]
macro_rules! __ui_outln {
    () => { $crate::ui::write_out(format_args!("\n")) };
    ($($arg:tt)*) => { $crate::ui::write_out(format_args!("{}\n", format_args!($($arg)*))) };
}

/// Writes a status line to stderr through `anstream`.
#[macro_export]
#[doc(hidden)]
macro_rules! __ui_err {
    ($($arg:tt)*) => { $crate::ui::write_err(format_args!($($arg)*)) };
}

/// `err!` with a newline.
#[macro_export]
#[doc(hidden)]
macro_rules! __ui_errln {
    () => { $crate::ui::write_err(format_args!("\n")) };
    ($($arg:tt)*) => { $crate::ui::write_err(format_args!("{}\n", format_args!($($arg)*))) };
}

pub use crate::{__ui_err as err, __ui_errln as errln, __ui_out as out, __ui_outln as outln};

#[doc(hidden)]
pub fn write_out(args: fmt::Arguments<'_>) {
    finish(anstream::stdout().write_fmt(args), "stdout");
}

#[doc(hidden)]
pub fn write_err(args: fmt::Arguments<'_>) {
    finish(anstream::stderr().write_fmt(args), "stderr");
}

/// What `std::println!` does with a write error, except that a closed pipe
/// is not one.
fn finish(r: std::io::Result<()>, stream: &str) {
    if let Err(e) = r
        && e.kind() != std::io::ErrorKind::BrokenPipe
    {
        panic!("failed printing to {stream}: {e}");
    }
}

/// Writes data to stdout as it is: a trace, a replay file, text a tool reads.
/// Never styled and never stripped (see the module docs).
pub fn data(args: fmt::Arguments<'_>) {
    #[allow(clippy::disallowed_macros, reason = "data is written raw on purpose")]
    {
        print!("{args}");
    }
}

/// `data` for stderr: a line that quotes what a board sent or a trace holds
/// (the two lines `trace diff` shows at a divergence). A capture garbled by a
/// wrong baud rate can hold escapes, and stripping them would show two
/// different lines as the same. Written whole, so the line gets no style.
pub fn data_err(args: fmt::Arguments<'_>) {
    #[allow(clippy::disallowed_macros, reason = "data is written raw on purpose")]
    {
        eprint!("{args}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn color_is_taken_out_in_any_position() {
        let mut a = args(&["check", "--color", "never", "app.wasm", "--color=always"]);
        assert_eq!(take_color(&mut a).unwrap(), Choice::Always);
        assert_eq!(a, args(&["check", "app.wasm"]));

        let mut a = args(&["run", "app.wasm"]);
        assert_eq!(take_color(&mut a).unwrap(), Choice::Auto);
        assert_eq!(a, args(&["run", "app.wasm"]));
    }

    #[test]
    fn bad_color_values_are_refused() {
        let e = take_color(&mut args(&["--color=red"])).unwrap_err();
        assert!(e.to_string().contains("not `red`"), "{e}");
        let e = take_color(&mut args(&["check", "--color"])).unwrap_err();
        assert!(e.to_string().contains("needs a value"), "{e}");
    }

    #[test]
    fn painting_is_off_for_library_callers() {
        // No test calls `init`, the same as Studio.
        assert_eq!(good("-> pass").to_string(), "-> pass");
        assert_eq!(format!("{:<6}|", em("ok")), "ok    |");
    }
}
