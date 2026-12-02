//! Counterfactual SplitMix64 laws for BlindBrowser v0.0.2.8 DOM Arena, Detached Query
//! Parity, Scoped `getElementById`, Declarative WebIDL Mixin SSOT, ECMA-402 `Intl`,
//! and `customElements.upgrade()` Non-Reentrancy.

#![forbid(unsafe_code)]

use blindbrowser::dom::dom_arena::{parse_xml_doc, DomArena, DomRef};
use blindbrowser::dom::dom_shadow::{CustomElementDef, ShadowMode};
use blindbrowser::webapi::webidl_table::{
    METHODS_CHARACTER_DATA_FULL, METHODS_DOCUMENT_FULL, METHODS_DOCUMENT_TYPE,
    METHODS_DOC_FRAGMENT, METHODS_ELEMENT_FULL, METHODS_SHADOW_ROOT_FULL, METHODS_URL_UTILS,
    MIXIN_CHILD_NODE, MIXIN_DOCUMENT_OR_SHADOW_ROOT, MIXIN_EVENT_TARGET,
    MIXIN_NON_DOCUMENT_TYPE_CHILD_NODE, MIXIN_PARENT_NODE, MIXIN_URL_UTILS,
};
use blindbrowser::{parse_html5, BrowserTab, JsPolicy, JsVal, RegVm};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn eval_str(tab: &mut BrowserTab, js: &str) -> String {
    match tab.eval_zerojs(js).expect("eval_zerojs") {
        JsVal::Str(s) => s,
        other => format!("{other:?}"),
    }
}

#[test]
fn law1_live_vs_detached_and_subdoc_parity_counterfactual() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut rng = 0x5630_3032_3801_0101u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    let x2 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut tab = BrowserTab::new(1024, 768);
        let html = format!(
            "<!doctype html><html><body>\
             <div id=\"live-box\" class=\"card\">\
               <a id=\"live-a\" href=\"https://docs.rs/serde/{seed}/?q=1#top\">Link_{seed:08x}</a>\
               <span id=\"live-s\">S_{seed:08x}</span>\
             </div>\
             </body></html>"
        );
        tab.load_page("https://docs.rs/serde/latest/serde/", &html, "", JsPolicy::default())
            .expect("load_page");
        let script = format!(
            "(() => {{\
               const liveBox = document.getElementById('live-box');\
               const liveA = document.getElementById('live-a');\
               const detBox = document.createElement('div');\
               detBox.id = 'det-box';\
               detBox.className = 'card';\
               const detA = document.createElement('a');\
               detA.href = 'https://docs.rs/serde/{seed}/?q=1#top';\
               detA.textContent = 'Link_{seed:08x}';\
               const detS = document.createElement('span');\
               detS.textContent = 'S_{seed:08x}';\
               detBox.append(detA, detS);\
               const frag = document.createDocumentFragment();\
               const fDiv = document.createElement('div');\
               fDiv.className = 'frag-inner';\
               const fP = document.createElement('p');\
               fP.textContent = 'Frag_{seed:08x}';\
               fDiv.appendChild(fP);\
               frag.appendChild(fDiv);\
               const host = document.createElement('x-card');\
               const sr = host.attachShadow({{ mode: 'open' }});\
               sr.innerHTML = '<em class=\"sr-em\">SR_{seed:08x}</em>';\
               const dp = new DOMParser();\
               const hHtml = '<section id=\"p-sec\"><a class=\"p-a\" ' +\
                 'href=\"https://docs.rs/serde/{seed}/?q=1#top\">H_{seed:08x}</a></section>';\
               const hDoc = dp.parseFromString(hHtml, 'text/html');\
               const xDoc = dp.parseFromString(\
                 '<root><Item id=\"xi\">{seed:08x}</Item></root>',\
                 'application/xml'\
               );\
               const badXml = dp.parseFromString('<root><unclosed></root>', 'application/xml');\
               const sub = document.implementation.createHTMLDocument('Sub_{seed:08x}');\
               const subEl = sub.createElement('b');\
               subEl.id = 'sub-b';\
               subEl.textContent = 'SubB_{seed:08x}';\
               sub.body.appendChild(subEl);\
               const parity = [\
                 liveBox.isConnected === true,\
                 detBox.isConnected === false,\
                 liveBox.nodeType === detBox.nodeType,\
                 liveBox.tagName === detBox.tagName,\
                 liveBox.children.length === detBox.children.length,\
                 liveA.pathname === detA.pathname,\
                 liveA.search === detA.search,\
                 liveA.hash === detA.hash,\
                 liveA.nextElementSibling.tagName === detA.nextElementSibling.tagName,\
                 detBox.querySelector('a') === detA,\
                 detBox.contains(detS),\
                 detS.getRootNode() === detBox,\
                 frag.nodeType === 11,\
                 frag.querySelector('.frag-inner > p').textContent,\
                 sr.host === host,\
                 sr.mode === 'open',\
                 sr.querySelector('.sr-em').textContent,\
                 hDoc.nodeType === 9,\
                 hDoc.querySelector('a.p-a').textContent,\
                 xDoc.documentElement.tagName,\
                 xDoc.querySelector('Item').textContent,\
                 xDoc.querySelector('item') === null,\
                 !!badXml.querySelector('parsererror'),\
                 sub.title,\
                 sub.getElementById('sub-b').textContent,\
                 document.getElementById('sub-b') === null\
               ];\
               return parity.join('|');\
             }})()"
        );
        eval_str(&mut tab, &script)
    };

    let r1 = run_case(x1);
    let r2 = run_case(x2);
    assert!(r1.starts_with("true|true|true|true|true|true|true|true|true|true|true|true|true|"));
    assert!(r1.contains(&format!("Frag_{x1:08x}|true|true|SR_{x1:08x}|true|H_{x1:08x}|root|")));
    assert!(r1.contains(&format!("{x1:08x}|true|true|Sub_{x1:08x}|SubB_{x1:08x}|true")));
    assert!(r2.contains(&format!("Sub_{x2:08x}|SubB_{x2:08x}|true")));
    assert_ne!(r1, r2);
}

