//! Counterfactual WebAPI truth, SSOT, and honest-undefined laws for BlindBrowser v0.0.2.5.

#![forbid(unsafe_code)]

use blindbrowser::{BrowserTab, JsPolicy, JsVal, NetCapability, RegVm};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn new_browser_vm(page_url: &str) -> RegVm {
    let mut vm = RegVm::new(JsPolicy::browser_default());
    vm.set_page_url(page_url);
    vm.install_web_apis();
    vm
}

fn b64_encode(bytes: &[u8]) -> String {
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(char::from(TBL[((n >> 18) & 0x3F) as usize]));
        out.push(char::from(TBL[((n >> 12) & 0x3F) as usize]));
        out.push(if chunk.len() > 1 { char::from(TBL[((n >> 6) & 0x3F) as usize]) } else { '=' });
        out.push(if chunk.len() > 2 { char::from(TBL[(n & 0x3F) as usize]) } else { '=' });
    }
    out
}

#[test]
fn law1_css_supports_ssot_and_condition_parser_counterfactual() {
    let mut vm = new_browser_vm("https://css.blindlabs.test/");
    let mut seed = 0x2501_1337_CAFE_BABEu64;
    for _ in 0..8 {
        let r = splitmix64(&mut seed);
        let rand_prop = format!("x-prop-{:08x}", r as u32);
        let rand_val = format!("val-{:08x}", (r >> 32) as u32);
        let js = format!(
            "CSS.supports({rand_prop:?}, {rand_val:?}) === false \
             && CSS.supports({decl:?}) === false",
            decl = format!("{rand_prop}: {rand_val}")
        );
        let out = vm.eval_ts(&js).expect("prng css supports");
        assert_eq!(vm.word_to_jsval(out), JsVal::Bool(true));
    }

    let out = vm
        .eval_ts(
            r#"
const flexOk = CSS.supports("display", "flex");
const gridOk = CSS.supports("display", "grid");
const subgridNo = CSS.supports("display", "subgrid");
const condAndNot = CSS.supports("(display: flex) and not (display: subgrid)");
const condOr = CSS.supports("(display: subgrid) or (display: grid)");
const condNested = CSS.supports("((display: flex) and (color: red)) or (display: subgrid)");
const condMixedInvalid = CSS.supports("(display: flex) and (color: red) or (display: grid)");
const condImportant = CSS.supports("display: flex !important");
const condSelector = CSS.supports("selector(:has(*))");
const condNotSelector = CSS.supports("not selector(:has(*))");
const customOk = CSS.supports("--accent-1", "10px");
const customBad = CSS.supports("--", "10px");
[
  flexOk === true,
  gridOk === true,
  subgridNo === false,
  flexOk !== subgridNo,
  condAndNot === true,
  condOr === true,
  condNested === true,
  condMixedInvalid === false,
  condImportant === true,
  condSelector === false,
  condNotSelector === true,
  customOk === true,
  customBad === false
].every(Boolean)
"#,
        )
        .expect("css supports conditions");
    assert_eq!(vm.word_to_jsval(out), JsVal::Bool(true));
}

