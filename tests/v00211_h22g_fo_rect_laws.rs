//! Counterfactual laws for H22g Defect (a): intrinsic `getBoundingClientRect()` /
//! `elem_layout_rect()` for unlaid-out `<svg>` subtree nodes and `<foreignObject>`
//! HTML descendants (curing Mermaid `1280x0` vertical squash).

#![forbid(unsafe_code)]

use blindbrowser::agent_dom::BrowserTab;
use blindbrowser::{JsPolicy, JsVal};

const SPLITMIX_GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;
const SPLITMIX_MUL1: u64 = 0xBF58_476D_1CE4_E5B9;
const SPLITMIX_MUL2: u64 = 0x94D0_49BB_1331_11EB;
const SVG_NS: &str = "http://www.w3.org/2000/svg";
const XHTML_NS: &str = "http://www.w3.org/1999/xhtml";

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(SPLITMIX_GAMMA);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(SPLITMIX_MUL1);
    z = (z ^ (z >> 27)).wrapping_mul(SPLITMIX_MUL2);
    z ^ (z >> 31)
}

fn rand_range(state: &mut u64, lo: u32, hi: u32) -> u32 {
    let span = u64::from(hi.saturating_sub(lo).saturating_add(1));
    lo.saturating_add((splitmix64(state) % span) as u32)
}

fn rand_alpha(state: &mut u64, len: usize) -> String {
    let mut out = String::with_capacity(len);
    for _ in 0..len {
        let ch = b'a' + (splitmix64(state) % 26) as u8;
        out.push(ch as char);
    }
    out
}

fn load_tab(body_html: &str) -> BrowserTab {
    let mut tab = BrowserTab::new(1280, 720);
    let mut pol = JsPolicy::browser_default();
    pol.max_fuel = 10_000_000;
    pol.max_heap_objects = 32_768;
    let html = format!("<!doctype html><html><body>{body_html}</body></html>");
    tab.load_page("https://wpt.test/h22g-fo-rect.html", &html, "", pol.clone())
        .expect("load html");
    tab.vm_mut().policy = pol;
    tab
}

fn eval_f64_vec(tab: &mut BrowserTab, js: &str) -> Vec<f64> {
    let wrapped = if js.contains("var ") {
        format!("(function(){{ {js} }})()")
    } else {
        format!("({js}).join(',')")
    };
    match tab.eval_zerojs(&wrapped) {
        Ok(JsVal::Str(s)) => s
            .split(',')
            .map(|p| p.parse::<f64>().unwrap_or_else(|_| panic!("bad float '{p}' in '{s}'")))
            .collect(),
        other => panic!("expected Str from `{wrapped}`, got {other:?}"),
    }
}

#[test]
fn foreign_object_label_rect_is_intrinsic_not_viewport_by_zero() {
    let mut tab = load_tab(
        r##"<svg id="s" width="400" height="200">
            <g><foreignObject><div id="lbl">Client</div></foreignObject></g>
            <g><foreignObject><div id="empty"></div></foreignObject></g>
            <g><foreignObject><div id="hid" style="display:none">Secret</div></foreignObject></g>
        </svg>"##,
    );
    let mut rng = 0x4822_6700_0001_BEEFu64;

    let r = eval_f64_vec(
        &mut tab,
        "var a = document.getElementById('lbl').getBoundingClientRect(); \
         var e = document.getElementById('empty').getBoundingClientRect(); \
         var h = document.getElementById('hid').getBoundingClientRect(); \
         return [a.width, a.height, a.right, a.bottom, e.width, e.height, h.width, h.height].join(',');",
    );
    assert!(r[0] > 0.0 && r[0] < 200.0, "Client width={}", r[0]);
    assert_ne!(r[0], 1280.0, "must not fall back to viewport width");
    assert!(r[1] > 10.0 && r[1] < 48.0, "Client height={}", r[1]);
    assert_ne!(r[1], 0.0, "must not collapse height to zero");
    assert_eq!(r[2], r[0], "right must equal x + width");
    assert_eq!(r[3], r[1], "bottom must equal y + height");
    assert_eq!((r[4], r[5]), (0.0, 0.0), "empty div must measure 0x0");
    assert_eq!((r[6], r[7]), (0.0, 0.0), "display:none div must measure 0x0");
    assert_ne!(r[0], r[4]);
    assert_ne!(r[1], r[5]);

    for _ in 0..8 {
        let short_len = rand_range(&mut rng, 2, 5) as usize;
        let short_s = rand_alpha(&mut rng, short_len);
        let extra_len = rand_range(&mut rng, 8, 16) as usize;
        let long_s = format!("{}{}", short_s, rand_alpha(&mut rng, extra_len));
        let js = format!(
            "var svg = document.createElementNS('{SVG_NS}', 'svg'); \
             var g = document.createElementNS('{SVG_NS}', 'g'); \
             var fo1 = document.createElementNS('{SVG_NS}', 'foreignObject'); \
             var d1 = document.createElementNS('{XHTML_NS}', 'div'); \
             d1.textContent = '{short_s}'; \
             fo1.appendChild(d1); \
             var fo2 = document.createElementNS('{SVG_NS}', 'foreignObject'); \
             var d2 = document.createElementNS('{XHTML_NS}', 'div'); \
             d2.textContent = '{long_s}'; \
             fo2.appendChild(d2); \
             g.appendChild(fo1); g.appendChild(fo2); svg.appendChild(g); \
             document.body.appendChild(svg); \
             var m1 = d1.getBoundingClientRect(); \
             var m2 = d2.getBoundingClientRect(); \
             return [m1.width, m1.height, m2.width, m2.height].join(',');"
        );
        let v = eval_f64_vec(&mut tab, &js);
        assert!(v[0] > 0.0 && v[0] < 200.0 && v[0] != 1280.0, "short={v:?}");
        assert!(v[2] > v[0] && v[2] < 500.0 && v[2] != 1280.0, "long={v:?}");
        assert!(v[1] > 10.0 && v[3] > 10.0, "heights={v:?}");
        assert_ne!(v[0], v[2], "longer label must widen rect");
    }
}

