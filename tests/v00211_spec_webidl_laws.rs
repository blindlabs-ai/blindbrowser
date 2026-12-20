//! Spec WebIDL compiled table & SplitMix64 counterfactual laws (`O_SPEC_WEBIDL`).

use blindbrowser::agent_dom::BrowserTab;
use blindbrowser::{JsPolicy, JsVal};

fn splitmix64_next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn new_tab() -> BrowserTab {
    let mut tab = BrowserTab::new(1280, 720);
    let pol = JsPolicy::browser_default();
    let html = "<!doctype html><html><body><div id='a'></div></body></html>";
    tab.load_page("https://wpt.test/", html, "", pol).expect("load html");
    tab
}

#[test]
fn unscopables_null_prototype_counterfactual_law() {
    let mut tab = new_tab();
    let mut rng = 0x51A7_2026_0211_0001u64;
    let ifaces = ["Document", "Element", "DocumentFragment", "DocumentType", "CharacterData"];
    for i in 0..ifaces.len() {
        let pick = (splitmix64_next(&mut rng) as usize + i) % ifaces.len();
        let iface = ifaces[pick];
        let key = format!("probe_{}", splitmix64_next(&mut rng) & 0xFFFF);
        let js = format!(
            r#"(() => {{
                const u = {iface}.prototype[Symbol.unscopables];
                const isNullProto = Object.getPrototypeOf(u) === null;
                const hasToString = ({key:?} in u) || ("toString" in u);
                return isNullProto && !hasToString;
            }})()"#
        );
        assert_eq!(tab.eval_zerojs(&js), Ok(JsVal::Bool(true)), "{iface} unscopables null proto");
    }
}

#[test]
fn ctor_arity_and_spread_counterfactual_law() {
    let mut tab = new_tab();
    let mut rng = 0x51A7_2026_0211_0002u64;
    let r1 = (splitmix64_next(&mut rng) & 0x0FFF_FFFF) as i32;
    let r2 = (splitmix64_next(&mut rng) & 0x0FFF_FFFF) as i32;
    assert_ne!(r1, r2);
    let js = format!(
        r#"(() => {{
            const eLen = Event.length;
            const tLen = Text.length;
            const ev1 = new CustomEvent("c", {{ detail: {r1}, bubbles: true }});
            const ev2 = new CustomEvent("c", {{ detail: {r2}, bubbles: false }});
            return JSON.stringify({{
                eLen, tLen,
                d1: ev1.detail, d2: ev2.detail,
                b1: ev1.bubbles, b2: ev2.bubbles
            }});
        }})()"#
    );
    let JsVal::Str(json) = tab.eval_zerojs(&js).expect("ctor spread") else {
        panic!("expected json");
    };
    assert!(json.contains("\"eLen\":1") && json.contains("\"tLen\":0"), "{json}");
    assert!(
        json.contains(&format!("\"d1\":{r1}")) && json.contains(&format!("\"d2\":{r2}")),
        "{json}"
    );
    assert!(json.contains("\"b1\":true") && json.contains("\"b2\":false"), "{json}");
}

#[test]
fn cdata_and_static_range_inheritance_law() {
    let mut tab = new_tab();
    let js = r#"(() => {
        const cdataOk = Object.getPrototypeOf(CDATASection.prototype) === Text.prototype;
        const srProto = Object.getPrototypeOf(StaticRange.prototype);
        const srOk = srProto !== AbstractRange.prototype
            ? Object.getPrototypeOf(srProto) === AbstractRange.prototype
            : true;
        return cdataOk && srOk;
    })()"#;
    assert_eq!(tab.eval_zerojs(js), Ok(JsVal::Bool(true)));
}