#[test]
fn law2_request_internal_slots_clone_body_and_xhr_counterfactual() {
    let mut seed = 0x9988_7766_5544_3322u64;
    let id1 = (splitmix64(&mut seed) as u32) | 1;
    let id2 = (splitmix64(&mut seed) as u32) | 1;
    assert_ne!(id1, id2);
    let url1 = format!("https://api.blindlabs.test/items/{id1}");
    let url2 = format!("https://api.blindlabs.test/hijack/{id2}");

    let mut tab = BrowserTab::new(1024, 768);
    tab.set_async_fetch_enabled(true);
    tab.set_cooperative_event_loop(true);
    tab.load_page(
        "https://api.blindlabs.test/",
        "<!doctype html><html><body></body></html>",
        "",
        JsPolicy::browser_default(),
    )
    .expect("load page");

    let script = format!(
        r#"
const req = new Request({url1:?}, {{ method: "POST", body: "payload-{id1}" }});
const cloned = req.clone();
let hits = 0;
Object.defineProperty(req, "url", {{
  get() {{ hits += 1; return {url2:?}; }}
}});
Object.defineProperty(req, "method", {{
  get() {{ return "DELETE"; }}
}});
const directUrl = req.url;
const clonedUrl = cloned.url;
const clonedMethod = cloned.method;
fetch(req);
const objBodyReq = new Request({url2:?}, {{ method: "POST", body: {{ bad: 1 }} }});
fetch(objBodyReq);
directUrl === {url2:?} && hits === 1 && clonedUrl === {url1:?} && clonedMethod === "POST"
"#
    );
    let res = tab.eval_zerojs(&script).expect("request slot immunity");
    assert_eq!(res, JsVal::Bool(true));

    let pending = tab.take_pending_fetches();
    assert_eq!(pending.len(), 2);
    assert_eq!(pending[0].url, url1);
    assert_eq!(pending[0].method, "POST");
    assert_eq!(pending[0].body, format!("payload-{id1}").into_bytes());
    assert_eq!(pending[1].url, url2);
    assert_ne!(pending[1].body, b"[object Object]");
    assert!(pending[1].body.is_empty());

    // Counterfactual XHR: unbacked request fails closed with status === 0, never fake 200/"OK"
    let mut vm = RegVm::new(JsPolicy {
        net: NetCapability { allowed_hosts: vec!["api.blindlabs.test".to_string()] },
        ..JsPolicy::browser_default()
    });
    vm.set_page_url("https://api.blindlabs.test/");
    vm.install_web_apis();
    let xhr_fail = vm
        .eval_ts(&format!(
            r#"
const x = new XMLHttpRequest();
let errFired = false;
x.onerror = () => {{ errFired = true; }};
x.open("GET", {url1:?}, false);
x.send();
x.status === 0 && x.statusText === "NetworkError" && x.responseText === "" && errFired
"#
        ))
        .expect("xhr fail closed");
    assert_eq!(vm.word_to_jsval(xhr_fail), JsVal::Bool(true));

    // Counterfactual: fixture-backed XHR returns 200 and body (f(x1) != f(x2))
    let expected = format!("ok-{id1}");
    vm.register_fetch_fixture(&url1, &expected);
    let xhr_ok = vm
        .eval_ts(&format!(
            r#"
const x2 = new XMLHttpRequest();
x2.open("GET", {url1:?}, false);
x2.send();
x2.status + "|" + x2.responseText
"#
        ))
        .expect("xhr fixture ok");
    assert_eq!(vm.word_to_jsval(xhr_ok), JsVal::Str(format!("200|{expected}")));
}

