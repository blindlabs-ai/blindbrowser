//! H22f Foreign-content namespace preservation laws across DOMParser (HTML5 & XML),
//! ParsedItem::Elem, populate_subdoc_node, importNode, adoptNode, and cloneNode.
//! Pure 7-bit ASCII, SplitMix64 counterfactual assertions.

use blindbrowser::agent_dom::BrowserTab;
use blindbrowser::{JsPolicy, JsVal};

const SPLITMIX_GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;
const SPLITMIX_MUL1: u64 = 0xBF58_476D_1CE4_E5B9;
const SPLITMIX_MUL2: u64 = 0x94D0_49BB_1331_11EB;

const XHTML_NS: &str = "http://www.w3.org/1999/xhtml";
const SVG_NS: &str = "http://www.w3.org/2000/svg";
const MATHML_NS: &str = "http://www.w3.org/1998/Math/MathML";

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
    tab.load_page("https://wpt.test/h22f-subdoc-ns.html", html, "", pol.clone())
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
fn html_domparser_preserves_svg_mathml_and_foreign_object_integration_points() {
    let mut rng = 0x22F1_A001_CAFE_BEEFu64;
    let label = rand_token(&mut rng, "lbl");
    let math_sym = rand_token(&mut rng, "m");
    let box_w = 100 + (splitmix64(&mut rng) % 200);
    let box_h = 40 + (splitmix64(&mut rng) % 80);
    let other_label = rand_token(&mut rng, "alt");
    assert_ne!(label, other_label);

    let sub_html = format!(
        "<div>\
           <svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {box_w} {box_h}\" width=\"{box_w}\" height=\"{box_h}\">\
             <defs><linearGradient id=\"g1\"></linearGradient></defs>\
             <rect width=\"{box_w}\" height=\"{box_h}\"></rect>\
             <foreignObject x=\"4\" y=\"4\" width=\"{box_w}\" height=\"{box_h}\">\
               <span class=\"nodeLabel\">{label}</span>\
             </foreignObject>\
           </svg>\
           <math><mi>{math_sym}</mi></math>\
         </div>"
    );

    let mut tab = new_tab_with_html("<!doctype html><html><body></body></html>");
    let script = format!(
        r#"(() => {{
            const sub = (new DOMParser()).parseFromString('{sub_html}', 'text/html');
            const div = sub.getElementsByTagName('div')[0];
            const svg = sub.getElementsByTagName('svg')[0];
            const grad = sub.getElementsByTagName('linearGradient')[0];
            const rect = sub.getElementsByTagName('rect')[0];
            const fo = sub.getElementsByTagName('foreignObject')[0];
            const span = sub.getElementsByTagName('span')[0];
            const math = sub.getElementsByTagName('math')[0];
            const mi = sub.getElementsByTagName('mi')[0];
            const vbAttr = svg.getAttribute('viewBox') || '';
            const hasExactVb = Array.prototype.some.call(svg.attributes, a => a.name === 'viewBox');
            return [
                div.namespaceURI, div.tagName,
                svg.namespaceURI, svg.tagName, svg.localName,
                grad.namespaceURI, grad.tagName,
                rect.namespaceURI, rect.tagName,
                fo.namespaceURI, fo.tagName,
                span.namespaceURI, span.tagName, span.localName, span.textContent,
                math.namespaceURI, math.tagName,
                mi.namespaceURI, mi.tagName, mi.textContent,
                vbAttr, hasExactVb ? '1' : '0'
            ].join('|');
        }})()"#
    );
    let out = eval_str(&mut tab, &script);
    let parts: Vec<&str> = out.split('|').collect();
    assert_eq!(parts.len(), 22, "unexpected field count in `{out}`");

    assert_eq!(parts[0], XHTML_NS);
    assert_eq!(parts[1], "DIV");
    assert_eq!(parts[2], SVG_NS);
    assert_ne!(parts[2], XHTML_NS);
    assert_eq!(parts[3], "svg");
    assert_ne!(parts[3], "SVG");
    assert_eq!(parts[4], "svg");
    assert_eq!(parts[5], SVG_NS);
    assert_eq!(parts[6], "linearGradient");
    assert_eq!(parts[7], SVG_NS);
    assert_eq!(parts[8], "rect");
    assert_eq!(parts[9], SVG_NS);
    assert_eq!(parts[10], "foreignObject");
    assert_ne!(parts[10], "FOREIGNOBJECT");
    assert_ne!(parts[10], "foreignobject");
    // HTML integration point: span inside foreignObject MUST be in XHTML namespace.
    assert_eq!(parts[11], XHTML_NS);
    assert_ne!(parts[11], SVG_NS);
    assert_eq!(parts[12], "SPAN");
    assert_eq!(parts[13], "span");
    assert_eq!(parts[14], label);
    assert_ne!(parts[14], other_label);
    // MathML namespace.
    assert_eq!(parts[15], MATHML_NS);
    assert_ne!(parts[15], XHTML_NS);
    assert_ne!(parts[15], SVG_NS);
    assert_eq!(parts[16], "math");
    assert_ne!(parts[16], "MATH");
    assert_eq!(parts[17], MATHML_NS);
    assert_eq!(parts[18], "mi");
    assert_eq!(parts[19], math_sym);
    // SVG camelCase attribute preserved through ParsedItem::Elem.
    assert_eq!(parts[20], format!("0 0 {box_w} {box_h}"));
    assert_eq!(parts[21], "1");
}

