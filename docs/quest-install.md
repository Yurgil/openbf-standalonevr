# Install OpenBF VR on Meta Quest

[Back to OpenBF](../README.md)

**Headsets.** The installer recognizes **Quest 2, Quest Pro, Quest 3 and Quest 3S**. Only Quest 3 has been tested on hardware. The other models are experimental. Launch, controls and performance still need to be checked on each of them. The original Quest is outside this preview.

## Download the installer

| Computer | Download | Open after extracting |
| --- | --- | --- |
| Windows x64 | [Windows ZIP](https://github.com/Yurgil/openbf-standalonevr/releases/download/quest-installer-preview-2/OpenBF-Quest-Windows-x64.zip) | **OpenBF.exe** |
| Mac with Apple silicon | [macOS ZIP](https://github.com/Yurgil/openbf-standalonevr/releases/download/quest-installer-preview-2/OpenBF-Quest-macOS-arm64.zip) | **OpenBF.app** |

Choose one ZIP. The [installer preview](https://github.com/Yurgil/openbf-standalonevr/releases/tag/quest-installer-preview-2) includes the OpenBF VR 0.4.16 (21) APK. The other source archives on the release page are for developers. If you already have build 21 and working game data on Quest, you can skip this installation.

You need your classic PC game files, a USB data cable and [Google Platform-Tools](https://developer.android.com/tools/releases/platform-tools). The computer prepares the data locally. Once the game is installed you can unplug the headset. You won't need a terminal, Rust, Python or a separate FFmpeg installation.

**Preview status.** The Windows build is unsigned and has not been run on Windows. The Mac build is signed locally and is not notarized. Download only from this fork and check the [published checksums](https://github.com/Yurgil/openbf-standalonevr/releases/download/quest-installer-preview-2/SHA256SUMS.txt) if your system flags a file.

## 1. Find your games

1. Install **Star Wars Battlefront II (2005)** from your library. Optionally install **Battlefront (2004)** for more maps. The 2017 game and Classic Collection won't work.
2. Extract the entire desktop launcher archive into its own writable folder. Keep **OpenBF-Quest.apk** next to **OpenBF.exe** on Windows or **OpenBF.app** on macOS. On macOS, move the **whole extracted folder** out of Downloads to a writable location such as your home folder. Open **OpenBF**.
3. Select **Quest → Find PC installs**. This searches for installed Steam, GOG, EA and retail copies. You don't need to sign into any store in OpenBF.

![Quest tab before game files have been selected](images/quest/openbf-quest.png)

If the game is missing, choose **Game files → Add folder**. Pick the game's installation folder containing **GameData**. On a Mac you can point to a copy of your installed PC game. A shortcut, store installer or compressed archive won't work.

![Game files page with the Add folder button](images/quest/openbf-sources.png)

## 2. Prepare the data

Return to **Quest**. Check the listed games and click **Build data**. Leave the launcher open until **Ready** appears with a path to **openbf.pak**. This file contains the converted game data. You don't need to move it yourself.

If you add another game later, use **Rebuild data** before installing again. In one Mac test with both games, preparation took about 28 minutes and produced a 5.56 GB archive. The computer needs extra space for temporary files. Step 5 includes models, audio and maps, so it can stay on screen for a long time. The bar shows steps, not elapsed time. During an update the headset needs room for a second copy of the archive until verification finishes.

## 3. Connect the headset

1. In the Meta Horizon mobile app, select your paired Quest, then **Headset Settings → Developer Mode**. Turn it on. If the option is missing, check the account and device steps in [Meta's setup guide](https://developers.meta.com/vr/documentation/android-apps/enable-developer-mode/).
2. Download [Android SDK Platform-Tools](https://developer.android.com/tools/releases/platform-tools) for your computer and extract the whole ZIP. Android Studio is unnecessary.
3. In **Quest → Choose adb**, open the extracted **platform-tools** folder. Select **adb.exe** on Windows or **adb** on macOS.
4. Connect one Quest with a USB data cable. Click **Check USB**. Put on the headset and allow USB debugging for your own computer. Click **Check USB** again until you see your model followed by **connected**.

## 4. Install and play

1. Close OpenBF on Quest. Check the APK path. The Quest installer preselects **OpenBF-Quest.apk** in its folder. If the path is missing, click **Choose APK** and select the matching **.apk** file.
2. For a first install, leave **Update APK only** unchecked. Click **Install on Quest**. Keep the cable connected and the launcher open while the data is copied and checked.
3. Wait for **APK installed and game data verified**. Open the headset's app library, look under **Unknown Sources** and start **OpenBF VR**. Try a short Instant Action match.

On **Quest 2, Quest Pro or Quest 3S**, check head tracking and both Touch controllers in the menu before starting a match. If stereo play stutters, try **Options → VR Options → Low Power Resolution**. This reduces the resolution of the game world and keeps the HUD sharp. You can change it without rebuilding data or reinstalling.

## Updating an existing installation

**Keep your existing app installed.** A full install replaces the previous game archive after verification. If the copy fails after the APK is installed, retry the full installation. The launcher does not compare the selected APK version with the data. Keep the files from the same ZIP together.

- **0.4.16 (21)** already has the included APK. Rebuild data only if you need it.
- **0.4.15 (20)** with working data can use **Update APK only**.
- **Older builds** should use a full install with newly built data. If you installed loose folders manually, the game can prefer them over an archive. Back up your old files before changing that layout.


The Quest installer does not install desktop updates from upstream. Get a new Quest bundle for updates. Only when the release notes say your current data is compatible, select **Update APK only**, choose the new APK and click **Install APK only**. This skips the archive transfer.

![Example of the USB check in update mode. In the bundled installer the APK path may already be selected](images/quest/openbf-usb.png)

## If you get stuck

| What you see | What to do |
|---|---|
| The tab says Quest 3 or the launcher expects Quest 3 | Download Preview 2, extract the complete ZIP into a new folder and open the new launcher. |
| No Quest tab | Check that you opened the port's launcher. The desktop-only release has no Quest tab. |
| macOS blocks launch | Move the entire extracted folder out of Downloads. Check the source, then follow [Apple’s guide to opening a trusted app](https://support.apple.com/en-us/102445). |
| Build data stays grey | Check that Game files lists the 2005 game, wait for scanning to finish and keep the entire launcher folder together. |
| Unexpected headset model | Connect only your headset. If the model is listed above, report the exact model text and your OS in [Issues](https://github.com/Yurgil/openbf-standalonevr/issues). Omit the serial number. |
| Unauthorized, offline or no device | Unlock the headset, reconnect a data cable, accept USB debugging and disconnect other Android devices. |
| Install button stays grey | Select the APK and wait for the data to show Ready. Keep APK-only mode off for the first install. |
| Not enough space or verification failed | Free space, reconnect and repeat the full install. The APK may already have updated. The previous archive is replaced only after verification. |
| Signature mismatch | Stop and get an APK from the same publisher. Uninstalling can erase saves. |