#[test]
fn law2_css_combinators_pseudos_and_rustdoc_vars_counterfactual() {
    let mut rng = 0x5630_3032_3801_0202u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    let x2 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut tab = BrowserTab::new(1024, 768);
        let html = format!(
            "<!doctype html><html><head>\
             <meta name=\"rustdoc-vars\" data-root-path=\"../\" data-seed=\"{seed:08x}\">\
             </head><body>\
             <div id=\"scope-box\">\
               <p class=\"lead\" data-k=\"a\">First_{seed:08x}</p>\
               <span class=\"mid\"></span>\
               <em class=\"tail\">End_{seed:08x}</em>\
               <div class=\"solo\"><b id=\"only-b\">Only_{seed:08x}</b></div>\
             </div>\
             </body></html>"
        );
        tab.load_page("https://docs.rs/serde/latest/serde/", &html, "", JsPolicy::default())
            .expect("load_page");

        let live_rustdoc = tab
            .document()
            .query_selector("head > meta[name='rustdoc-vars']")
            .and_then(|nid| tab.document().get_attr(nid, "data-seed").map(str::to_string))
            .unwrap_or_default();
        assert_eq!(live_rustdoc, format!("{seed:08x}"));

        let js = format!(
            "(() => {{\
               const meta = document.querySelector(\"head > meta[name='rustdoc-vars']\");\
               const liveRoot = document.querySelector(':root').tagName;\
               const box = document.getElementById('scope-box');\
               const liveHits = [\
                 meta ? meta.getAttribute('data-seed') : 'none',\
                 liveRoot,\
                 box.querySelector(':scope > p.lead').textContent,\
                 box.querySelector('p.lead + span.mid:empty') !== null,\
                 box.querySelector('p.lead ~ em.tail:not(.lead)').textContent,\
                 box.querySelector('p:first-child').className,\
                 box.querySelector('div.solo:last-child').className,\
                 box.querySelector('#only-b:only-child').textContent\
               ];\
               const det = document.createElement('div');\
               det.innerHTML = '<p class=\"lead\">DFirst_{seed:08x}</p><span class=\"mid\"></span>\
                 <em class=\"tail\">DEnd_{seed:08x}</em>\
                 <div class=\"solo\"><b id=\"donly\">DOnly_{seed:08x}</b></div>';\
               const detHits = [\
                 det.querySelector(':scope > p.lead').textContent,\
                 det.querySelector('p.lead + span.mid:empty') !== null,\
                 det.querySelector('p.lead ~ em.tail:not(.lead)').textContent,\
                 det.querySelector('p:first-child').className,\
                 det.querySelector('div.solo:last-child').className,\
                 det.querySelector('#donly:only-child').textContent\
               ];\
               const dp = new DOMParser().parseFromString(\
                 '<html><head><meta name=\"rustdoc-vars\" data-seed=\"{seed:08x}\"></head>\
                  <body><section><i class=\"x\"></i><u>U_{seed:08x}</u></section></body></html>',\
                 'text/html'\
               );\
               const dpHits = [\
                 dp.querySelector(\"head > meta[name='rustdoc-vars']\").getAttribute('data-seed'),\
                 dp.querySelector(':root').tagName,\
                 dp.querySelector('section > i.x:empty + u').textContent\
               ];\
               return liveHits.concat(detHits, dpHits).join('|');\
             }})()"
        );
        eval_str(&mut tab, &js)
    };

    let r1 = run_case(x1);
    let r2 = run_case(x2);
    assert!(r1.contains("|HTML|First_"));
    assert!(r1.contains("|true|End_"));
    assert!(r1.contains(&format!("|DFirst_{x1:08x}|true|DEnd_{x1:08x}|lead|solo|DOnly_{x1:08x}")));
    assert!(r1.ends_with(&format!("|{x1:08x}|HTML|U_{x1:08x}")));
    assert!(r2.ends_with(&format!("|{x2:08x}|HTML|U_{x2:08x}")));
    assert_ne!(r1, r2);
}

