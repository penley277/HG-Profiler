#!/usr/bin/env bash
# Build portable static hg-profiler binaries for Linux.
#
# Requires rustup targets:
#   x86_64-unknown-linux-musl
#   aarch64-unknown-linux-musl
#
# Output: dist/hg-profiler-<version>-linux-<arch>-musl.tar.gz + SHA256SUMS
set -euo pipefail

cd "$(dirname "$0")"

VERSION=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n1)
if [[ -z "$VERSION" ]]; then
  echo "error: cannot read version from Cargo.toml" >&2
  exit 1
fi

DIST=${DIST_DIR:-dist}
HOST=$(rustc -vV | sed -n 's/^host: //p')
SYSROOT=$(rustc --print sysroot)
LLD="$SYSROOT/lib/rustlib/$HOST/bin/rust-lld"
if [[ ! -x "$LLD" ]]; then
  LLD=$(find "$SYSROOT/lib/rustlib" -path '*/bin/rust-lld' -type f 2>/dev/null | head -n1 || true)
fi

TARGETS=(
  "x86_64-unknown-linux-musl:x86_64"
  "aarch64-unknown-linux-musl:aarch64"
)

if command -v rustup >/dev/null 2>&1; then
  for spec in "${TARGETS[@]}"; do
    target=${spec%%:*}
    if ! rustup target list --installed | grep -qx "$target"; then
      echo "==> rustup target add $target"
      rustup target add "$target"
    fi
  done
fi

rm -rf "$DIST"
mkdir -p "$DIST"

for spec in "${TARGETS[@]}"; do
  target=${spec%%:*}
  arch=${spec##*:}
  echo "==> building $target"

  case "$target" in
    aarch64-unknown-linux-musl)
      if [[ -z "${LLD:-}" || ! -x "$LLD" ]]; then
        echo "error: rust-lld not found; install Rust with rustup" >&2
        exit 1
      fi
      CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$LLD" \
        cargo build --release --target "$target"
      ;;
    *)
      cargo build --release --target "$target"
      ;;
  esac

  bin="target/$target/release/hg-profiler"
  if [[ ! -x "$bin" ]]; then
    echo "error: missing $bin" >&2
    exit 1
  fi
  if command -v file >/dev/null 2>&1; then
    file "$bin" | grep -Eq 'statically linked|static-pie linked' || {
      echo "error: $bin is not a static executable" >&2
      file "$bin" >&2
      exit 1
    }
  fi

  package="hg-profiler-${VERSION}-linux-${arch}-musl"
  mkdir -p "$DIST/$package"
  cp "$bin" "$DIST/$package/hg-profiler"
  touch -d @0 "$DIST/$package/hg-profiler"
  tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner \
    -C "$DIST" -czf "$DIST/$package.tar.gz" "$package"
  rm -rf "$DIST/$package"
  echo "    $DIST/$package.tar.gz"
done

(
  cd "$DIST"
  sha256sum ./*.tar.gz > SHA256SUMS
)

echo
echo "artifacts in $DIST:"
cat "$DIST/SHA256SUMS"