#[test]
fn abort_signal_static_and_node_remove_child_counterfactual_law() {
    let mut tab = new_tab();
    let mut rng = 0x51A7_2026_0211_0003u64;
    let r1 = (splitmix64_next(&mut rng) & 0x0FFF_FFFF) as i32;
    let r2 = (splitmix64_next(&mut rng) & 0x0FFF_FFFF) as i32;
    assert_ne!(r1, r2);
    let js = format!(
        r#"(() => {{
            const s1 = AbortSignal.abort({r1});
            const s2 = AbortSignal.abort({r2});
            const t1 = AbortSignal.timeout(50);
            const comb = AbortSignal.any([s1, t1]);
            const box = document.getElementById("a");
            const txt = document.createTextNode("cm-{r1}");
            box.appendChild(txt);
            const before = box.childNodes.length;
            const removed = box.removeChild(txt);
            const after = box.childNodes.length;
            return s1.aborted && s1.reason === {r1} && s2.reason === {r2}
                && s1.reason !== s2.reason && comb.aborted
                && removed === txt && before === 1 && after === 0;
        }})()"#
    );
    assert_eq!(tab.eval_zerojs(&js), Ok(JsVal::Bool(true)));
}

#[test]
fn webidl_check_receiver_global_vs_nonglobal_law() {
    let mut tab = new_tab();
    let js = r#"(() => {
        const gOk = Window.prototype.addEventListener !== undefined
            && (() => {{
                let caught = false;
                try {{
                    const d = Object.getOwnPropertyDescriptor(Event.prototype, "type");
                    d.get.call(null);
                }} catch (e) {{
                    caught = e instanceof TypeError;
                }}
                return caught;
            }})();
        let globOk = false;
        try {{
            const fn = EventTarget.prototype.addEventListener;
            fn.call(null, "test_ev", () => {{}});
            globOk = true;
        }} catch (_) {{
            globOk = false;
        }}
        return gOk && globOk;
    })()"#;
    assert_eq!(tab.eval_zerojs(js), Ok(JsVal::Bool(true)));
}

#[test]
fn nodelist_htmlcollection_and_abort_nonshadow_counterfactual_law() {
    let mut tab = new_tab();
    let mut rng = 0x51A7_2026_0211_0004u64;
    let id1 = format!("id_{}", splitmix64_next(&mut rng) & 0xFFFF);
    let id2 = format!("id_{}", splitmix64_next(&mut rng) & 0xFFFF);
    assert_ne!(id1, id2);
    let js = format!(
        r#"(() => {{
            const box = document.getElementById("a");
            const d1 = document.createElement("span");
            d1.id = "{id1}";
            const d2 = document.createElement("span");
            d2.id = "{id2}";
            box.appendChild(d1);
            box.appendChild(d2);
            const qsa = box.querySelectorAll("span");
            const col = box.children;
            const cnodes = box.childNodes;
            const colOk = (qsa instanceof NodeList) && (col instanceof HTMLCollection)
                && (cnodes instanceof NodeList)
                && qsa.length === 2 && qsa.item(0) === d1 && qsa.item(1) === d2
                && col.length === 2 && col.item(1) === d2
                && col.namedItem("{id1}") === d1 && col.namedItem("{id2}") === d2
                && col.namedItem("{id1}") !== col.namedItem("{id2}")
                && Array.from(col).length === 2
                && [...cnodes].length === 2
                && Object.getOwnPropertyDescriptor(qsa, "length") === undefined
                && Object.getOwnPropertyDescriptor(col, "length") === undefined
                && Object.prototype.toString.call(qsa) === "[object NodeList]"
                && Object.prototype.toString.call(col) === "[object HTMLCollection]";
            const ctrl = new AbortController();
            const sig = ctrl.signal;
            const abortOk = !Object.prototype.hasOwnProperty.call(ctrl, "signal")
                && !Object.prototype.hasOwnProperty.call(sig, "aborted")
                && !Object.prototype.hasOwnProperty.call(sig, "reason")
                && !Object.prototype.hasOwnProperty.call(sig, "onabort")
                && sig.aborted === false
                && !Object.prototype.hasOwnProperty.call(box.attributes, "length");
            return colOk && abortOk;
        }})()"#
    );
    assert_eq!(tab.eval_zerojs(&js), Ok(JsVal::Bool(true)));
}