#[test]
fn law3_scoped_get_element_by_id_isolation_counterfactual() {
    let mut rng = 0x5630_3032_3801_0303u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    let x2 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut doc = parse_html5(&format!(
            "<!doctype html><html><body>\
             <div id=\"live_{seed:08x}\">Live</div>\
             <template id=\"tpl\"><span id=\"inert_{seed:08x}\">Inert</span></template>\
             </body></html>"
        ));
        let subdoc = doc.create_sub_document(false);
        let sub_el = doc.create_element("div");
        let _ = doc.set_attr(sub_el, "id", &format!("sub_{seed:08x}"));
        let _ = doc.append_child(subdoc, sub_el);
        let det_el = doc.create_element("p");
        let _ = doc.set_attr(det_el, "id", &format!("det_{seed:08x}"));

        assert!(doc.get_element_by_id(&format!("live_{seed:08x}")).is_some());
        assert!(doc.get_element_by_id(&format!("inert_{seed:08x}")).is_none());
        assert!(doc.get_element_by_id(&format!("sub_{seed:08x}")).is_none());
        assert!(doc.get_element_by_id(&format!("det_{seed:08x}")).is_none());
        assert!(doc
            .get_element_by_id_in(subdoc, &format!("sub_{seed:08x}"))
            .is_some());

        let mut arena = DomArena::from_main(doc);
        let d1 = arena.alloc_html_doc();
        let d2 = arena.alloc_xml_doc();
        let xml = parse_xml_doc(&format!("<Box><Tag id=\"x_{seed:08x}\">{seed}</Tag></Box>"));
        if let Some(slot) = arena.doc_mut(d2) {
            *slot = xml;
        }
        assert!(arena
            .get_element_by_id(DomRef { doc: 0, node: 0 }, &format!("x_{seed:08x}"))
            .is_none());
        assert!(arena
            .get_element_by_id(DomRef { doc: d1, node: 0 }, &format!("live_{seed:08x}"))
            .is_none());
        let x_ref = DomRef { doc: d2, node: 0 };
        let xml_hit = arena.get_element_by_id(x_ref, &format!("x_{seed:08x}"));
        assert!(xml_hit.is_some());

        let mut tab = BrowserTab::new(1024, 768);
        tab.load_page(
            "https://example.test/",
            &format!(
                "<!doctype html><html><body>\
                 <div id=\"l_{seed:08x}\">L</div>\
                 <template id=\"t\"><span id=\"in_{seed:08x}\">I</span></template>\
                 </body></html>"
            ),
            "",
            JsPolicy::default(),
        )
        .expect("load");
        let js = format!(
            "(() => {{\
               const det = document.createElement('div');\
               det.id = 'detjs_{seed:08x}';\
               const sub = document.implementation.createHTMLDocument('S');\
               const se = sub.createElement('p');\
               se.id = 'subjs_{seed:08x}';\
               sub.body.appendChild(se);\
               const tpl = document.getElementById('t');\
               return [\
                 !!document.getElementById('l_{seed:08x}'),\
                 document.getElementById('in_{seed:08x}') === null,\
                 !!tpl.content.getElementById('in_{seed:08x}'),\
                 document.getElementById('detjs_{seed:08x}') === null,\
                 document.getElementById('subjs_{seed:08x}') === null,\
                 sub.getElementById('subjs_{seed:08x}') === se,\
                 'l_{seed:08x}'\
               ].join('|');\
             }})()"
        );
        eval_str(&mut tab, &js)
    };

    let r1 = run_case(x1);
    let r2 = run_case(x2);
    assert!(r1.starts_with("true|true|true|true|true|true|"));
    assert!(r2.starts_with("true|true|true|true|true|true|"));
    assert_ne!(r1, r2);
}

