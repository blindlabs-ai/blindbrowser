//! Lazy stateful HTML5 `CanvasRenderingContext2D`, `CanvasGradient`, `CanvasPattern`,
//! and `TextMetrics` (`v007` zero-init-delta: allocated only on `<canvas>.getContext("2d")`).

use super::webapi_events::alloc_web_obj;
use super::webapi_fetch::{alloc_u8a_word, word_to_body_bytes};
use super::webapi_geom::make_dom_matrix_from_arg;
use super::webapi_platform::set_obj_props;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::render::svg_parse::mul_affine_2d;
use crate::zero_js_ast::JsTrap;

const KEY_CANVAS_CTX_2D: &str = "\x01canvas_ctx_2d";
const KEY_CTX_STACK: &str = "\x01ctx_stack";
const KEY_CTX_TX: &str = "\x01ctx_tx";
const KEY_CTX_DASH: &str = "\x01ctx_dash";
const KEY_CTX_PIXELS: &str = "\x01ctx_pixels";
const KEY_CTX_PIXEL_W: &str = "\x01ctx_pixel_w";
const KEY_CTX_PIXEL_H: &str = "\x01ctx_pixel_h";
const KEY_GRAD_STOPS: &str = "\x01grad_stops";
const DEFAULT_CANVAS_W: u32 = 300;
const DEFAULT_CANVAS_H: u32 = 150;

const DEFAULT_BLACK_HEX: &str = "#000000";
const DEFAULT_FONT: &str = "10px sans-serif";
const DEFAULT_FONT_PX: f64 = 10.0;
const CHAR_WIDTH_FACTOR: f64 = 0.6;
const ASCENT_FACTOR: f64 = 0.8;
const DESCENT_FACTOR: f64 = 0.2;
const MAX_IMAGE_DATA_PIXELS: usize = 1_048_576;

const STYLE_KEYS: &[&str] = &[
    "fillStyle",
    "strokeStyle",
    "font",
    "globalAlpha",
    "lineWidth",
    "textAlign",
    "textBaseline",
    "lineCap",
    "lineJoin",
    "miterLimit",
    "globalCompositeOperation",
    "imageSmoothingEnabled",
    "shadowBlur",
    "shadowColor",
    "shadowOffsetX",
    "shadowOffsetY",
];

/// Returns the lazy per-`<canvas>` `CanvasRenderingContext2D` for `"2d"`, or `null`.
pub(super) fn get_canvas_context(
    vm: &mut RegVm,
    eid: u32,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let is_canvas = doc
        .as_deref()
        .unwrap_or(&vm.detached_dom)
        .element(eid as usize)
        .is_some_and(|e| e.tag.eq_ignore_ascii_case("canvas"));
    if !is_canvas {
        return Ok(JsWord::NULL);
    }
    let ctx_id = match args.first().copied().filter(|&w| w != JsWord::UNDEFINED) {
        Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
        None => return Ok(JsWord::NULL),
    };
    if !ctx_id.eq_ignore_ascii_case("2d") {
        return Ok(JsWord::NULL);
    }
    let sym = vm.syms.intern(KEY_CANVAS_CTX_2D);
    if let Some(cached) = vm.get_elem_expando(eid, sym) {
        if cached.as_obj_id().is_some() {
            return Ok(cached);
        }
    }
    let ctx = alloc_canvas_2d_obj(vm, eid)?;
    vm.set_elem_expando_by_name(eid, KEY_CANVAS_CTX_2D, ctx)?;
    Ok(ctx)
}

