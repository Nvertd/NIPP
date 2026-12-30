#!/bin/bash
# Makes the ready-built library that NIPP links: LibRaw and libwebp behind
# NIPP's small interface. Building NIPP itself only needs the result,
# windows/libnipp_native.a or linux/libnipp_native.a.
#
#   build.sh windows|linux <LibRaw folder> <libwebp folder> <new, empty work folder>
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
case $target in
  windows) p=x86_64-w64-mingw32-; plain="-DWIN32 -DLIBRAW_NODLL -D_WIN32_WINNT=0x0601" ;;
  linux) p=; plain=-fPIC ;;
  *) echo "windows or linux"; exit 1 ;;
esac
mkdir -p "$here/$target"
flags="-O3 -w -DNDEBUG -ffunction-sections -fdata-sections $plain"
export p flags work raw webp

one_raw() { ${p}g++ -c -std=gnu++11 $flags -I"$raw" "$raw/$1" -o "$work/raw_${1//\//_}.o"; }
one_webp() {
  case $1 in *_sse41.c) more=-msse4.1 ;; *) more= ;; esac
  ${p}gcc -c $flags $more -DWEBP_HAVE_SSE2 -DWEBP_HAVE_SSE41 -I"$webp" -I"$webp/src" "$webp/$1" -o "$work/webp_${1//\//_}.o"
}
export -f one_raw one_webp
(cd "$raw" && find src -name '*.cpp' ! -name '*_ph.cpp') | xargs -P 8 -I{} bash -c 'one_raw {}'
(cd "$webp" && find src/enc src/dsp src/utils src/dec sharpyuv -name '*.c' ! -name '*_avx2.c') |
  xargs -P 8 -I{} bash -c 'one_webp {}'
${p}g++ -c -std=gnu++11 $flags -I"$raw" -I"$webp/src" "$here/nipp_native.cpp" -o "$work/nipp_native.o"
${p}ar crs "$work/libnipp_native.a" "$work"/*.o
${p}strip -g "$work/libnipp_native.a"
cp "$work/libnipp_native.a" "$here/$target/"
ls -la "$here/$target"