#[test]
fn import_node_clone_node_and_dompurify_ns_guard_preserve_foreign_namespaces() {
    let mut rng = 0x22F2_B002_1234_5678u64;
    let tok_a = rand_token(&mut rng, "nodeA");
    let tok_b = rand_token(&mut rng, "nodeB");
    let math_tok = rand_token(&mut rng, "sym");
    assert_ne!(tok_a, tok_b);

    let sub_html = format!(
        "<svg width=\"120\" height=\"60\">\
           <rect x=\"1\" y=\"1\" width=\"118\" height=\"58\"></rect>\
           <foreignObject x=\"4\" y=\"4\" width=\"100\" height=\"40\">\
             <span data-id=\"{tok_a}\">{tok_b}</span>\
           </foreignObject>\
         </svg>\
         <math><mi>{math_tok}</mi></math>"
    );

    let mut tab = new_tab_with_html("<!doctype html><html><body></body></html>");
    let script = format!(
        r#"(() => {{
            const XHTML = '{XHTML_NS}';
            const SVG = '{SVG_NS}';
            const MATHML = '{MATHML_NS}';
            const sub = (new DOMParser()).parseFromString('{sub_html}', 'text/html');
            const svg = sub.getElementsByTagName('svg')[0];
            const math = sub.getElementsByTagName('math')[0];

            // Deep and shallow importNode / cloneNode.
            const impDeep = document.importNode(svg, true);
            const impShallow = document.importNode(svg, false);
            const clDeep = svg.cloneNode(true);
            const clShallow = svg.cloneNode(false);
            const impMath = document.importNode(math, true);
            const clMath = math.cloneNode(true);

            // Append imported nodes into live HTML document.
            document.body.appendChild(impDeep);
            document.body.appendChild(impMath);

            const impFo = impDeep.getElementsByTagName('foreignObject')[0];
            const impSpan = impDeep.getElementsByTagName('span')[0];
            const clFo = clDeep.getElementsByTagName('foreignObject')[0];
            const clSpan = clDeep.getElementsByTagName('span')[0];
            const impMi = impMath.getElementsByTagName('mi')[0];
            const clMi = clMath.getElementsByTagName('mi')[0];

            // DOMPurify-style isValidNamespace check with HTML integration point for foreignObject.
            function isValidNs(el) {{
                const tag = (el.nodeName || '').toLowerCase();
                const parent = el.parentNode;
                const pTag = parent ? (parent.nodeName || '').toLowerCase() : '';
                if (el.namespaceURI === SVG) {{
                    return tag === 'svg' || tag === 'rect' || tag === 'foreignobject';
                }}
                if (el.namespaceURI === MATHML) {{
                    return tag === 'math' || tag === 'mi';
                }}
                if (el.namespaceURI === XHTML) {{
                    return pTag === 'foreignobject' && tag === 'span';
                }}
                return false;
            }}
            const liveSvg = document.body.getElementsByTagName('svg')[0];
            const walk = [liveSvg, liveSvg.getElementsByTagName('rect')[0], impFo, impSpan];
            const allValid = walk.every(isValidNs);
            const sanitized = allValid ? liveSvg.outerHTML : '';

            // Counterfactual: a wrong-namespace XHTML <svg> element MUST fail isValidNs.
            const badSvg = document.createElement('svg');
            const badValid = isValidNs(badSvg);

            return [
                impDeep.namespaceURI, impDeep.tagName,
                impShallow.namespaceURI, impShallow.tagName,
                clDeep.namespaceURI, clDeep.tagName,
                clShallow.namespaceURI, clShallow.tagName,
                impFo.namespaceURI, impFo.tagName,
                impSpan.namespaceURI, impSpan.tagName, impSpan.textContent,
                clFo.namespaceURI, clFo.tagName,
                clSpan.namespaceURI, clSpan.tagName, clSpan.textContent,
                impMath.namespaceURI, impMi.namespaceURI, impMi.textContent,
                clMath.namespaceURI, clMi.namespaceURI, clMi.textContent,
                allValid ? '1' : '0',
                badValid ? '1' : '0',
                sanitized.indexOf('{tok_b}') >= 0 ? '1' : '0',
                sanitized.length > 0 ? '1' : '0'
            ].join('|');
        }})()"#
    );
    let out = eval_str(&mut tab, &script);
    let p: Vec<&str> = out.split('|').collect();
    assert_eq!(p.len(), 28, "unexpected field count in `{out}`");

    assert_eq!(p[0], SVG_NS);
    assert_eq!(p[1], "svg");
    assert_eq!(p[2], SVG_NS);
    assert_eq!(p[3], "svg");
    assert_eq!(p[4], SVG_NS);
    assert_eq!(p[5], "svg");
    assert_eq!(p[6], SVG_NS);
    assert_eq!(p[7], "svg");
    assert_eq!(p[8], SVG_NS);
    assert_eq!(p[9], "foreignObject");
    assert_eq!(p[10], XHTML_NS);
    assert_ne!(p[10], SVG_NS);
    assert_eq!(p[11], "SPAN");
    assert_eq!(p[12], tok_b);
    assert_eq!(p[13], SVG_NS);
    assert_eq!(p[14], "foreignObject");
    assert_eq!(p[15], XHTML_NS);
    assert_ne!(p[15], SVG_NS);
    assert_eq!(p[16], "SPAN");
    assert_eq!(p[17], tok_b);
    assert_eq!(p[18], MATHML_NS);
    assert_eq!(p[19], MATHML_NS);
    assert_eq!(p[20], math_tok);
    assert_eq!(p[21], MATHML_NS);
    assert_eq!(p[22], MATHML_NS);
    assert_eq!(p[23], math_tok);
    assert_eq!(p[24], "1", "DOMPurify isValidNs must accept parsed+imported SVG");
    assert_eq!(p[25], "0", "counterfactual XHTML <svg> must fail isValidNs");
    assert_ne!(p[24], p[25]);
    assert_eq!(p[26], "1");
    assert_eq!(p[27], "1");
}