fn alloc_canvas_2d_obj(vm: &mut RegVm, eid: u32) -> Result<JsWord, JsTrap> {
    let ctx = alloc_web_obj(vm, "CanvasRenderingContext2D", "CanvasRenderingContext2D")?;
    let black_fill = vm.alloc_str(DEFAULT_BLACK_HEX.to_string());
    let black_stroke = vm.alloc_str(DEFAULT_BLACK_HEX.to_string());
    let font_w = vm.alloc_str(DEFAULT_FONT.to_string());
    let align_w = vm.alloc_str("start".to_string());
    let base_w = vm.alloc_str("alphabetic".to_string());
    let cap_w = vm.alloc_str("butt".to_string());
    let join_w = vm.alloc_str("miter".to_string());
    let comp_w = vm.alloc_str("source-over".to_string());
    let shadow_w = vm.alloc_str("rgba(0, 0, 0, 0)".to_string());
    let stack = vm.alloc_arr(Vec::new())?;
    let tx = alloc_tx_array(vm, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0])?;
    let dash = vm.alloc_arr(Vec::new())?;
    set_obj_props(
        vm,
        ctx,
        &[
            ("canvas", JsWord::from_elem_id(eid)),
            ("fillStyle", black_fill),
            ("strokeStyle", black_stroke),
            ("font", font_w),
            ("globalAlpha", JsWord::from_f64(1.0)),
            ("lineWidth", JsWord::from_f64(1.0)),
            ("textAlign", align_w),
            ("textBaseline", base_w),
            ("lineCap", cap_w),
            ("lineJoin", join_w),
            ("miterLimit", JsWord::from_f64(DEFAULT_FONT_PX)),
            ("globalCompositeOperation", comp_w),
            ("imageSmoothingEnabled", JsWord::TRUE),
            ("shadowBlur", JsWord::from_f64(0.0)),
            ("shadowColor", shadow_w),
            ("shadowOffsetX", JsWord::from_f64(0.0)),
            ("shadowOffsetY", JsWord::from_f64(0.0)),
            (KEY_CTX_STACK, stack),
            (KEY_CTX_TX, tx),
            (KEY_CTX_DASH, dash),
        ],
    )?;
    Ok(ctx)
}

fn alloc_tx_array(vm: &mut RegVm, m: [f64; 6]) -> Result<JsWord, JsTrap> {
    vm.alloc_arr(m.into_iter().map(JsWord::from_f64).collect())
}

fn read_tx(vm: &RegVm, oid: u32) -> [f64; 6] {
    let mut m = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_CTX_TX).and_then(|w| w.as_arr_id()) {
        if let Some(arr) = vm.arrays.get(aid as usize) {
            if arr.len() >= 6 {
                for i in 0..6 {
                    m[i] = vm.to_num(arr[i]);
                }
            }
        }
    }
    m
}

fn write_tx(vm: &mut RegVm, recv: JsWord, oid: u32, m: [f64; 6]) -> Result<(), JsTrap> {
    if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_CTX_TX).and_then(|w| w.as_arr_id()) {
        if let Some(arr) = vm.arrays.get_mut(aid as usize) {
            if arr.len() >= 6 {
                for (slot, val) in arr.iter_mut().take(6).zip(m) {
                    *slot = JsWord::from_f64(val);
                }
                return Ok(());
            }
        }
    }
    let tx = alloc_tx_array(vm, m)?;
    vm.set_own_slot_name(recv, KEY_CTX_TX, tx)
}

fn num_arg(vm: &RegVm, args: &[JsWord], idx: usize, def: f64) -> f64 {
    args.get(idx)
        .copied()
        .filter(|&w| w != JsWord::UNDEFINED)
        .map_or(def, |w| vm.to_num(w))
}

fn parse_font_px(font: &str) -> f64 {
    for tok in font.split_whitespace() {
        let low = tok.to_ascii_lowercase();
        if let Some(num) = low.strip_suffix("px").and_then(|s| s.parse::<f64>().ok()) {
            if num.is_finite() && num > 0.0 {
                return num;
            }
        }
        if let Some(num) = low.strip_suffix("pt").and_then(|s| s.parse::<f64>().ok()) {
            if num.is_finite() && num > 0.0 {
                return num * (96.0 / 72.0);
            }
        }
        if let Some(num) = low
            .strip_suffix("rem")
            .or_else(|| low.strip_suffix("em"))
            .and_then(|s| s.parse::<f64>().ok())
        {
            if num.is_finite() && num > 0.0 {
                return num * 16.0;
            }
        }
    }
    DEFAULT_FONT_PX
}

fn save_ctx_state(vm: &mut RegVm, oid: u32) -> Result<JsWord, JsTrap> {
    let snap = vm.alloc_obj(None)?;
    for &key in STYLE_KEYS {
        if let Some(val) = vm.get_obj_prop_by_name(oid, key) {
            vm.set_own_slot_name(snap, key, val)?;
        }
    }
    let tx = alloc_tx_array(vm, read_tx(vm, oid))?;
    vm.set_own_slot_name(snap, KEY_CTX_TX, tx)?;
    if let Some(aid) = vm
        .get_obj_prop_by_name(oid, KEY_CTX_STACK)
        .and_then(|w| w.as_arr_id())
    {
        if let Some(arr) = vm.arrays.get_mut(aid as usize) {
            arr.push(snap);
        }
    }
    Ok(JsWord::UNDEFINED)
}

