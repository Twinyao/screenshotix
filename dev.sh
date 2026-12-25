#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
windows_root="$(cygpath -m "$root")"
export RUSTUP_HOME="$windows_root/.rust/rustup"
export CARGO_HOME="$windows_root/.rust/cargo"
export PATH="$root/.rust/tools:$PATH"
cd "$root"
hide_root="target.x86_64-pc-windows-gnu.rustflags=['--remap-path-prefix=$windows_root=.']"
"$root/.rust/cargo/bin/cargo.exe" --config "$hide_root" "$@"
program="$root/target/release/screenshotix.exe"
installer="$root/target/release/screenshotix-setup.exe"
if [ "$program" -nt "$installer" ]; then
  cp "$program" "$installer"
fi