#[test]
fn foreign_object_multiline_br_and_p_increase_height() {
    let mut tab = load_tab(
        r##"<svg id="s" width="400" height="300">
            <foreignObject><div id="one">Alpha</div></foreignObject>
            <foreignObject><div id="br3">Alpha<br>Beta<br>Gamma</div></foreignObject>
            <foreignObject><div id="p3"><p>Alpha</p><p>Beta</p><p>Gamma</p></div></foreignObject>
            <foreignObject><div id="p2c"><p>One</p><p>Two</p></div></foreignObject>
            <foreignObject><div id="p2w">
                <p>One</p>
                <p>Two</p>
            </div></foreignObject>
            <foreignObject><div id="pad" style="padding: 8px 12px;">Alpha</div></foreignObject>
            <foreignObject><div id="expl" style="width: 111px; height: 47px;">Alpha</div></foreignObject>
            <foreignObject><div id="lh2" style="line-height: 2; font-size: 16px;"><span>Alpha</span></div></foreignObject>
        </svg>"##,
    );
    let v = eval_f64_vec(
        &mut tab,
        "var ids = ['one','br3','p3','p2c','p2w','pad','expl','lh2']; \
         var out = []; \
         for (var i = 0; i < ids.length; i++) { \
           var r = document.getElementById(ids[i]).getBoundingClientRect(); \
           out.push(r.width, r.height); \
         } \
         return out.join(',');",
    );
    let (w1, h1) = (v[0], v[1]);
    let (wbr3, hbr3) = (v[2], v[3]);
    let (wp3, hp3) = (v[4], v[5]);
    let (wp2c, hp2c) = (v[6], v[7]);
    let (wp2w, hp2w) = (v[8], v[9]);
    let (wpad, hpad) = (v[10], v[11]);
    let (wexpl, hexpl) = (v[12], v[13]);
    let (_wlh2, hlh2) = (v[14], v[15]);

    assert_ne!(h1, hbr3, "3-line <br> must be taller than 1-line");
    assert_ne!(h1, hp3, "3-line <p> must be taller than 1-line");
    assert!(hbr3 > h1 * 2.5 && wbr3 > 0.0, "h1={h1} hbr3={hbr3} wbr3={wbr3}");
    assert!(hp3 > h1 * 2.5 && wp3 > 0.0, "h1={h1} hp3={hp3} wp3={wp3}");
    assert_eq!((wp2c, hp2c), (wp2w, hp2w), "source newlines must not add phantom lines");
    assert!(wpad > w1 + 20.0 && hpad > h1 + 12.0, "padding must expand rect: ({w1},{h1}) -> ({wpad},{hpad})");
    assert_eq!((wexpl, hexpl), (111.0, 47.0), "explicit inline width/height must apply");
    assert!(hlh2 >= 32.0 && hlh2 > h1, "line-height: 2 at 16px must be >=32, got {hlh2}");
}

#[test]
fn svg_rect_inside_unlaid_out_svg_and_html_outside_svg_laws() {
    let mut rng = 0x5547_4132_0022_6701u64;
    for _ in 0..6 {
        let rw = rand_range(&mut rng, 20, 180);
        let rh = rand_range(&mut rng, 15, 140);
        let rx = rand_range(&mut rng, 0, 60);
        let ry = rand_range(&mut rng, 0, 60);
        let mut tab = load_tab(&format!(
            r##"<svg id="s" width="400" height="300"><rect id="r" x="{rx}" y="{ry}" width="{rw}" height="{rh}"/></svg><div id="outside">plain</div>"##
        ));
        let v = eval_f64_vec(
            &mut tab,
            "var r = document.getElementById('r').getBoundingClientRect(); \
             var o = document.getElementById('outside').getBoundingClientRect(); \
             var u = document.createElement('div'); document.body.appendChild(u); \
             var ur = u.getBoundingClientRect(); \
             var d = document.createElement('div').getBoundingClientRect(); \
             return [r.x, r.y, r.width, r.height, o.width, o.height, ur.width, ur.height, d.width, d.height].join(',');",
        );
        assert_eq!(v[0], f64::from(rx), "rect x");
        assert_eq!(v[1], f64::from(ry), "rect y");
        assert_eq!(v[2], f64::from(rw), "rect width");
        assert_eq!(v[3], f64::from(rh), "rect height");
        assert_ne!(v[2], 1280.0);
        assert_ne!(v[3], 0.0);
        assert_eq!(v[4], 1280.0, "laid-out HTML outside <svg> retains width");
        assert!(v[5] > 0.0, "laid-out HTML outside <svg> retains real height");
        assert_eq!((v[6], v[7]), (1280.0, 0.0), "unlaid-out HTML outside <svg> retains prior fallback");
        assert_eq!((v[8], v[9]), (0.0, 0.0), "detached HTML element remains 0x0");
    }
}
