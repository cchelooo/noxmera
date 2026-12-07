#!/usr/bin/env bash
# Read-only environment checks for the Rust/GPUI launcher.
set -u
errors=0
check() {
  if command -v "$1" >/dev/null 2>&1; then
    printf '[OK] %s\n' "$1"
  else
    printf '[MISSING] %s\n' "$1"
    errors=$((errors + 1))
  fi
}
check cargo
check rustc
check python3
case "$(uname -s)" in
  Darwin)
    if xcrun --find clang >/dev/null 2>&1 && xcrun --show-sdk-path >/dev/null 2>&1; then
      printf '[OK] Apple compiler and SDK\n'
    else
      printf '[MISSING] Xcode Command Line Tools (xcode-select --install)\n'
      errors=$((errors + 1))
    fi
    ;;
  Linux)
    check pkg-config
    printf 'Use the GPUI Linux build prerequisites linked in README.md.\n'
    printf 'A locked Cargo build is the authoritative check for native libraries.\n'
    ;;
esac
if ! java -version >/dev/null 2>&1; then
  printf '[INFO] System Java absent; Minecraft runtimes can be downloaded by the launcher.\n'
fi
printf 'Missing tools: %s\n' "$errors"
(( errors == 0 ))
