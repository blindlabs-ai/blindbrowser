//! Math, Promise combinators, number formatting, and scroll argument helpers.

use crate::constants::vm_sentinels::KEY_PRNG_STATE;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::{
    is_catchable, Microtask, NativeFn, PromCombKind, PromCombinator, PromHandler, RegVm,
};
use crate::zero_js_ast::JsTrap;

pub(super) fn format_number_locale(mut raw: String, n: f64) -> String {
    if !n.is_finite() || raw.contains('e') || raw.contains('E') {
        return raw;
    }
    let (neg, rest) = match raw.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, raw.as_str()),
    };
    let (int_part, frac_part) = match rest.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (rest, None),
    };
    let need_neg = neg && n != 0.0;
    let commas = int_part.len().saturating_sub(1) / 3;
    let need =
        usize::from(need_neg) + int_part.len() + commas + frac_part.map_or(0, |f| f.len() + 1);
    if (int_part.len() <= 3 && !need_neg) || need > 512 {
        return raw;
    }
    let mut buf = [0u8; 512];
    let mut pos = 0usize;
    if need_neg {
        buf[pos] = b'-';
        pos += 1;
    }
    let len = int_part.len();
    for (idx, ch) in int_part.bytes().enumerate() {
        if idx > 0 && (len - idx) % 3 == 0 {
            buf[pos] = b',';
            pos += 1;
        }
        buf[pos] = ch;
        pos += 1;
    }
    if let Some(f) = frac_part {
        buf[pos] = b'.';
        pos += 1;
        buf[pos..pos + f.len()].copy_from_slice(f.as_bytes());
        pos += f.len();
    }
    if let Ok(s) = std::str::from_utf8(&buf[..pos]) {
        if raw.capacity() < pos {
            raw.reserve(pos - raw.len());
        }
        raw.clear();
        raw.push_str(s);
    }
    raw
}

pub(super) fn to_i32_js(x: f64) -> i32 {
    if !x.is_finite() || x == 0.0 {
        0
    } else {
        (x.trunc().rem_euclid(4_294_967_296.0) as u32) as i32
    }
}

pub(super) fn run_promise_combinator(
    vm: &mut RegVm,
    kind: PromCombKind,
    iterable: JsWord,
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let items = match vm.collect_iterable_words(iterable, doc) {
        Ok(v) => v,
        Err(trap) if is_catchable(&trap) => {
            let err_w = vm.trap_err_word(&trap);
            return vm.make_rejected_promise(err_w);
        }
        Err(trap) => return Err(trap),
    };
    if items.is_empty() {
        return match kind {
            PromCombKind::All | PromCombKind::AllSettled => {
                let arr = vm.alloc_arr(Vec::new())?;
                vm.make_resolved_promise(arr)
            }
            PromCombKind::Any => {
                let msg = vm.alloc_str("All promises were rejected".to_string());
                let agg = vm.alloc_error_obj("AggregateError", &[msg])?;
                let arr = vm.alloc_arr(Vec::new())?;
                vm.set_obj_prop_name(agg, "errors", arr)?;
                vm.make_rejected_promise(agg)
            }
        };
    }
    let n = items.len();
    let target_pid = vm.make_pending_promise()?;
    let comb_id = vm.prom_combinators.len() as u32;
    vm.prom_combinators.push(PromCombinator {
        kind,
        target_pid,
        remaining: n,
        settled_out: false,
        results: vec![JsWord::UNDEFINED; n],
    });
    for (idx, item) in items.into_iter().enumerate() {
        let on_ful = vm.alloc_native(NativeFn::PromCombStep {
            comb_id,
            idx,
            is_reject: false,
        })?;
        let on_rej = vm.alloc_native(NativeFn::PromCombStep {
            comb_id,
            idx,
            is_reject: true,
        })?;
        if let Some(pid) = item.as_prom_id() {
            let settled = vm
                .promises
                .get(pid as usize)
                .and_then(|p| p.settled.then_some((p.rejected, p.value)));
            if let Some((rejected, value)) = settled {
                let cb = if rejected { on_rej } else { on_ful };
                vm.microtasks.push_back(Microtask {
                    cb: Some(cb),
                    arg: value,
                    is_reject: rejected,
                    target_prom: None,
                });
            } else if let Some(p) = vm.promises.get_mut(pid as usize) {
                p.handlers.push(PromHandler {
                    on_fulfilled: Some(on_ful),
                    on_rejected: Some(on_rej),
                    target_prom: u32::MAX,
                });
            }
        } else {
            vm.microtasks.push_back(Microtask {
                cb: Some(on_ful),
                arg: item,
                is_reject: false,
                target_prom: None,
            });
        }
    }
    Ok(JsWord::from_prom_id(target_pid))
}

