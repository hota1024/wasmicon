# tools/

`wasmicon-gen` turns `wit/` into generated code; `wasmicon-cli` is the
`wasmicon` command apps are built, checked and flashed with. Shell and Python
helpers live beside them.

- `wasmicon-gen` writes the four files listed in `src/lib.rs::outputs`. Any
  change to `emit.rs`, `lower.rs` or a WIT doc comment regenerates them; commit
  the outputs in the same commit. `cargo run -p wasmicon-gen -- --check` and
  `tests/generated_up_to_date.rs` fail otherwise. `tools/wit2sig.py` is the
  reference signature derivation; `sh tools/check-sigs.sh` cross-checks it.
- `wasmicon-cli` error strings are lowercase, without a trailing period, with
  values in backticks. Integration tests assert on substrings of these messages
  and on the `match: N lines` line of `verify/diff-traces.sh`; change both sides.
- `wasmicon-cli` prints status with `ui::outln!` / `ui::errln!` and styles it
  with `ui::good` / `bad` / `warn` / `step` / `cmd` / `em` / `dim`; data (a
  trace, relayed board bytes, a replay file, a line quoting them) goes through
  `ui::data` / `ui::data_err` or a plain `Write`, never styled and never
  stripped (docs/app-workflow.md §4.1). `clippy.toml` refuses the `std` print
  macros; `tests/color.rs` checks that a pipe gets no escapes, a trace is the
  same bytes with `--color always`, and trace text keeps its escapes. Do not pad a `String` that
  holds a styled value; pad the `Painted` value itself. A wait of the CLI's own
  gets `ui::waiting` / `ui::progress`, drawn on a terminal only and cleared
  when dropped; print nothing while one is alive. `tests/fw.rs` checks that a
  download into a pipe gets no carriage return.
- `--json`: a command records its result with `ui::record("key", &value)`
  (raw values, snake_case keys), and the binary writes the document when the
  command ends. With `--json`, `ui::outln!` and `ui::data` already go to
  stderr; a tool the CLI runs gets `.stdout(ui::child_stdout())`, and a new
  raw write to stdout must check `ui::json()`. `tests/json.rs` checks that
  stdout is one document for every command that needs no board
  (docs/app-workflow.md §4.1).
- The `wasmicon` command line is clap derive types in `src/main.rs`, turned
  into the library's `Options`; clap stays out of the library (`host` feature).
  An option rule clap cannot state goes in the conversion and fails with
  `usage(...)`, so it exits 2 like clap's own errors (docs/app-workflow.md §4.1,
  `tests/cli.rs`).
- `src/flags.rs` is the source of truth for guest build flags. `apps/.cargo/config.toml`
  and every `asconfig.json` are byte-exact copies checked by `tests/flags.rs`.
- `src/new.rs` scaffolds must stay English and pass `tools/check-english.sh`
  when generated.
- `studio-data` writes `studio/src/generated/*.json` from the profiles and
  `new::create`. A change to a profile, `new.rs` or `flags.rs` needs
  `cargo run -p studio-data`; `--check` and `tests/up_to_date.rs` fail otherwise.
- Scripts are POSIX `sh` with a header of purpose, `Requires:` and `Usage:`.
- Verify from the repository root:
  `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test -p wasmicon-gen -p wasmicon-cli`,
  `cargo run -p wasmicon-gen -- --check`, `sh tools/check-sigs.sh`.
