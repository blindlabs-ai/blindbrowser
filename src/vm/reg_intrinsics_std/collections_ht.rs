use crate::constants::vm_sentinels::{
    BIGINT_HASH_SEED, SPLITMIX_GAMMA, SPLITMIX_MUL1, SPLITMIX_MUL2, STR_HASH_SEED,
};
use crate::nanbox::JsWord;
use crate::reg_vm::{OpenHashIndex, RegVm, COLL_TOMB};

const HT_EMPTY: u32 = u32::MAX;
const HT_TOMB: u32 = u32::MAX - 1;

pub(super) fn canon_svz_word(w: JsWord) -> JsWord {
    if w.is_int() {
        return w;
    }
    match w.as_f64() {
        Some(n) if n.is_nan() => JsWord::from_f64(f64::NAN),
        Some(0.0) => JsWord::from_int(0),
        Some(n) => JsWord::from_num(n),
        None => w,
    }
}

pub(super) fn svz_eq(strings: &[String], bigints: &[i128], a: JsWord, b: JsWord) -> bool {
    let (ca, cb) = (canon_svz_word(a), canon_svz_word(b));
    ca == cb
        || matches!(
            (ca.as_str_id(), cb.as_str_id()),
            (Some(sa), Some(sb)) if strings.get(sa as usize) == strings.get(sb as usize)
        )
        || matches!(
            (ca.as_bigint_id(), cb.as_bigint_id()),
            (Some(ba), Some(bb)) if bigints.get(ba as usize) == bigints.get(bb as usize)
        )
}

pub(super) fn hash_svz(strings: &[String], bigints: &[i128], w: JsWord) -> u64 {
    let c = canon_svz_word(w);
    if let Some(sid) = c.as_str_id() {
        let mut h: u64 = 0xCBF2_9CE4_8422_2325;
        for &b in strings.get(sid as usize).map_or(&[][..], String::as_bytes) {
            h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3);
        }
        return h ^ STR_HASH_SEED;
    }
    if let Some(bid) = c.as_bigint_id() {
        let v = bigints.get(bid as usize).copied().unwrap_or(0);
        let lo = (v as u64).wrapping_add(BIGINT_HASH_SEED);
        let hi = (((v >> 32) >> 32) as u64).wrapping_mul(SPLITMIX_GAMMA);
        let mut z = lo ^ hi ^ 0x4249_474E_5431_0001;
        z = (z ^ (z >> 30)).wrapping_mul(SPLITMIX_MUL1);
        z = (z ^ (z >> 27)).wrapping_mul(SPLITMIX_MUL2);
        return z ^ (z >> 31);
    }
    let mut z = c.0.wrapping_add(SPLITMIX_GAMMA);
    z = (z ^ (z >> 30)).wrapping_mul(SPLITMIX_MUL1);
    z = (z ^ (z >> 27)).wrapping_mul(SPLITMIX_MUL2);
    z ^ (z >> 31)
}

pub(super) fn coll_len(vm: &RegVm, is_map: bool, id: u32) -> usize {
    if is_map {
        vm.maps.get(id as usize).map_or(0, Vec::len)
    } else {
        vm.sets.get(id as usize).map_or(0, Vec::len)
    }
}

pub(super) fn coll_key_at(vm: &RegVm, is_map: bool, id: u32, idx: usize) -> JsWord {
    if is_map {
        vm.maps
            .get(id as usize)
            .and_then(|m| m.get(idx))
            .map_or(COLL_TOMB, |p| p.0)
    } else {
        vm.sets
            .get(id as usize)
            .and_then(|s| s.get(idx))
            .copied()
            .unwrap_or(COLL_TOMB)
    }
}

pub(crate) fn coll_live_pairs(vm: &RegVm, is_map: bool, id: u32) -> Vec<(JsWord, JsWord)> {
    if is_map {
        vm.maps.get(id as usize).map_or_else(Vec::new, |m| {
            m.iter().copied().filter(|&(k, _)| k != COLL_TOMB).collect()
        })
    } else {
        vm.sets.get(id as usize).map_or_else(Vec::new, |s| {
            s.iter()
                .copied()
                .filter(|&x| x != COLL_TOMB)
                .map(|x| (x, x))
                .collect()
        })
    }
}

pub(super) fn ht_rehash(vm: &RegVm, ht: &mut OpenHashIndex, is_map: bool, id: u32, len: usize) {
    let cap = ht.live.saturating_mul(2).max(8).next_power_of_two();
    ht.slots = vec![HT_EMPTY; cap];
    ht.used = 0;
    ht.live = 0;
    let mask = cap.saturating_sub(1);
    for i in 0..len {
        let k = coll_key_at(vm, is_map, id, i);
        if k == COLL_TOMB {
            continue;
        }
        let mut idx = (hash_svz(&vm.strings, &vm.bigints, k) as usize) & mask;
        for _ in 0..cap {
            if let Some(s) = ht.slots.get_mut(idx) {
                if *s == HT_EMPTY {
                    *s = i as u32;
                    ht.used = ht.used.saturating_add(1);
                    ht.live = ht.live.saturating_add(1);
                    break;
                }
            }
            idx = idx.saturating_add(1) & mask;
        }
    }
}

