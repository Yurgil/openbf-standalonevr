# Quest standalone and the shared engine

Quest and PCVR share the `openbf_vr` backend from `sprucey149/openbf`
at `ad46c44689f127c710104ce8eb5aae9c97f950d3` (OpenBF 0.4.0).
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
Touch controls. The default Quest 3 target is 1680 × 1760 per eye at scale 1,
subject to the OpenXR view and atlas limits. Low Power Resolution scales the
stereo world to 75% on each axis and keeps the HUD at full resolution.
Physics runs at 30 Hz. The desktop mirror, per-eye swapchains, controller
profiles and gesture mapping stay in the optional Windows/Linux extension.
Quest links the backend directly, including with `--no-default-features`.

Quest uses single-sample scene passes (MSAA off) and requests 16× anisotropic
filtering for linear scene samplers where supported. Nearest-neighbour
samplers stay unfiltered. Stereo skips desktop FXAA and can draw directly
into the bloom input. Check the `Quest raster stereo` log for the actual
world size, sample count and anisotropy on the device.

The engine now uses LAN protocol v15. The previous public Quest beta used v14.
The Android manifest lacks the INTERNET permission needed for LAN sockets.
LAN remains unverified on Quest. Peers need the same revision and content. Tracked infantry and spatial shot/combat input are
offline-only. Touch actions that map to ordinary pad buttons, such as hero
accept/decline and zoom, use the normal LAN input clock.

## Weapon handling on Quest 3

Open **Options → VR Options** from the main menu or while paused. On Quest,
this category sits alongside **Audio Options**, **Graphics Options** and
**Controls**. The profile remembers each switch independently.

| Switch | Default | Effect |
|---|---|---|
| Stereo View | Off | Turns on separate eye views and head tracking in battle. Menus stay flat. |
| Immersion → Weapon Recoil | On | Adds weight, recoil and spread for solo first-person infantry in stereo. Switch it off for direct tracking. |
| Immersion → Hand Throw | Off | Pick a grenade up at the left hip and throw it with the left hand. |

For tracked weapons, enable **Stereo View** and select **Graphics Options →
Viewpoint → 1st Person**. With stereo enabled, **Low Power Resolution**
appears in **VR Options**. During a battle, the same page also opens
**VR HUD Layout**. Resetting graphics leaves VR settings alone.

Aim with the right Touch controller. For a long gun, bring the left hand to
the front of the visible gun, then squeeze and hold the left grip. The two
hands steer the gun together. Release the grip to aim one-handed again.
If a grab misses, release and squeeze again at the fore-end.

Pistols follow the wrist quickly. Unsupported rifles take longer to swing,
climb more under fire and spread successive rounds farther apart. Bracing
a rifle restores its original first-shot spread. Heavy guns kick harder,
and rocket launchers retain a strong kick even when braced. Recoil starts
after a round leaves the muzzle and affects the following shots. The muzzle
climbs toward the top of the gun. Turn the gun on its side and the kick
follows it sideways. The grip moves back and toward the same side. The
view continues to follow the head independently.

To feel firing pulses, turn on **Options → Controls → Gamepad → Rumble on Fire**.
The gamepad rumble level also applies to Touch.

For a headset check, try a pistol, a sustained
rifle burst with each grip and a launcher at the same target. Repeat with
the rifle rolled 90° left and right. Check that the sight and the next
shot follow the visible barrel, that the head stays independent and that
switching guns, losing tracking and recentering clear the kick.
Check the switches again after relaunching. Flat play, third person, LAN,
vehicles and sabers keep their existing weapon controls.

### Grenades and timed charges

In solo first-person stereo, select a grenade and release the foregrip.
With **Hand Throw** off, hold the left trigger and point the left controller.
The arc shows up to three seconds of flight, ending at the first contact
in the current scene. It does not predict bounces or movement of other units.
Release within 0.35 seconds for the shortest throw. Power increases over the
next second and stops at the weapon's speed limit.

With **Hand Throw** on, press the left trigger near your left hip, lift
the grenade, swing and release the trigger. Keep hold of the controller.
A press away from the belt requires a new press at the belt. A pause,
tracking loss or recenter cancels the throw. Test seated and standing.

Time bombs retain their placement controls. In Quest flat and stereo views,
the number above a nearby charge shows the remaining seconds, rounded up.
It uses the BF2 gamefont_large atlas with a small shadow and no backplate.
The model and font are already in the campaign pack. Check a live generator
in Space Yavin, attach a charge, and watch the generator change as it takes
damage. A remote detpack or proximity mine should have no number.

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
`org.openbf.quest`, version 0.4.16 (21). Keep the signing key outside Git.
The previous public beta was 0.4.15 (20).

Check the shared paths headlessly with the following commands. On macOS
the PCVR modules compile for unit tests only.

```sh
cargo build --manifest-path engine/Cargo.toml --locked -p game --bin game
cargo test --manifest-path engine/Cargo.toml --locked -p openbf_vr
cargo test --manifest-path engine/Cargo.toml --locked -p game --bin game --no-default-features -- quest_presentation touch
cargo test --manifest-path engine/Cargo.toml --locked -p net --lib
```

For the Quest gun tests, run these from the repository root. The last two
commands use a local bake of both games. The grip check uses a headless GPU.

```sh
cargo test --manifest-path engine/Cargo.toml --locked -p core --lib tracked_infantry
cargo test --manifest-path engine/Cargo.toml --locked -p game --bin game --no-default-features -- quest_weapon:: quest_settings_persist
cargo test --manifest-path engine/Cargo.toml --locked -p ui --lib -- quest_ vr_options
export OPENBF_ASSETS_DIR=/absolute/path/to/assets_baked
cargo test --manifest-path engine/Cargo.toml --locked -p game --bin game --no-default-features -- baked_infantry_guns --ignored
bash scripts/gpu_tests.sh --game-lib --include-ignored --locked baked_rifles_and_launchers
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