fn restore_ctx_state(vm: &mut RegVm, recv: JsWord, oid: u32) -> Result<JsWord, JsTrap> {
    let popped = vm
        .get_obj_prop_by_name(oid, KEY_CTX_STACK)
        .and_then(|w| w.as_arr_id())
        .and_then(|aid| vm.arrays.get_mut(aid as usize))
        .and_then(Vec::pop)
        .and_then(|w| w.as_obj_id());
    let Some(soid) = popped else {
        return Ok(JsWord::UNDEFINED);
    };
    for &key in STYLE_KEYS {
        if let Some(val) = vm.get_obj_prop_by_name(soid, key) {
            vm.set_own_slot_name(recv, key, val)?;
        }
    }
    let tx = read_tx(vm, soid);
    write_tx(vm, recv, oid, tx)?;
    Ok(JsWord::UNDEFINED)
}

fn make_text_metrics(
    vm: &mut RegVm,
    oid: u32,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let text = match args.first().copied().filter(|&w| w != JsWord::UNDEFINED) {
        Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
        None => String::new(),
    };
    let font = vm
        .get_obj_prop_by_name(oid, "font")
        .map_or_else(|| DEFAULT_FONT.to_string(), |w| vm.format_word(w));
    let px = parse_font_px(&font);
    let width = (text.chars().count() as f64) * px * CHAR_WIDTH_FACTOR;
    let tm = alloc_web_obj(vm, "TextMetrics", "TextMetrics")?;
    set_obj_props(
        vm,
        tm,
        &[
            ("width", JsWord::from_f64(width)),
            ("actualBoundingBoxLeft", JsWord::from_f64(0.0)),
            ("actualBoundingBoxRight", JsWord::from_f64(width)),
            ("actualBoundingBoxAscent", JsWord::from_f64(px * ASCENT_FACTOR)),
            ("actualBoundingBoxDescent", JsWord::from_f64(px * DESCENT_FACTOR)),
            ("fontBoundingBoxAscent", JsWord::from_f64(px * ASCENT_FACTOR)),
            ("fontBoundingBoxDescent", JsWord::from_f64(px * DESCENT_FACTOR)),
        ],
    )?;
    Ok(tm)
}

fn canvas_backing_dims(vm: &RegVm, oid: u32, doc: Option<&Document>) -> (u32, u32) {
    let d = doc.unwrap_or(&vm.detached_dom);
    let eid = vm.get_obj_prop_by_name(oid, "canvas").and_then(|w| w.as_elem_id());
    let parse_dim = |attr: &str, def: u32| -> u32 {
        eid.and_then(|id| d.get_attr(id as usize, attr))
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|&v| v > 0)
            .unwrap_or(def)
    };
    let w = parse_dim("width", DEFAULT_CANVAS_W);
    let h = parse_dim("height", DEFAULT_CANVAS_H);
    if (w as usize).saturating_mul(h as usize) > MAX_IMAGE_DATA_PIXELS {
        (DEFAULT_CANVAS_W, DEFAULT_CANVAS_H)
    } else {
        (w, h)
    }
}

fn alloc_image_data_with_bytes(
    vm: &mut RegVm,
    w: u32,
    h: u32,
    bytes: Vec<u8>,
) -> Result<JsWord, JsTrap> {
    let data = alloc_u8a_word(vm, bytes)?;
    let cs = vm.alloc_str("srgb".to_string());
    let img = alloc_web_obj(vm, "ImageData", "ImageData")?;
    set_obj_props(
        vm,
        img,
        &[
            ("data", data),
            ("width", JsWord::from_f64(f64::from(w))),
            ("height", JsWord::from_f64(f64::from(h))),
            ("colorSpace", cs),
        ],
    )?;
    Ok(img)
}

fn make_image_data(vm: &mut RegVm, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let (w, h) = if let Some(img_oid) = args.first().and_then(|w| w.as_obj_id()) {
        let iw = vm.get_obj_prop_by_name(img_oid, "width").map_or(1.0, |v| vm.to_num(v));
        let ih = vm.get_obj_prop_by_name(img_oid, "height").map_or(1.0, |v| vm.to_num(v));
        (iw.abs().max(1.0) as u32, ih.abs().max(1.0) as u32)
    } else {
        let w = num_arg(vm, args, 0, 1.0).abs().max(1.0) as u32;
        let h = num_arg(vm, args, 1, 1.0).abs().max(1.0) as u32;
        (w, h)
    };
    let px = (w as usize).saturating_mul(h as usize).min(MAX_IMAGE_DATA_PIXELS);
    alloc_image_data_with_bytes(vm, w, h, vec![0u8; px.saturating_mul(4)])
}