#[test]
fn dom_idl_ext_ops_counterfactual_law() {
    let mut tab = new_tab();
    let mut rng = 0x51A7_2026_0211_0005u64;
    let a1 = format!("data-k{}", splitmix64_next(&mut rng) & 0xFFFF);
    let a2 = format!("data-k{}", splitmix64_next(&mut rng) & 0xFFFF);
    let v1 = format!("v{}", splitmix64_next(&mut rng) & 0xFFFF);
    let v2 = format!("v{}", splitmix64_next(&mut rng) & 0xFFFF);
    assert_ne!(a1, a2);
    assert_ne!(v1, v2);
    let js = format!(
        r#"(() => {{
            const box = document.getElementById("a");
            const attr1 = document.createAttribute("{a1}");
            attr1.value = "{v1}";
            const attr2 = document.createAttribute("{a2}");
            attr2.value = "{v2}";
            box.setAttributeNode(attr1);
            box.setAttributeNode(attr2);
            const g1 = box.getAttributeNode("{a1}");
            const g2 = box.getAttributeNode("{a2}");
            const attrOk = g1 !== null && g2 !== null
                && g1.value === "{v1}" && g2.value === "{v2}" && g1.value !== g2.value
                && box.removeAttributeNode(attr1) === attr1
                && box.getAttributeNode("{a1}") === null;
            const t1 = document.createTextNode("{v1}-");
            const t2 = document.createTextNode("{v2}");
            box.appendChild(t1);
            box.appendChild(t2);
            const wt = t1.wholeText;
            box.normalize();
            const normOk = wt === "{v1}-{v2}" && box.childNodes.length === 1
                && box.firstChild.data === "{v1}-{v2}";
            const s1 = document.createElement("b");
            const s2 = document.createElement("i");
            box.appendChild(s1);
            box.appendChild(s2);
            box.moveBefore(s2, s1);
            const moveOk = box.children[0] === s2 && box.children[1] === s1;
            const ni = document.createNodeIterator(box, NodeFilter.SHOW_ELEMENT);
            const n0 = ni.nextNode();
            const n1 = ni.nextNode();
            const niOk = n0 === box && n1 === s2
                && document.createNSResolver(box) === box;
            box.classList = "{v1} {v2}";
            const clsOk = box.className === "{v1} {v2}";
            const dtlEntriesOk = DOMTokenList.prototype.entries === Array.prototype.entries;
            const nlEntriesOk = NodeList.prototype.entries === Array.prototype.entries;
            const dtOk = document.doctype instanceof DocumentType;
            const cerOk = document.customElementRegistry instanceof CustomElementRegistry;
            const protoOk = clsOk && dtlEntriesOk && nlEntriesOk && dtOk && cerOk;
            return JSON.stringify({{ attrOk, normOk, moveOk, niOk, protoOk, clsOk, dtlEntriesOk, nlEntriesOk, dtOk, cerOk }});
        }})()"#
    );
    assert_eq!(
        tab.eval_zerojs(&js),
        Ok(JsVal::Str(
            r#"{"attrOk":true,"normOk":true,"moveOk":true,"niOk":true,"protoOk":true,"clsOk":true,"dtlEntriesOk":true,"nlEntriesOk":true,"dtOk":true,"cerOk":true}"#.to_string()
        ))
    );
}

