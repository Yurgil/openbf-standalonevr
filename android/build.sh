#!/usr/bin/env bash
# Build and verify a test-signed standalone Quest APK from this checkout.
set -euo pipefail
android=$(cd "$(dirname "$0")" && pwd -P)
root=$(dirname "$android")
: "${ANDROID_HOME:?Set ANDROID_HOME to the Android SDK}"
case "$(uname -s)" in
    Darwin) host=darwin-x86_64 ;;
    Linux)  host=linux-x86_64 ;;
    *) echo "Use the Linux or macOS NDK host tools" >&2; exit 2 ;;
esac
ndk="$ANDROID_HOME/ndk/27.0.12077973/toolchains/llvm/prebuilt/$host/bin"
tools="$ANDROID_HOME/build-tools/35.0.0"
export CC_aarch64_linux_android="$ndk/aarch64-linux-android29-clang"
export CXX_aarch64_linux_android="$CC_aarch64_linux_android++"
export AR_aarch64_linux_android="$ndk/llvm-ar"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CC_aarch64_linux_android"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/engine/target}"
for option in "$@"; do
    if [[ $option == --offline ]]; then export CARGO_NET_OFFLINE=true; fi
done

# Check the pinned files before compiling or signing anything.
sdk="$android/third_party/openxr"
if command -v sha256sum >/dev/null; then
    (cd "$sdk" && sha256sum -c SHA256SUMS)
else
    (cd "$sdk" && shasum -a 256 -c SHA256SUMS)
fi

cargo rustc --manifest-path "$root/engine/Cargo.toml" --locked --release \
    --config 'profile.release.debug=0' --config 'profile.release.strip="none"' \
    --target aarch64-linux-android -p game --lib --crate-type cdylib \
    -- -C link-arg=-Wl,-z,max-page-size=16384
jni="$android/.native/game/arm64-v8a"
mkdir -p "$jni"
install -m 0644 "$CARGO_TARGET_DIR/aarch64-linux-android/release/libgame.so" "$jni/"

"${OPENBF_GRADLE:-gradle}" --no-daemon -p "$android" "$@" :app:assembleRelease
apk="$android/app/build/outputs/apk/release/app-release.apk"
"$tools/zipalign" -c -P 16 4 "$apk"
"$tools/apksigner" verify --verbose "$apk"
unzip -tq "$apk"
libs=$(unzip -Z1 "$apk" | grep '^lib/' | LC_ALL=C sort)
if [[ $libs != 'lib/arm64-v8a/libgame.so
lib/arm64-v8a/libopenxr_loader.so' ]]; then
    echo "Unexpected APK libraries: $libs" >&2
    exit 1
fi
# Fail if packaging substituted the loader or dropped a license.
loader=lib/arm64-v8a/libopenxr_loader.so
unzip -p "$apk" "$loader" | cmp - "$sdk/$loader"
for notice in "$sdk"/assets/licenses/openxr/*; do
    unzip -p "$apk" "assets/licenses/openxr/${notice##*/}" | cmp - "$notice"
done
echo "$apk"
