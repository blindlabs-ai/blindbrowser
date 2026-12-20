//! H22b Wave 2 laws:
//! - O(1)-amortized tree-order NodeIterator cursor (no per-step preorder Vec rebuild).
//! - WHATWG DOM Sec 6.1 semantics: referenceNode, pointerBeforeReferenceNode,
//!   mid-stream direction flips (next -> prev -> next), whatToShow masks,
//!   custom NodeFilter callback/object (FILTER_REJECT == FILTER_SKIP descent),
//!   re-entrancy InvalidStateError, ShadowRoot roots, detached reference fallback.
//! - 1,500-node DOM full NodeIterator sweep completes in < 50 ms.
//! - IntersectionObserver empty fast-exit returns 0 when unregistered while
//!   preserving exact delivery when >= 1 observer is registered.

use blindbrowser::agent_dom::BrowserTab;
use blindbrowser::{JsPolicy, JsVal};
use std::time::Instant;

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

fn new_tab(html: &str) -> BrowserTab {
    let mut tab = BrowserTab::new(1280, 720);
    let mut pol = JsPolicy::browser_default();
    pol.max_fuel = 50_000_000;
    pol.max_heap_objects = 131_072;
    tab.load_page("https://wpt.test/h22b-iter-obs.html", html, "", pol.clone())
        .expect("load html");
    tab.vm_mut().policy = pol;
    tab
}

fn eval_str(tab: &mut BrowserTab, src: &str) -> String {
    match tab.eval_zerojs(src) {
        Ok(JsVal::Str(s)) => s,
        other => panic!("expected string from script, got {other:?}"),
    }
}

fn build_random_tree_js(seed: &mut u64, total_nodes: usize) -> (String, usize) {
    let mut js = String::from(
        "var root = document.getElementById('root');\n\
         var pool = [root];\n\
         var tagMap = ['div', 'span', 'p', 'section', 'li'];\n",
    );
    let mut elem_count = 1usize;
    for i in 0..total_nodes {
        let r = splitmix64(seed);
        let parent_idx = (r as usize) % elem_count;
        let kind = (r >> 16) % 10;
        let label = format!("n{i}_{:04x}", (r >> 32) as u16);
        if kind < 6 {
            let tag_idx = ((r >> 24) as usize) % 5;
            js.push_str(&format!(
                "var e{i} = document.createElement(tagMap[{tag_idx}]);\n\
                 e{i}.id = '{label}';\n\
                 pool[{parent_idx}].appendChild(e{i});\n\
                 pool.push(e{i});\n"
            ));
            elem_count += 1;
        } else if kind < 8 {
            js.push_str(&format!(
                "var t{i} = document.createTextNode('txt:{label}');\n\
                 pool[{parent_idx}].appendChild(t{i});\n"
            ));
        } else {
            js.push_str(&format!(
                "var c{i} = document.createComment('cmt:{label}');\n\
                 pool[{parent_idx}].appendChild(c{i});\n"
            ));
        }
    }
    (js, elem_count)
}