#[test]
fn webidl_tearoff_ssot_counterfactual_law() {
    let mut tab = new_tab();
    let mut rng = 0x51A7_2026_0211_0006u64;
    let s1 = splitmix64_next(&mut rng) & 0xFFFF;
    let s2 = splitmix64_next(&mut rng) & 0xFFFF;
    assert_ne!(s1, s2);
    let js = format!(
        r#"(() => {{
            const el = document.getElementById("a");
            const txt = document.createTextNode("hi");
            const k1 = "nonexistent_{s1}";
            const k2 = "nonexistent_{s2}";
            const pos = typeof el.normalize === "function"
                && typeof document.createAttribute === "function"
                && typeof txt.splitText === "function"
                && typeof el.getAttributeNode === "function"
                && typeof document.append === "function"
                && el.insertBefore.length === 2
                && document.createAttribute.length === 1;
            const neg = typeof el[k1] === "undefined"
                && typeof el[k2] === "undefined"
                && typeof document[k1] === "undefined"
                && typeof txt[k2] === "undefined"
                && k1 !== k2;
            return pos && neg;
        }})()"#
    );
    assert_eq!(tab.eval_zerojs(&js), Ok(JsVal::Bool(true)));
}

#[test]
fn document_html_editing_ops_counterfactual_law() {
    let mut tab = new_tab();
    let mut rng = 0x51A7_2026_0211_0007u64;
    let s1 = format!("cmd_{}", splitmix64_next(&mut rng) & 0xFFFF);
    let s2 = format!("cmd_{}", splitmix64_next(&mut rng) & 0xFFFF);
    assert_ne!(s1, s2);
    let js = format!(
        r#"(() => {{
            const boolOps = [
                "execCommand",
                "queryCommandEnabled",
                "queryCommandIndeterm",
                "queryCommandState",
                "queryCommandSupported"
            ];
            const cmds = ["copy", "bold", "{s1}", "{s2}"];
            for (const op of boolOps) {{
                if (typeof document[op] !== "function" || document[op].length < 1) return false;
                if (typeof Document.prototype[op] !== "function") return false;
                for (const cmd of cmds) {{
                    if (document[op](cmd) !== false) return false;
                    if (Document.prototype[op].call(document, cmd) !== false) return false;
                }}
                let missingThrew = false;
                try {{ document[op](); }} catch (e) {{ missingThrew = e instanceof TypeError; }}
                if (!missingThrew) return false;
                let badRecvThrew = false;
                try {{ Document.prototype[op].call({{}}, "{s1}"); }} catch (e) {{ badRecvThrew = e instanceof TypeError; }}
                if (!badRecvThrew) return false;
            }}
            if (document.execCommand("copy", false, "{s1}") !== false) return false;
            if (typeof document.queryCommandValue !== "function" || document.queryCommandValue.length < 1) return false;
            if (document.queryCommandValue("{s1}") !== "") return false;
            if (Document.prototype.queryCommandValue.call(document, "{s2}") !== "") return false;
            return "{s1}" !== "{s2}" && document.getElementById("a") !== null;
        }})()"#
    );
    assert_eq!(tab.eval_zerojs(&js), Ok(JsVal::Bool(true)));
}

fn verify_singleton_proto_tearoff(seed: u64) -> (bool, f64, bool) {
    let mut tab = new_tab();
    let js = format!(
        r#"(() => {{
            const perf = globalThis.performance;
            const isFn = typeof perf.now === "function";
            const t = isFn ? perf.now.bind(perf)() : -1;
            const missUndef = typeof perf["no_{seed}"] === "undefined";
            return JSON.stringify([isFn, t, missUndef]);
        }})()"#
    );
    let JsVal::Str(json) = tab.eval_zerojs(&js).expect("verify_singleton_proto_tearoff") else {
        panic!("expected json");
    };
    let inner = json.trim_start_matches('[').trim_end_matches(']');
    let parts: Vec<&str> = inner.split(',').collect();
    let is_fn = parts.first().copied() == Some("true");
    let t = parts.get(1).and_then(|s| s.parse::<f64>().ok()).unwrap_or(-1.0);
    let miss_undef = parts.get(2).copied() == Some("true");
    (is_fn, t, miss_undef)
}

