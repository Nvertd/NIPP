#!/bin/bash
# Makes the ready-built library that NIPP links: LibRaw and libwebp behind
# NIPP's small interface. Building NIPP itself only needs the result,
# windows/, linux/ or macos/libnipp_native.a. The one for macOS isn't kept
# here: mac/build.sh makes it, once for each kind of processor.
#
#   build.sh windows|linux|macos-arm64|macos-x86_64 <LibRaw folder> <libwebp folder> <new, empty work folder>
#
# LibRaw 0.22.3: https://www.libraw.org
# libwebp: the copy in the Rust crate libwebp-sys 0.14.5
set -e
here=$(cd "$(dirname "$0")" && pwd)
target=$1
raw=$(cd "$2" && pwd)
webp=$(cd "$3" && pwd)
mkdir "$4" # stops here when it exists already
work=$(cd "$4" && pwd)
sse="-DWEBP_HAVE_SSE2 -DWEBP_HAVE_SSE41"
strip=-g
case $target in
  windows) p=x86_64-w64-mingw32-; plain="-DWIN32 -DLIBRAW_NODLL -D_WIN32_WINNT=0x0601" ;;
  linux) p=; plain=-fPIC ;;
  macos-*)
    p=; strip=-S; plain="-fPIC -arch ${target#macos-} -mmacosx-version-min=11.0"
    if [ "$target" = macos-arm64 ]; then sse=; fi ;;
  *) echo "windows, linux, macos-arm64 or macos-x86_64"; exit 1 ;;
esac
mkdir -p "$here/$target"
flags="-O3 -w -DNDEBUG -ffunction-sections -fdata-sections $plain"
export p flags work raw webp sse

one_raw() { ${p}g++ -c -std=gnu++11 $flags -I"$raw" "$raw/$1" -o "$work/raw_${1//\//_}.o"; }
one_webp() {
  case $1$sse in *_sse41.c-*) more=-msse4.1 ;; *) more= ;; esac
  ${p}gcc -c $flags $more $sse -I"$webp" -I"$webp/src" "$webp/$1" -o "$work/webp_${1//\//_}.o"
}
export -f one_raw one_webp
(cd "$raw" && find src -name '*.cpp' ! -name '*_ph.cpp') | xargs -P 8 -I{} bash -c 'one_raw {}'
(cd "$webp" && find src/enc src/dsp src/utils src/dec sharpyuv -name '*.c' ! -name '*_avx2.c') |
  xargs -P 8 -I{} bash -c 'one_webp {}'
${p}g++ -c -std=gnu++11 $flags -I"$raw" -I"$webp/src" "$here/nipp_native.cpp" -o "$work/nipp_native.o"
${p}ar crs "$work/libnipp_native.a" "$work"/*.o
${p}strip $strip "$work/libnipp_native.a"
cp "$work/libnipp_native.a" "$here/$target/"
ls -la "$here/$target"
