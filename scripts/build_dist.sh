#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BLINDLABS="$(cd "$ROOT/../.." && pwd)"
ARCH="${1:-$(uname -m)}"
case "$ARCH" in
  x86_64|aarch64) TARGET="${ARCH}-unknown-linux-musl" ;;
  *) echo "unsupported arch: $ARCH (expected x86_64 or aarch64)" >&2; exit 2 ;;
esac
UPPER_TARGET="$(printf '%s' "$TARGET" | tr 'a-z-' 'A-Z_')"
SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-1700000000}"
VERSION="${BLINDBROWSER_VERSION:-v0.0.2.11}"
DIST_DIR="$ROOT/dist"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT

for lock in "$ROOT/Cargo.lock" "$BLINDLABS/firmware/blindos/cosmic_bridge/Cargo.lock" "$BLINDLABS/firmware/zero-cc/Cargo.lock"; do
  if [ -f "$lock" ] && grep -q '^source =' "$lock"; then
    echo "FAIL: external crate source found in $lock" >&2; exit 1
  fi
done

RUSTFLAGS_MUSL="-C target-feature=+crt-static -C link-self-contained=yes -C strip=symbols"
build_musl() {
  local dir="$1" bin="$2" out="$3"
  (cd "$dir" && env -u RUSTFLAGS \
    "CARGO_TARGET_${UPPER_TARGET}_LINKER=rust-lld" \
    "CARGO_TARGET_${UPPER_TARGET}_RUSTFLAGS=${RUSTFLAGS_MUSL}" \
    cargo build --release --offline --target "$TARGET" --bin "$bin")
  cp "$dir/target/$TARGET/release/$bin" "$STAGE/$out"
}

build_musl "$ROOT" zerorun zerorun
build_musl "$BLINDLABS/firmware/blindos/cosmic_bridge" cosmic_bridge cosmic_bridge
build_musl "$BLINDLABS/firmware/blindos/cosmic_bridge" blindbrowser_x11 blindbrowser

ZCC_DIR="$BLINDLABS/firmware/zero-cc"
ZCC_BIN="$ZCC_DIR/target/release/zero-cc"
[ -x "$ZCC_BIN" ] || (cd "$ZCC_DIR" && env -u RUSTFLAGS cargo build --release --offline --bin zero-cc)

