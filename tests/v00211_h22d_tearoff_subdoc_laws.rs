//! H22d Unbound WebIDL DOM prototype tear-off + DOMParser sub-document dispatch laws:
//! - DOMPurify caches `ye = document.getElementsByTagName`, `ge = document.createNodeIterator`,
//!   `fe = document.createDocumentFragment`, `me = document.importNode` and invokes them via
//!   `.call(subdoc, ...)` where `subdoc = (new DOMParser()).parseFromString(html, "text/html")`.
//! - Tear-offs from `document`, `subdoc`, `Element`, and `Navigator` must be UNBOUND prototype
//!   methods honoring explicit `thisArg`, never wrapped in `NativeFn::BoundFn`.
//! - `document.<m> === Document.prototype.<m>` and `el.<m> === Element.prototype.<m>` (WebIDL 3.7.4).
//! - Detached invocation (`const f = document.getElementsByTagName; f("body")`) throws TypeError.

use blindbrowser::agent_dom::BrowserTab;
use blindbrowser::{JsPolicy, JsVal};

const SPLITMIX_GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;
const SPLITMIX_MUL1: u64 = 0xBF58_476D_1CE4_E5B9;
const SPLITMIX_MUL2: u64 = 0x94D0_49BB_1331_11EB;

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(SPLITMIX_GAMMA);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(SPLITMIX_MUL1);
    z = (z ^ (z >> 27)).wrapping_mul(SPLITMIX_MUL2);
    z ^ (z >> 31)
}

fn rand_token(state: &mut u64, prefix: &str) -> String {
    format!("{prefix}_{:08x}", splitmix64(state) as u32)
}

fn new_tab_with_html(html: &str) -> BrowserTab {
    let mut tab = BrowserTab::new(1280, 720);
    let mut pol = JsPolicy::browser_default();
    pol.max_fuel = 10_000_000;
    pol.max_heap_objects = 32_768;
    tab.load_page("https://wpt.test/h22d-tearoff.html", html, "", pol.clone())
        .expect("load html");
    tab.vm_mut().policy = pol;
    tab
}

fn eval_str(tab: &mut BrowserTab, src: &str) -> String {
    match tab.eval_zerojs(src) {
        Ok(JsVal::Str(s)) => s,
        other => panic!("expected string from `{src}`, got {other:?}"),
    }
}

