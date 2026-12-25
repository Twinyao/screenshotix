#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
target=x86_64-pc-windows-gnu
version=1.101.0
export RUSTUP_HOME="$(cygpath -m "$root")/.rust/rustup"
export CARGO_HOME="$(cygpath -m "$root")/.rust/cargo"
mkdir -p "$root/.rust/setup" "$root/.rust/tools"
cd "$root/.rust/setup"
url="https://static.rust-lang.org/rustup/dist/$target/rustup-init.exe"
curl -sSfO "$url"
curl -sSf "$url.sha256" | cut -d' ' -f1 | sed 's/$/  rustup-init.exe/' | sha256sum -c -
./rustup-init.exe -y --no-modify-path --profile minimal --default-host "$target" \
  --default-toolchain "$version" -c clippy -c rustfmt -c llvm-tools
cd "$root"
rm -r "$root/.rust/setup"
bin="$root/.rust/rustup/toolchains/$version-$target/lib/rustlib/$target/bin"
cp "$bin"/*.dll "$root/.rust/tools/"
cp "$bin/llvm-ar.exe" "$root/.rust/tools/dlltool.exe"
