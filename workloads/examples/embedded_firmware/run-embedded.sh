#!/usr/bin/env bash
set -euo pipefail

RESULTS_DIR="${1:-/workspace/results}"
SRC_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
mkdir -p "$RESULTS_DIR"

command -v arm-none-eabi-gcc >/dev/null 2>&1 || { echo "Missing arm-none-eabi-gcc"; exit 1; }
command -v arm-none-eabi-size >/dev/null 2>&1 || { echo "Missing arm-none-eabi-size"; exit 1; }
command -v arm-none-eabi-readelf >/dev/null 2>&1 || { echo "Missing arm-none-eabi-readelf"; exit 1; }

arm-none-eabi-gcc --version | head -n 2 > "$RESULTS_DIR/tool-versions.txt"

arm-none-eabi-gcc -mcpu=cortex-m3 -mthumb -Os -ffreestanding -nostdlib \
  -Wl,-T,"$SRC_DIR/linker.ld" -Wl,--gc-sections \
  "$SRC_DIR/firmware.c" -o "$RESULTS_DIR/firmware.elf"

arm-none-eabi-size "$RESULTS_DIR/firmware.elf" > "$RESULTS_DIR/elf-size.txt"
arm-none-eabi-readelf -h "$RESULTS_DIR/firmware.elf" > "$RESULTS_DIR/elf-header.txt"

grep -q "Machine:.*ARM" "$RESULTS_DIR/elf-header.txt" || {
  echo "Unexpected ELF architecture in firmware.elf" >&2
  exit 1
}

if arm-none-eabi-gcc -mcpu=cortex-m3 -mthumb -Wl,-T,"/nonexistent/bad.ld" "$SRC_DIR/firmware.c" -o "$RESULTS_DIR/bad.elf" > "$RESULTS_DIR/negative-control.log" 2>&1; then
  echo "Negative control unexpectedly succeeded with missing linker script" >&2
  exit 1
fi

echo "EMBEDDED_FIRMWARE_WORKLOAD_PASS"