fn put_image_data(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    args: &[JsWord],
    doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    let Some(img_oid) = args.first().and_then(|w| w.as_obj_id()) else {
        return Ok(JsWord::UNDEFINED);
    };
    let sw = vm.get_obj_prop_by_name(img_oid, "width").map_or(0.0, |v| vm.to_num(v)).max(0.0) as u32;
    let sh = vm.get_obj_prop_by_name(img_oid, "height").map_or(0.0, |v| vm.to_num(v)).max(0.0) as u32;
    if sw == 0 || sh == 0 {
        return Ok(JsWord::UNDEFINED);
    }
    let Some(data_w) = vm.get_obj_prop_by_name(img_oid, "data") else {
        return Ok(JsWord::UNDEFINED);
    };
    let src = word_to_body_bytes(vm, data_w);
    let dx = num_arg(vm, args, 1, 0.0).trunc() as i64;
    let dy = num_arg(vm, args, 2, 0.0).trunc() as i64;
    let (cw, ch) = canvas_backing_dims(vm, oid, doc);
    let need = (cw as usize).saturating_mul(ch as usize).saturating_mul(4);
    let cur_uid = vm.get_obj_prop_by_name(oid, KEY_CTX_PIXELS).and_then(|w| w.as_u8a_id());
    let same_dims = vm.get_obj_prop_by_name(oid, KEY_CTX_PIXEL_W).and_then(|w| w.as_int())
        == Some(cw as i32)
        && vm.get_obj_prop_by_name(oid, KEY_CTX_PIXEL_H).and_then(|w| w.as_int())
            == Some(ch as i32);
    let uid = if let (Some(id), true) = (cur_uid, same_dims) {
        if let Some(buf) = vm.u8arrays.get_mut(id as usize) {
            if buf.len() < need {
                buf.resize(need, 0);
            }
        }
        id
    } else {
        let u8w = alloc_u8a_word(vm, vec![0u8; need])?;
        vm.set_own_slot_name(recv, KEY_CTX_PIXELS, u8w)?;
        vm.set_own_slot_name(recv, KEY_CTX_PIXEL_W, JsWord::from_int(cw as i32))?;
        vm.set_own_slot_name(recv, KEY_CTX_PIXEL_H, JsWord::from_int(ch as i32))?;
        u8w.as_u8a_id().unwrap_or(0)
    };
    let (rx0, ry0, rx1, ry1) = if args.len() >= 7 {
        let x = num_arg(vm, args, 3, 0.0).trunc() as i64;
        let y = num_arg(vm, args, 4, 0.0).trunc() as i64;
        let rw = num_arg(vm, args, 5, f64::from(sw)).trunc() as i64;
        let rh = num_arg(vm, args, 6, f64::from(sh)).trunc() as i64;
        (x.max(0), y.max(0), (x + rw).min(i64::from(sw)), (y + rh).min(i64::from(sh)))
    } else {
        (0, 0, i64::from(sw), i64::from(sh))
    };
    let Some(dst) = vm.u8arrays.get_mut(uid as usize) else {
        return Ok(JsWord::UNDEFINED);
    };
    for sy in ry0..ry1 {
        let ty = dy + sy;
        if ty < 0 || ty >= i64::from(ch) {
            continue;
        }
        for sx in rx0..rx1 {
            let tx = dx + sx;
            if tx < 0 || tx >= i64::from(cw) {
                continue;
            }
            let si = ((sy as usize) * (sw as usize) + (sx as usize)) * 4;
            let di = ((ty as usize) * (cw as usize) + (tx as usize)) * 4;
            if si + 4 <= src.len() && di + 4 <= dst.len() {
                dst[di..di + 4].copy_from_slice(&src[si..si + 4]);
            }
        }
    }
    Ok(JsWord::UNDEFINED)
}

