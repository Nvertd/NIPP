#!/bin/bash
# Makes NIPP.app for Apple silicon and Intel, in target/mac. Needs Xcode's
# command line tools and Rust. Fetches LibRaw and libwebp the first time.
set -euo pipefail
cd "$(dirname "$0")/.."
export MACOSX_DEPLOYMENT_TARGET=11.0
parts=target/mac-parts
mkdir -p "$parts"

fetch() { # name, sum, addresses
  local file=$parts/$1 sum=$2
  shift 2
  for from in "$@"; do
    if [ -f "$file" ] && echo "$sum  $file" | shasum -a 256 -c - >/dev/null 2>&1; then return; fi
    curl -fsSL --retry 3 -o "$file" "$from" || true
  done
  echo "$sum  $file" | shasum -a 256 -c -
}
raw=libraw_0.22.3.orig.tar.gz
fetch $raw fc6b94387df269bdfe4dff4a38740fe703fd8df0c3bae41e294f037cdb3ecd75 \
  https://deb.debian.org/debian/pool/main/libr/libraw/$raw \
  http://archive.ubuntu.com/ubuntu/pool/main/libr/libraw/$raw \
  http://archive.ubuntu.com/ubuntu/pool/universe/libr/libraw/$raw
fetch webp.crate e9f5fb44f18054c7f3ceaab5c75ee33077edc79a25de3420eb8d7efda7b3de0e \
  https://static.crates.io/crates/libwebp-sys/libwebp-sys-0.14.5.crate

native=libraries/native
if [ ! -f $native/macos/libnipp_native.a ]; then
  mkdir -p "$parts/raw" "$parts/webp"
  tar xzf "$parts/$raw" -C "$parts/raw" --strip-components 1
  tar xzf "$parts/webp.crate" -C "$parts/webp" --strip-components 1
  for arch in arm64 x86_64; do
    rm -rf "${parts:?}/work-$arch"
    bash $native/build.sh macos-$arch "$parts/raw" "$parts/webp/vendor" "$parts/work-$arch"
  done
  mkdir -p $native/macos
  lipo -create $native/macos-arm64/libnipp_native.a $native/macos-x86_64/libnipp_native.a -output $native/macos/libnipp_native.a
fi

for arch in aarch64 x86_64; do
  rustup target add $arch-apple-darwin
  cargo build --release --locked --target $arch-apple-darwin
done

app=target/mac/NIPP.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/Licenses"
lipo -create target/aarch64-apple-darwin/release/nipp target/x86_64-apple-darwin/release/nipp -output "$app/Contents/MacOS/NIPP"
cp mac/Info.plist "$app/Contents/"
cp LICENSE $native/licenses/* assets/RedHatDisplay-LICENSE.txt "$app/Contents/Resources/Licenses/"
icons=$parts/NIPP.iconset
mkdir -p "$icons"
for size in 16 32 128 256 512; do
  sips -z $size $size assets/icon-mac.png --out "$icons/icon_${size}x$size.png" >/dev/null
  sips -z $((size * 2)) $((size * 2)) assets/icon-mac.png --out "$icons/icon_${size}x$size@2x.png" >/dev/null
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/NIPP.icns"
# without an Apple account it can only be signed for itself, which Apple silicon needs to start it
codesign --force --sign - "$app"
codesign --verify --strict --verbose=2 "$app"
lipo -info "$app/Contents/MacOS/NIPP"
ditto -c -k --keepParent "$app" "target/mac/NIPP-Mac.zip"
ls -la target/mac
