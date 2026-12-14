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
//! - Data: a trace on stdout, the bytes relayed from a board, a replay file,
//!   and a line that quotes them (`trace diff`'s diverging lines, a board's
//!   id line in a hint). Other tools and the trace-equality tests read these
//!   (docs/abi-spec.md §9), so they are written raw with `data` / `data_err`
//!   or a plain `std::io::Write`, never styled and never passed through
//!   `anstream`: its stripping would delete escapes that a guest app printed
//!   itself, or that a garbled capture holds.
//!
//! `clippy.toml` disallows the `std` print macros in this crate, so a status
//! line cannot reach a stream without the stripping by accident. (Not
//! `anstream::println!` either: it expands to `std::println!` under
//! `cfg(test)`, which the lint would flag at every call.)
//!
//! `--json`: stdout holds one JSON document and nothing else, written by the
//! binary when the command ends (`record`, `document`). Every status line and
//! every piece of data that is not in the document goes to stderr instead, as
//! does the stdout of a tool wasmicon runs (`child_stdout`), so a program can
//! read stdout whole. The document is never styled.
//!
//! Progress: a wait of wasmicon's own (a firmware download, a source fetch,
//! the console wait) gets a line on stderr that redraws itself (`waiting`,
//! `progress`). It is drawn only on a terminal, whatever `--color` says: a
//! pipe or a log file gets no carriage returns, and the bytes it got before.
//! The line is cleared before anything else is printed, so it never shares a
//! line with a status line. A wait of another tool (espflash, picotool,
//! cargo) draws its own and gets none.
//!
//! The library is also Wasmicon Studio's (`tools/studio-pack`), which shows
//! the strings `check::report` and `deploy` build. Painting is off until
//! `init` turns it on, and only the `wasmicon` binary calls `init`, so every
//! string the library builds for Studio and for unit tests is plain.

use std::ffi::OsString;
use std::fmt;
use std::io::Write as _;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use anstyle::{AnsiColor, Effects, Style};

/// Whether `Painted` writes escapes. Off for library callers (see the module
/// docs).
static ENABLED: AtomicBool = AtomicBool::new(false);

/// Whether progress lines are drawn: stderr is a terminal and `init` ran.
static PROGRESS: AtomicBool = AtomicBool::new(false);

/// Whether `--json` was given (`set_json`).
static JSON: AtomicBool = AtomicBool::new(false);

/// The fields of the `--json` document.
static RECORD: Mutex<Vec<(String, serde_json::Value)>> = Mutex::new(Vec::new());

/// Turns `--json` on: stdout is kept for the document (see the module docs).
pub fn set_json() {
    JSON.store(true, Ordering::Relaxed);
}

/// Whether `--json` was given. A command checks it only to leave out of
/// stderr what it put in the document (a trace), or to skip work done only
/// for a person to read.
#[must_use]
pub fn json() -> bool {
    JSON.load(Ordering::Relaxed)
}

/// Adds `key` to the `--json` document; nothing without `--json`. A key
/// recorded twice keeps the last value. The document's keys come out
/// sorted, as serde_json's map keeps them.
///
/// A value JSON cannot hold (a path that is not UTF-8) is `null`: the
/// document is still written, as the exit status is.
pub fn record<T: serde::Serialize + ?Sized>(key: &str, value: &T) {
    if !json() {
        return;
    }
    let value = serde_json::to_value(value).unwrap_or(serde_json::Value::Null);
    let mut r = RECORD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match r.iter_mut().find(|(k, _)| k == key) {
        Some(slot) => slot.1 = value,
        None => r.push((key.to_string(), value)),
    }
}

