# Khronos OpenXR Android Loader 1.1.49

This directory contains the ARM64 loader and the three headers used by
`engine/crates/game/src/android/openxr.c`. The Android build links and packages
the same loader. Gradle copies [the notices](assets/licenses/openxr/NOTICE.txt)
and their license texts into the APK under `assets/licenses/openxr/`.

## Provenance

- [Khronos release and checksums](https://github.com/KhronosGroup/OpenXR-SDK-Source/releases/tag/release-1.1.49)
- [Maven Central AAR](https://repo.maven.apache.org/maven2/org/khronos/openxr/openxr_loader_for_android/1.1.49/openxr_loader_for_android-1.1.49.aar)
  with SHA-256 `9a731db8a21bfc5c4be47c8862a508a2e4db3d7167062dc65683cedf7563f0cd`.
  The headers come from `prefab/modules/headers/include/openxr/`, the loader
  from `jni/arm64-v8a/` and the Apache license from `META-INF/LICENSE`.
  Only `openxr.h` differs from the archive. It has one whitespace cleanup
  and a comment recording that change.
- [Source archive](https://repo.maven.apache.org/maven2/org/khronos/openxr/openxr_loader_for_android/1.1.49/openxr_loader_for_android-1.1.49-sources.jar)
  with SHA-256 `d150d023a872ebf8a01f5dfc25d5f5217de6c0d699025173ecec2516513ce30c`.
  The other license texts come from `LICENSES/` and the `LICENSE` files in
  `src/external/jsoncpp` and `src/external/jnipp`. See the
  [loader build](https://github.com/KhronosGroup/OpenXR-SDK-Source/blob/release-1.1.49/src/loader/CMakeLists.txt),
  [NDK r23c toolchain notice](https://android.googlesource.com/platform/prebuilts/clang/host/linux-x86/+/refs/tags/ndk-r23c/clang-r416183c2/NOTICE)
  and [libunwind license](https://android.googlesource.com/toolchain/llvm-project/+/refs/tags/ndk-r23c/libunwind/LICENSE.TXT).

From this directory run `shasum -a 256 -c SHA256SUMS` (or
`sha256sum -c SHA256SUMS` on Linux). When upgrading, check the AAR manifest
against the app's OpenXR permissions and queries, refresh notices, and verify
the new loader against the APK with `bash android/build.sh` from the repo root.