#[test]
fn law4_webidl_mixin_ssot_and_honest_undefined_counterfactual() {
    for &m in MIXIN_PARENT_NODE {
        assert!(METHODS_ELEMENT_FULL.contains(&m));
        assert!(METHODS_DOCUMENT_FULL.contains(&m));
        assert!(METHODS_DOC_FRAGMENT.contains(&m));
    }
    for &m in MIXIN_CHILD_NODE {
        assert!(METHODS_ELEMENT_FULL.contains(&m));
        assert!(METHODS_DOCUMENT_TYPE.contains(&m));
        assert!(METHODS_CHARACTER_DATA_FULL.contains(&m));
    }
    for &m in MIXIN_DOCUMENT_OR_SHADOW_ROOT {
        assert!(METHODS_DOCUMENT_FULL.contains(&m));
        assert!(METHODS_SHADOW_ROOT_FULL.contains(&m));
    }
    for &m in MIXIN_URL_UTILS {
        assert!(METHODS_URL_UTILS.contains(&m));
    }
    assert!(MIXIN_EVENT_TARGET.contains(&"addEventListener"));
    assert!(MIXIN_NON_DOCUMENT_TYPE_CHILD_NODE.iter().any(|&(k, _)| k == "nextElementSibling"));

    let mut rng = 0x5630_3032_3801_0404u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    let x2 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut tab = BrowserTab::new(800, 600);
        let html = format!(
            "<!doctype html><html><body>\
             <a id=\"a\" href=\"https://ex.test/{seed}\">x</a></body></html>"
        );
        tab.load_page("https://example.test/", &html, "", JsPolicy::default())
            .expect("load");
        eval_str(
            &mut tab,
            "(() => {\
               const a = document.getElementById('a');\
               return [\
                 typeof Element.prototype.append,\
                 typeof Element.prototype.after,\
                 typeof Document.prototype.prepend,\
                 typeof DocumentFragment.prototype.replaceChildren,\
                 typeof ShadowRoot.prototype.getAnimations,\
                 typeof HTMLAnchorElement.prototype.toString,\
                 typeof WritableStream,\
                 typeof OffscreenCanvas,\
                 typeof FontFace,\
                 a.pathname\
               ].join('|');\
             })()",
        )
    };

    let r1 = run_case(x1);
    let r2 = run_case(x2);
    let pfx = "function|function|function|function|function|function|undefined|undefined|undefined";
    assert_eq!(r1, format!("{pfx}|/{x1}"));
    assert_eq!(r2, format!("{pfx}|/{x2}"));
    assert_ne!(r1, r2);
}

