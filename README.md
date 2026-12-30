# OpenBF VR for Meta Quest

Play **Star Wars Battlefront II (2005)** on Quest without a PC connection after setup. Add your copy of **Battlefront (2004)** for its maps. OpenBF is an open-source remake written in Rust with help from AI agents and community contributors. You supply the classic PC game files.

**[Download for Windows x64](https://github.com/Yurgil/openbf-standalonevr/releases/download/quest-installer-preview-2/OpenBF-Quest-Windows-x64.zip)** · **[Download for Mac with Apple silicon](https://github.com/Yurgil/openbf-standalonevr/releases/download/quest-installer-preview-2/OpenBF-Quest-macOS-arm64.zip)**

**[Step-by-step installation with screenshots](docs/quest-install.md)** · [Preview notes and checksums](https://github.com/Yurgil/openbf-standalonevr/releases/tag/quest-installer-preview-2)

**Headsets.** The installer recognizes **Quest 2, Quest Pro, Quest 3 and Quest 3S** over USB. We have tested the game on **Quest 3**. The other three models are experimental. Their startup, controls and frame rates still need hardware testing.

Each ZIP contains the Quest installer, converter, FFmpeg and the **OpenBF VR 0.4.16 (21)** APK. You'll also need [Google Platform-Tools](https://developer.android.com/tools/releases/platform-tools), a USB data cable and Developer Mode on Quest. No terminal or compiler is needed. Already playing build 21? You can keep your installation.

**Unofficial fan project.** Not affiliated with or endorsed by Lucasfilm,
Disney, Electronic Arts, LucasArts or Pandemic Studios.

## Quest standalone beta

**OpenBF VR** uses Android OpenXR. It supports flat and stereo views, head and Touch tracking, first-person aiming, two-handed grips on supported weapons, a curved HUD and a Touch menu pointer. Play Instant Action, Rise of the Empire and Galactic Conquest with your own game data. The Quest APK shares the `openbf_vr` backend with PCVR.

[APK only](https://github.com/Yurgil/openbf-standalonevr/releases/tag/v0.4.16.21-beta) · [Installation](docs/quest-install.md) · [Touch controls](#touch-controls) · [VR Options](#vr-options)

**New in 0.4.16 (21)** — Aim grenades with your left controller or [throw from your belt](#throwing-grenades). In Space Assault, shield generators show their energy field and beam, and nearby time bombs display the remaining seconds. Both eyes share a shadow map. This build also reduces sun glare and fixes a dark roof panel in the Grand Hall on Coruscant.

### Tested on Quest

Headset testing used Quest 3 with PC game data from Star Wars: Battlefront (2004) and Star Wars: Battlefront II (2005). Game data from other platforms, including PS2 and Xbox, remain unverified on Quest. The desktop compatibility information below applies to the upstream desktop build.

### Multiplayer on Quest

- **Split-screen.** Unavailable in the current Quest build. Flat and Stereo both show only one player's view, even when casting to another screen.
- **LAN multiplayer.** The engine supports LAN, but this remains untested on Quest. The Android manifest currently lacks the [socket permission](https://developer.android.com/reference/android/Manifest.permission#INTERNET) needed for LAN. Peers need matching data and builds from the same commit. The engine now uses protocol v15. The public 0.4.14 (19) beta used v14. Tracked infantry and spatial combat input are available in offline play.
- **Online multiplayer.** Internet multiplayer is currently unavailable in the Quest beta.

### Prepare PC data and install

1. Extract the entire ZIP into a writable folder. Open **OpenBF** and select **Quest**.
2. Click **Find PC installs** or add your game folder under **Game files**. Click **Build data** and wait for **Ready**.
3. Enable Developer Mode on the headset. Connect it over USB, select **adb** from Platform-Tools and approve USB debugging in the headset.
4. Click **Check USB**, then **Install on Quest**. Leave **Update APK only** off for a first installation. Once verification finishes, open **OpenBF VR** in **Unknown Sources** on Quest.

[See screenshots, setup requirements and troubleshooting](docs/quest-install.md). The Windows installer is cross-compiled and has not been tested on Windows. The macOS app is not notarized.

### Touch controls

These are the default bindings for Meta Quest Touch controllers. **L3** and **R3** mean clicking the left and right sticks. A **thumbrest** is the small touch-sensitive pad beside each stick. **Grip** is the side button under your middle finger.

#### Menus and pause

| Control | Action |
| --- | --- |
| Left stick | Navigate menus |
| A | Confirm |
| B | Go back |
| Point with the right controller and press the right trigger | Select the item under the pointer |
| Menu on the left controller | Pause the battle |

#### Infantry

| Control | Action |
| --- | --- |
| Left stick | Move |
| Right stick | Turn |
| L3 while moving forward | Sprint |
| R3 | Toggle zoom, including in stereo |
| Right trigger | Fire the primary weapon |
| Left trigger | Use the secondary weapon. With a grenade selected, [hold to aim and release to throw](#throwing-grenades) in solo first-person stereo |
| Right Grip | Cycle primary weapons |
| Left Grip away from the foregrip | Cycle secondary weapons |
| Hold Left Grip near the foregrip | Steady a supported weapon with both hands |
| A | Jump |
| B while stationary | Crouch or stand up |
| X | Reload |
| Y | Interact or enter a vehicle |

#### Throwing grenades

In solo play, enable **Stereo View** and select **1st Person**. Release the foregrip and use **Left Grip** away from the gun to cycle to a grenade.

- **Aim with an arc** (default). Hold the left trigger and point your left controller. The arc shows up to three seconds of flight and stops at the first impact. Release within **0.35 seconds** for a short toss. Hold longer to increase power over the next second.
- **Throw from your belt**. Enable **Options → VR Options → Immersion → Hand Throw**. Press and hold the left trigger at your left hip, lift your hand, then swing and release the trigger. Keep hold of the controller. Your swing determines the throw.

Time bombs, detpacks and mines keep their usual controls. Only time bombs show a countdown.

#### Button combinations

Keep your thumb on the indicated thumbrest while pressing the other button.

| Combination | Action |
| --- | --- |
| Left thumbrest + R3 | Switch between first and third person |
| Right thumbrest + X | Hide or show the HUD |
| Right thumbrest + hold Y | Show the battle map while held |
| Right thumbrest + double-tap Y within 0.3 seconds | Pin the battle map open or close it |
| Hold the left thumbrest for 0.3 seconds, then press A | Accept a hero offer |
| Hold the left thumbrest for 0.3 seconds, then press B | Decline a hero offer |

When a hero offer appears, lift your thumb from the left thumbrest first. Keep A and B released until the hold is complete.

| Infantry combination | Action |
| --- | --- |
| Push the left stick fully forward or sideways and press B | Roll |
| Double-tap B within one second while stationary | Go prone where supported |
| Press A to jump, then press A again in the air | Activate the jetpack if equipped |

#### Squad orders

Touch the **left thumbrest** and move the **right stick** in the direction shown.

| Right stick | On foot | Driving a ground vehicle |
| --- | --- | --- |
| ↑ Up | Move Out | — |
| ↓ Down | Hold Position | — |
| ← Left | Cancel Order | Order squad to get out |
| → Right | Follow Me | Order squad to board |

Lift your thumb off the thumbrest and let the right stick return to center to resume turning or steering.

#### Vehicles and turrets

| Control | Action |
| --- | --- |
| Left stick | Drive a ground vehicle |
| Right stick | Steer or aim the turret |
| Right trigger | Fire the primary weapon |
| Left trigger | Fire the secondary weapon |
| L3 | Boost where supported |
| Right Grip | Change seats |
| Y | Exit the vehicle or turret |

**Space transports in Battlefront II.** Select a friendly transport with a free passenger seat on the spawn map. You can board it in flight and press **Right Grip** to take over from an AI pilot. Once it lands, troops can still spawn outside.

#### Starfighters

For forward-flying starfighters, the two layouts swap the vertical stick controls.

| Layout | Left stick ↔ | Left stick ↕ | Right stick ↔ | Right stick ↕ |
| --- | --- | --- | --- | --- |
| Classic | Yaw | Pitch | Roll | Throttle |
| RC Mode 2 | Yaw | Throttle | Roll | Pitch |

| Control | Action |
| --- | --- |
| A | In Battlefront II, take off or land in a valid landing area |
| B, then steer left or right | Perform a side roll |
| Double-tap B, then steer | Reverse direction in a supported Battlefront II starfighter |

### VR Options

Open **Options → VR Options** from the main menu or the pause screen.

| Setting | Default | What it does |
| --- | --- | --- |
| Stereo View | Off | Enable separate views for each eye and head tracking in battle |
| Immersion → Weapon Recoil | On | Add weapon weight, recoil and grip-dependent spread in solo first-person stereo play |
| Immersion → Hand Throw | Off | Pick up a grenade at your left hip and throw it with a swing |
| Low Power Resolution | Off | Reduce the stereo world resolution while keeping the HUD at full resolution. Available in stereo |
| VR HUD Layout | — | Move and resize individual HUD elements during a battle |

#### Two-handed aiming

Enable **Stereo View** and select **Options → Graphics Options → Viewpoint → 1st Person**. Aim with the right controller. Bring your left hand to the front of the gun, then squeeze and hold **Left Grip**. Release it to aim one-handed again.

Bracing a rifle steadies it and reduces recoil. Recoil follows the angle of the barrel while the camera follows your head. Turn **Immersion → Weapon Recoil** off for direct tracking. See the [Quest weapon guide](docs/quest-android.md#weapon-handling-on-quest-3) for details.

#### HUD layout editor

Open **Pause → Options → VR Options → VR HUD Layout** during a battle.

| Control | Action |
| --- | --- |
| Left stick ↑ / ↓ | Select a row |
| Left stick ← / → | Choose a HUD element or adjust its position or size |
| A | Activate the selected option |
| B | Finish editing |

### Quest graphics

The Quest build uses a shared 2048 × 2048 shadow map, soft particles and distant terrain where supported. **Hard Shadows** starts on at each launch. Changes to this setting last until you close the app.

### Build the ARM64 APK

Use Rust 1.100.0 with the `aarch64-linux-android` target, JDK 17, Gradle 8.12, Android SDK and Build Tools 35 and NDK 27.0.12077973. Set `JAVA_HOME` and `ANDROID_HOME` as described in the [Quest build and smoke-test guide](docs/quest-android.md#build-a-test-apk). The [Khronos OpenXR loader and headers](android/third_party/openxr/README.md) are included. Cargo and Gradle fetch public dependencies on the first build.

```sh
bash android/build.sh
```

The test-signed APK is written to `android/app/build/outputs/apk/release/app-release.apk`. Use the original debug keystore via `OPENBF_BETA_KEYSTORE` when building an update for an existing test installation.

### Developer setup

[Build and package the Quest installer](docs/quest-installer-build.md)

<details>
<summary>Prepare and install data manually from source</summary>

Use the same source revision for the app and data. For a build from this branch, install the [host build tools](docs/building.md#tools), including ffmpeg with Vorbis support. Set `BF1` and `BF2` to the absolute paths of your classic PC installations. From the repository root, run the scan and check the result before baking.

```sh
(cd engine && cargo xtask pack --scan-only --game-files "$BF1" --game-files "$BF2")
(cd engine && cargo xtask pack --bake-only --game-files "$BF1" --game-files "$BF2")
```

Enable developer mode, connect the Quest by USB, accept USB debugging and confirm it appears in `adb devices`. For a local build, use the [build output](#build-the-arm64-apk) in the install command. Install your app and copy its matching baked directories to the app's external storage.

```sh
adb install -r "/path/to/openbf-vr-0.4.16.21-beta.apk"
dst=/sdcard/Android/data/org.openbf.quest/files
adb shell mkdir -p "$dst"
adb push engine/assets_baked engine/missions "$dst/"
```

You can also copy an `openbf.pak` containing both directories to the same location. If you already have the 0.4.15 (20) beta and its game data, run only the install command above. Keep the existing app installed to preserve your saves. For the older `maps-campaign-5015e39` pack, follow the [Galactic Conquest supplement instructions](docs/quest-android.md#offline-galactic-conquest).

</details>

## Get it on desktop

The following downloads are for playing on a computer. For standalone VR, use the [Quest installer](docs/quest-install.md).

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

## Graphics settings

The game has four graphics settings: Low, Medium, High and Ultra.

- **Medium** is mostly the original game's look.
- **Low** is lighter, for old or slow computers.
- **High** and **Ultra** are not finished. They add modern lighting and
  effects, and they have known visible bugs, such as colors that are off on
  some maps. Later versions will fix these.

**These settings will change.** High and Ultra will be reworked in later
versions of the game, so they will not look the way they do today.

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

- [Quest installation and troubleshooting](docs/quest-install.md)
- [Desktop installation and updates](docs/install.md)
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
