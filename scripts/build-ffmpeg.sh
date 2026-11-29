#!/usr/bin/env bash
# 쎈스컬에 넣을 ffmpeg 라이브러리(libavformat/libavcodec/libswscale/libavutil) 정적 빌드.
# 프로그램(exe) 안에 직접 링크해서, 디코더를 열어 둔 채 빠르게 탐색한다.
# - 디코더·디멀티플렉서는 전부 켬(웬만한 영상 형식 지원: H.264/H.265/ProRes/DNxHD/AV1/VP9/MPEG-2/XAVC/AVCHD/MXF/MKV …)
# - 인코더·먹서·네트워크·장치는 끔(프레임 뽑기에 필요 없음) → 크기 절약
# - AV1 은 ffmpeg 자체 소프트웨어 디코더가 없어서 dav1d(BSD 라이선스)를 정적으로 붙임
# - LGPL 구성(GPL 라이브러리 미포함)
# 필요: git, make, nasm, meson, ninja, pkg-config (windows 는 mingw-w64 추가)
#
# 사용법: scripts/build-ffmpeg.sh <windows|native> <출력폴더>
#   windows: 리눅스에서 mingw-w64 로 교차 빌드
#   native : 지금 OS(맥/리눅스)용
# 결과: <출력폴더>/include, <출력폴더>/lib(*.a, pkgconfig), FFMPEG-LICENSE.txt
# 그 다음: SENSE_CULL_FFMPEG_DIR=<출력폴더> cargo build --release
set -euo pipefail

TARGET=${1:?windows|native}
OUT=$(mkdir -p "${2:?출력폴더}" && cd "$2" && pwd)
VERSION=n7.1.1
DAV1D_VERSION=1.5.1
NPROC=$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 4)
WORK=$(mktemp -d)
DEPS=$OUT
SRC=$WORK/ffmpeg
git clone --depth 1 -b "$VERSION" https://github.com/FFmpeg/FFmpeg.git "$SRC"

COMMON=(
  --prefix="$OUT" --enable-static --disable-shared --disable-debug --disable-doc --disable-programs
  --disable-avdevice --disable-avfilter --disable-swresample --disable-postproc
  # autodetect 를 끄면 멀티스레드도 꺼지므로 아래 case 에서 스레드를 직접 켠다(4K 디코딩 속도에 중요)
  --disable-network --disable-devices --disable-hwaccels --disable-autodetect
  --disable-encoders --disable-muxers --disable-filters
  --disable-protocols --enable-protocol=file,pipe
  --disable-bsfs --enable-bsf=h264_mp4toannexb,hevc_mp4toannexb,null
)

# ── dav1d (AV1) ──
git clone --depth 1 -b "$DAV1D_VERSION" https://github.com/videolan/dav1d.git "$WORK/dav1d"
MESON_ARGS=(--buildtype=release --default-library=static --prefix="$DEPS" --libdir=lib
  -Denable_tools=false -Denable_tests=false -Denable_examples=false)
if [ "$TARGET" = windows ]; then
  MESON_ARGS+=(--cross-file="$WORK/dav1d/package/crossfiles/x86_64-w64-mingw32.meson")
fi
meson setup "$WORK/dav1d-build" "$WORK/dav1d" "${MESON_ARGS[@]}"
ninja -C "$WORK/dav1d-build" install
export PKG_CONFIG_LIBDIR="$DEPS/lib/pkgconfig"
export PKG_CONFIG_PATH="$DEPS/lib/pkgconfig"

# ── ffmpeg ──
COMMON+=(--enable-libdav1d --pkg-config=pkg-config --pkg-config-flags=--static)
BUILD=$WORK/ffmpeg-build
mkdir -p "$BUILD"
cd "$BUILD"
case "$TARGET" in
  windows)
    "$SRC/configure" "${COMMON[@]}" --arch=x86_64 --target-os=mingw32 \
      --cross-prefix=x86_64-w64-mingw32- --extra-ldflags=-static --enable-w32threads
 ;;
  native)
    "$SRC/configure" "${COMMON[@]}" --enable-pthreads
 ;;
  *) echo "알 수 없는 대상: $TARGET" >&2; exit 1 ;;
esac

make -j"$NPROC"
make install
# 배포 시 함께 제공해야 하는 라이선스
{
  echo "This program bundles FFmpeg (https://ffmpeg.org), licensed under the LGPL v2.1 or later,"
  echo "and dav1d (https://code.videolan.org/videolan/dav1d), licensed under the BSD 2-clause license."
  echo "FFmpeg source: https://github.com/FFmpeg/FFmpeg/tree/$VERSION  (configure flags: scripts/build-ffmpeg.sh)"
  echo
  echo "==================== FFmpeg: LGPL v2.1 ===================="
  cat "$SRC/COPYING.LGPLv2.1"
  echo
  echo "==================== dav1d: BSD 2-clause ===================="
  cat "$WORK/dav1d/COPYING"
} > "$OUT/FFMPEG-LICENSE.txt"
ls -la "$OUT"
