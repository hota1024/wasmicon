#!/bin/sh
# Reads how deep the native stack of a running ESP firmware has gone.
#
# The firmware must be built with `stack-stats`, and with `trace` for the
# deeper peak of the RTT trace (`--features trace,stack-stats`; the default
# build has no trace, docs/decisions.md A-20). It fills the unused stack
# with 0xA5A5A5A5 at boot (`ports/common/src/stack.rs`). This reads the stack
# through the debug probe and reports the bytes from the lowest word that no
# longer holds the pattern up to the top. Run it while the app runs (an app
# that never returns is fine) or after it has returned.
#
# Requires: POSIX sh, awk, probe-rs, llvm-nm (rustup component llvm-tools)
# Usage:
#   sh verify/stack-peak.sh <chip> <firmware.elf>
#   sh verify/stack-peak.sh esp32s3 ports/esp32s3/target/xtensa-esp32s3-none-elf/release/wasmicon-esp32s3
#
# With several probes connected, name one the way probe-rs does:
#   PROBE_RS_PROBE=303a:1001:<MAC> sh verify/stack-peak.sh ...
set -eu

if [ $# -ne 2 ]; then
    echo "Usage: sh verify/stack-peak.sh <chip> <firmware.elf>" >&2
    exit 2
fi
chip=$1
elf=$2

# The repository's pinned toolchain may lack llvm-tools; any toolchain's
# llvm-nm reads these symbols.
nm=$(ls "$(rustc --print sysroot)"/lib/rustlib/*/bin/llvm-nm \
    "${RUSTUP_HOME:-$HOME/.rustup}"/toolchains/*/lib/rustlib/*/bin/llvm-nm 2>/dev/null | head -1 || true)
if [ -z "$nm" ]; then
    echo "llvm-nm not found: rustup component add llvm-tools" >&2
    exit 1
fi

# The painted range: from the word above esp-hal's stack guard (the firmware
# never writes the guard) to the top of the stack.
sym() {
    "$nm" "$elf" | awk -v s="$1" '$3 == s { print $1; exit }'
}
guard=$(sym __stack_chk_guard)
top=$(sym _stack_start)
if [ -z "$guard" ] || [ -z "$top" ]; then
    echo "$elf: no __stack_chk_guard or _stack_start symbol (not an esp-hal firmware?)" >&2
    exit 1
fi
low=$(( 0x$guard + 4 ))
high=$(( 0x$top ))
words=$(( (high - low) / 4 ))

# `probe-rs read` prints `<address>: <word> <word> ...`; the first word that
# is not the pattern marks the deepest point.
out=$(probe-rs read --chip "$chip" b32 "$(printf '0x%x' "$low")" "$words" 2>&1) || {
    echo "$out" >&2
    exit 1
}
echo "$out" | awk -v low="$low" -v high="$high" '
    /^[0-9a-fA-F]+:/ {
        for (i = 2; i <= NF; i++) {
            w = tolower($i)
            if (w == "a5a5a5a5") {
                painted++
            } else if (!found) {
                found = 1
                at = low + n * 4
            }
            n++
        }
    }
    END {
        size = high - low
        if (n != (high - low) / 4) {
            printf "read %d words, expected %d\n", n, (high - low) / 4 > "/dev/stderr"
            exit 1
        }
        # Not one painted word: a firmware built without stack-stats, or a
        # stack that overran all of it. Either way there is no peak to
        # report, and the whole stack must not be reported as used.
        if (painted == 0) {
            printf "no painted word: built without stack-stats, or the stack overran all of it\n" > "/dev/stderr"
            exit 1
        }
        if (!found) {
            printf "no word changed: was the firmware reset after flashing?\n" > "/dev/stderr"
            exit 1
        }
        used = high - at
        printf "stack used: %d B of %d B painted (%d B left above the guard)\n", used, size, size - used
        if (at == low) {
            printf "  the lowest painted word changed: the stack may have run past it\n"
        }
    }'
