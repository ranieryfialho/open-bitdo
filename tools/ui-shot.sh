#!/bin/bash
# ui-shot.sh <out.png> [O8_PAGE=n] [O8_BACK=1] [O8_PICK=i] [O8_SIZE=WxH] [O8_LIGHT=1] [profile.bin]
# Renders the app window to a PNG without a screen grabber (debug build,
# software renderer). Pages: 0 controllers, 1 profiles, 2 mapping, 3 macros,
# 4 sticks, 5 triggers, 6 vibration, 7 RGB, 8 motion.
set -e
out=$1; shift
env_args=(); file=()
for a in "$@"; do case $a in O8_*) env_args+=("$a");; *) file=("$a");; esac; done
ppm=$(mktemp --suffix=.ppm)
env "${env_args[@]}" O8_SNAPSHOT="$ppm" SLINT_BACKEND=winit-software \
  "$(dirname "$0")/../target/debug/open-8bitdo" "${file[@]}"
python3 - "$ppm" "$out" <<'PY'
import sys, zlib, struct
d = open(sys.argv[1], 'rb').read()
_, size, _, px = d.split(b'\n', 3)
w, h = map(int, size.split())
raw = b''.join(b'\0' + px[y*w*3:(y+1)*w*3] for y in range(h))
def ch(t, c): return struct.pack('>I', len(c)) + t + c + struct.pack('>I', zlib.crc32(t + c))
open(sys.argv[2], 'wb').write(b'\x89PNG\r\n\x1a\n' + ch(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 2, 0, 0, 0)) + ch(b'IDAT', zlib.compress(raw)) + ch(b'IEND', b''))
PY
rm -f "$ppm"
