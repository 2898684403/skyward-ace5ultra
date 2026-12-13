#!/usr/bin/env bash
# 构建 PLC110 recovery 镜像（vendor_boot 替换镜像）。
#
# 用法:
#   scripts/build.sh [版本名]            # 产物 out/plc110-<版本名>.img
#
# 环境要求:
#   - Linux / WSL2，Rust 1.100（rust-toolchain.toml 已钉住）+ cargo-ndk
#   - Android NDK，默认 ~/build/ndk，可用 ANDROID_NDK_HOME 覆盖
#   - 同型号设备原厂 vendor_boot 镜像作为打包基底，
#     默认 ~/build/vb.img，可用 STOCK_VB 覆盖
#
# 示例:
#   ANDROID_NDK_HOME=/opt/ndk STOCK_VB=/path/to/vendor_boot_b_stock.img scripts/build.sh v1
set -euo pipefail

VERSION="${1:-local}"
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BUILD_DIR="${BUILD_DIR:-$HOME/build/skyward-plc110}"
STOCK_VB="${STOCK_VB:-$HOME/build/vb.img}"

TARGET_DIR="$BUILD_DIR/target"
mkdir -p "$BUILD_DIR" "$REPO/out"

cd "$REPO"
export PATH="$HOME/.cargo/bin:$PATH"
export ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-$HOME/build/ndk}"
export CARGO_TARGET_DIR="$TARGET_DIR"

echo "== cargo ndk build (skyward) =="
cargo ndk -t arm64-v8a --platform 30 build --locked --release -p skyward -j 4
RUSTFLAGS="-C target-feature=+crt-static" cargo ndk -t arm64-v8a --platform 30 build --locked --release -p skyward-system-init --target-dir "$TARGET_DIR/system-init" -j 4
cargo build --locked --release -p skyward-pack -j 4

render_args=()
if [[ "${PLC110_RENDER:-1}" == 1 ]]; then
  render_args+=(--plc110-render)
fi

echo "== pack =="
OUT="$REPO/out/plc110-$VERSION.img"
"$TARGET_DIR/release/skyward-pack" recovery \
  "${render_args[@]}" \
  --stock "$STOCK_VB" \
  --binary "$TARGET_DIR/aarch64-linux-android/release/skyward" \
  --system-init "$TARGET_DIR/system-init/aarch64-linux-android/release/system-init" \
  --config devices/plc110.toml \
  --font resources/fonts/MiSans-subset.ttf \
  --mono resources/fonts/KirkMono-Regular.ttf \
  --mono-license resources/fonts/KirkMono-OFL.txt \
  --out "$OUT"

ls -l "$OUT"
echo "完成：$OUT"