#[test]
fn law5_ecma402_intl_collator_rtf_locale_counterfactual() {
    let mut rng = 0x5630_3032_3801_0505u64;
    let x1 = (splitmix64(&mut rng) & 0x0FFF) + 10;
    let x2 = (splitmix64(&mut rng) & 0x0FFF) + 10;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut tab = BrowserTab::new(800, 600);
        tab.load_page(
            "https://example.test/",
            "<html><body></body></html>",
            "",
            JsPolicy::default(),
        )
        .expect("load");
        let n_lo = seed % 9 + 1;
        let n_hi = n_lo + 20;
        let js = format!(
            "(() => {{\
               const colNum = new Intl.Collator('en-US', {{ numeric: true, sensitivity: 'base' }});\
               const sorted = ['item{n_hi}', 'item2', 'item{n_lo}'].sort(colNum.compare);\
               const colBase = new Intl.Collator('en', {{ sensitivity: 'base' }});\
               const colVar = new Intl.Collator('en', {{ sensitivity: 'variant' }});\
               const opts = colNum.resolvedOptions();\
               const colSup = Intl.Collator.supportedLocalesOf(['de-DE', 'en-US']);\
               const rtfAuto = new Intl.RelativeTimeFormat('en-US', {{\
                 numeric: 'auto', style: 'long'\
               }});\
               const rtfAlw = new Intl.RelativeTimeFormat('en-US', {{\
                 numeric: 'always', style: 'short'\
               }});\
               const parts = rtfAlw.formatToParts(-{n_lo}, 'day');\
               const rtfOpts = rtfAuto.resolvedOptions();\
               const rtfSup = Intl.RelativeTimeFormat.supportedLocalesOf(['fr-FR']);\
               const loc = new Intl.Locale('zh-Hans-CN-u-ca-gregory-nu-latn');\
               const minLoc = new Intl.Locale('en-Latn-US').minimize();\
               const maxLoc = new Intl.Locale('ja').maximize();\
               return [\
                 sorted.join(','),\
                 colBase.compare('a', 'A'),\
                 colVar.compare('a', 'A') !== 0,\
                 opts.numeric,\
                 opts.sensitivity,\
                 colSup.length,\
                 rtfAuto.format(-1, 'day'),\
                 rtfAlw.format({n_lo}, 'hour'),\
                 parts.map((p) => p.type + ':' + p.value).join('+'),\
                 rtfOpts.numeric,\
                 rtfSup[0],\
                 loc.baseName,\
                 loc.language,\
                 loc.script,\
                 loc.region,\
                 loc.calendar,\
                 loc.numberingSystem,\
                 minLoc.toString(),\
                 maxLoc.toString()\
               ].join('|');\
             }})()"
        );
        eval_str(&mut tab, &js)
    };

    let r1 = run_case(x1);
    let r2 = run_case(x2);
    assert!(r1.contains("|0|true|true|base|2|yesterday|"), "r1={r1}");
    assert!(
        r1.contains("|auto|fr-FR|zh-Hans-CN|zh|Hans|CN|gregory|latn|en|ja-Jpan-JP"),
        "r1={r1}"
    );
    assert!(
        r2.contains("|auto|fr-FR|zh-Hans-CN|zh|Hans|CN|gregory|latn|en|ja-Jpan-JP"),
        "r2={r2}"
    );
    assert_ne!(r1, r2);
}

#[test]
fn law6_custom_elements_upgrade_non_reentrancy_counterfactual() {
    let mut rng = 0x5630_3032_3801_0606u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    let x2 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let tag = format!("x-card-{seed:08x}");
        let mut doc = parse_html5(&format!("<div><{tag} id=\"ce\"></{tag}></div>"));
        let ce_id = doc.get_element_by_id("ce").expect("ce element");
        let _ = doc.define_custom_element(CustomElementDef {
            name: tag.clone(),
            ctor_tag: tag.clone(),
            observed_attrs: vec!["data-v".to_string()],
            shadow_template_html: Some("<slot></slot>".to_string()),
            shadow_mode: Some(ShadowMode::Open),
        });
        let first_events = doc.custom_elements.take_events();
        assert_eq!(first_events.len(), 2);
        assert!(doc.custom_elements.is_upgraded(ce_id));
        assert!(doc.custom_elements.take_events().is_empty());

        let mut tab = BrowserTab::new(800, 600);
        tab.load_page(
            "https://example.test/",
            "<html><body></body></html>",
            "",
            JsPolicy::default(),
        )
        .expect("load");
        let js = format!(
            "(() => {{\
               let ctorCount = 0;\
               let connCount = 0;\
               let attrCount = 0;\
               class CardEl extends HTMLElement {{\
                 static get observedAttributes() {{ return ['data-seed']; }}\
                 constructor() {{ super(); ctorCount += 1; }}\
                 connectedCallback() {{ connCount += 1; }}\
                 attributeChangedCallback(n, o, v) {{ attrCount += 1; }}\
               }}\
               const box = document.createElement('div');\
               const el = document.createElement('{tag}');\
               el.setAttribute('data-seed', '{seed:08x}');\
               box.appendChild(el);\
               customElements.define('{tag}', CardEl);\
               customElements.upgrade(box);\
               customElements.upgrade(box);\
               customElements.upgrade(el);\
               document.body.appendChild(box);\
               customElements.upgrade(box);\
               return [ctorCount, connCount, attrCount, '{tag}'].join('|');\
             }})()"
        );
        eval_str(&mut tab, &js)
    };

    let r1 = run_case(x1);
    let r2 = run_case(x2);
    assert_eq!(r1, format!("1|1|1|x-card-{x1:08x}"));
    assert_eq!(r2, format!("1|1|1|x-card-{x2:08x}"));
    assert_ne!(r1, r2);
}

