//! Writes `studio/src/generated/*.json` from the board profiles and the `new` scaffold.

use anyhow::{Context, Result, bail};
use std::path::PathBuf;

const USAGE: &str = "\
studio-data - writes the board data and scaffolds that Wasmicon Studio reads

Usage:
    cargo run -p studio-data -- [options]

Options:
    --root <dir>   repository root (default: the current directory)
    --check        write nothing; exit 1 if a file is out of date
    -h, --help     show this help
";

fn main() -> Result<()> {
    let mut root = PathBuf::from(".");
    let mut check = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--root" => root = PathBuf::from(args.next().context("`--root` needs a value")?),
            "--check" => check = true,
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(());
            }
            other => bail!("unknown argument `{other}`\n\n{USAGE}"),
        }
    }

    let mut stale = Vec::new();
    for o in studio_data::outputs(&root)? {
        let current = std::fs::read_to_string(&o.path).unwrap_or_default();
        if current == o.contents {
            continue;
        }
        if check {
            stale.push(o.path.display().to_string());
        } else {
            if let Some(parent) = o.path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&o.path, &o.contents)
                .with_context(|| format!("cannot write `{}`", o.path.display()))?;
            println!("wrote {}", o.path.display());
        }
    }
    if !stale.is_empty() {
        bail!(
            "out of date: {}; run `cargo run -p studio-data`",
            stale.join(", ")
        );
    }
    Ok(())
}
