#!/bin/sh
# Builds dist/soulshale-ui-gallery-<version>.soul for Linux x86_64 (glibc 2.28+, like the server).
# The gallery depends on ../soulshale-ui-sdk, so mount the repository root and work in this folder:
#   docker run --rm -v "<repo root>:/repo" -v ss-cargo:/usr/local/cargo/registry
#     -v ss-cargo-git:/usr/local/cargo/git -v ss-target-gallery:/target -v ss-tools:/opt/tools
#     -e CARGO_TARGET_DIR=/target -w /repo/soulshale-ui-gallery rust:1.99 sh build.sh
set -e
if [ ! -x /opt/tools/zig/zig ]; then
  curl -sSfL https://ziglang.org/download/0.14.1/zig-x86_64-linux-0.14.1.tar.xz -o /tmp/zig.tar.xz
  mkdir -p /opt/tools/zig && tar -xJf /tmp/zig.tar.xz -C /opt/tools/zig --strip-components=1
fi
[ -x /opt/tools/bin/cargo-zigbuild ] || cargo install -q --locked --root /opt/tools cargo-zigbuild
export PATH=/opt/tools/bin:/opt/tools/zig:$PATH

cargo test --release -q
cargo zigbuild --release --target x86_64-unknown-linux-gnu.2.28

version=$(sed -n 's/^version = "\(.*\)"/\1/p' plugin.toml)
pkg=/tmp/pkg && rm -rf $pkg && mkdir -p $pkg/native/x86_64-unknown-linux-gnu
cp plugin.toml $pkg/
cp "${CARGO_TARGET_DIR:-target}/x86_64-unknown-linux-gnu/release/libsoulshale_ui_gallery.so" \
  $pkg/native/x86_64-unknown-linux-gnu/
out=$(pwd)/dist && mkdir -p "$out" && rm -f "$out"/*
cd $pkg && python3 -c "
import os, sys, zipfile
with zipfile.ZipFile(sys.argv[1], 'w', zipfile.ZIP_DEFLATED) as z:
    for root, _, files in os.walk('.'):
        for f in files:
            p = os.path.join(root, f)[2:]
            z.write(p, p)
" "$out/soulshale-ui-gallery-$version.soul"
ls -la "$out"