cat > "$STAGE/bb_media_kernels.rs" <<'RS'
/// @domain y: 0..=255
/// @domain u: 0..=255
/// @domain v: 0..=255
pub fn yuv420_to_bgrx_bt601(y: &[u8; 8], u: &[u8; 8], v: &[u8; 8], out: &mut [u32; 8]) {
    for lane in 0..8 {
        let (c, cb, cr) = ((y[lane] as i32 - 16) * 298, u[lane] as i32 - 128, v[lane] as i32 - 128);
        let (r0, g0, b0) = ((c + 409 * cr + 128) >> 8, (c - 100 * cb - 208 * cr + 128) >> 8, (c + 516 * cb + 128) >> 8);
        let r = if r0 < 0 { 0 } else if r0 > 255 { 255 } else { r0 } as u32;
        let g = if g0 < 0 { 0 } else if g0 > 255 { 255 } else { g0 } as u32;
        let b = if b0 < 0 { 0 } else if b0 > 255 { 255 } else { b0 } as u32;
        out[lane] = b | (g << 8) | (r << 16) | 0xFF00_0000;
    }
}
/// @domain top: -16384..=16384
/// @domain bot: -16384..=16384
pub fn idct4x4(top: &[i32; 8], bot: &[i32; 8], out_top: &mut [i32; 8], out_bot: &mut [i32; 8]) {
    let (t0, t4, t8, t12) = (top[0]+top[1]+top[2]+(top[3]>>1), top[4]+top[5]+top[6]+(top[7]>>1), bot[0]+bot[1]+bot[2]+(bot[3]>>1), bot[4]+bot[5]+bot[6]+(bot[7]>>1));
    let (e0, e1, e2, e3) = (t0+t8, t0-t8, (t4>>1)-t12, t4+(t12>>1));
    out_top[0] = (e0+e3+32)>>6; out_top[4] = (e1+e2+32)>>6; out_bot[0] = (e1-e2+32)>>6; out_bot[4] = (e0-e3+32)>>6;
    let (t3, t7, t11, t15) = (top[0]-top[1]+top[2]-(top[3]>>1), top[4]-top[5]+top[6]-(top[7]>>1), bot[0]-bot[1]+bot[2]-(bot[3]>>1), bot[4]-bot[5]+bot[6]-(bot[7]>>1));
    let (f0, f1, f2, f3) = (t3+t11, t3-t11, (t7>>1)-t15, t7+(t15>>1));
    out_top[3] = (f0+f3+32)>>6; out_top[7] = (f1+f2+32)>>6; out_bot[3] = (f1-f2+32)>>6; out_bot[7] = (f0-f3+32)>>6;
    let (t1, t5, t9, t13) = (top[0]+(top[1]>>1)-top[2]-top[3], top[4]+(top[5]>>1)-top[6]-top[7], bot[0]+(bot[1]>>1)-bot[2]-bot[3], bot[4]+(bot[5]>>1)-bot[6]-bot[7]);
    let (g0, g1, g2, g3) = (t1+t9, t1-t9, (t5>>1)-t13, t5+(t13>>1));
    out_top[1] = (g0+g3+32)>>6; out_top[5] = (g1+g2+32)>>6; out_bot[1] = (g1-g2+32)>>6; out_bot[5] = (g0-g3+32)>>6;
    let (t2, t6, t10, t14) = (top[0]-(top[1]>>1)-top[2]+top[3], top[4]-(top[5]>>1)-top[6]+top[7], bot[0]-(bot[1]>>1)-bot[2]+bot[3], bot[4]-(bot[5]>>1)-bot[6]+bot[7]);
    let (h0, h1, h2, h3) = (t2+t10, t2-t10, (t6>>1)-t14, t6+(t14>>1));
    out_top[2] = (h0+h3+32)>>6; out_top[6] = (h1+h2+32)>>6; out_bot[2] = (h1-h2+32)>>6; out_bot[6] = (h0-h3+32)>>6;
}
RS

T0_MS="$(date +%s%3N)"
"$ZCC_BIN" "$STAGE/bb_media_kernels.rs" --target "$ARCH" \
  --kernel yuv420_to_bgrx_bt601,idct4x4 --emit-pipe-exec "$STAGE/bb_media_kernels_zcc"
DT_MS=$(( $(date +%s%3N) - T0_MS ))
rm -f "$STAGE/bb_media_kernels.rs"
[ "$DT_MS" -lt 250 ] || { echo "FAIL: zero-cc compile ${DT_MS}ms >= 250ms" >&2; exit 1; }
ZCC_SZ="$(stat -c%s "$STAGE/bb_media_kernels_zcc")"
[ "$ZCC_SZ" -lt 16384 ] || { echo "FAIL: bb_media_kernels_zcc ${ZCC_SZ}B >= 16384B" >&2; exit 1; }

for b in zerorun cosmic_bridge blindbrowser bb_media_kernels_zcc; do
  chmod 0755 "$STAGE/$b"
  hdr="$(readelf -lW -d "$STAGE/$b")"
  if printf '%s\n' "$hdr" | grep -Eq 'PT_INTERP|INTERP|NEEDED| RWE '; then
    echo "FAIL: ELF static/W^X check failed on $b" >&2; exit 1
  fi
done
ZR_SZ="$(stat -c%s "$STAGE/zerorun")"
[ "$ZR_SZ" -lt 6291456 ] || { echo "FAIL: zerorun ${ZR_SZ}B >= 6MiB" >&2; exit 1; }
BB_SZ="$(stat -c%s "$STAGE/blindbrowser")"
[ "$BB_SZ" -lt 7340032 ] || { echo "FAIL: blindbrowser ${BB_SZ}B >= 7MiB" >&2; exit 1; }