#[test]
fn law3_data_url_fetch_counterfactual() {
    let mut seed = 0x1020_3040_5060_7080u64;
    let r1 = splitmix64(&mut seed) as u32;
    let r2 = (splitmix64(&mut seed) as u32) ^ 0x55AA_1234;
    assert_ne!(r1, r2);

    let p1 = format!("hello%20world-{r1:08x}");
    let expected1 = format!("hello world-{r1:08x}");
    let raw_json = format!(r#"{{"v":{r2}}}"#);
    let b64_json = b64_encode(raw_json.as_bytes());
    let data_pct = format!("data:text/plain;charset=utf-8,{p1}");
    let data_b64 = format!("DATA:application/json;BASE64,{b64_json}#ignored-frag");

    let mut tab = BrowserTab::new(800, 600);
    tab.set_cooperative_event_loop(true);
    tab.load_page(
        "https://data.blindlabs.test/",
        "<!doctype html><html><body></body></html>",
        "",
        JsPolicy::browser_default(),
    )
    .expect("load data url tab");

    let js = format!(
        r#"
let out1 = "";
let ct1 = "";
let out2 = "";
let ct2 = "";
let badRejected = false;
fetch({data_pct:?}).then((r) => {{
  ct1 = r.headers.get("content-type") || "";
  return r.text();
}}).then((t) => {{ out1 = t; }});
fetch({data_b64:?}).then((r) => {{
  ct2 = r.headers.get("content-type") || "";
  return r.text();
}}).then((t) => {{ out2 = t; }});
fetch("data:text/plain;base64,!!!invalid!!!").catch(() => {{ badRejected = true; }});
"#
    );
    tab.eval_zerojs(&js).expect("eval data fetch");
    let _ = tab.tick_event_loop(16, 800.0, 600.0, 8_000);
    let res = tab
        .eval_zerojs("[out1, ct1, out2, ct2, badRejected, out1 !== out2].join('|')")
        .expect("read data fetch results");
    let expected = format!(
        "{expected1}|text/plain;charset=utf-8|{raw_json}|application/json|true|true"
    );
    assert_eq!(res, JsVal::Str(expected));
}

#[test]
fn law4_mediasource_lifecycle_decodercaps_and_blob_origin_counterfactual() {
    let mut tab_null = BrowserTab::new(800, 600);
    tab_null
        .load_page("about:blank", "<html><body></body></html>", "", JsPolicy::default())
        .expect("load about:blank");
    let null_blob = tab_null
        .eval_zerojs("URL.createObjectURL(new MediaSource()).startsWith('blob:null/')")
        .expect("null origin blob");
    assert_eq!(null_blob, JsVal::Bool(true));

    let mut seed = 0xCAFE_0025_1122_3344u64;
    let rand_codec = format!("video/x-rand-{:08x}", splitmix64(&mut seed) as u32);

    let mut tab = BrowserTab::new(800, 600);
    tab.load_page(
        "https://media.blindlabs.test/",
        "<html><body></body></html>",
        "",
        JsPolicy::default(),
    )
    .expect("load media origin");
    let js = format!(
        r#"
const ms = new MediaSource();
const initState = ms.readyState;
let closedErr = "";
try {{ ms.addSourceBuffer('video/mp4; codecs="avc1.42E01E"'); }} catch (e) {{ closedErr = e.name; }}
let sourceOpenCount = 0;
ms.addEventListener("sourceopen", () => {{ sourceOpenCount += 1; }});
const u = URL.createObjectURL(ms);
const originPrefix = u.startsWith("blob:https://media.blindlabs.test/");
const v = document.createElement("video");
const mp4Play = v.canPlayType('video/mp4; codecs="avc1.42E01E"');
const webmPlay = v.canPlayType('video/webm; codecs="vp9"');
const randPlay = v.canPlayType({rand_codec:?});
v.src = u;
const openState = ms.readyState;
let webmErr = "";
try {{ ms.addSourceBuffer('video/webm; codecs="vp9"'); }} catch (e) {{ webmErr = e.name; }}
const sb = ms.addSourceBuffer('video/mp4; codecs="avc1.42E01E"');
[
  initState === "closed",
  closedErr === "InvalidStateError",
  originPrefix === true,
  sourceOpenCount === 1,
  openState === "open",
  mp4Play === "probably",
  webmPlay === "",
  randPlay === "",
  webmErr === "NotSupportedError",
  typeof sb.appendBuffer === "function",
  MediaSource.isTypeSupported('video/mp4; codecs="avc1.42E01E"') === true,
  MediaSource.isTypeSupported('video/webm; codecs="vp9"') === false
].every(Boolean)
"#
    );
    let ok = tab.eval_zerojs(&js).expect("mediasource lifecycle");
    assert_eq!(ok, JsVal::Bool(true));
}

#[test]
fn law5_fonts_check_and_purged_globals_truth() {
    let mut vm = new_browser_vm("https://truth.blindlabs.test/");
    let mut doc = blindbrowser::parse_html5("<!doctype html><html><body></body></html>");
    let mut seed = 0x5566_7788_1122_3344u64;
    let rand_font = format!("16px Font_{:08x}", splitmix64(&mut seed) as u32);
    let out = vm
        .eval_ts_with_doc(
            &format!(
                r#"
const fontsFalse = document.fonts.check("12px MissingFont") === false
  && document.fonts.check({rand_font:?}) === false;
const purgedGone = [
  typeof WebSocket,
  typeof CompressionStream,
  typeof OffscreenCanvas,
  typeof FontFace,
  typeof Intl.PluralRules,
  typeof Intl.DisplayNames,
  typeof Intl.Segmenter
].every((t) => t === "undefined");
const streamsImpl = [
  typeof TextEncoderStream,
  typeof TextDecoderStream,
  typeof WritableStream,
  typeof TransformStream,
  typeof DecompressionStream
].every((t) => t === "function");
const intlImpl = typeof Intl.Collator === "function"
  && typeof Intl.RelativeTimeFormat === "function";
fontsFalse && purgedGone && streamsImpl && intlImpl
"#
            ),
            Some(&mut doc),
        )
        .expect("fonts & purged globals");
    assert_eq!(vm.word_to_jsval(out), JsVal::Bool(true));
}

#[test]
fn law6_intl_locale_differentiation_and_parts_ssot_counterfactual() {
    let mut vm = new_browser_vm("https://intl.blindlabs.test/");
    let mut seed = 0xABCD_EF01_2345_6789u64;
    let n1 = ((splitmix64(&mut seed) % 8000) + 1234) as f64 + 0.5;
    let n2 = ((splitmix64(&mut seed) % 8000) + 1234) as f64 + 0.25;
    assert_ne!(n1, n2);

    let r_u = splitmix64(&mut seed);
    let unk1 = format!(
        "qx-{}{}",
        (b'A' + (r_u % 26) as u8) as char,
        (b'A' + ((r_u >> 8) % 26) as u8) as char
    );
    let unk2 = format!(
        "zv-{}{}",
        (b'A' + ((r_u >> 16) % 26) as u8) as char,
        (b'A' + ((r_u >> 24) % 26) as u8) as char
    );

    let out = vm
        .eval_ts(&format!(
            r#"
const nfEn = new Intl.NumberFormat("en-US", {{ minimumFractionDigits: 2 }});
const nfDe = new Intl.NumberFormat("de-DE", {{ minimumFractionDigits: 2 }});
const nfFr = new Intl.NumberFormat("fr-FR", {{ minimumFractionDigits: 2 }});
const nfPct = new Intl.NumberFormat("en-US", {{ style: "percent" }});
const nfCur = new Intl.NumberFormat("en-US", {{ style: "currency", currency: "USD" }});
const nfNoGrp = new Intl.NumberFormat("en-US", {{ useGrouping: false }});

const sEn1 = nfEn.format({n1});
const sEn2 = nfEn.format({n2});
const sDe1 = nfDe.format({n1});
const sFr1 = nfFr.format({n1});
const partsJoin = nfEn.formatToParts({n1}).map((p) => p.value).join("");
const hasGroupPart = nfEn.formatToParts({n1}).some((p) => p.type === "group");
const noGrpStr = nfNoGrp.format(12345);

const lfEn = new Intl.ListFormat("en-US", {{ type: "conjunction" }});
const lfDe = new Intl.ListFormat("de-DE", {{ type: "conjunction" }});
const lfOr = new Intl.ListFormat("en-US", {{ type: "disjunction" }});
const lfItems = ["A", "B", "C"];
const lfPartsJoin = lfEn.formatToParts(lfItems).map((p) => p.value).join("");

const ts1 = 1736942705000;
const ts2 = 1737029105000;
const dtEn = new Intl.DateTimeFormat("en-US");
const dtDe = new Intl.DateTimeFormat("de-DE");
const dtJa = new Intl.DateTimeFormat("ja-JP");
const dtFull = new Intl.DateTimeFormat("en-US", {{
  year: "numeric", month: "long", day: "numeric",
  hour: "numeric", minute: "2-digit", hour12: true
}});
const dtPartsJoin = dtFull.formatToParts(ts1).map((p) => p.value).join("");

const sloKnown = Intl.NumberFormat.supportedLocalesOf(["en-us", "de-de", "fr-fr"]).join(",");
const sloUnknown = Intl.NumberFormat.supportedLocalesOf([{unk1:?}, {unk2:?}]).length;

[
  sEn1 !== sEn2,
  sEn1 !== sDe1 && sEn1 !== sFr1 && sDe1 !== sFr1,
  sEn1 === partsJoin && hasGroupPart,
  nfPct.format(0.25) === "25%",
  nfCur.format(12.5).startsWith("$"),
  noGrpStr === "12345",
  nfEn.resolvedOptions().locale === "en-US",
  lfEn.format(lfItems) === "A, B, and C",
  lfDe.format(lfItems) === "A, B und C",
  lfOr.format(lfItems) === "A, B, or C",
  lfEn.format(lfItems) === lfPartsJoin,
  dtEn.format(ts1) !== dtEn.format(ts2),
  dtEn.format(ts1) !== dtDe.format(ts1) && dtEn.format(ts1) !== dtJa.format(ts1),
  dtFull.format(ts1) === dtPartsJoin,
  dtFull.format(ts1).includes("January") && dtFull.format(ts1).includes("PM"),
  sloKnown === "en-US,de-DE,fr-FR",
  sloUnknown === 0
].every(Boolean)
"#
        ))
        .expect("intl counterfactual");
    assert_eq!(vm.word_to_jsval(out), JsVal::Bool(true));

    let bad = vm.eval_ts(r#"Intl.ListFormat.supportedLocalesOf("bad_tag")"#);
    assert!(bad.is_err(), "malformed locale tag must throw RangeError");
}