#[test]
fn webapi_singleton_proto_tearoff_counterfactual_law() {
    let mut rng = 0x51A7_2026_0211_0008u64;
    let s1 = splitmix64_next(&mut rng) & 0xFFFF;
    let s2 = splitmix64_next(&mut rng) & 0xFFFF;
    assert_ne!(s1, s2);
    let (is_fn1, t1, miss1) = verify_singleton_proto_tearoff(s1);
    let (is_fn2, t2, miss2) = verify_singleton_proto_tearoff(s2);
    assert!(is_fn1 && t1 >= 0.0 && miss1);
    assert!(is_fn2 && t2 >= 0.0 && miss2);

    let mut tab = new_tab();
    let js = format!(
        r#"(() => {{
            const perf = globalThis.performance;
            const nowFn = perf.now;
            const markFn = perf.mark;
            const measureFn = perf.measure;
            const byNameFn = perf.getEntriesByName;
            const byTypeFn = perf.getEntriesByType;
            const clearMarksFn = perf.clearMarks;
            const clearMeasuresFn = perf.clearMeasures;
            const allFns = [nowFn, markFn, measureFn, byNameFn, byTypeFn, clearMarksFn, clearMeasuresFn]
                .every((f) => typeof f === "function");
            const tBind = nowFn.bind(perf)();
            const tCall = nowFn.call(perf);
            perf.mark("m_{s1}");
            markFn.bind(perf)("m_{s2}");
            measureFn.bind(perf)("d_{s1}", "m_{s1}", "m_{s2}");
            const e1 = byNameFn.bind(perf)("m_{s1}");
            const e2 = byNameFn.bind(perf)("m_{s2}");
            const eMiss = byNameFn.bind(perf)("m_absent_{s1}");
            const marks = byTypeFn.bind(perf)("mark");
            const measures = byTypeFn.bind(perf)("measure");
            const beforeClear = e1.length === 1 && e1[0].name === "m_{s1}"
                && e2.length === 1 && e2[0].name === "m_{s2}"
                && eMiss.length === 0
                && marks.length >= 2 && measures.length >= 1;
            clearMarksFn.bind(perf)("m_{s1}");
            clearMeasuresFn.bind(perf)("d_{s1}");
            const afterClear = byNameFn.bind(perf)("m_{s1}").length === 0
                && byTypeFn.bind(perf)("measure").length === 0;
            const missUndef = typeof perf["missing_{s1}"] === "undefined"
                && typeof perf["missing_{s2}"] === "undefined"
                && typeof customElements.define === "function"
                && typeof customElements["missing_{s1}"] === "undefined";
            return allFns && tBind >= 0 && tCall >= 0 && beforeClear && afterClear && missUndef;
        }})()"#
    );
    assert_eq!(tab.eval_zerojs(&js), Ok(JsVal::Bool(true)));
}

