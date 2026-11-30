#!/usr/bin/env bash
set -euo pipefail
# Sovereign Fugue Mechanical Pre-Handoff Gate (TVCL Tier-1)
# Usage: ./scripts/track_gate.sh <max_net_loc> <file1> [file2 ...]

if [ "$#" -lt 2 ] || ! printf '%s' "$1" | grep -Eq '^[0-9]+$'; then
  echo "usage: $0 <max_net_loc> <file1> [file2 ...]" >&2; exit 2
fi
MAX_LOC="$1"; shift
ABS_FILES=(); RS_FILES=(); FAILED=()
mark_fail() { FAILED+=("$1"); }
for raw in "$@"; do
  [ -f "$raw" ] || { echo "error: file not found: $raw" >&2; exit 2; }
  abs="$(realpath "$raw")"; ABS_FILES+=("$abs")
  case "$abs" in *.rs) RS_FILES+=("$abs") ;; esac
done

# 1 & 2. Exact TOTAL_NET_LOC + MAX_LINE_LEN <= 100 (added if tracked, all if untracked)
tn=0; ul=0; bh=0; max_len=0; over_100=0; worst="none"
for abs in "${ABS_FILES[@]}"; do
  groot="$(git -C "$(dirname "$abs")" rev-parse --show-toplevel 2>/dev/null || true)"
  tracked=0
  if [ -n "$groot" ]; then
    grel="$(realpath --relative-to="$groot" "$abs")"
    if git -C "$groot" ls-files --error-unmatch -- "$grel" >/dev/null 2>&1; then tracked=1; fi
  fi
  if [ "$tracked" -eq 1 ]; then
    st="$(git -C "$groot" diff HEAD --numstat -- "$grel" | head -n 1 || true)"
    if [ -n "$st" ]; then
      IFS=$'\t' read -r add del _ <<< "$st"
      if [ "$add" = "-" ] || [ "$del" = "-" ]; then bh=$((bh + 1))
      else tn=$((tn + add - del)); fi
    fi
    read -r fl fo <<< "$(git -C "$groot" diff HEAD -U0 -- "$grel" | LC_ALL=C awk '
      /^diff --git /{h=0;next} /^@@ /{h=1;next}
      h && /^\+/{s=substr($0,2);sub(/\r$/,"",s);l=length(s);if(l>100)o++;if(l>m)m=l}
      END{printf "%d %d\n",m+0,o+0}')"
  else
    lines="$(wc -l < "$abs" | tr -d ' ')"; ul=$((ul + lines))
    read -r fl fo <<< "$(LC_ALL=C awk '{sub(/\r$/,"");l=length($0);if(l>100)o++;if(l>m)m=l}
      END{printf "%d %d\n",m+0,o+0}' "$abs")"
  fi
  over_100=$((over_100 + fo))
  if [ "$fl" -gt "$max_len" ]; then max_len="$fl"; worst="$(basename "$abs")"; fi
done
tot=$((tn + ul))
if [ "$bh" -eq 0 ] && [ "$tot" -le "$MAX_LOC" ]; then s1="PASS"
else s1="FAIL"; mark_fail "TOTAL_NET_LOC"; fi
echo "[1/6] TOTAL_NET_LOC=$tot (tracked=$tn untracked=$ul max=$MAX_LOC bin=$bh) $s1"
if [ "$max_len" -le 100 ]; then s2="PASS"; else s2="FAIL"; mark_fail "MAX_LINE_LEN"; fi
echo "[2/6] MAX_LINE_LEN=$max_len (limit=100 over_100=$over_100 worst=$worst) $s2"

# 3. Hygiene: 0 .clamp(, 0 #[allow(, 0 unsafe (excl #![forbid(unsafe_code)]), 0 non-ASCII
c_cl=0; c_al=0; c_un=0; c_na=0
for abs in "${ABS_FILES[@]}"; do
  n=$(grep -Fc '.clamp(' "$abs" || true); c_cl=$((c_cl + n))
  n=$(grep -Fc '#[allow(' "$abs" || true); c_al=$((c_al + n))
  n=$(sed 's/#!\[forbid(unsafe_code)\]//g' "$abs" | grep -Fc 'unsafe' || true)
  c_un=$((c_un + n))
  n=$(LC_ALL=C tr -cd '\200-\377' < "$abs" | wc -c | tr -d ' '); c_na=$((c_na + n))
done
if [ "$c_cl" -eq 0 ] && [ "$c_al" -eq 0 ] && [ "$c_un" -eq 0 ] && [ "$c_na" -eq 0 ]; then
  s3="PASS"
else s3="FAIL"; mark_fail "HYGIENE"; fi
echo "[3/6] HYGIENE clamp=$c_cl allow=$c_al unsafe=$c_un non_ascii=$c_na $s3"