#[test]
fn node_iterator_random_trees_match_reference_dfs_and_masks() {
    let mut rng = 0x4832_3242_CAFE_0001u64;
    for trial in 0..4u64 {
        let n_nodes = 28 + ((splitmix64(&mut rng) as usize) % 16);
        let (build_js, _elems) = build_random_tree_js(&mut rng, n_nodes);
        let mut tab = new_tab(
            "<!doctype html><html><body><div id=\"root\"></div></body></html>",
        );
        let script = format!(
            r#"
            {build_js}
            function keyOf(n) {{
                if (!n) return "null";
                if (n.nodeType === 1) return "E:" + n.id;
                if (n.nodeType === 3) return "T:" + n.textContent;
                if (n.nodeType === 8) return "C:" + n.textContent;
                return "O:" + n.nodeType;
            }}
            function refDfs(node, out) {{
                out.push(node);
                var kids = node.childNodes;
                for (var i = 0; i < kids.length; i++) {{
                    refDfs(kids[i], out);
                }}
            }}
            var refAll = [];
            refDfs(root, refAll);
            var refAllKeys = refAll.map(keyOf).join(",");
            var refRevKeys = refAll.slice().reverse().map(keyOf).join(",");
            var refElemKeys = refAll.filter(function(n) {{ return n.nodeType === 1; }}).map(keyOf).join(",");
            var refTextKeys = refAll.filter(function(n) {{ return n.nodeType === 3; }}).map(keyOf).join(",");
            var refCmtKeys = refAll.filter(function(n) {{ return n.nodeType === 8; }}).map(keyOf).join(",");

            var itAll = document.createNodeIterator(root, 0xFFFFFFFF, null);
            var beforePrev = itAll.previousNode();
            var refAfterNull = keyOf(itAll.referenceNode);
            var ptrAfterNull = String(itAll.pointerBeforeReferenceNode);

            var fwd = [];
            var cur;
            while ((cur = itAll.nextNode()) !== null) {{
                fwd.push(keyOf(cur));
            }}
            var endRef = keyOf(itAll.referenceNode);
            var endPtr = String(itAll.pointerBeforeReferenceNode);
            var rev = [];
            while ((cur = itAll.previousNode()) !== null) {{
                rev.push(keyOf(cur));
            }}
            var startRef = keyOf(itAll.referenceNode);
            var startPtr = String(itAll.pointerBeforeReferenceNode);

            var itElem = document.createNodeIterator(root, 1, null);
            var elems = [];
            while ((cur = itElem.nextNode()) !== null) elems.push(keyOf(cur));

            var itText = document.createNodeIterator(root, 4, null);
            var texts = [];
            while ((cur = itText.nextNode()) !== null) texts.push(keyOf(cur));

            var itCmt = document.createNodeIterator(root, 128, null);
            var cmts = [];
            while ((cur = itCmt.nextNode()) !== null) cmts.push(keyOf(cur));

            var okAll = (fwd.join(",") === refAllKeys) && (rev.join(",") === refRevKeys);
            var okMasks = (elems.join(",") === refElemKeys)
                && (texts.join(",") === refTextKeys)
                && (cmts.join(",") === refCmtKeys);
            var okBounds = (beforePrev === null)
                && (refAfterNull === "E:root")
                && (ptrAfterNull === "true")
                && (endPtr === "false")
                && (endRef === keyOf(refAll[refAll.length - 1]))
                && (startPtr === "true")
                && (startRef === "E:root");

            okAll + "|" + okMasks + "|" + okBounds + "|"
                + elems.join(",") + "|" + texts.join(",") + "|" + cmts.join(",");
            "#
        );
        let out = eval_str(&mut tab, &script);
        let parts: Vec<&str> = out.split('|').collect();
        assert_eq!(parts[0], "true", "trial {trial}: fwd/rev DFS mismatch");
        assert_eq!(parts[1], "true", "trial {trial}: whatToShow mask mismatch");
        assert_eq!(parts[2], "true", "trial {trial}: boundary/pointer mismatch");
        assert_ne!(parts[3], parts[4], "trial {trial}: SHOW_ELEMENT vs SHOW_TEXT");
        assert_ne!(parts[3], parts[5], "trial {trial}: SHOW_ELEMENT vs SHOW_COMMENT");
    }
}

#[test]
fn node_iterator_direction_flips_filters_shadow_and_detach() {
    let mut rng = 0x4832_3242_BEEF_7702u64;
    let tok = format!("{:08x}", splitmix64(&mut rng) as u32);
    let mut tab = new_tab(
        "<!doctype html><html><body>\
         <div id=\"root\">\
           <div id=\"a\"><span id=\"a1\">hi</span><span id=\"a2\"></span></div>\
           <div id=\"b\"><b id=\"b1\"></b></div>\
         </div>\
         <div id=\"host\"></div>\
         </body></html>",
    );
    let script = format!(
        r##"
        function idOf(n) {{ return n ? (n.id || n.textContent || ("#" + n.nodeType)) : "null"; }}
        var root = document.getElementById("root");
        var it = document.createNodeIterator(root, 1, null);
        var seq = [];
        seq.push(idOf(it.nextNode()) + ":" + it.pointerBeforeReferenceNode);
        seq.push(idOf(it.nextNode()) + ":" + it.pointerBeforeReferenceNode);
        seq.push(idOf(it.nextNode()) + ":" + it.pointerBeforeReferenceNode);
        seq.push(idOf(it.previousNode()) + ":" + it.pointerBeforeReferenceNode);
        seq.push(idOf(it.previousNode()) + ":" + it.pointerBeforeReferenceNode);
        seq.push(idOf(it.nextNode()) + ":" + it.pointerBeforeReferenceNode);
        seq.push(idOf(it.nextNode()) + ":" + it.pointerBeforeReferenceNode);
        seq.push(idOf(it.nextNode()) + ":" + it.pointerBeforeReferenceNode);
        seq.push(idOf(it.nextNode()) + ":" + it.pointerBeforeReferenceNode);
        seq.push(idOf(it.nextNode()) + ":" + it.pointerBeforeReferenceNode);
        seq.push(idOf(it.nextNode()) + ":" + it.pointerBeforeReferenceNode);

        var rejSeen = [];
        var itRej = document.createNodeIterator(root, 1, {{
            acceptNode: function(n) {{
                if (n.id === "a") return 2;
                return 1;
            }}
        }});
        var x;
        while ((x = itRej.nextNode()) !== null) rejSeen.push(idOf(x));

        var fnSeen = [];
        var itFn = document.createNodeIterator(root, 1, function(n) {{
            return (n.id === "a2" || n.id === "b") ? 3 : 1;
        }});
        while ((x = itFn.nextNode()) !== null) fnSeen.push(idOf(x));

        var reentName = "";
        var itReent;
        itReent = document.createNodeIterator(root, 1, function() {{
            try {{
                itReent.nextNode();
            }} catch (e) {{
                reentName = e.name;
            }}
            return 1;
        }});
        itReent.nextNode();

        var host = document.getElementById("host");
        var sr = host.attachShadow({{ mode: "open" }});
        var s1 = document.createElement("div");
        s1.id = "s1_{tok}";
        var s2 = document.createElement("span");
        s2.id = "s2_{tok}";
        s1.appendChild(s2);
        sr.appendChild(s1);
        var itSr = document.createNodeIterator(sr, 1, null);
        var srIds = [];
        while ((x = itSr.nextNode()) !== null) srIds.push(idOf(x));

        var itDet = document.createNodeIterator(root, 1, null);
        var d0 = idOf(itDet.nextNode());
        var d1 = idOf(itDet.nextNode());
        var d2 = idOf(itDet.nextNode());
        var a1El = document.getElementById("a1");
        a1El.parentNode.removeChild(a1El);
        var afterDet = [];
        while ((x = itDet.nextNode()) !== null) afterDet.push(idOf(x));

        seq.join(",") + "|" + rejSeen.join(",") + "|" + fnSeen.join(",")
            + "|" + reentName + "|" + srIds.join(",") + "|"
            + d0 + "," + d1 + "," + d2 + "->" + afterDet.join(",");
        "##
    );
    let out = eval_str(&mut tab, &script);
    let p: Vec<&str> = out.split('|').collect();
    assert_eq!(
        p[0],
        "root:false,a:false,a1:false,a1:true,a:true,a:false,a1:false,a2:false,b:false,b1:false,null:false"
    );
    assert_eq!(p[1], "root,a1,a2,b,b1");
    assert_eq!(p[2], "root,a,a1,b1");
    assert_ne!(p[1], p[2], "different NodeFilter callbacks must differ");
    assert_eq!(p[3], "InvalidStateError");
    assert_eq!(p[4], format!("s1_{tok},s2_{tok}"));
    assert_eq!(p[5], "root,a,a1->a,a2,b,b1");
}