pub(super) fn ht_probe_core(
    vm: &RegVm,
    ht: &mut OpenHashIndex,
    is_map: bool,
    id: u32,
    len: usize,
    key: JsWord,
    grow: bool,
) -> (Option<usize>, Option<usize>) {
    if ht.slots.is_empty() && len > 0 {
        ht.live = len;
        ht_rehash(vm, ht, is_map, id, len);
    }
    if grow
        && (ht.slots.is_empty()
            || ht.used.saturating_add(1).saturating_mul(10) >= ht.slots.len().saturating_mul(7))
    {
        ht_rehash(vm, ht, is_map, id, len);
    }
    let cap = ht.slots.len();
    if cap == 0 {
        return (None, None);
    }
    let mask = cap.saturating_sub(1);
    let (mut idx, mut tomb) = (
        (hash_svz(&vm.strings, &vm.bigints, key) as usize) & mask,
        None,
    );
    for _ in 0..cap {
        let slot = ht.slots.get(idx).copied().unwrap_or(HT_EMPTY);
        if slot == HT_EMPTY {
            return (None, tomb.or(Some(idx)));
        }
        if slot == HT_TOMB {
            if tomb.is_none() {
                tomb = Some(idx);
            }
        } else if svz_eq(
            &vm.strings,
            &vm.bigints,
            coll_key_at(vm, is_map, id, slot as usize),
            key,
        ) {
            return (Some(idx), None);
        }
        idx = idx.saturating_add(1) & mask;
    }
    (None, tomb)
}

pub(crate) fn ht_upsert(vm: &mut RegVm, is_map: bool, id: u32, raw_k: JsWord, val: JsWord) {
    let k = canon_svz_word(raw_k);
    let len = coll_len(vm, is_map, id);
    let mut ht = (if is_map {
        vm.map_ht.remove(&id)
    } else {
        vm.set_ht.remove(&id)
    })
    .unwrap_or_default();
    let (found, ins) = ht_probe_core(vm, &mut ht, is_map, id, len, k, true);
    if let Some(si) = found {
        if is_map {
            let ei = ht.slots.get(si).copied().unwrap_or(0) as usize;
            if let Some(slot) = vm.maps.get_mut(id as usize).and_then(|m| m.get_mut(ei)) {
                slot.1 = val;
            }
        }
    } else if let Some(ins_i) = ins {
        let ei = if is_map {
            let Some(m) = vm.maps.get_mut(id as usize) else {
                return;
            };
            let i = m.len() as u32;
            m.push((k, val));
            i
        } else {
            let Some(s) = vm.sets.get_mut(id as usize) else {
                return;
            };
            let i = s.len() as u32;
            s.push(k);
            i
        };
        if let Some(s) = ht.slots.get_mut(ins_i) {
            if *s == HT_EMPTY {
                ht.used = ht.used.saturating_add(1);
            }
            *s = ei;
            ht.live = ht.live.saturating_add(1);
        }
    }
    if is_map {
        vm.map_ht.insert(id, ht);
    } else {
        vm.set_ht.insert(id, ht);
    }
}

pub(crate) fn ht_lookup(
    vm: &mut RegVm,
    is_map: bool,
    id: u32,
    raw_k: JsWord,
) -> Option<(usize, usize)> {
    let len = coll_len(vm, is_map, id);
    if len == 0 {
        return None;
    }
    let mut ht = (if is_map {
        vm.map_ht.remove(&id)
    } else {
        vm.set_ht.remove(&id)
    })
    .unwrap_or_default();
    let (found, _) = ht_probe_core(vm, &mut ht, is_map, id, len, canon_svz_word(raw_k), false);
    let res = found.and_then(|si| ht.slots.get(si).copied().map(|ei| (si, ei as usize)));
    if is_map {
        vm.map_ht.insert(id, ht);
    } else {
        vm.set_ht.insert(id, ht);
    }
    res
}

pub(crate) fn ht_delete(vm: &mut RegVm, is_map: bool, id: u32, raw_k: JsWord) -> bool {
    let Some((si, ei)) = ht_lookup(vm, is_map, id, raw_k) else {
        return false;
    };
    if is_map {
        if let Some(s) = vm.maps.get_mut(id as usize).and_then(|m| m.get_mut(ei)) {
            *s = (COLL_TOMB, JsWord::UNDEFINED);
        }
    } else if let Some(s) = vm.sets.get_mut(id as usize).and_then(|v| v.get_mut(ei)) {
        *s = COLL_TOMB;
    }
    let htm = if is_map {
        &mut vm.map_ht
    } else {
        &mut vm.set_ht
    };
    if let Some(ht) = htm.get_mut(&id) {
        if let Some(s) = ht.slots.get_mut(si) {
            *s = HT_TOMB;
        }
        ht.live = ht.live.saturating_sub(1);
    }
    true
}