# 4. zero-check --no-ledger on listed .rs files (0 errors, 0 warnings)
BLINDLABS_ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
ZC_DEF="${BLINDLABS_ROOT}/firmware/zero-check/target/release/zero-check"
ZC_BIN="$(command -v zero-check 2>/dev/null || echo "$ZC_DEF")"
if [ "${#RS_FILES[@]}" -eq 0 ]; then
  echo "[4/6] ZERO_CHECK skipped (rs_files=0) PASS"
elif [ ! -x "$ZC_BIN" ]; then
  echo "[4/6] ZERO_CHECK missing=$ZC_BIN FAIL"; mark_fail "ZERO_CHECK"
else
  set +e; zc_out="$("$ZC_BIN" --no-ledger "${RS_FILES[@]}" 2>&1)"; zc_rc=$?; set -e
  zc_s="$(printf '%s\n' "$zc_out" | grep '\[ZERO-CHECK-V2\]' | tail -n 1 || true)"
  zc_e="$(printf '%s\n' "$zc_s" | sed -n 's/.*errors=\([0-9][0-9]*\).*/\1/p')"
  zc_w="$(printf '%s\n' "$zc_s" | sed -n 's/.*warnings=\([0-9][0-9]*\).*/\1/p')"
  if [ "$zc_rc" -eq 0 ] && [ "${zc_e:-1}" -eq 0 ] && [ "${zc_w:-1}" -eq 0 ]; then s4="PASS"
  else s4="FAIL"; mark_fail "ZERO_CHECK"; printf '%s\n' "$zc_out" | tail -n 10 >&2; fi
  echo "[4/6] ZERO_CHECK rc=$zc_rc errors=${zc_e:-?} warnings=${zc_w:-?} files=${#RS_FILES[@]} $s4"
fi

# 5. ripwire --clones on listed .rs files (Type-2 groups="0"; Type-3 advisory)
if [ "${#RS_FILES[@]}" -eq 0 ]; then
  echo "[5/6] RIPWIRE_CLONES skipped (rs_files=0) PASS"
elif ! command -v ripwire >/dev/null 2>&1; then
  echo "[5/6] RIPWIRE_CLONES missing=ripwire FAIL"; mark_fail "RIPWIRE_CLONES"
else
  set +e; rw_out="$(ripwire --clones "${RS_FILES[@]}" 2>&1)"; rw_rc=$?; set -e
  rw_t="$(printf '%s\n' "$rw_out" | sed -n 's/.*\(<clones [^>]*>\).*/\1/p' | tail -n 1)"
  rw_g="$(printf '%s\n' "$rw_t" | sed -n 's/.* groups="\([0-9][0-9]*\)".*/\1/p')"
  rw_t3="$(printf '%s\n' "$rw_t" | sed -n 's/.* type3="\([0-9][0-9]*\)".*/\1/p')"
  rw_l="$(printf '%s\n' "$rw_t" | sed -n 's/.* total_loc="\([0-9][0-9]*\)".*/\1/p')"
  if [ "$rw_rc" -eq 0 ] && [ -n "$rw_g" ] && [ "$rw_g" -eq 0 ]; then s5="PASS"
  else s5="FAIL"; mark_fail "RIPWIRE_CLONES"; fi
  echo "[5/6] RIPWIRE_CLONES rc=$rw_rc groups=${rw_g:-?} type3=${rw_t3:-?} loc=${rw_l:-?} $s5"
fi

# 6. cargo clippy --all-targets --offline -- -D warnings in owning crate
cdir="$(dirname "${ABS_FILES[0]}")"
while [ "$cdir" != "/" ] && [ ! -f "$cdir/Cargo.toml" ]; do cdir="$(dirname "$cdir")"; done
if [ ! -f "$cdir/Cargo.toml" ]; then
  echo "[6/6] CARGO_CLIPPY missing=Cargo.toml FAIL"; mark_fail "CARGO_CLIPPY"
else
  set +e
  cl_cmd="env -u RUSTFLAGS cargo clippy --all-targets --offline -- -D warnings"
  cl_out="$(cd "$cdir" && $cl_cmd 2>&1)"
  cl_rc=$?
  set -e
  cl_w="$(printf '%s\n' "$cl_out" | grep -Ec '^warning(\[|:)' || true)"
  if [ "$cl_rc" -eq 0 ] && [ "$cl_w" -eq 0 ]; then s6="PASS"
  else s6="FAIL"; mark_fail "CARGO_CLIPPY"; printf '%s\n' "$cl_out" | tail -n 12 >&2; fi
  echo "[6/6] CARGO_CLIPPY rc=$cl_rc warnings=$cl_w crate=$cdir $s6"
fi

if [ "${#FAILED[@]}" -eq 0 ]; then echo "TRACK_GATE: PASS (6/6)"; exit 0; fi
echo "TRACK_GATE: FAIL (failed: ${FAILED[*]})"; exit 1