#[test]
fn named_node_map_live_drain_and_mutation_counterfactual_law() {
    let mut tab = new_tab();
    let mut rng = 0x51A7_2026_0211_0009u64;
    let s1 = format!("v1_{}", splitmix64_next(&mut rng) & 0xFFFF);
    let s2 = format!("v2_{}", splitmix64_next(&mut rng) & 0xFFFF);
    assert_ne!(s1, s2);
    let js = format!(
        r#"(() => {{
            const el = document.createElement("div");
            el.setAttribute("id", "host");
            el.setAttribute("class", "cls");
            el.setAttribute("data-seed", "{s1}");
            const e = el.attributes;
            const descOk = Object.getOwnPropertyDescriptor(e, "length") === undefined
                && !Object.prototype.hasOwnProperty.call(e, "length");
            const drained = [];
            while (e.length) {{
                const prev = e[0];
                el.removeAttributeNode(prev);
                if (prev.ownerElement !== null) return false;
                if (e[0] === prev) return false;
                drained.push(prev.name);
            }}
            const drainOk = drained.join(",") === "id,class,data-seed"
                && e.length === 0 && e[0] === undefined && e.item(0) === null
                && Array.from(e).length === 0 && [...e].length === 0;
            el.setAttribute("data-a", "{s1}");
            el.setAttribute("data-b", "{s2}");
            const addOk = e.length === 2
                && e[0].name === "data-a" && e[0].value === "{s1}"
                && e[1].name === "data-b" && e[1].value === "{s2}"
                && e["data-a"].value === "{s1}" && e["data-b"].value === "{s2}"
                && e.item(1).value === "{s2}"
                && Array.from(e).length === 2 && [...e].length === 2;
            el.removeAttribute("data-a");
            const arrFrom = Array.from(e);
            const spread = [...e];
            const forOfNames = [];
            for (const a of e) {{
                forOfNames.push(a.name + ":" + a.value);
            }}
            const rmOk = e.length === 1
                && e[0].name === "data-b" && e[0].value === "{s2}"
                && e["data-b"].value === "{s2}" && e["data-a"] === undefined
                && e[1] === undefined
                && arrFrom.length === 1 && arrFrom[0].value === "{s2}"
                && spread.length === 1 && spread[0].name === "data-b"
                && forOfNames.join("|") === "data-b:{s2}";
            el.setAttribute("item", "{s1}");
            el.setAttribute("toString", "{s2}");
            el.setAttribute("getNamedItem", "{s1}");
            const noShadowOk = typeof e.item === "function"
                && typeof e.toString === "function"
                && typeof e.getNamedItem === "function"
                && e.getNamedItem("item").value === "{s1}"
                && e.getNamedItem("toString").value === "{s2}";
            return descOk && drainOk && addOk && rmOk && noShadowOk && "{s1}" !== "{s2}";
        }})()"#
    );
    assert_eq!(tab.eval_zerojs(&js), Ok(JsVal::Bool(true)));
}

fn verify_htmlcollection_named_item(seed: u64) -> (bool, bool, bool) {
    let mut tab = BrowserTab::new(1280, 720);
    let html = format!(
        r#"<!doctype html><html><body>
            <form id="fid_{seed}" name="fname_{seed}">
                <input id="inp_{seed}" name="iname_{seed}" type="text">
                <input type="image" id="imgin_{seed}">
            </form>
            <img id="im_{seed}" name="imgname_{seed}">
            <a id="lk_{seed}" href="/p_{seed}" name="an_{seed}">link</a>
            <embed id="em_{seed}" name="emname_{seed}">
            <script id="sc_{seed}">window.__ok_{seed}=1;</script>
        </body></html>"#
    );
    tab.load_page("https://wpt.test/col", &html, "", JsPolicy::browser_default())
        .expect("load html");
    let js = format!(
        r#"(() => {{
            const forms = document.forms;
            const isCol = (forms instanceof HTMLCollection) && !Array.isArray(forms);
            const f = forms[0];
            const byName = forms.namedItem("fname_{seed}") === f
                && forms.namedItem("fid_{seed}") === f
                && forms.namedItem("missing_{seed}") === null;
            const emptyNull = forms.namedItem("") === null;
            return JSON.stringify([isCol, byName, emptyNull]);
        }})()"#
    );
    let JsVal::Str(json) = tab.eval_zerojs(&js).expect("verify_htmlcollection_named_item") else {
        panic!("expected json");
    };
    let inner = json.trim_start_matches('[').trim_end_matches(']');
    let parts: Vec<&str> = inner.split(',').collect();
    (
        parts.first().copied() == Some("true"),
        parts.get(1).copied() == Some("true"),
        parts.get(2).copied() == Some("true"),
    )
}