#[test]
fn law7_live_vs_detached_doc_none_parity_and_reentrant_borrow_counterfactual() {
    assert!(
        !std::path::Path::new("src/webapi/webapi_dom_query.rs").exists(),
        "split-brain webapi_dom_query.rs must remain deleted"
    );

    let mut rng = 0x5630_3032_3801_0707u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    let x2 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    assert_ne!(x1, x2);

    let eval_parity = |seed: u64, use_live_doc: bool| -> String {
        let mut vm = RegVm::new(JsPolicy::default());
        vm.set_page_url("https://docs.rs/serde/latest/serde/");
        vm.install_web_apis();
        let mut doc = parse_html5(&format!(
            "<!doctype html><html><body><div id=\"root-{seed:08x}\"></div></body></html>"
        ));
        let js = format!(
            "(() => {{\
               const root = document.getElementById('root-{seed:08x}');\
               const box = document.createElement('div');\
               box.id = 'box-{seed:08x}';\
               box.className = 'alpha beta';\
               box.setAttribute('data-seed', '{seed:08x}');\
               const a = document.createElement('a');\
               a.href = 'https://docs.rs/serde/{seed}/?q=1#top';\
               a.textContent = 'A_{seed:08x}';\
               const txt = new Text('T_{seed:08x}');\
               const cmt = new Comment('C_{seed:08x}');\
               const frag = new DocumentFragment();\
               const fp = document.createElement('p');\
               fp.textContent = 'F_{seed:08x}';\
               frag.appendChild(fp);\
               box.append(a, txt, cmt, frag);\
               const host = document.createElement('div');\
               const sr = host.attachShadow({{ mode: 'open' }});\
               sr.innerHTML = '<i class=\"sr-i\">SR_{seed:08x}</i>';\
               const xdoc = new DOMParser().parseFromString(\
                 '<root><Item>{seed:08x}</Item></root>', 'application/xml'\
               );\
               const rng = document.createRange();\
               const rfrag = rng.createContextualFragment('<u>U_{seed:08x}</u>');\
               const ser = new XMLSerializer().serializeToString(a);\
               const tw = document.createTreeWalker(box, NodeFilter.SHOW_ELEMENT, null, false);\
               const twFirst = tw.nextNode();\
               let moSeen = '';\
               const mo = new MutationObserver((recs) => {{\
                 moSeen = recs[0].target.getAttribute('data-seed');\
               }});\
               mo.observe(box, {{ attributes: true }});\
               box.setAttribute('data-mo', '{seed:08x}');\
               const moCount = mo.takeRecords().length;\
               mo.disconnect();\
               const cloned = box.cloneNode(true);\
               if (root) {{ root.appendChild(box); }}\
               const detClone = cloned.cloneNode(true);\
               return [\
                 root !== null,\
                 box.isConnected,\
                 detClone.isConnected,\
                 box instanceof HTMLElement,\
                 a instanceof HTMLAnchorElement,\
                 txt instanceof Text,\
                 cmt instanceof Comment,\
                 sr instanceof ShadowRoot,\
                 xdoc instanceof XMLDocument,\
                 a.pathname,\
                 box.classList.contains('beta'),\
                 box.attributes.getNamedItem('data-seed').value,\
                 rfrag.querySelector('u').textContent,\
                 ser.includes('A_{seed:08x}'),\
                 twFirst === a,\
                 moCount >= 1,\
                 detClone.querySelector('a').textContent,\
                 a.getRootNode({{ composed: true }}) !== null,\
                 moSeen === ''\
               ].join('|');\
             }})()"
        );
        let out = if use_live_doc {
            vm.eval_ts_with_doc(&js, Some(&mut doc)).expect("eval_ts_with_doc")
        } else {
            vm.eval_ts(&js).expect("eval_ts")
        };
        match vm.word_to_jsval(out) {
            JsVal::Str(s) => s,
            other => format!("{other:?}"),
        }
    };

    let live1 = eval_parity(x1, true);
    let det1 = eval_parity(x1, false);
    let det2 = eval_parity(x2, false);
    let pfx_live = "true|true|false|true|true|true|true|true|true";
    let pfx_det = "false|false|false|true|true|true|true|true|true";
    assert!(live1.starts_with(pfx_live), "live1={live1}");
    assert!(det1.starts_with(pfx_det), "det1={det1}");
    assert_eq!(
        live1.split('|').skip(2).collect::<Vec<_>>(),
        det1.split('|').skip(2).collect::<Vec<_>>(),
        "live and detached must agree on all WebIDL ops except isConnected/root"
    );
    assert!(det1.contains(&format!(
        "/{x1}/|true|{x1:08x}|U_{x1:08x}|true|true|true|A_{x1:08x}|true|true"
    )));
    assert!(det2.contains(&format!(
        "/{x2}/|true|{x2:08x}|U_{x2:08x}|true|true|true|A_{x2:08x}|true|true"
    )));
    assert_ne!(det1, det2);

    let eval_reentrant = |seed: u64| -> String {
        let mut vm = RegVm::new(JsPolicy::default());
        vm.install_web_apis();
        let js = format!(
            "(() => {{\
               const detachedEl = document.createElement('div');\
               detachedEl.setAttribute('data-in', 'in_{seed:08x}');\
               const seen = {{ attr: '', title: '', text: '' }};\
               detachedEl.setAttribute('data-out', {{\
                 toString() {{\
                   seen.attr = detachedEl.getAttribute('data-in') || 'EMPTY';\
                   return seen.attr + '_attr';\
                 }}\
               }});\
               detachedEl.title = {{\
                 toString() {{\
                   seen.title = detachedEl.getAttribute('data-out') || 'EMPTY';\
                   return seen.title + '_title';\
                 }}\
               }};\
               detachedEl.textContent = {{\
                 toString() {{\
                   seen.text = detachedEl.getAttribute('data-in') || 'EMPTY';\
                   return seen.text + '_txt';\
                 }}\
               }};\
               return [\
                 seen.attr,\
                 detachedEl.getAttribute('data-out'),\
                 seen.title,\
                 detachedEl.title,\
                 seen.text,\
                 detachedEl.textContent\
               ].join('|');\
             }})()"
        );
        let out = vm.eval_ts(&js).expect("reentrant eval_ts");
        match vm.word_to_jsval(out) {
            JsVal::Str(s) => s,
            other => format!("{other:?}"),
        }
    };

    let re1 = eval_reentrant(x1);
    let re2 = eval_reentrant(x2);
    assert_eq!(
        re1,
        format!(
            "in_{x1:08x}|in_{x1:08x}_attr|in_{x1:08x}_attr|\
             in_{x1:08x}_attr_title|in_{x1:08x}|in_{x1:08x}_txt"
        )
    );
    assert_eq!(
        re2,
        format!(
            "in_{x2:08x}|in_{x2:08x}_attr|in_{x2:08x}_attr|\
             in_{x2:08x}_attr_title|in_{x2:08x}|in_{x2:08x}_txt"
        )
    );
    assert_ne!(re1, re2);
}

