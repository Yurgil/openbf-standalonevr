# OpenBF

OpenBF is an open-source remake that combines Star Wars: Battlefront (2004)
and Star Wars: Battlefront II (2005) into one game for Windows, Linux and
macOS. It is new code, written in Rust with help from AI agents and community
contributors. You build it from your own copies of the games, on your own
machine. No game files are included.

**Unofficial fan project.** Not affiliated with or endorsed by Lucasfilm,
Disney, Electronic Arts, LucasArts or Pandemic Studios.

## Quest 3 standalone beta

**OpenBF VR** runs on Quest 3 through Android OpenXR. It supports flat and stereo views, head and Touch tracking, first-person aiming, two-handed grips on supported weapons, a curved HUD and a Touch menu pointer. Play Instant Action, Rise of the Empire and Galactic Conquest with your own game data. The Quest APK shares the `openbf_vr` backend with PCVR.

### Tested on Quest

Headset testing used Quest 3 with PC game data from Star Wars: Battlefront (2004) and Star Wars: Battlefront II (2005). Game data from other platforms, including PS2 and Xbox, remain unverified on Quest. Quest 2 and Quest 3S have not been tested. The desktop compatibility information below applies to the upstream desktop build.

### Multiplayer on Quest

- **Split-screen.** Unavailable in the current Quest build. Flat and Stereo both show only one player's view, even when casting to another screen.
- **LAN multiplayer.** The engine supports LAN, but this remains untested on Quest. The Android manifest currently lacks the [socket permission](https://developer.android.com/reference/android/Manifest.permission#INTERNET) needed for LAN. Peers need matching data and builds from the same commit. This branch uses protocol v14. The earlier 0.4.14 (19) APK uses v13 and cannot join a v14 session. Tracked infantry and spatial combat input are available in offline play.
- **Online multiplayer.** Internet multiplayer is currently unavailable in the Quest beta.

### Prepare PC data and install

Use the same source revision for the app and data. For a build from this branch, install the [host build tools](docs/building.md#tools), including ffmpeg with Vorbis support. Set `BF1` and `BF2` to the absolute paths of your classic PC installations. From the repository root, run the scan and check the result before baking.

```sh
(cd engine && cargo xtask pack --scan-only --game-files "$BF1" --game-files "$BF2")
(cd engine && cargo xtask pack --bake-only --game-files "$BF1" --game-files "$BF2")
```

Enable developer mode, connect the Quest by USB, accept USB debugging and confirm it appears in `adb devices`. For a local build, use the [build output](#build-the-arm64-apk) in the install command. The example filename refers to the earlier test APK. Install your app and copy its matching baked directories to the app's external storage.

```sh
adb install "/path/to/openbf-vr-0.4.14.19-beta.apk"
dst=/sdcard/Android/data/org.openbf.quest/files
adb shell mkdir -p "$dst"
adb push engine/assets_baked engine/missions "$dst/"
```

You can also copy an `openbf.pak` containing both directories to the same location. Use `adb install -r` for an in-place update signed with the same key. For the older `maps-campaign-5015e39` pack, follow the [Galactic Conquest supplement instructions](docs/quest-android.md#offline-galactic-conquest).

### Touch controls

- **Menu and pause.** Use the left stick, A to confirm and B to go back. Point with the right Touch and press its trigger to select. Menu opens pause.
- **Infantry.** Use the left stick to move and the right stick to turn. The triggers fire primary and secondary weapons. A jumps, X reloads and Y interacts. Hold the left grip near a supported weapon's foregrip for a two-handed hold.
- **Squad orders.** Hold the left thumbrest and move the right stick up for Move Out, down for Hold Position, left for Cancel Order or right for Follow Me. When driving ground vehicles, left orders the squad to get out and right orders them to board. Lift your thumb off the left thumbrest and return the right stick to neutral before turning or steering again.
- **Battle map and zoom.** Hold the right thumbrest and hold Y to show the map until Y is released. Double-press Y within 300 ms with the thumbrest held to toggle the map. Press the right stick (R3) to toggle zoom, including in Stereo.
- **Vehicles.** Use the sticks to drive and aim, the triggers to fire, the right grip to change seats and Y to exit. On forward-flying starfighters, Classic maps yaw/pitch to the left stick and roll/throttle to the right. RC Mode 2 maps yaw/throttle to the left and roll/pitch to the right.

For stereo first person, choose **Options → Graphics Options → Stereo View → Stereo** and **Viewpoint → 1st Person**.

### Build the ARM64 APK

Use Rust 1.100.0 with the `aarch64-linux-android` target, JDK 17, Gradle 8.12, Android SDK and Build Tools 35 and NDK 27.0.12077973. Set `JAVA_HOME` and `ANDROID_HOME` as described in the [Quest build and smoke-test guide](docs/quest-android.md#build-a-test-apk). The [Khronos OpenXR loader and headers](android/third_party/openxr/README.md) are included. Cargo and Gradle fetch public dependencies on the first build.

```sh
bash android/build.sh
```

The test-signed APK is written to `android/app/build/outputs/apk/release/app-release.apk`. Use the original debug keystore via `OPENBF_BETA_KEYSTORE` when building an update for an existing test installation.

## Get it on desktop

1. Download the launcher for your system from
   [Releases](https://github.com/sprucey149/openbf/releases/latest).
2. Unpack it into a folder you own and run **OpenBF**. On macOS, move
   `OpenBF.app` to Applications first.
3. Open **Game files** and add the folders or files that hold your copies of
   the games. The launcher shows what it found in each.
4. On **Play**, press **Build game**, wait for "Setup complete", then press
   **Play**.

The launcher checks for updates when it starts and shows a banner on the
**Play** page when one is ready. Step-by-step help for each system, including the macOS
security prompt, is in [docs/install.md](docs/install.md).

## Supported desktop copies

- **Battlefront II is required.** Battlefront I is optional and adds its maps.
- **PC copies** of the classic 2004 and 2005 releases from Steam, GOG, EA or
  a retail install. The launcher finds these by itself.
- **Other copies** can be added by hand on the **Game files** page
  ([which copies work](docs/install.md#which-copies-work)).
- **Not supported:** the 64-bit Classic Collection.

## What works on desktop

- **Instant Action** on every ground map of the games you built from.
- **Galactic Conquest.**
- **Splitscreen** for 2 to 4 players.
- **LAN play** for up to 16 players, also over a VPN. Bots fill the rest.

See [docs/playing.md](docs/playing.md) for controls, mods and texture packs,
and [docs/lan.md](docs/lan.md) for LAN games.

## Known limits

- This is a work in progress. Open problems are listed in the
  [issues](https://github.com/sprucey149/openbf/issues).
- LAN play between a Mac and a Windows or Linux PC does not work yet. It is
  untested whether the cause is the processor (Apple Silicon vs x86-64) or
  the operating system. See
  [#217](https://github.com/sprucey149/openbf/issues/217).
- macOS needs Apple Silicon (M1 or later). The app is not notarized, so macOS
  blocks it the first time ([how to open it](docs/install.md#macos)).

## Links

- [Install, update and troubleshooting](docs/install.md)
- [Playing, controls and bug reports](docs/playing.md)
- [LAN and VPN games](docs/lan.md)
- [Privacy](docs/privacy.md): gameplay records stay on your machine; nothing
  is uploaded.
- [Issues](https://github.com/sprucey149/openbf/issues): to report a bug,
  press **F9** in the game right after it happens and attach the snapshot
  ([how](docs/playing.md#report-a-bug)).
- [Contributing](CONTRIBUTING.md) and the project [plan](PLAN.md)
- [Building from source](docs/building.md)
- [![Support on Boosty](https://img.shields.io/badge/Support_on_Boosty-F15F2C?style=for-the-badge&logo=boosty&logoColor=white)](https://boosty.to/yurgil/donate)

## Legal

OpenBF is MIT licensed ([LICENSE](LICENSE)). See the [OpenXR third-party notices](android/third_party/openxr/assets/licenses/openxr/NOTICE.txt) for the bundled Android loader. It contains no code or assets
from the original games. Star Wars and Battlefront are trademarks of their
owners. OpenBF is not affiliated with or endorsed by Lucasfilm, Disney,
Electronic Arts, LucasArts or Pandemic Studios.