#[test]
fn htmlcollection_ssot_named_item_and_nodelist_counterfactual_law() {
    let mut rng = 0x51A7_2026_0211_000Au64;
    let s1 = splitmix64_next(&mut rng) & 0xFFFF;
    let s2 = splitmix64_next(&mut rng) & 0xFFFF;
    assert_ne!(s1, s2);
    assert_eq!(verify_htmlcollection_named_item(s1), (true, true, true));
    assert_eq!(verify_htmlcollection_named_item(s2), (true, true, true));

    let mut tab = BrowserTab::new(1280, 720);
    let html = format!(
        r#"<!doctype html><html><body>
            <form id="fm_{s1}" name="fn_{s1}">
                <input id="in1_{s1}" name="n1_{s1}">
                <input type="image" id="im_skip_{s1}">
                <button id="btn_{s2}" name="b_{s2}">Go</button>
            </form>
            <img id="img_{s1}" name="imgn_{s1}">
            <a id="a1_{s1}" href="/h_{s1}" name="anc_{s1}">link</a>
            <embed id="emb_{s1}">
            <table id="tbl_{s1}">
                <thead><tr id="tr0_{s1}"><th id="th_{s1}">H</th></tr></thead>
                <tbody><tr id="tr1_{s1}"><td id="td_{s1}">D</td></tr></tbody>
            </table>
            <select id="sel_{s1}">
                <optgroup label="g"><option id="opt_{s1}">O</option></optgroup>
            </select>
            <script id="scr_{s1}">window.__c = 1;</script>
        </body></html>"#
    );
    tab.load_page("https://wpt.test/all_cols", &html, "", JsPolicy::browser_default())
        .expect("load all_cols");
    let js = format!(
        r#"(() => {{
            const docCols = [
                document.forms, document.images, document.scripts,
                document.links, document.anchors, document.embeds, document.plugins
            ];
            const docOk = docCols.every((c) => (c instanceof HTMLCollection) && !Array.isArray(c)
                && Array.from(c).length === c.length && [...c].length === c.length
                && c.namedItem("") === null)
                && docCols.slice(0, 5).every((c) => c.length >= 1 && c[0] === c.item(0));
            const fm = document.forms.namedItem("fn_{s1}");
            const els = fm.elements;
            const formOk = fm !== null && (els instanceof HTMLCollection)
                && els.length === 2
                && els.namedItem("n1_{s1}") === els[0]
                && els.namedItem("b_{s2}") === els[1]
                && els.namedItem("im_skip_{s1}") === null
                && els.namedItem("") === null
                && Array.from(els).length === 2 && [...els].length === 2;
            const tbl = document.getElementById("tbl_{s1}");
            const tr1 = document.getElementById("tr1_{s1}");
            const sel = document.getElementById("sel_{s1}");
            const structOk = (tbl.rows instanceof HTMLCollection) && tbl.rows.length === 2
                && tbl.rows.namedItem("tr0_{s1}") === tbl.rows[0]
                && tbl.rows.namedItem("") === null
                && (tr1.cells instanceof HTMLCollection) && tr1.cells.length === 1
                && tr1.cells.namedItem("td_{s1}") === tr1.cells[0]
                && (sel.options instanceof HTMLCollection) && sel.options.length === 1
                && sel.options.namedItem("opt_{s1}") === sel.options[0];
            const nd = new Document();
            const cs = document.currentScript;
            let iterSeen = 0;
            for (const f of document.forms) {{
                if (f === fm) iterSeen += 1;
            }}
            const nlOk = (document.childNodes instanceof NodeList)
                && (fm.childNodes instanceof NodeList)
                && (nd.childNodes instanceof NodeList) && (nd.children instanceof HTMLCollection)
                && (cs.childNodes instanceof NodeList) && (cs.children instanceof HTMLCollection)
                && (cs.querySelectorAll("x") instanceof NodeList)
                && iterSeen === 1;
            return docOk && formOk && structOk && nlOk;
        }})()"#
    );
    assert_eq!(tab.eval_zerojs(&js), Ok(JsVal::Bool(true)));
}