if [ "$(uname -m)" = "$ARCH" ]; then
  python3 - "$STAGE/bb_media_kernels_zcc" <<'PY'
import hashlib, struct, subprocess, sys
binp, N = sys.argv[1], 1024
yb, ub, vb = (bytes((i * m + a) & 255 for i in range(N * 8)) for m, a in ((73, 19), (41, 97), (29, 131)))
clip = lambda x: 0 if x < 0 else (255 if x > 255 else x)
ry = b"".join(struct.pack("<I", clip(((yb[i]-16)*298+516*(ub[i]-128)+128)>>8) | (clip(((yb[i]-16)*298-100*(ub[i]-128)-208*(vb[i]-128)+128)>>8)<<8) | (clip(((yb[i]-16)*298+409*(vb[i]-128)+128)>>8)<<16) | 0xFF000000) for i in range(N * 8))
tv = [((i * 257 - 4096) % 16385) - 8192 for i in range(N * 8)]
bv = [((i * 193 - 2048) % 16385) - 8192 for i in range(N * 8)]
rot, rob = [], []
for blk in range(N):
    c16, t = tv[blk*8:(blk+1)*8] + bv[blk*8:(blk+1)*8], [0] * 16
    for r in range(4):
        i = r * 4; e0, e1, e2, e3 = c16[i]+c16[i+2], c16[i]-c16[i+2], (c16[i+1]>>1)-c16[i+3], c16[i+1]+(c16[i+3]>>1)
        t[i:i+4] = [e0+e3, e1+e2, e1-e2, e0-e3]
    ot, ob = [0]*8, [0]*8
    for col in range(4):
        e0, e1, e2, e3 = t[col]+t[8+col], t[col]-t[8+col], (t[4+col]>>1)-t[12+col], t[4+col]+(t[12+col]>>1)
        ot[col], ot[4+col], ob[col], ob[4+col] = (e0+e3+32)>>6, (e1+e2+32)>>6, (e1-e2+32)>>6, (e0-e3+32)>>6
    rot.extend(ot); rob.extend(ob)
ri = struct.pack(f"<{N*8}i", *rot) + struct.pack(f"<{N*8}i", *rob)
pl = struct.pack("<II", 0, N) + yb + ub + vb + struct.pack("<II", 1, N) + struct.pack(f"<{N*8}i", *tv) + struct.pack(f"<{N*8}i", *bv)
res = subprocess.run([binp], input=pl, capture_output=True)
assert res.returncode == 0 and hashlib.sha256(res.stdout[:len(ry)]).digest() == hashlib.sha256(ry).digest() and hashlib.sha256(res.stdout[len(ry):]).digest() == hashlib.sha256(ri).digest()
assert subprocess.run([binp], input=struct.pack("<II", 9, 1), capture_output=True).returncode == 2
assert subprocess.run([binp], input=struct.pack("<II", 0, 1025), capture_output=True).returncode == 2
print("bb_media_kernels_zcc 1024-macroblock SHA-256 parity + OOB exit-2: PASS")
PY
  if strings "$STAGE/blindbrowser" | grep -q -- '--self-check'; then
    "$STAGE/blindbrowser" --self-check --offline
  fi
fi

mkdir -p "$DIST_DIR"
TAR_OUT="$DIST_DIR/blindbrowser-${VERSION}-${ARCH}.tar.zst"
tar --sort=name --mtime="@${SOURCE_DATE_EPOCH}" --owner=0 --group=0 --numeric-owner \
  -C "$STAGE" -cf - zerorun cosmic_bridge blindbrowser bb_media_kernels_zcc | zstd -19 -T0 -q -f -o "$TAR_OUT"
(cd "$DIST_DIR" && sha256sum "blindbrowser-${VERSION}"-*.tar.zst) > "$DIST_DIR/SHA256SUMS.txt"
echo "OK: $TAR_OUT (zcc=${ZCC_SZ}B in ${DT_MS}ms, blindbrowser=${BB_SZ}B)"