fn get_image_data(vm: &mut RegVm, oid: u32, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let sx = num_arg(vm, args, 0, 0.0).trunc() as i64;
    let sy = num_arg(vm, args, 1, 0.0).trunc() as i64;
    let sw = num_arg(vm, args, 2, 1.0).abs().max(1.0) as u32;
    let sh = num_arg(vm, args, 3, 1.0).abs().max(1.0) as u32;
    let px = (sw as usize).saturating_mul(sh as usize).min(MAX_IMAGE_DATA_PIXELS);
    let mut out = vec![0u8; px.saturating_mul(4)];
    let cw = vm.get_obj_prop_by_name(oid, KEY_CTX_PIXEL_W).and_then(|w| w.as_int()).unwrap_or(0);
    let ch = vm.get_obj_prop_by_name(oid, KEY_CTX_PIXEL_H).and_then(|w| w.as_int()).unwrap_or(0);
    if cw > 0 && ch > 0 {
        if let Some(src) = vm
            .get_obj_prop_by_name(oid, KEY_CTX_PIXELS)
            .and_then(|w| w.as_u8a_id())
            .and_then(|id| vm.u8arrays.get(id as usize))
        {
            let row_lim = sh.min((px / (sw as usize).max(1)) as u32);
            for oy in 0..row_lim {
                let cy = sy + i64::from(oy);
                if cy < 0 || cy >= i64::from(ch) {
                    continue;
                }
                for ox in 0..sw {
                    let cx = sx + i64::from(ox);
                    if cx < 0 || cx >= i64::from(cw) {
                        continue;
                    }
                    let si = ((cy as usize) * (cw as usize) + (cx as usize)) * 4;
                    let di = ((oy as usize) * (sw as usize) + (ox as usize)) * 4;
                    if si + 4 <= src.len() && di + 4 <= out.len() {
                        out[di..di + 4].copy_from_slice(&src[si..si + 4]);
                    }
                }
            }
        }
    }
    alloc_image_data_with_bytes(vm, sw, sh, out)
}

fn make_canvas_gradient(vm: &mut RegVm) -> Result<JsWord, JsTrap> {
    let grad = alloc_web_obj(vm, "CanvasGradient", "CanvasGradient")?;
    let stops = vm.alloc_arr(Vec::new())?;
    vm.set_own_slot_name(grad, KEY_GRAD_STOPS, stops)?;
    Ok(grad)
}

fn apply_set_transform(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    let m = if args.is_empty() {
        [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]
    } else if let Some(moid) = args.first().and_then(|w| w.as_obj_id()) {
        let get = |k1: &str, k2: &str, def: f64| -> f64 {
            vm.get_obj_prop_by_name(moid, k1)
                .or_else(|| vm.get_obj_prop_by_name(moid, k2))
                .filter(|&w| w != JsWord::UNDEFINED)
                .map_or(def, |w| vm.to_num(w))
        };
        [
            get("a", "m11", 1.0),
            get("b", "m12", 0.0),
            get("c", "m21", 0.0),
            get("d", "m22", 1.0),
            get("e", "m41", 0.0),
            get("f", "m42", 0.0),
        ]
    } else {
        [
            num_arg(vm, args, 0, 1.0),
            num_arg(vm, args, 1, 0.0),
            num_arg(vm, args, 2, 0.0),
            num_arg(vm, args, 3, 1.0),
            num_arg(vm, args, 4, 0.0),
            num_arg(vm, args, 5, 0.0),
        ]
    };
    write_tx(vm, recv, oid, m)?;
    Ok(JsWord::UNDEFINED)
}