pub(super) fn eval_math(vm: &mut RegVm, name: &str, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let a0 = args.first().map_or(f64::NAN, |&w| vm.to_num(w));
    let a1 = args.get(1).map_or(f64::NAN, |&w| vm.to_num(w));
    let out = match name {
        "abs" => a0.abs(),
        "floor" => a0.floor(),
        "ceil" => a0.ceil(),
        "round" => a0.round(),
        "sqrt" => a0.sqrt(),
        "cbrt" => a0.cbrt(),
        "sin" => a0.sin(),
        "cos" => a0.cos(),
        "tan" => a0.tan(),
        "asin" => a0.asin(),
        "acos" => a0.acos(),
        "atan" => a0.atan(),
        "atan2" => a0.atan2(a1),
        "exp" => a0.exp(),
        "log" => a0.ln(),
        "log2" => a0.log2(),
        "log10" => a0.log10(),
        "trunc" => a0.trunc(),
        "sign" => {
            if a0 == 0.0 || a0.is_nan() {
                a0
            } else {
                a0.signum()
            }
        }
        "pow" => a0.powf(a1),
        "hypot" => args
            .iter()
            .fold(0.0_f64, |acc, &w| {
                let v = vm.to_num(w);
                acc + v * v
            })
            .sqrt(),
        "imul" => f64::from(to_i32_js(a0).wrapping_mul(to_i32_js(a1))),
        "clz32" => f64::from((to_i32_js(a0) as u32).leading_zeros() as i32),
        "fround" => f64::from(a0 as f32),
        "random" => {
            let sym = vm.syms.intern(KEY_PRNG_STATE);
            let mut s = vm
                .globals
                .get(&sym)
                .and_then(|w| w.as_int())
                .unwrap_or(0x1234_5679) as u32;
            if s == 0 {
                s = 0x1234_5679;
            }
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            vm.globals.insert(sym, JsWord::from_int(s as i32));
            f64::from(s) / 4_294_967_296.0
        }
        "min" => {
            if args.is_empty() {
                f64::INFINITY
            } else {
                args.iter()
                    .skip(1)
                    .fold(a0, |acc, &w| acc.min(vm.to_num(w)))
            }
        }
        "max" => {
            if args.is_empty() {
                f64::NEG_INFINITY
            } else {
                args.iter()
                    .skip(1)
                    .fold(a0, |acc, &w| acc.max(vm.to_num(w)))
            }
        }
        _ => return Err(JsTrap::TypeError(format!("unknown Math.{name}"))),
    };
    Ok(JsWord::from_num(out))
}

pub(super) fn format_i128_radix(v: i128, radix: u32) -> String {
    if radix == 10 {
        return v.to_string();
    }
    if v == 0 {
        return "0".to_string();
    }
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let neg = v < 0;
    let mut mag = v.unsigned_abs();
    let r = u128::from(radix);
    let mut buf = Vec::new();
    while mag > 0 {
        if let Some(&ch) = DIGITS.get((mag % r) as usize) {
            buf.push(ch as char);
        }
        mag /= r;
    }
    if neg {
        buf.push('-');
    }
    buf.reverse();
    buf.into_iter().collect()
}

pub(super) fn parse_scroll_args(
    vm: &RegVm,
    args: &[JsWord],
    def_x: f64,
    def_y: f64,
) -> (f64, f64) {
    if let Some(oid) = args.first().and_then(|w| w.as_obj_id()) {
        let x = vm
            .get_obj_prop_by_name(oid, "left")
            .filter(|w| !w.is_nullish())
            .map(|w| vm.to_num(w))
            .filter(|v| v.is_finite())
            .unwrap_or(def_x);
        let y = vm
            .get_obj_prop_by_name(oid, "top")
            .filter(|w| !w.is_nullish())
            .map(|w| vm.to_num(w))
            .filter(|v| v.is_finite())
            .unwrap_or(def_y);
        return (x, y);
    }
    let x = args
        .first()
        .copied()
        .filter(|w| !w.is_nullish())
        .map(|w| vm.to_num(w))
        .filter(|v| v.is_finite())
        .unwrap_or(def_x);
    let y = args
        .get(1)
        .copied()
        .filter(|w| !w.is_nullish())
        .map(|w| vm.to_num(w))
        .filter(|v| v.is_finite())
        .unwrap_or(def_y);
    (x, y)
}