#[test]
fn law8_non_document_honest_undefined_tearoffs_counterfactual() {
    let mut rng = 0x5630_3032_3801_0808u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    let x2 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    assert_ne!(x1, x2);

    let run_case = |seed: u64, live_doc: bool| -> String {
        let mut vm = RegVm::new(JsPolicy::default());
        vm.install_web_apis();
        let mut doc = parse_html5(&format!(
            "<!doctype html><html><body><div id=\"h_{seed:08x}\"></div></body></html>"
        ));
        let js = format!(
            "(() => {{\
               const frag = document.createDocumentFragment();\
               const div = document.createElement('div');\
               const txt = document.createTextNode('t_{seed:08x}');\
               const cmt = document.createComment('c_{seed:08x}');\
               const sub = document.implementation.createHTMLDocument('s_{seed:08x}');\
               const dp = new DOMParser().parseFromString('<p>p_{seed:08x}</p>', 'text/html');\
               const createSafeFragment = (doc) => {{\
                 const list = ['article', 'section'];\
                 const safe = doc.createDocumentFragment();\
                 if (safe.createElement) {{\
                   for (let i = 0; i < list.length; i++) {{ safe.createElement(list[i]); }}\
                 }}\
                 return safe;\
               }};\
               const sFrag = createSafeFragment(document);\
               const el = document.createElement('article');\
               el.textContent = 'jq_{seed:08x}';\
               sFrag.appendChild(el);\
               return [\
                 frag.createElement === undefined,\
                 frag.createDocumentFragment === undefined,\
                 div.createElement === undefined,\
                 div.getElementById === undefined,\
                 txt.createElement === undefined,\
                 cmt.createElement === undefined,\
                 sub.setAttribute === undefined,\
                 typeof sub.createElement === 'function',\
                 typeof dp.createElement === 'function',\
                 typeof frag.getElementById === 'function',\
                 sFrag.querySelector('article').textContent\
               ].join('|');\
             }})()"
        );
        let out = if live_doc {
            vm.eval_ts_with_doc(&js, Some(&mut doc)).expect("live eval")
        } else {
            vm.eval_ts(&js).expect("detached eval")
        };
        match vm.word_to_jsval(out) {
            JsVal::Str(s) => s,
            other => format!("{other:?}"),
        }
    };

    let l1 = run_case(x1, true);
    let d1 = run_case(x1, false);
    let l2 = run_case(x2, true);
    let pfx = "true|true|true|true|true|true|true|true|true|true|";
    assert_eq!(l1, format!("{pfx}jq_{x1:08x}"));
    assert_eq!(d1, l1);
    assert_eq!(l2, format!("{pfx}jq_{x2:08x}"));
    assert_ne!(l1, l2);
}