#[test]
fn dompurify_subdoc_tearoff_dispatch_is_isolated_from_live_document() {
    let mut rng = 0x22D1_0001_BEEF_CAFEu64;
    let live_count = 55 + (splitmix64(&mut rng) % 15) as usize;
    let sub_count = 2 + (splitmix64(&mut rng) % 4) as usize;
    assert_ne!(live_count, sub_count);
    let cls_tok = rand_token(&mut rng, "cls");
    let name_tok = rand_token(&mut rng, "nm");
    let id_tok = rand_token(&mut rng, "id");
    let attr_k = format!("data-{}", rand_token(&mut rng, "k"));
    let attr_v = rand_token(&mut rng, "v");

    let mut live_body = String::new();
    for i in 0..live_count {
        live_body.push_str(&format!(
            "<div class=\"{cls_tok}\" name=\"{name_tok}\"><span id=\"live_{i}\">live_{i}</span></div>"
        ));
    }
    let live_html = format!("<!doctype html><html><body>{live_body}</body></html>");

    let mut sub_inner = String::new();
    for i in 0..sub_count {
        sub_inner.push_str(&format!(
            "<span class=\"{cls_tok}\" name=\"{name_tok}\" id=\"{id_tok}_{i}\">sub_{i}</span>"
        ));
    }
    let sub_html = format!(
        "<!doctype html><html><body><p {attr_k}=\"{attr_v}\">{sub_inner}</p></body></html>"
    );

    let mut tab = new_tab_with_html(&live_html);
    let script = format!(
        r#"(() => {{
            const ue = document;
            const ye = ue.getElementsByTagName;
            const ge = ue.createNodeIterator;
            const fe = ue.createDocumentFragment;
            const me = ue.importNode;
            const qsa = ue.querySelectorAll;
            const qs = ue.querySelector;
            const gcn = ue.getElementsByClassName;
            const gbn = ue.getElementsByName;
            const gid = ue.getElementById;
            const ctw = ue.createTreeWalker;
            const ce = ue.createElement;
            const ct = ue.createTextNode;
            const cc = ue.createComment;
            const an = ue.adoptNode;
            const subdoc = (new DOMParser()).parseFromString('{sub_html}', 'text/html');

            const liveBodies = ye.call(ue, 'body');
            const subBodies = ye.call(subdoc, 'body');
            const liveSpans = ye.call(ue, 'span');
            const subSpans = ye.call(subdoc, 'span');

            const subBody = subBodies[0];
            const itSub = ge.call(subdoc, subBody, 1 | 4);
            let subVisited = 0;
            let n = null;
            while ((n = itSub.nextNode())) {{
                subVisited += 1;
            }}
            const itLive = ge.call(ue, ue.body, 1 | 4);
            let liveVisited = 0;
            while ((n = itLive.nextNode())) {{
                liveVisited += 1;
            }}

            const frag = fe.call(subdoc);
            const firstSubSpan = subSpans[0];
            const imported = me.call(ue, firstSubSpan, true);
            const adopted = an.call(subdoc, ct.call(subdoc, 'ok'));
            const tw = ctw.call(subdoc, subBody, 1);
            let twCount = 0;
            while (tw.nextNode()) {{
                twCount += 1;
            }}
            const madeEl = ce.call(subdoc, 'em');
            const madeCmt = cc.call(subdoc, 'note');
            const subById = gid.call(subdoc, '{id_tok}_0');
            const liveMissingId = gid.call(ue, '{id_tok}_0');
            const subQs = qs.call(subdoc, 'p[{attr_k}]');
            const subQsa = qsa.call(subdoc, 'span.{cls_tok}');
            const subGcn = gcn.call(subdoc, '{cls_tok}');
            const subGbn = gbn.call(subdoc, '{name_tok}');
            const liveGcn = gcn.call(ue, '{cls_tok}');

            return [
                liveBodies[0] === ue.body,
                subBodies[0] !== ue.body,
                subBodies.length,
                liveSpans.length,
                subSpans.length,
                subVisited,
                liveVisited,
                frag.nodeType,
                imported !== firstSubSpan,
                imported.tagName,
                imported.textContent,
                adopted.nodeType,
                adopted.textContent,
                twCount,
                madeEl.tagName,
                madeCmt.nodeType,
                subById !== null && subById.textContent === 'sub_0',
                liveMissingId === null,
                subQs !== null && subQs.getAttribute('{attr_k}') === '{attr_v}',
                subQsa.length,
                subGcn.length,
                subGbn.length,
                liveGcn.length
            ].join('|');
        }})()"#
    );
    let out = eval_str(&mut tab, &script);
    let parts: Vec<&str> = out.split('|').collect();
    assert_eq!(parts.len(), 23, "unexpected output: {out}");
    assert_eq!(parts[0], "true");
    assert_eq!(parts[1], "true");
    assert_eq!(parts[2], "1");
    let got_live_spans: usize = parts[3].parse().expect("live spans");
    let got_sub_spans: usize = parts[4].parse().expect("sub spans");
    assert_eq!(got_live_spans, live_count);
    assert_eq!(got_sub_spans, sub_count);
    assert_ne!(got_live_spans, got_sub_spans);
    let sub_visited: usize = parts[5].parse().expect("sub visited");
    let live_visited: usize = parts[6].parse().expect("live visited");
    // subBody + <p> + sub_count * (<span> + text node)
    assert_eq!(sub_visited, 2 + sub_count * 2, "subVisited={sub_visited}");
    assert!(live_visited > live_count * 2, "liveVisited={live_visited}");
    assert_ne!(sub_visited, live_visited);
    assert_eq!(parts[7], "11");
    assert_eq!(parts[8], "true");
    assert_eq!(parts[9], "SPAN");
    assert_eq!(parts[10], "sub_0");
    assert_eq!(parts[11], "3");
    assert_eq!(parts[12], "ok");
    // TreeWalker(subBody, SHOW_ELEMENT) visits <p> + sub_count * <span>
    assert_eq!(parts[13], (1 + sub_count).to_string());
    assert_eq!(parts[14], "EM");
    assert_eq!(parts[15], "8");
    assert_eq!(parts[16], "true");
    assert_eq!(parts[17], "true");
    assert_eq!(parts[18], "true");
    assert_eq!(parts[19], sub_count.to_string());
    assert_eq!(parts[20], sub_count.to_string());
    assert_eq!(parts[21], sub_count.to_string());
    assert_eq!(parts[22], live_count.to_string());
}