#[test]
fn xml_domparser_tracks_xmlns_default_prefix_and_self_closing_scopes() {
    let mut rng = 0x22F3_C003_ABCD_EF01u64;
    let txt = rand_token(&mut rng, "xml");
    let xml = format!(
        "<root xmlns=\"http://www.w3.org/2000/svg\">\
           <rect width=\"10\" height=\"10\"/>\
           <foreignObject>\
             <span xmlns=\"http://www.w3.org/1999/xhtml\">{txt}</span>\
             <circle r=\"3\"/>\
           </foreignObject>\
           <math xmlns=\"http://www.w3.org/1998/Math/MathML\"><mi>z</mi></math>\
           <m:mn xmlns:m=\"http://www.w3.org/1998/Math/MathML\">7</m:mn>\
           <line/>\
         </root>"
    );
    let mut tab = new_tab_with_html("<!doctype html><html><body></body></html>");
    let script = format!(
        r#"(() => {{
            const xmlDoc = (new DOMParser()).parseFromString('{xml}', 'image/svg+xml');
            const root = xmlDoc.documentElement;
            const rect = xmlDoc.getElementsByTagName('rect')[0];
            const fo = xmlDoc.getElementsByTagName('foreignObject')[0];
            const span = xmlDoc.getElementsByTagName('span')[0];
            const circle = xmlDoc.getElementsByTagName('circle')[0];
            const math = xmlDoc.getElementsByTagName('math')[0];
            const mi = xmlDoc.getElementsByTagName('mi')[0];
            const mn = xmlDoc.getElementsByTagName('m:mn')[0];
            const line = xmlDoc.getElementsByTagName('line')[0];
            return [
                root.namespaceURI,
                rect.namespaceURI,
                fo.namespaceURI,
                span.namespaceURI, span.textContent,
                circle.namespaceURI,
                math.namespaceURI, mi.namespaceURI,
                mn.namespaceURI,
                line.namespaceURI
            ].join('|');
        }})()"#
    );
    let out = eval_str(&mut tab, &script);
    let p: Vec<&str> = out.split('|').collect();
    assert_eq!(p.len(), 10, "unexpected field count in `{out}`");
    assert_eq!(p[0], SVG_NS);
    assert_eq!(p[1], SVG_NS);
    assert_eq!(p[2], SVG_NS);
    assert_eq!(p[3], XHTML_NS);
    assert_ne!(p[3], SVG_NS);
    assert_eq!(p[4], txt);
    // Closing </span> restores outer SVG default namespace.
    assert_eq!(p[5], SVG_NS);
    assert_eq!(p[6], MATHML_NS);
    assert_eq!(p[7], MATHML_NS);
    // Prefixed binding resolves MathML and does not leak to sibling <line/>.
    assert_eq!(p[8], MATHML_NS);
    assert_eq!(p[9], SVG_NS);
    assert_ne!(p[8], p[9]);
}

