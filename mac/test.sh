#!/bin/bash
# Tests NIPP on this Mac: its own tests on both kinds of processor, a made-up
# memory card, the Trash, and whether the app opens and quits.
set -uo pipefail
cd "$(dirname "$0")/.."
export MACOSX_DEPLOYMENT_TARGET=11.0
out=target/mac-test
if [ "$(uname -m)" = arm64 ]; then here=aarch64-apple-darwin; else here=x86_64-apple-darwin; fi
mkdir -p $out
bad=0
step() { echo "== $*"; "$@" || { echo "::error::failed: $*"; bad=1; }; }

for name in "SONY A:MS-DOS FAT32" "SONY B:ExFAT"; do
  hdiutil create -quiet -size 200m -layout MBRSPUD -fs "${name#*:}" -volname "${name%:*}" "$out/${name%:*}.dmg"
  hdiutil attach -quiet "$out/${name%:*}.dmg"
done
ls -la /Volumes
card="/Volumes/SONY A"
mkdir -p "$card/DCIM/100MSDCF"
for i in 1 2 3 4; do sips -s format jpeg -z 800 1200 assets/icon.png --out "$card/DCIM/100MSDCF/DSC0000$i.JPG" >/dev/null; done
diskutil info "$card"

step cargo test --release --locked --target $here
NIPP_CARD="$card" step cargo test --release --locked --target $here a_card_and_the_trash -- --ignored --nocapture
NIPP_CARD="/Volumes/SONY B" step cargo test --release --locked --target $here a_card_and_the_trash -- --ignored --nocapture
TMPDIR="$card/" step cargo test --release --locked --target $here copier -- --nocapture
if [ $here = x86_64-apple-darwin ]; then :; elif arch -x86_64 /usr/bin/true; then step cargo test --release --locked --target x86_64-apple-darwin; else echo "::warning::Intel not tested"; fi

data="$HOME/Library/Application Support/NIPP"
open target/mac/NIPP.app
sleep 15
screencapture -x $out/home.png
pmset -g assertions | grep -i nipp
step osascript -e 'tell application "NIPP" to quit'
sleep 4
if pgrep -x NIPP; then echo "::error::did not quit"; bad=1; fi
cat "$data/nipp.log"
if grep -q "ERROR\|CRASH" "$data/nipp.log"; then bad=1; fi
exit $bad