#[test]
fn element_tearoff_honors_explicit_this_and_webidl_identity_and_illegal_invocation() {
    let mut rng = 0x22D1_0002_1337_A55Eu64;
    let key = format!("data-{}", rand_token(&mut rng, "ak"));
    let val_a = rand_token(&mut rng, "va");
    let val_b = rand_token(&mut rng, "vb");
    assert_ne!(val_a, val_b);

    let mut tab = new_tab_with_html(
        "<!doctype html><html><body><div id=\"e1\"></div><div id=\"e2\"></div></body></html>",
    );
    let script = format!(
        r#"(() => {{
            const e1 = document.getElementById('e1');
            const e2 = document.getElementById('e2');
            const sub = (new DOMParser()).parseFromString('<html><body><b id="x">z</b></body></html>', 'text/html');
            const xml = (new DOMParser()).parseFromString('<root><item>hi</item></root>', 'text/xml');

            // Explicit thisArg mutation on e2 via e1's torn-off method.
            const sa = e1.setAttribute;
            const ga = e1.getAttribute;
            sa.call(e1, '{key}', '{val_a}');
            sa.call(e2, '{key}', '{val_b}');
            const e1v = ga.call(e1, '{key}');
            const e2v = ga.call(e2, '{key}');

            // WebIDL Sec 3.7.4 method identity across instances and prototypes.
            const idChecks = [
                document.getElementsByTagName === Document.prototype.getElementsByTagName,
                document.createNodeIterator === Document.prototype.createNodeIterator,
                document.createDocumentFragment === Document.prototype.createDocumentFragment,
                document.importNode === Document.prototype.importNode,
                sub.getElementsByTagName === Document.prototype.getElementsByTagName,
                e1.setAttribute === Element.prototype.setAttribute,
                e1.setAttribute === e2.setAttribute,
                e1.getAttribute === Element.prototype.getAttribute
            ].every(Boolean);

            // Detached / wrong-brand calls must throw TypeError.
            const threwTypeError = (fn) => {{
                try {{
                    fn();
                    return false;
                }} catch (e) {{
                    return e instanceof TypeError;
                }}
            }};
            const fDoc = document.getElementsByTagName;
            const fNI = document.createNodeIterator;
            const fFrag = document.createDocumentFragment;
            const fEl = e1.setAttribute;
            const illegalOk = [
                threwTypeError(() => fDoc('body')),
                threwTypeError(() => fDoc.call({{}}, 'body')),
                threwTypeError(() => fNI(document.body, 1)),
                threwTypeError(() => fFrag()),
                threwTypeError(() => fEl('{key}', 'bad')),
                threwTypeError(() => fEl.call(document, '{key}', 'bad'))
            ].every(Boolean);

            const xmlItems = document.getElementsByTagName.call(xml, 'item');
            const cdata = document.createCDATASection.call(xml, 'raw');
            return [
                e1v,
                e2v,
                idChecks,
                illegalOk,
                xmlItems.length,
                xmlItems[0].textContent,
                cdata.nodeType
            ].join('|');
        }})()"#
    );
    let out = eval_str(&mut tab, &script);
    assert_eq!(out, format!("{val_a}|{val_b}|true|true|1|hi|4"));
}

#[test]
fn detached_document_method_traps_uncaught_type_error() {
    let mut tab = new_tab_with_html("<!doctype html><html><body><p>a</p></body></html>");
    let err = tab.eval_zerojs("const f = document.getElementsByTagName; f('body');");
    assert!(
        err.is_err(),
        "detached document.getElementsByTagName must throw TypeError, got {err:?}"
    );
    let msg = format!("{err:?}");
    assert!(
        msg.contains("TypeError"),
        "expected TypeError for Illegal invocation, got {msg}"
    );
}

#[test]
fn svg_geom_tearoff_exposed_only_on_svg_and_honors_explicit_this() {
    let mut rng = 0x22D1_0003_5F60_7777u64;
    let w1 = 20 + (splitmix64(&mut rng) % 40) as u32;
    let w2 = w1 + 15 + (splitmix64(&mut rng) % 40) as u32;
    assert_ne!(w1, w2);
    let html = format!(
        "<!doctype html><html><body><div id=\"d\"></div>\
         <svg width=\"300\" height=\"200\">\
         <rect id=\"r1\" x=\"0\" y=\"0\" width=\"{w1}\" height=\"10\"></rect>\
         <rect id=\"r2\" x=\"5\" y=\"5\" width=\"{w2}\" height=\"12\"></rect>\
         <text id=\"t1\" x=\"0\" y=\"16\">hello</text>\
         </svg></body></html>"
    );
    let mut tab = new_tab_with_html(&html);
    let out = eval_str(
        &mut tab,
        r#"(() => {
            const d = document.getElementById('d');
            const r1 = document.getElementById('r1');
            const r2 = document.getElementById('r2');
            const t1 = document.getElementById('t1');
            const bb1 = r1.getBBox;
            const bb2 = r2.getBBox;
            let detachedThrew = false;
            try { bb1(); } catch (e) { detachedThrew = e instanceof TypeError; }
            return [
                typeof r1.getBBox,
                typeof r1.getTotalLength,
                typeof r1.getPointAtLength,
                typeof t1.getComputedTextLength,
                typeof d.getBBox,
                typeof d.getComputedTextLength,
                typeof d.getTotalLength,
                bb1 === bb2,
                bb1.call(r1).width,
                bb1.call(r2).width,
                detachedThrew
            ].join('|');
        })()"#,
    );
    assert_eq!(
        out,
        format!("function|function|function|function|undefined|undefined|undefined|true|{w1}|{w2}|true")
    );
}