/// The `--json` document of a command that ended: its name, whether it
/// passed, the error that stopped it if one did, and what it recorded.
#[must_use]
pub fn document(command: &str, ok: bool, error: Option<String>) -> serde_json::Value {
    let mut doc = serde_json::Map::new();
    doc.insert("command".into(), command.into());
    doc.insert("ok".into(), ok.into());
    if let Some(e) = error {
        doc.insert("error".into(), e.into());
    }
    let r = std::mem::take(
        &mut *RECORD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    for (k, v) in r {
        doc.insert(k, v);
    }
    serde_json::Value::Object(doc)
}

/// Writes the `--json` document to stdout, raw, with a newline.
pub fn write_document(doc: &serde_json::Value) {
    let mut out = std::io::stdout().lock();
    finish(
        serde_json::to_writer_pretty(&mut out, doc)
            .map_err(std::io::Error::from)
            .and_then(|()| writeln!(out)),
        "stdout",
    );
}

/// The stdout to give a tool wasmicon runs whose output a person reads
/// (espflash, picotool, cargo): the terminal's as before, and stderr with
/// `--json`, which keeps stdout for the document.
#[must_use]
pub fn child_stdout() -> std::process::Stdio {
    if json() {
        #[cfg(unix)]
        {
            use std::os::fd::AsFd as _;
            if let Ok(fd) = std::io::stderr().as_fd().try_clone_to_owned() {
                return std::process::Stdio::from(fd);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsHandle as _;
            if let Ok(h) = std::io::stderr().as_handle().try_clone_to_owned() {
                return std::process::Stdio::from(h);
            }
        }
        // Better lost than in the document.
        return std::process::Stdio::null();
    }
    std::process::Stdio::inherit()
}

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
    PROGRESS.store(
        std::io::IsTerminal::is_terminal(&std::io::stderr()),
        Ordering::Relaxed,
    );
}

/// A progress line on stderr, cleared when dropped (also on an early return
/// with `?`, so an error never lands on it). Without a terminal it is
/// nothing.
pub struct Progress {
    #[cfg(feature = "host")]
    bar: Option<indicatif::ProgressBar>,
}

impl Progress {
    fn hidden() -> Self {
        Self {
            #[cfg(feature = "host")]
            bar: None,
        }
    }

    /// Whether the line is drawn.
    #[must_use]
    pub fn is_drawn(&self) -> bool {
        #[cfg(feature = "host")]
        {
            self.bar.is_some()
        }
        #[cfg(not(feature = "host"))]
        {
            false
        }
    }

    /// How far a byte count has got (`progress`). Set, not added: a retried
    /// download starts the file again.
    pub fn set(&self, _done: u64) {
        #[cfg(feature = "host")]
        if let Some(b) = &self.bar {
            b.set_position(_done);
        }
    }
}

impl Drop for Progress {
    fn drop(&mut self) {
        #[cfg(feature = "host")]
        if let Some(b) = &self.bar {
            b.finish_and_clear();
        }
    }
}

/// `template` with `{{style}}` and `{{/}}` turned into `style`'s escapes, or
/// into nothing when status lines are not styled.
#[cfg(feature = "host")]
fn template(t: &str, style: Style) -> String {
    let painted = ENABLED.load(Ordering::Relaxed)
        && anstream::AutoStream::choice(&std::io::stderr()) != anstream::ColorChoice::Never;
    let (on, off) = if painted {
        (style.render().to_string(), style.render_reset().to_string())
    } else {
        (String::new(), String::new())
    };
    t.replace("{{style}}", &on).replace("{{/}}", &off)
}

/// A line of `len` that draws `msg` with template `t` on stderr. Styled
/// before it is shown, so that indicatif's default style never flashes up.
#[cfg(feature = "host")]
fn draw(len: Option<u64>, msg: &str, t: &str) -> indicatif::ProgressBar {
    let style = indicatif::ProgressStyle::with_template(&template(t, STEP))
        .expect("the templates here are valid")
        .tick_chars("⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏ ")
        // Whole cells, as `wasmicon slots` draws them: a partly filled
        // block leaves a hole in its cell.
        .progress_chars("█░");
    let bar =
        indicatif::ProgressBar::with_draw_target(len, indicatif::ProgressDrawTarget::hidden())
            .with_style(style)
            .with_message(msg.to_string());
    bar.set_draw_target(indicatif::ProgressDrawTarget::stderr());
    bar.enable_steady_tick(std::time::Duration::from_millis(100));
    bar
}

/// A wait with no measure: `msg` and the time it has taken. Without a
/// terminal, `msg` is printed once as a status line instead, so a pipe gets
/// what it always got.
#[must_use]
pub fn waiting(msg: &str) -> Progress {
    #[cfg(feature = "host")]
    if PROGRESS.load(Ordering::Relaxed) {
        return Progress {
            bar: Some(draw(None, msg, "{{style}}{spinner}{{/}} {msg} {elapsed}")),
        };
    }
    errln!("{msg}");
    Progress::hidden()
}

/// Work whose amount is not counted (a `git clone`): a spinner and the time
/// taken. Without a terminal, nothing; the caller has said what it does.
#[must_use]
pub fn busy(_msg: &str) -> Progress {
    #[cfg(feature = "host")]
    if PROGRESS.load(Ordering::Relaxed) {
        return Progress {
            bar: Some(draw(None, _msg, "{{style}}{spinner}{{/}} {msg} {elapsed}")),
        };
    }
    Progress::hidden()
}

/// A transfer of `total` bytes (a spinner and the count when the total is not
/// known). Without a terminal, nothing.
#[must_use]
pub fn progress(_msg: &str, _total: Option<u64>) -> Progress {
    #[cfg(feature = "host")]
    if PROGRESS.load(Ordering::Relaxed) {
        let t = if _total.is_some() {
            "{{style}}{spinner}{{/}} {msg}  {bar:24}  {bytes} of {total_bytes}  {eta}"
        } else {
            "{{style}}{spinner}{{/}} {msg}  {bytes}"
        };
        return Progress {
            bar: Some(draw(_total, _msg, t)),
        };
    }
    Progress::hidden()
}

/// Removes every `--color <when>` / `--color=<when>` from `args` and returns
/// the last one given (`Auto` when there is none). Taken out before the
/// subcommand parsers see the arguments, so the option is accepted in any
/// position and no parser has to know it.
///
/// What is not an option is left alone: everything after `--`, and the value
/// of an option that takes any text, even text starting with `-` (`--ignore
/// --color` ignores the text `--color`). `swallows` says which options those
/// are. An argument that is not UTF-8 is never `--color`; it is left for the
/// parser, which names it.
pub fn take_color(
    args: &mut Vec<OsString>,
    swallows: impl Fn(&str) -> bool,
) -> anyhow::Result<Choice> {
    let mut choice = Choice::Auto;
    let mut i = 0;
    while i < args.len() {
        let Some(arg) = args[i].to_str() else {
            i += 1;
            continue;
        };
        if arg == "--" {
            break;
        }
        if let Some(v) = arg.strip_prefix("--color=") {
            choice = Choice::parse(v)?;
            args.remove(i);
        } else if arg == "--color" {
            let Some(v) = args.get(i + 1) else {
                anyhow::bail!("`--color` needs a value: `auto`, `always` or `never`");
            };
            choice = Choice::parse(&v.to_string_lossy())?;
            args.drain(i..i + 2);
        } else if swallows(arg) {
            i += 2;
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

/// A style of a command's own, for what the meanings above do not cover:
/// the two kinds of bar of `slots`.
pub fn styled<T>(style: Style, value: T) -> Painted<T> {
    paint(style, value)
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

/// A status line for stdout; on stderr with `--json`.
#[doc(hidden)]
pub fn write_out(args: fmt::Arguments<'_>) {
    if json() {
        return write_err(args);
    }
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
/// With `--json` it goes to stderr: what a program needs of it is in the
/// document.
pub fn data(args: fmt::Arguments<'_>) {
    if json() {
        return data_err(args);
    }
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

    fn args(v: &[&str]) -> Vec<OsString> {
        v.iter().map(OsString::from).collect()
    }

    fn none(_: &str) -> bool {
        false
    }

    #[test]
    fn color_is_taken_out_in_any_position() {
        let mut a = args(&["check", "--color", "never", "app.wasm", "--color=always"]);
        assert_eq!(take_color(&mut a, none).unwrap(), Choice::Always);
        assert_eq!(a, args(&["check", "app.wasm"]));

        let mut a = args(&["run", "app.wasm"]);
        assert_eq!(take_color(&mut a, none).unwrap(), Choice::Auto);
        assert_eq!(a, args(&["run", "app.wasm"]));
    }

    #[test]
    fn an_option_value_or_an_operand_is_not_taken() {
        let ignore = |a: &str| a == "--ignore";
        let mut a = args(&["trace", "diff", "--ignore", "--color", "a", "b"]);
        assert_eq!(take_color(&mut a, ignore).unwrap(), Choice::Auto);
        assert_eq!(a.len(), 6);

        let mut a = args(&["check", "--color", "never", "--", "--color", "always"]);
        assert_eq!(take_color(&mut a, none).unwrap(), Choice::Never);
        assert_eq!(a, args(&["check", "--", "--color", "always"]));
    }

    #[cfg(unix)]
    #[test]
    fn an_argument_that_is_not_utf8_is_left_for_the_parser() {
        use std::os::unix::ffi::OsStringExt;
        let odd = OsString::from_vec(vec![b'a', 0xff, b'.', b'w']);
        let mut a = vec![OsString::from("check"), odd.clone(), "--color=never".into()];
        assert_eq!(take_color(&mut a, none).unwrap(), Choice::Never);
        assert_eq!(a, [OsString::from("check"), odd]);
    }

    #[test]
    fn bad_color_values_are_refused() {
        let e = take_color(&mut args(&["--color=red"]), none).unwrap_err();
        assert!(e.to_string().contains("not `red`"), "{e}");
        let e = take_color(&mut args(&["check", "--color"]), none).unwrap_err();
        assert!(e.to_string().contains("needs a value"), "{e}");
    }

    #[test]
    fn painting_is_off_for_library_callers() {
        // No test calls `init`, the same as Studio.
        assert_eq!(good("-> pass").to_string(), "-> pass");
        assert_eq!(format!("{:<6}|", em("ok")), "ok    |");
    }
}
