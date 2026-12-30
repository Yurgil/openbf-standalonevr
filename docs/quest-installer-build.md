# Rebuilding the Quest installer preview

For normal installation, use the [player guide](quest-install.md). This page describes how the two preview ZIPs are assembled on an Apple silicon Mac.

The source for the **launcher** and **bake** tool is in this checkout. The `quest-installer` feature opens the Quest tab first, preselects the adjacent APK and prevents redirects or updates to the upstream desktop launcher. The desktop pack writer, FFmpeg, app metadata and third-party notices come from the matching [OpenBF 0.4.0 desktop release](https://github.com/sprucey149/openbf/releases/tag/v0.4.0). No PC game files are needed for packaging.

## Inputs

Use Rust 1.100.0, the locked Cargo workspace and macOS command line tools. For Windows add the Rust target `x86_64-pc-windows-gnullvm` and the [LLVM-MinGW 20261215 UCRT macOS toolchain](https://github.com/mstorsjo/llvm-mingw/releases/tag/20261215) on PATH. Place these files in a local folder outside the source tree and set `INPUT` to its absolute path.

- [openbf-macos-arm64.tar.gz](https://github.com/sprucey149/openbf/releases/download/v0.4.0/openbf-macos-arm64.tar.gz)
- [openbf-windows-x64.zip](https://github.com/sprucey149/openbf/releases/download/v0.4.0/openbf-windows-x64.zip)
- [openbf-vr-0.4.16.21-beta.apk](https://github.com/Yurgil/openbf-standalonevr/releases/download/v0.4.16.21-beta/openbf-vr-0.4.16.21-beta.apk)

The packaging script checks all three inputs by SHA-256 when building both platforms. The pinned APK preserves the existing certificate. For an independently signed APK, see [Android build instructions](quest-android.md#build-a-test-apk) and update the expected checksum in your own packaging script. An APK signed with another key cannot update the public beta in place.

## Build from the repository root

Use Bash. The example assumes the standard Cargo target directory. Set the compiler path remapping to suit your build workspace. The packaged apps are for testing. Windows has no publisher signature and macOS uses ad hoc signing.

```bash
set -eu
export CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_OPT_LEVEL=2
export CARGO_TARGET_DIR="$PWD/engine/target"
export CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER=x86_64-w64-mingw32-clang
export CC_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-clang
export CXX_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-clang++
export AR_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-ar
export WINDRES=x86_64-w64-mingw32-windres
export RUSTFLAGS="--remap-path-prefix=$PWD=/build --remap-path-prefix=$HOME=/home/build"
(
  cd engine
  cargo test --locked -p launcher --lib --features quest-installer
  for target in aarch64-apple-darwin x86_64-pc-windows-gnullvm; do
    cargo build --locked --release --target "$target" --features launcher/quest-installer \
      -p launcher --bin openbf-launcher -p bake --bin bake
  done
)
apk="$INPUT/openbf-vr-0.4.16.21-beta.apk"
bash android/package-quest-installer.sh macOS-arm64 \
  "$CARGO_TARGET_DIR/aarch64-apple-darwin/release" "$INPUT/openbf-macos-arm64.tar.gz" "$apk" "$INPUT/out"
bash android/package-quest-installer.sh Windows-x64 \
  "$CARGO_TARGET_DIR/x86_64-pc-windows-gnullvm/release" "$INPUT/openbf-windows-x64.zip" "$apk" "$INPUT/out"
```

Before distributing, verify the ZIPs, compare both embedded APKs to the signed input, and include checksums and the FFmpeg, libogg and libvorbis source archives identified in the bundled FFmpeg notice. Keep converted game data, personal logs, saves, keys and private build paths out of releases.