#[test]
fn law9_template_content_owner_document_counterfactual() {
    let mut rng = 0x5630_3032_3801_0909u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    let x2 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut tab = BrowserTab::new(1024, 768);
        let html = format!(
            "<!doctype html><html><body>\
             <template id=\"parsed-tpl\"><span class=\"p\">P_{seed:08x}</span></template>\
             </body></html>"
        );
        tab.load_page("https://example.test/", &html, "", JsPolicy::default())
            .expect("load_page");
        let js = format!(
            "(() => {{\
               const checkTpl = (tpl, expectTag) => {{\
                 const c = tpl.content;\
                 const od = c.ownerDocument;\
                 const f = od.createDocumentFragment();\
                 const n = od.createElement('b');\
                 n.textContent = '{seed:08x}_' + expectTag;\
                 f.appendChild(n);\
                 return c.nodeType === 11 && od !== null && od.nodeType === 9\
                   && f.nodeType === 11 && f.firstChild.textContent;\
               }};\
               const tParsed = document.getElementById('parsed-tpl');\
               const tCreated = document.createElement('template');\
               const host = document.createElement('div');\
               host.innerHTML = '<template><i class=\"ih\">IH_{seed:08x}</i></template>';\
               const tInner = host.querySelector('template');\
               const tCloneDeep = tInner.cloneNode(true);\
               const tCloneShallow = tInner.cloneNode(false);\
               const dp = new DOMParser().parseFromString(\
                 '<template><u class=\"dp\">DP_{seed:08x}</u></template>', 'text/html'\
               );\
               const tDp = dp.querySelector('template');\
               const sub = document.implementation.createHTMLDocument('sub_{seed:08x}');\
               const tSubEl = sub.createElement('template');\
               sub.body.innerHTML = '<template><em>SI_{seed:08x}</em></template>';\
               const tSubInner = sub.body.querySelector('template');\
               return [\
                 checkTpl(tParsed, 'parsed'),\
                 checkTpl(tCreated, 'created'),\
                 checkTpl(tInner, 'inner'),\
                 checkTpl(tCloneDeep, 'cdeep'),\
                 checkTpl(tCloneShallow, 'cshal'),\
                 checkTpl(tDp, 'dp'),\
                 checkTpl(tSubEl, 'subel'),\
                 checkTpl(tSubInner, 'subin'),\
                 tInner.content.querySelector('.ih').textContent,\
                 tCloneDeep.content.querySelector('.ih').textContent,\
                 tCloneShallow.content.childNodes.length === 0,\
                 tDp.content.querySelector('.dp').textContent\
               ].join('|');\
             }})()"
        );
        eval_str(&mut tab, &js)
    };

    let r1 = run_case(x1);
    let r2 = run_case(x2);
    let expected = |s: u64| {
        format!(
            "{s:08x}_parsed|{s:08x}_created|{s:08x}_inner|{s:08x}_cdeep|\
             {s:08x}_cshal|{s:08x}_dp|{s:08x}_subel|{s:08x}_subin|\
             IH_{s:08x}|IH_{s:08x}|true|DP_{s:08x}"
        )
    };
    assert_eq!(r1, expected(x1));
    assert_eq!(r2, expected(x2));
    assert_ne!(r1, r2);
}
