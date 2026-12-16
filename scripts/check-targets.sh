#!/usr/bin/env bash
set -euo pipefail

host_target="$(rustc -vV | awk '/^host:/ { print $2 }')"
require_all=false
if [[ ${1:-} == --require-all ]]; then
  require_all=true
  shift
fi
if [[ $# -eq 0 ]]; then
  requested_targets=(x86_64-unknown-linux-gnu x86_64-pc-windows-gnu)
else
  requested_targets=("$@")
fi

target_is_available() {
  local target="$1"

  if [[ "$target" == "$host_target" ]]; then
    return 0
  fi

  if command -v rustup >/dev/null 2>&1; then
    grep -Fxq "$target" < <(rustup target list --installed)
    return $?
  fi

  # Toolchains without rustup (for example the Nix shell) ship targets in the sysroot.
  [[ -d "$(rustc --print sysroot)/lib/rustlib/$target/lib" ]]
  return $?
}

for target in "${requested_targets[@]}"; do
  if target_is_available "$target"; then
    echo "==> cargo check --locked --target $target"
    cargo check --locked --target "$target"
  elif $require_all; then
    echo "==> required target $target is not installed for this toolchain" >&2
    exit 1
  else
    echo "==> skipping $target; target is not installed for this toolchain" >&2
  fi
done