/// Dispatches method calls on `CanvasRenderingContext2D`.
pub(super) fn call_canvas2d_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "fillRect" | "clearRect" | "strokeRect" | "beginPath" | "closePath" | "moveTo"
        | "lineTo" | "bezierCurveTo" | "quadraticCurveTo" | "arc" | "arcTo" | "ellipse"
        | "rect" | "roundRect" | "fill" | "stroke" | "clip" | "drawImage" | "fillText"
        | "strokeText" | "drawFocusIfNeeded" | "scrollPathIntoView" => {
            Ok(JsWord::UNDEFINED)
        }
        "putImageData" => put_image_data(vm, recv, oid, args, doc.as_deref()),
        "isPointInPath" | "isPointInStroke" => Ok(JsWord::FALSE),
        "save" => save_ctx_state(vm, oid),
        "restore" => restore_ctx_state(vm, recv, oid),
        "scale" => {
            let cur = read_tx(vm, oid);
            let sx = num_arg(vm, args, 0, 1.0);
            let sy = num_arg(vm, args, 1, 1.0);
            write_tx(vm, recv, oid, mul_affine_2d(cur, [sx, 0.0, 0.0, sy, 0.0, 0.0]))?;
            Ok(JsWord::UNDEFINED)
        }
        "translate" => {
            let cur = read_tx(vm, oid);
            let dx = num_arg(vm, args, 0, 0.0);
            let dy = num_arg(vm, args, 1, 0.0);
            write_tx(vm, recv, oid, mul_affine_2d(cur, [1.0, 0.0, 0.0, 1.0, dx, dy]))?;
            Ok(JsWord::UNDEFINED)
        }
        "rotate" => {
            let cur = read_tx(vm, oid);
            let rad = num_arg(vm, args, 0, 0.0);
            let (sin, cos) = rad.sin_cos();
            write_tx(vm, recv, oid, mul_affine_2d(cur, [cos, sin, -sin, cos, 0.0, 0.0]))?;
            Ok(JsWord::UNDEFINED)
        }
        "transform" => {
            let cur = read_tx(vm, oid);
            let rhs = [
                num_arg(vm, args, 0, 1.0),
                num_arg(vm, args, 1, 0.0),
                num_arg(vm, args, 2, 0.0),
                num_arg(vm, args, 3, 1.0),
                num_arg(vm, args, 4, 0.0),
                num_arg(vm, args, 5, 0.0),
            ];
            write_tx(vm, recv, oid, mul_affine_2d(cur, rhs))?;
            Ok(JsWord::UNDEFINED)
        }
        "setTransform" => apply_set_transform(vm, recv, oid, args),
        "resetTransform" => {
            write_tx(vm, recv, oid, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0])?;
            Ok(JsWord::UNDEFINED)
        }
        "getTransform" => {
            let arr = alloc_tx_array(vm, read_tx(vm, oid))?;
            make_dom_matrix_from_arg(vm, Some(arr))
        }
        "measureText" => make_text_metrics(vm, oid, args, doc),
        "createImageData" => make_image_data(vm, args),
        "getImageData" => get_image_data(vm, oid, args),
        "createLinearGradient" | "createRadialGradient" | "createConicGradient" => {
            make_canvas_gradient(vm)
        }
        "createPattern" => alloc_web_obj(vm, "CanvasPattern", "CanvasPattern"),
        "setLineDash" => {
            let vals = args
                .first()
                .and_then(|w| w.as_arr_id())
                .and_then(|aid| vm.arrays.get(aid as usize))
                .map(|a| a.iter().map(|&w| JsWord::from_f64(vm.to_num(w))).collect())
                .unwrap_or_default();
            let dash = vm.alloc_arr(vals)?;
            vm.set_own_slot_name(recv, KEY_CTX_DASH, dash)?;
            Ok(JsWord::UNDEFINED)
        }
        "getLineDash" => {
            let vals = vm
                .get_obj_prop_by_name(oid, KEY_CTX_DASH)
                .and_then(|w| w.as_arr_id())
                .and_then(|aid| vm.arrays.get(aid as usize).cloned())
                .unwrap_or_default();
            vm.alloc_arr(vals)
        }
        _ => Err(JsTrap::TypeError(format!("unknown CanvasRenderingContext2D.{name}"))),
    }
}

/// Dispatches method calls on `CanvasGradient`.
pub(super) fn call_canvas_gradient_method(
    vm: &mut RegVm,
    _recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if name != "addColorStop" {
        return Err(JsTrap::TypeError(format!("unknown CanvasGradient.{name}")));
    }
    let offset = num_arg(vm, args, 0, 0.0);
    if !offset.is_finite() || !(0.0..=1.0).contains(&offset) {
        return Err(JsTrap::TypeError(
            "CanvasGradient.addColorStop offset must be in [0, 1]".to_string(),
        ));
    }
    let color = match args.get(1).copied().filter(|&w| w != JsWord::UNDEFINED) {
        Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
        None => String::new(),
    };
    let cw = vm.alloc_str(color);
    let pair = vm.alloc_arr(vec![JsWord::from_f64(offset), cw])?;
    if let Some(aid) = vm
        .get_obj_prop_by_name(oid, KEY_GRAD_STOPS)
        .and_then(|w| w.as_arr_id())
    {
        if let Some(arr) = vm.arrays.get_mut(aid as usize) {
            arr.push(pair);
        }
    }
    Ok(JsWord::UNDEFINED)
}

/// Dispatches method calls on `CanvasPattern`.
pub(super) fn call_canvas_pattern_method(
    _vm: &mut RegVm,
    _recv: JsWord,
    _oid: u32,
    name: &str,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "setTransform" => Ok(JsWord::UNDEFINED),
        _ => Err(JsTrap::TypeError(format!("unknown CanvasPattern.{name}"))),
    }
}
