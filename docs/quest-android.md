# Quest standalone and the shared engine

Quest and PCVR share the in-tree `engine/crates/openbf_vr` backend.
Both paths use its OpenXR headset selection, Vulkan instance, physical device,
queue, session, sRGB swapchain and wgpu image import. They also share pose
transforms, head clipping, heading, panel hit testing and trigger arming.

GameActivity starts `game/src/android.rs`. The Android adapter initializes the
Khronos loader with the JVM and Activity. It binds Touch and Touch Plus, handles
focus, recentering, frame pacing and composition, and falls back to an EGL
Android Surface if native Vulkan setup fails. Rust owns the OpenXR instance
and the native Vulkan session and swapchain. The C adapter borrows them until
it releases its action spaces. Only the fallback session and swapchain are
created and destroyed in C.

Quest uses a single side-by-side atlas, its own curved HUD and the existing
Touch controls. The desktop mirror, per-eye swapchains, controller profiles
and gesture mapping stay in the optional Windows/Linux extension. Quest
links the backend directly, including with `--no-default-features`.

In stereo the selected graphics tier sets a fixed world scale for both eyes.
Automatic resolution adjustment applies in flat view.
The integration uses the shared single-sample scene passes. The old Android
fork's MSAA path and renderer-specific A/B experiments (including rigid
occlusion replay) are not active. Fixed stereo still supports the shared
renderer settings and timestamp-enabled adapters. Compare image quality and
frame timing on the headset before replacing a known-good Quest build.

The shared engine uses LAN protocol v14, including the Galactic Conquest
lobby envelope. Older v11 and v13 Quest binaries cannot join it. The Android
manifest lacks `android.permission.INTERNET` for network sockets. LAN on
Quest remains untested. Peers need the same revision and content. Tracked infantry and spatial shot/combat input are
offline-only. Touch actions that map to ordinary pad buttons, such as hero
accept/decline and zoom, use the normal LAN input clock.

## Build a test APK

Use Rust 1.100.0, JDK 17, Gradle 8.12, Android SDK platform 35,
Build Tools 35.0.0 and NDK 27.0.12077973 on macOS or x86-64 Linux.
Set `JAVA_HOME` to the JDK and `ANDROID_HOME` to the SDK. Put Cargo,
Gradle, Bash, unzip, cmp and either sha256sum or shasum on PATH.
Alternatively, set `OPENBF_GRADLE` to the Gradle executable. With rustup,
install the target for the pinned compiler before running the build.

```sh
rustup target add --toolchain 1.100.0 aarch64-linux-android
```

Run from the repository root. Cargo and Gradle resolve their usual public
packages. Add `--offline` with populated dependency caches. A single checkout
includes the Android app, shared backend, adapter, [Khronos OpenXR 1.1.49
headers, ARM64 loader and licenses](../android/third_party/openxr/README.md).
The build requires no game data, separate AAR or other project checkout.
It checks the vendored hashes, compiles the release library targeting API 29,
assembles the APK, checks its signature, alignment and CRCs, and compares
the packaged loader and license files byte for byte.

```sh
bash android/build.sh
adb install -r android/app/build/outputs/apk/release/app-release.apk
```

The APK uses the Gradle debug signing key for local tests. For an in-place
upgrade of the beta, set `OPENBF_BETA_KEYSTORE` to the absolute path of its
original Android debug keystore before building. The package is
`org.openbf.quest`, version 0.4.14 (19). A new build records its own Git revision.
The earlier `openbf-vr-0.4.14.19-beta.apk` came from `6a3b84dd6e4a` before
integration with this fork. Its checksum applies only to that APK.

Check the shared paths headlessly with the following commands. On macOS
the PCVR modules compile for unit tests only.

```sh
cargo build --manifest-path engine/Cargo.toml --locked -p game --bin game
cargo test --manifest-path engine/Cargo.toml --locked -p openbf_vr
cargo test --manifest-path engine/Cargo.toml --locked -p game --bin game --no-default-features -- quest_presentation touch
cargo test --manifest-path engine/Cargo.toml --locked -p net --lib
```

## Quest 3 smoke test

Start the app and check the Touch diagnostic screen without game data.
With game data, aim at the menu, release the trigger, click and enter a
match. Check distinct left and right views, head rotation and translation,
both grips and aim rays, stick movement, weapon actions, HUD and audio.
Open and dismiss the system menu while holding a trigger. Check that
tracking resumes, no shot fires on return and a fresh press works.
Repeat with the `org.openbf.quest.ANDROID_SURFACE` boolean intent extra
set to true to exercise the fallback.

Game data remains external. Place either both loose
directories (`assets_baked`, `missions`) or a valid `openbf.pak` containing
both in the application's external storage. Regenerate data with the matching
engine/tools to exercise new baked content, including Galactic Conquest. Do
not check proprietary inputs, cooked game data, or signed builds into Git.

## Offline Galactic Conquest

The shell needs both `assets_baked/bf2_gal1` and `assets_baked/galactic/galaxy.ron`.
For a complete pack or loose bake, start the game as usual. For an older Quest
campaign pack with the galaxy scene but no definition, generate a supplement
from your own BF2 PC `SHELL.LVL` and the exact pack on the headset. Set
`SHELL_LVL` and `PACK` to those files on the host, and `OUT` to an existing
directory outside the checkout. Use a fresh output subdirectory.

```sh
cargo run --manifest-path engine/Cargo.toml --locked -p bake --bin bake -- \
  quest-galactic "$SHELL_LVL" "$PACK" "$OUT/galactic"
adb push "$OUT/galactic" /sdcard/Android/data/org.openbf.quest/files/
```

The tool checks the scene and the pinned galaxy and reports the number of
optional texture sheets (21 for the tested PC copy). Restart the app. The
log line `Mounted Galactic Conquest alongside openbf.pak` confirms the
supplement was selected. It supplies only the missing definition and named
GC sheets. A pack with its own definition takes precedence. A missing or
invalid supplement leaves the other modes available. The APK contains no
game data.

In Singleplayer, select Galactic Conquest and a scenario. Use the left
stick to navigate, A to confirm, B to go back, and the right trigger to
select with the panel ray. Click the left or right stick to zoom out or in.
Y opens the shop, grips select tabs and X ends your turn on the galaxy map.
During the AI's turn, X only speeds up playback.
Use Menu to pause and save. Saves belong to the current profile in private
app storage. After a battle, check the result and site owner, return to the
map, save, restart and load the slot. Check Rise of the Empire and Instant
Action independently. For a second check, restart from the result of the
Rebels' first attack on Felucia before pressing Continue. Load `all_auto`
and check that the AI takes its turn before you can act on the map.

For a headless check with the older pack, run this test alone because the
archive mount is process-wide. It uses synthetic button presses, the real
round setup and a bot battle, and a temporary profile. It compares loading
the post-battle autosave with pressing Continue, then checks a manual save.
It does not test OpenXR tracking or rendering.

```sh
OPENBF_QUEST_PACK="$PACK" OPENBF_QUEST_GC="$OUT/galactic" RUST_MIN_STACK=16777216 \
  cargo test --manifest-path engine/Cargo.toml --locked -p game --bin game \
  --no-default-features quest_gc_packed_round_trip -- --ignored --nocapture --test-threads=1
```