#[test]
fn node_iterator_1500_nodes_linear_speed_law() {
    let mut rng = 0x4832_3242_5EED_0003u64;
    let mut tab = new_tab("<!doctype html><html><body><div id=\"root\"></div></body></html>");
    let mut build_js = String::from(
        "var root = document.getElementById('root');\n\
         var frag = document.createDocumentFragment();\n\
         var branches = [];\n\
         for (var b = 0; b < 50; b++) {\n\
             var sec = document.createElement('section');\n\
             branches.push(sec);\n\
             frag.appendChild(sec);\n\
         }\n",
    );
    for i in 0..1450usize {
        let b = (splitmix64(&mut rng) as usize) % 50;
        build_js.push_str(&format!(
            "var n{i} = document.createElement('div');\n\
             branches[{b}].appendChild(n{i});\n"
        ));
    }
    build_js.push_str("root.appendChild(frag);\n");
    tab.eval_zerojs(&build_js).expect("build 1500-node DOM");

    let start = Instant::now();
    let counts = eval_str(
        &mut tab,
        r#"
        var it = document.createNodeIterator(document.getElementById('root'), 1, null);
        var fwd = 0;
        while (it.nextNode() !== null) fwd++;
        var rev = 0;
        while (it.previousNode() !== null) rev++;
        fwd + "," + rev;
        "#,
    );
    let elapsed = start.elapsed();
    assert_eq!(counts, "1501,1501", "must visit root + 50 sections + 1450 divs");
    assert!(
        elapsed.as_millis() < 50,
        "1500-node NodeIterator sweep took {} ms (must be < 50 ms)",
        elapsed.as_millis()
    );
    println!("H22B_NODE_ITERATOR_1500_SWEEP_MS={:.2}", elapsed.as_secs_f64() * 1000.0);
}

#[test]
fn intersection_observer_empty_fast_exit_vs_registered_law() {
    let mut rng = 0x4832_3242_0B50_0004u64;
    let tok = format!("{:08x}", splitmix64(&mut rng) as u32);
    let mut tab = new_tab(&format!(
        "<!doctype html><html><body>\
         <div id=\"vis_{tok}\" style=\"position:absolute;left:10px;top:10px;width:120px;height:80px;\">v</div>\
         <div id=\"off_{tok}\" style=\"position:absolute;left:5000px;top:5000px;width:40px;height:40px;\">o</div>\
         </body></html>"
    ));
    let unreg_delivered = tab.deliver_intersection_observers();
    assert_eq!(unreg_delivered, 0, "unregistered must fast-exit with 0");

    tab.eval_zerojs(&format!(
        r#"
        var ioLog = [];
        var io = new IntersectionObserver(function(entries) {{
            for (var i = 0; i < entries.length; i++) {{
                ioLog.push(entries[i].target.id + ":" + entries[i].isIntersecting);
            }}
        }});
        io.observe(document.getElementById("vis_{tok}"));
        io.observe(document.getElementById("off_{tok}"));
        "#
    ))
    .expect("register IntersectionObserver");
    let reg_delivered = tab.deliver_intersection_observers();
    assert_ne!(
        unreg_delivered, reg_delivered,
        "registered observer must deliver entries vs 0 fast-exit"
    );
    assert_eq!(reg_delivered, 2);
    let log = eval_str(&mut tab, "ioLog.join(',');");
    assert_eq!(log, format!("vis_{tok}:true,off_{tok}:false"));
}