fn eval_beacon_probe(seed: u64) -> String {
    let mut tab = new_tab();
    let js = format!(
        r#"(() => {{
            const typesOk = typeof navigator.sendBeacon === "function"
                && typeof navigator.vibrate === "function"
                && typeof navigator.javaEnabled === "function"
                && typeof Navigator.prototype.sendBeacon === "function";
            const sibOk = navigator.vibrate({seed}) === false
                && navigator.vibrate([100, 50, 100]) === false
                && navigator.javaEnabled() === false;
            let brandErr = false;
            try {{
                Navigator.prototype.sendBeacon.call({{}}, "/b_{seed}");
            }} catch (e) {{
                brandErr = e instanceof TypeError;
            }}
            let missingErr = false;
            try {{
                navigator.sendBeacon();
            }} catch (e) {{
                missingErr = e instanceof TypeError;
            }}
            const badUrls = [
                "javascript:alert({seed})",
                "data:text/plain,{seed}",
                "ftp://example.test/{seed}",
                "file:///tmp/{seed}",
                "https://",
                "https://bad host.test/{seed}",
                "http://[::1"
            ];
            const badOk = badUrls.every((u) => {{
                try {{
                    navigator.sendBeacon(u, "x");
                    return false;
                }} catch (e) {{
                    return e instanceof TypeError;
                }}
            }});
            const usp = new URLSearchParams();
            usp.set("seed", "{seed}");
            const fd = new FormData();
            fd.append("s", "{seed}");
            const ab = new ArrayBuffer(8);
            const u8 = new Uint8Array([1, 2, 3, 4]);
            const blob = new Blob(["b_{seed}"]);
            const ok1 = navigator.sendBeacon("/rel_{seed}") === true;
            const ok2 = navigator.sendBeacon("http://example.test/p_{seed}", "txt_{seed}") === true;
            const ok3 = navigator.sendBeacon.bind(navigator)("https://example.test/b", u8) === true;
            const ok4 = Navigator.prototype.sendBeacon.call(navigator, "/ab", ab) === true;
            const ok5 = navigator.sendBeacon("/bl", blob) === true;
            const ok6 = navigator.sendBeacon("/usp", usp) === true;
            const ok7 = navigator.sendBeacon("/fd", fd) === true;
            const ok8 = navigator.sendBeacon("/nl", null) === true;
            const ok9 = navigator.sendBeacon("/un", undefined) === true;
            const overSingle = navigator.sendBeacon("/over", new Uint8Array(65537)) === false;
            return JSON.stringify({{
                seed: {seed},
                typesOk, sibOk, brandErr, missingErr, badOk,
                sendsOk: ok1 && ok2 && ok3 && ok4 && ok5 && ok6 && ok7 && ok8 && ok9,
                overSingle
            }});
        }})()"#
    );
    let JsVal::Str(out) = tab.eval_zerojs(&js).expect("beacon counterfactual probe") else {
        panic!("expected json string");
    };
    out
}

#[test]
fn navigator_send_beacon_and_siblings_counterfactual_law() {
    let mut rng = 0x51A7_2026_0211_0011u64;
    let s1 = splitmix64_next(&mut rng) & 0xFFFF;
    let s2 = splitmix64_next(&mut rng) & 0xFFFF;
    assert_ne!(s1, s2);
    let out1 = eval_beacon_probe(s1);
    let out2 = eval_beacon_probe(s2);
    assert_ne!(out1, out2);
    for out in [&out1, &out2] {
        assert!(out.contains("\"typesOk\":true"), "{out}");
        assert!(out.contains("\"sibOk\":true"), "{out}");
        assert!(out.contains("\"brandErr\":true"), "{out}");
        assert!(out.contains("\"missingErr\":true"), "{out}");
        assert!(out.contains("\"badOk\":true"), "{out}");
        assert!(out.contains("\"sendsOk\":true"), "{out}");
        assert!(out.contains("\"overSingle\":true"), "{out}");
    }

    let mut tab = new_tab();
    let quota_js = r#"(() => {
        const half = new Uint8Array(32768);
        const q1 = navigator.sendBeacon("/q1", half);
        const q2 = navigator.sendBeacon("/q2", half);
        const qOver = navigator.sendBeacon("/q3", new Uint8Array(1));
        const qZero = navigator.sendBeacon("/q4", null);
        return JSON.stringify([q1, q2, qOver, qZero]);
    })()"#;
    assert_eq!(
        tab.eval_zerojs(quota_js),
        Ok(JsVal::Str("[true,true,false,true]".to_string()))
    );
}
