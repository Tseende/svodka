#!/usr/bin/env bash
set -euo pipefail

ffmpeg_archive=$1
lame_archive=$2
jobs=${3:-4}

if ! command -v pkg-config >/dev/null; then
  echo 'Install pkgconf before building FFmpeg and LAME.' >&2
  exit 1
fi

ldflags=-L../lame-src/libmp3lame/.libs
ffmpeg_target=ffmpeg
case "$(uname -s)" in
  Darwin) export MACOSX_DEPLOYMENT_TARGET=13.4 ;;
  MINGW*|UCRT*)
    ldflags+=' -static'
    ffmpeg_target=ffmpeg.exe
    ;;
esac

mkdir lame-src ffmpeg-src no-system-packages
tar -xf "$lame_archive" -C lame-src --strip-components=1
tar -xf "$ffmpeg_archive" -C ffmpeg-src --strip-components=1

(
  cd lame-src
  PKG_CONFIG_LIBDIR=../no-system-packages ./configure \
    --disable-shared --enable-static --disable-frontend --disable-decoder --disable-gtktest
  make -j"$jobs"
)

cd ffmpeg-src
# LAME's public header is installed under lame/, the path FFmpeg checks.
mkdir -p ../lame-include/lame
cp ../lame-src/include/lame.h ../lame-include/lame/
./configure --disable-autodetect --disable-network --disable-x86asm --disable-doc \
  --disable-ffplay --disable-ffprobe --disable-avdevice --disable-encoders \
  --enable-encoder=pcm_s16le,libmp3lame --enable-libmp3lame \
  --extra-cflags=-I../lame-include --extra-ldflags="$ldflags"
make -j"$jobs" "$ffmpeg_target"