#[test]
fn inner_html_svg_and_xml_self_closing_xmlns_do_not_leak_namespace() {
    let mut rng = 0x22F4_D004_9988_7766u64;
    let tok = rand_token(&mut rng, "ih");
    let mut tab = new_tab_with_html("<!doctype html><html><body><div id=\"host\"></div></body></html>");
    let script = format!(
        r#"(() => {{
            const host = document.getElementById('host');
            host.innerHTML = '<svg><rect/><foreignObject><span>{tok}</span></foreignObject></svg><p>ok</p>';
            const svg = host.getElementsByTagName('svg')[0];
            const rect = host.getElementsByTagName('rect')[0];
            const fo = host.getElementsByTagName('foreignObject')[0];
            const span = host.getElementsByTagName('span')[0];
            const p = host.getElementsByTagName('p')[0];

            const x = (new DOMParser()).parseFromString(
                '<wrap><self xmlns="http://www.w3.org/2000/svg"/><plain/></wrap>',
                'application/xml'
            );
            const selfEl = x.getElementsByTagName('self')[0];
            const plainEl = x.getElementsByTagName('plain')[0];
            return [
                svg.namespaceURI, svg.tagName,
                rect.namespaceURI,
                fo.namespaceURI, fo.tagName,
                span.namespaceURI, span.tagName, span.textContent,
                p.namespaceURI,
                selfEl.namespaceURI,
                plainEl.namespaceURI
            ].join('|');
        }})()"#
    );
    let out = eval_str(&mut tab, &script);
    let p: Vec<&str> = out.split('|').collect();
    assert_eq!(p.len(), 11, "unexpected field count in `{out}`");
    assert_eq!(p[0], SVG_NS);
    assert_eq!(p[1], "svg");
    assert_eq!(p[2], SVG_NS);
    assert_eq!(p[3], SVG_NS);
    assert_eq!(p[4], "foreignObject");
    assert_eq!(p[5], XHTML_NS);
    assert_eq!(p[6], "SPAN");
    assert_eq!(p[7], tok);
    assert_eq!(p[8], XHTML_NS);
    assert_eq!(p[9], SVG_NS);
    assert_eq!(p[10], XHTML_NS);
    assert_ne!(p[9], p[10]);
}
