//! H22 ShadowRoot / attachShadow WHATWG DOM Sec 4.8 & 4.9 laws:
//! - ShadowRoot inherits from DocumentFragment: nodeType === 11,
//!   nodeName === "#document-fragment", ownerDocument === document.
//! - React ownerDocument dispatch `(9 === n.nodeType ? n : n.ownerDocument)`
//!   resolves to document on both document and shadowRoot.
//! - Duplicate attachShadow (open or closed) and invalid shadow host tags throw
//!   DOMException with name === "NotSupportedError" and code === 9 (not TypeError).
//! - Invalid mode still throws TypeError per WebIDL enum conversion.
//! - shadowRoot.{host,mode,getElementById,querySelector,querySelectorAll,
//!   appendChild,innerHTML} and node.getRootNode() remain intact.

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

fn new_tab() -> BrowserTab {
    let mut tab = BrowserTab::new(1280, 720);
    let mut pol = JsPolicy::browser_default();
    pol.max_fuel = 10_000_000;
    pol.max_heap_objects = 32_768;
    tab.load_page(
        "https://wpt.test/h22-shadow-dom.html",
        "<!doctype html><html><body><div id=\"host\"></div><input id=\"bad\"></body></html>",
        "",
        pol.clone(),
    )
    .expect("load base html");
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
fn shadow_root_is_document_fragment_with_owner_document_law() {
    let mut rng = 0x22A5_1101_CAFE_B001u64;
    let tok_doc = rand_token(&mut rng, "dt");
    let tok_sr = rand_token(&mut rng, "st");
    let mut tab = new_tab();
    let script = format!(
        r#"
        var host = document.getElementById("host");
        var sr = host.attachShadow({{ mode: "open" }});
        var frag = document.createDocumentFragment();
        var docNt = document.nodeType;
        var srNt = sr.nodeType;
        var fragNt = frag.nodeType;
        var srName = sr.nodeName;
        var srOdEqDoc = (sr.ownerDocument === document);
        var srSelfDoc = (sr.ownerDocument === sr);
        var srOdNt = sr.ownerDocument.nodeType;
        function pickDoc(n) {{ return 9 === n.nodeType ? n : n.ownerDocument; }}
        var tnDoc = pickDoc(document).createTextNode("{tok_doc}");
        var tnSr = pickDoc(sr).createTextNode("{tok_sr}");
        var elSr = pickDoc(sr).createElement("span");
        elSr.id = "inner-el";
        elSr.className = "chip";
        elSr.appendChild(tnSr);
        sr.appendChild(elSr);
        var foundId = sr.getElementById("inner-el");
        var foundQs = sr.querySelector(".chip");
        var foundQsaLen = sr.querySelectorAll("span").length;
        var rootSame = (elSr.getRootNode() === sr);
        var rootComposed = (elSr.getRootNode({{ composed: true }}) === document);
        var hostOk = (sr.host === host);
        var modeOk = (sr.mode === "open");
        var html = sr.innerHTML;
        [
            docNt, srNt, fragNt, srName,
            srOdEqDoc, srSelfDoc, srOdNt,
            tnDoc.textContent, tnSr.textContent,
            foundId === elSr, foundQs === elSr, foundQsaLen,
            rootSame, rootComposed, hostOk, modeOk, html
        ].map(String).join("|")
        "#,
    );
    let out = eval_str(&mut tab, &script);
    let p: Vec<&str> = out.split('|').collect();
    assert_eq!(p.len(), 17, "unexpected output: {out}");
    assert_eq!(p[0], "9", "document.nodeType must remain 9");
    assert_eq!(p[1], "11", "ShadowRoot.nodeType must be 11");
    assert_ne!(p[1], p[0], "ShadowRoot.nodeType must differ from DOCUMENT_NODE");
    assert_eq!(p[2], "11", "DocumentFragment.nodeType must be 11");
    assert_eq!(p[3], "#document-fragment");
    assert_eq!(p[4], "true", "shadowRoot.ownerDocument must equal document");
    assert_eq!(p[5], "false", "shadowRoot.ownerDocument must not equal self");
    assert_eq!(p[6], "9");
    assert_eq!(p[7], tok_doc);
    assert_eq!(p[8], tok_sr);
    assert_ne!(p[7], p[8], "counterfactual text nodes must differ");
    assert_eq!(p[9], "true", "shadowRoot.getElementById failed");
    assert_eq!(p[10], "true", "shadowRoot.querySelector failed");
    assert_eq!(p[11], "1", "shadowRoot.querySelectorAll failed");
    assert_eq!(p[12], "true", "getRootNode() inside shadow must return shadowRoot");
    assert_eq!(p[13], "true", "getRootNode({{composed:true}}) must return document");
    assert_eq!(p[14], "true", "shadowRoot.host must equal host");
    assert_eq!(p[15], "true", "shadowRoot.mode must equal open");
    assert!(p[16].contains(&tok_sr), "shadowRoot.innerHTML missing token: {}", p[16]);
}

#[test]
fn attach_shadow_not_supported_error_and_react_shadow_reuse_law() {
    let mut rng = 0x22A5_1102_DEAD_C0DEu64;
    let payload = rand_token(&mut rng, "rs");
    let mut tab = new_tab();
    let script = format!(
        r#"
        var host = document.getElementById("host");
        var first = host.attachShadow({{ mode: "open" }});
        var dupName = "", dupCode = -1, dupMsg = "";
        var recovered = null;
        try {{
            host.attachShadow({{ mode: "open" }});
        }} catch (e) {{
            dupName = e && e.name ? e.name : "";
            dupCode = e && typeof e.code === "number" ? e.code : -1;
            dupMsg = e && e.message ? e.message : "";
            if (e && e.name === "NotSupportedError") {{
                recovered = host.shadowRoot;
            }}
        }}
        var target = recovered;
        var el = (9 === target.nodeType ? target : target.ownerDocument).createElement("p");
        el.textContent = "{payload}";
        target.appendChild(el);

        var closedHost = document.createElement("section");
        document.body.appendChild(closedHost);
        var closedSr = closedHost.attachShadow({{ mode: "closed" }});
        var closedDupName = "";
        try {{
            closedHost.attachShadow({{ mode: "open" }});
        }} catch (e) {{
            closedDupName = e && e.name ? e.name : "";
        }}

        var bad = document.getElementById("bad");
        var badName = "", badCode = -1;
        try {{
            bad.attachShadow({{ mode: "open" }});
        }} catch (e) {{
            badName = e && e.name ? e.name : "";
            badCode = e && typeof e.code === "number" ? e.code : -1;
        }}

        var modeHost = document.createElement("article");
        var modeErrName = "";
        try {{
            modeHost.attachShadow({{ mode: "invalid" }});
        }} catch (e) {{
            modeErrName = e && e.name ? e.name : "";
        }}

        var fresh = document.createElement("div");
        [
            dupName, dupCode, dupMsg.length > 0,
            recovered === first, recovered.textContent, fresh.textContent,
            closedSr.nodeType, closedSr.mode, closedDupName,
            badName, badCode, modeErrName
        ].map(String).join("|")
        "#,
    );
    let out = eval_str(&mut tab, &script);
    let p: Vec<&str> = out.split('|').collect();
    assert_eq!(p.len(), 12, "unexpected output: {out}");
    assert_eq!(p[0], "NotSupportedError");
    assert_ne!(p[0], "TypeError", "duplicate attachShadow must not throw TypeError");
    assert_eq!(p[1], "9", "DOMException.NOT_SUPPORTED_ERR code must be 9");
    assert_eq!(p[2], "true");
    assert_eq!(p[3], "true", "react-shadow recovery must reuse original shadowRoot");
    assert_eq!(p[4], payload);
    assert_ne!(p[4], p[5], "attached shadow must differ from unattached element");
    assert_eq!(p[6], "11", "closed shadowRoot.nodeType must be 11");
    assert_eq!(p[7], "closed");
    assert_eq!(p[8], "NotSupportedError", "duplicate on closed host must throw NotSupportedError");
    assert_eq!(p[9], "NotSupportedError", "invalid host tag must throw NotSupportedError");
    assert_ne!(p[9], "TypeError");
    assert_eq!(p[10], "9");
    assert_eq!(p[11], "TypeError", "invalid mode must remain TypeError");
}

#[test]
fn shadow_inner_html_and_tree_walker_fragment_law() {
    let mut rng = 0x22A5_1103_BEEF_9999u64;
    let tok = rand_token(&mut rng, "tw");
    let mut tab = new_tab();
    let script = format!(
        r#"
        var host = document.getElementById("host");
        var sr = host.attachShadow({{ mode: "open" }});
        sr.innerHTML = "<div id=\"wrap\"><b class=\"hi\">{tok}</b></div>";
        var hit = sr.getElementById("wrap");
        var bold = sr.querySelector(".hi");
        var tw = document.createTreeWalker(sr, 0x400);
        var twNode = tw.currentNode;
        var docNt = document.nodeType;
        var emptyHost = document.createElement("div");
        [
            Boolean(hit), bold ? bold.textContent : "",
            twNode === sr, twNode.nodeType, docNt,
            sr.innerHTML, emptyHost.innerHTML
        ].map(String).join("|")
        "#,
    );
    let out = eval_str(&mut tab, &script);
    let p: Vec<&str> = out.split('|').collect();
    assert_eq!(p.len(), 7, "unexpected output: {out}");
    assert_eq!(p[0], "true");
    assert_eq!(p[1], tok);
    assert_eq!(p[2], "true");
    assert_eq!(p[3], "11");
    assert_ne!(p[3], p[4]);
    assert!(p[5].contains(&tok), "innerHTML missing token: {}", p[5]);
    assert_ne!(p[5], p[6], "populated shadowRoot must differ from empty div");
}

#[test]
fn shadow_root_rejects_append_child_without_stealing_children() {
    let mut rng = 0x22A5_1104_1234_5678u64;
    let tok = rand_token(&mut rng, "keep");
    let mut tab = new_tab();
    let script = format!(
        r#"
        var host = document.getElementById("host");
        var sr = host.attachShadow({{ mode: "open" }});
        var child = document.createElement("span");
        child.textContent = "{tok}";
        sr.appendChild(child);
        var threw = false;
        try {{
            host.appendChild(sr);
        }} catch (e) {{
            threw = true;
        }}
        var srCount = sr.childNodes.length;
        var hostCount = host.childNodes.length;
        [threw, srCount, hostCount, sr.textContent, host.textContent].map(String).join("|")
        "#,
    );
    let out = eval_str(&mut tab, &script);
    let p: Vec<&str> = out.split('|').collect();
    assert_eq!(p.len(), 5, "unexpected output: {out}");
    assert_eq!(p[0], "true", "appendChild(shadowRoot) must throw");
    assert_eq!(p[1], "1", "shadowRoot child must remain intact");
    assert_eq!(p[2], "0", "host must not steal shadowRoot child");
    assert_eq!(p[3], tok);
    assert_ne!(p[3], p[4]);
}

#[test]
fn shadow_tree_walker_what_to_show_and_namespace_lookup_laws() {
    let mut rng = 0x22A5_1105_F00D_CAFEu64;
    let ns_uri = format!("https://example.test/{}", rand_token(&mut rng, "ns"));
    let mut tab = new_tab();
    let script = format!(
        r#"
        var host = document.getElementById("host");
        var sr = host.attachShadow({{ mode: "open" }});
        var child = document.createElement("div");
        child.setAttribute("xmlns", "{ns_uri}");
        child.setAttribute("xmlns:p", "{ns_uri}");
        sr.appendChild(child);

        var niFrag = document.createNodeIterator(sr, 0x400);
        var niText = document.createNodeIterator(sr, 0x4);
        var hitFrag = niFrag.nextNode();
        var hitText = niText.nextNode();

        var twPrev = document.createTreeWalker(sr, 0x400);
        twPrev.currentNode = child;
        var prevHit = twPrev.previousNode();

        var frag = document.createDocumentFragment();
        var fchild = document.createElement("span");
        fchild.setAttribute("xmlns", "{ns_uri}");
        fchild.setAttribute("xmlns:p", "{ns_uri}");
        frag.appendChild(fchild);

        [
            hitFrag === sr,
            hitText === sr,
            prevHit === null,
            sr.lookupNamespaceURI(null),
            sr.lookupNamespaceURI("p"),
            sr.lookupPrefix("{ns_uri}"),
            child.lookupNamespaceURI(null),
            child.lookupNamespaceURI("p"),
            child.lookupPrefix("{ns_uri}"),
            frag.lookupNamespaceURI(null),
            frag.lookupPrefix("{ns_uri}"),
            fchild.lookupNamespaceURI(null)
        ].map(String).join("|")
        "#,
    );
    let out = eval_str(&mut tab, &script);
    let p: Vec<&str> = out.split('|').collect();
    assert_eq!(p.len(), 12, "unexpected output: {out}");
    assert_eq!(p[0], "true", "NodeIterator(SHOW_DOCUMENT_FRAGMENT) must match ShadowRoot");
    assert_eq!(p[1], "false", "NodeIterator(SHOW_TEXT) must NOT match ShadowRoot");
    assert_ne!(p[0], p[1], "SHOW_DOCUMENT_FRAGMENT vs SHOW_TEXT counterfactual must differ");
    assert_eq!(p[2], "true", "TreeWalker.previousNode stops at root");
    assert_eq!(p[3], "null", "ShadowRoot.lookupNamespaceURI(null) must be null");
    assert_eq!(p[4], "null", "ShadowRoot.lookupNamespaceURI('p') must be null");
    assert_eq!(p[5], "null", "ShadowRoot.lookupPrefix must be null");
    assert_eq!(
        p[6], "http://www.w3.org/1999/xhtml",
        "HTML child default namespace lookup must return XHTML NS"
    );
    assert_eq!(p[7], ns_uri, "child prefixed namespace lookup must succeed");
    assert_eq!(p[8], "p", "child prefix lookup must return p");
    assert_ne!(p[3], p[6], "ShadowRoot must differ from its child element NS lookup");
    assert_ne!(p[4], p[7], "ShadowRoot prefixed NS must differ from child element");
    assert_ne!(p[5], p[8], "ShadowRoot lookupPrefix must differ from child element");
    assert_eq!(p[9], "null", "DocumentFragment.lookupNamespaceURI(null) must be null");
    assert_eq!(p[10], "null", "DocumentFragment.lookupPrefix must be null");
    assert_eq!(
        p[11], "http://www.w3.org/1999/xhtml",
        "DocumentFragment HTML child default NS lookup must return XHTML NS"
    );
}
