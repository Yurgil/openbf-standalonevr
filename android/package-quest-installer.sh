#!/usr/bin/env bash
# Package on macOS. Use only the pinned, game-data-free desktop runtime archives.
set -euo pipefail
export COPYFILE_DISABLE=1
if [[ $# != 5 ]]; then
    echo "Usage: $0 Windows-x64|macOS-arm64 release-dir upstream-archive apk output-dir" >&2
    exit 2
fi
repo=$(cd "$(dirname "$0")/.." && pwd)
name="OpenBF-Quest3-$1"
bins=$2
base=$3
apk=$4
mkdir -p "$5"
out=$(cd "$5" && pwd)
[[ ! -e "$out/$name.zip" ]] || { echo "Output already exists" >&2; exit 1; }
check() {
    [[ $(shasum -a 256 < "$1" | awk '{print $1}') == "$2" ]] || {
        echo "Wrong input checksum: $1" >&2
        exit 1
    }
}
check "$apk" 6918df28c5e1c3183735c142eb4414c547710797316ffa917c900e365e52bc19
work=$(mktemp -d "${TMPDIR:-/tmp}/quest-package.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
root="$work/$name"
case "$1" in
    macOS-arm64)
        check "$base" 23c46303254ef0c49c07a8a9cf3b83f7be21665de19587eb828127b6f1144f14
        mkdir "$root"
        tar -xzf "$base" -C "$root"
        app="$root/OpenBF.app"
        launcher="$app/Contents/MacOS/OpenBF"
        bake="$app/Contents/Resources/bin/openbf-bake"
        install -m755 "$bins/openbf-launcher" "$launcher"
        install -m755 "$bins/bake" "$bake"
        strip -x "$launcher" "$bake"
        codesign --force --sign - "$bake"
        codesign --force --sign - "$app"
        codesign --verify --deep --strict "$app"
        ;;
    Windows-x64)
        check "$base" 519a4c017af269911d017e9ea167fadbee00a89e13f4be8cfad4565375a0acc2
        unzip -q "$base" -d "$work"
        mv "$work/OpenBF" "$root"
        install -m755 "$bins/openbf-launcher.exe" "$root/OpenBF.exe"
        install -m755 "$bins/bake.exe" "$root/bin/openbf-bake.exe"
        llvm-strip "$root/OpenBF.exe" "$root/bin/openbf-bake.exe"
        ;;
    *) echo "Unknown platform" >&2; exit 2 ;;
esac
cp "$apk" "$root/OpenBF-Quest3.apk"
cp "$repo/LICENSE" "$root/"
mkdir -p "$root/docs/images/quest"
cp "$repo/docs/images/quest/"openbf-{quest,sources,usb}.png "$root/docs/images/quest/"
sed 's|(../README.md)|(https://github.com/Yurgil/openbf-standalonevr)|' "$repo/docs/quest-install.md" > "$root/docs/quest-install.md"
cp "$repo/android/quest-start.txt" "$root/START-HERE.txt"
(cd "$work" && zip -qr "$name.zip" "$name" && unzip -tq "$name.zip")
cp "$work/$name.zip" "$out/"
shasum -a 256 "$out/$name.zip"
