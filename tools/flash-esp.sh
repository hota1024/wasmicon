#!/bin/sh
# Cargo runner of the ESP ports: refuses a firmware that would reach the app
# slot, then flashes it as `espflash flash --monitor` did.
#
# The app slot starts at 1 MiB of flash (profile::*_SLOT in ports/common) and
# the firmware is placed at 0x10000, the start of the `factory` partition, so
# the image may be at most 960 KiB. A larger one would overwrite the app and
# config slots when flashed (docs/firmware-manager.md §10). The linker cannot
# check this here: the ESP link addresses are where the cache maps the image,
# not where it sits in flash. So the image espflash would write is built
# first and measured.
#
# Requires: espflash
# Usage (ports/<board>/.cargo/config.toml):
#   runner = ["../../tools/flash-esp.sh", "<chip>"]
# cargo appends the ELF and the arguments of `cargo run`.
set -eu

if [ $# -lt 2 ]; then
    echo "usage: flash-esp.sh <chip> <elf> [espflash flash arguments]" >&2
    exit 2
fi
chip=$1
elf=$2
shift 2

# Where the firmware starts and where the app slot starts.
image_at=$((0x10000))
slot_at=$((0x100000))
limit=$((slot_at - image_at))

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
if ! espflash save-image --chip "$chip" "$elf" "$tmp/app.bin" >"$tmp/log" 2>&1; then
    cat "$tmp/log" >&2
    echo "flash-esp.sh: espflash could not build the image to measure; not flashed" >&2
    exit 1
fi
size=$(wc -c <"$tmp/app.bin" | tr -d ' ')

if [ "$size" -gt "$limit" ]; then
    echo "flash-esp.sh: the firmware image is $size B; at 0x10000 it reaches the app slot" >&2
    echo "  at 1 MiB (at most $limit B fit). Not flashed" >&2
    exit 1
fi
echo "flash-esp.sh: firmware image $size B of $limit B before the app slot" >&2
exec espflash flash --monitor "$elf" "$@"
