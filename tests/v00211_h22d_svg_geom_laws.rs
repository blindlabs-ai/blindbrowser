//! H22d W3C SVG 2 geometry and text metrics laws:
//! - `getBBox()` computes real bounding boxes for `<rect>`, `<circle>`, `<ellipse>`,
//!   `<line>`, `<polygon>`, `<polyline>`, `<path>` (including curves, arcs, implicit L,
//!   tightly concatenated numbers, Z), `<text>`/`<tspan>`, `<foreignObject>`, `<use>`,
//!   and `<g>`/`<svg>` container unions with child `transform` attributes.
//! - Non-rendered subtrees (`<defs>`, `<style>`, `<title>`, `<desc>`, `<clipPath>`,
//!   `display="none"`) are skipped in container union bboxes; empty containers give 0x0.
//! - `getComputedTextLength()` scales monotonically with text length and `font-size`
//!   (attribute, inline style, inherited, `px`/`pt`/`em`).
//! - `getTotalLength()` and `getPointAtLength(d)` compute exact lengths/points on
//!   `<line>`, `<rect>`, `<circle>`, `<ellipse>`, `<polyline>`, `<polygon>`, and `<path>`,
//!   clamping out-of-range / non-finite distances cleanly.
//! - Non-SVG HTML elements (`<div>`) do not gain SVG geometry methods.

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

fn rand_range(state: &mut u64, lo: i64, hi: i64) -> f64 {
    let span = (hi - lo + 1) as u64;
    (lo + (splitmix64(state) % span) as i64) as f64
}

fn load_svg_tab(svg_html: &str) -> BrowserTab {
    let mut tab = BrowserTab::new(1280, 720);
    let mut pol = JsPolicy::browser_default();
    pol.max_fuel = 10_000_000;
    pol.max_heap_objects = 32_768;
    let html = format!("<!doctype html><html><body><div id=\"plain\">hi</div>{svg_html}</body></html>");
    tab.load_page("https://wpt.test/h22d-svg-geom.html", &html, "", pol.clone())
        .expect("load svg html");
    tab.vm_mut().policy = pol;
    tab
}

fn eval_f64_vec(tab: &mut BrowserTab, expr: &str) -> Vec<f64> {
    let wrapped = if expr.contains("var ") {
        let (head, tail) = expr.rsplit_once(';').expect("stmt;expr");
        format!("(function(){{ {head}; return ({tail}).join(','); }})()")
    } else {
        format!("({expr}).join(',')")
    };
    match tab.eval_zerojs(&wrapped) {
        Ok(JsVal::Str(s)) => s
            .split(',')
            .map(|p| p.parse::<f64>().unwrap_or_else(|_| panic!("bad float '{p}' in '{s}'")))
            .collect(),
        other => panic!("expected str from `{wrapped}`, got {other:?}"),
    }
}

fn assert_close(actual: f64, expected: f64, tol: f64, label: &str) {
    assert!(
        actual.is_finite() && (actual - expected).abs() <= tol,
        "{label}: actual={actual} expected={expected} tol={tol}"
    );
}

#[test]
fn svg_primitive_and_path_bbox_counterfactual_laws() {
    let mut rng = 0x56A2_2026_1101_BEEFu64;
    for _ in 0..4 {
        let rx = rand_range(&mut rng, 5, 80);
        let ry = rand_range(&mut rng, 5, 80);
        let rw = rand_range(&mut rng, 20, 140);
        let rh = rand_range(&mut rng, 15, 120);
        let cx = rand_range(&mut rng, 20, 100);
        let cy = rand_range(&mut rng, 20, 100);
        let r = rand_range(&mut rng, 8, 40);
        let erx = rand_range(&mut rng, 10, 45);
        let ery = rand_range(&mut rng, 5, 35);
        let lx1 = rand_range(&mut rng, 10, 90);
        let ly1 = rand_range(&mut rng, 10, 90);
        let lx2 = lx1 + rand_range(&mut rng, 15, 80);
        let ly2 = ly1 - rand_range(&mut rng, 10, 60);
        let tx = rand_range(&mut rng, 10, 60);
        let ty = rand_range(&mut rng, 10, 60);
        let pw = rand_range(&mut rng, 30, 90);
        let ph = rand_range(&mut rng, 25, 80);
        let sx = 2.0;

        let svg = format!(
            r##"<svg id="s" width="600" height="400">
                <defs><rect id="def_r" x="0" y="0" width="999" height="999"/></defs>
                <title>ignore me</title>
                <desc>also ignore</desc>
                <clipPath id="cp"><rect x="0" y="0" width="888" height="888"/></clipPath>
                <rect id="r1" x="{rx}" y="{ry}" width="{rw}" height="{rh}"/>
                <rect id="r2" x="{}" y="{}" width="{}" height="{}"/>
                <circle id="c1" cx="{cx}" cy="{cy}" r="{r}"/>
                <ellipse id="e1" cx="{cx}" cy="{cy}" rx="{erx}" ry="{ery}"/>
                <line id="l1" x1="{lx1}" y1="{ly1}" x2="{lx2}" y2="{ly2}"/>
                <polygon id="pg" points="10,10 60,15 35,70"/>
                <polyline id="pl" points="5,20 25,5 45,35"/>
                <path id="p_abs" d="M10-20L.5.5H50V40Z"/>
                <path id="p_curve" d="M0 0 C20 40 60 40 80 0 S120 -40 140 0 Q160 30 180 0 T220 0 A20 10 0 0 1 260 0"/>
                <path id="p_empty" d=""/>
                <foreignObject id="fo" x="12" y="18" width="120" height="44"><div>ok</div></foreignObject>
                <foreignObject id="fo_auto" x="4" y="6"><div>hello world</div></foreignObject>
                <g id="g_empty"><defs><rect x="0" y="0" width="500" height="500"/></defs><rect x="0" y="0" width="400" height="400" style="display:none"/></g>
                <g id="g_tx">
                    <rect x="0" y="0" width="20" height="10" transform="translate({tx},{ty})"/>
                    <rect x="0" y="0" width="10" height="10" transform="scale({sx},{sx})"/>
                    <rect x="0" y="0" width="300" height="300" display="none"/>
                </g>
                <g id="g_rot">
                    <rect x="0" y="0" width="40" height="20" transform="matrix(0,1,-1,0,50,10)"/>
                </g>
                <use id="u1" href="#def_r" x="5" y="7"/>
                <g id="g_path">
                    <path d="M0 0 l{pw} 0 0 {ph}"/>
                </g>
            </svg>"##,
            rx + 17.0,
            ry + 9.0,
            rw + 23.0,
            rh + 11.0,
        );
        let mut tab = load_svg_tab(&svg);

        let b_r1 = eval_f64_vec(&mut tab, "var b=document.getElementById('r1').getBBox();[b.x,b.y,b.width,b.height]");
        let b_r2 = eval_f64_vec(&mut tab, "var b=document.getElementById('r2').getBBox();[b.x,b.y,b.width,b.height]");
        assert_ne!(b_r1, b_r2);
        assert_close(b_r1[0], rx, 1e-4, "rect x");
        assert_close(b_r1[1], ry, 1e-4, "rect y");
        assert_close(b_r1[2], rw, 1e-4, "rect w");
        assert_close(b_r1[3], rh, 1e-4, "rect h");

        let b_c = eval_f64_vec(&mut tab, "var b=document.getElementById('c1').getBBox();[b.x,b.y,b.width,b.height]");
        assert_close(b_c[0], cx - r, 1e-4, "circle x");
        assert_close(b_c[1], cy - r, 1e-4, "circle y");
        assert_close(b_c[2], r * 2.0, 1e-4, "circle w");
        assert_close(b_c[3], r * 2.0, 1e-4, "circle h");

        let b_e = eval_f64_vec(&mut tab, "var b=document.getElementById('e1').getBBox();[b.x,b.y,b.width,b.height]");
        assert_close(b_e[0], cx - erx, 1e-4, "ellipse x");
        assert_close(b_e[1], cy - ery, 1e-4, "ellipse y");
        assert_close(b_e[2], erx * 2.0, 1e-4, "ellipse w");
        assert_close(b_e[3], ery * 2.0, 1e-4, "ellipse h");

        let b_l = eval_f64_vec(&mut tab, "var b=document.getElementById('l1').getBBox();[b.x,b.y,b.width,b.height]");
        assert_close(b_l[0], lx1.min(lx2), 1e-4, "line x");
        assert_close(b_l[1], ly1.min(ly2), 1e-4, "line y");
        assert_close(b_l[2], (lx2 - lx1).abs(), 1e-4, "line w");
        assert_close(b_l[3], (ly2 - ly1).abs(), 1e-4, "line h");

        let b_pg = eval_f64_vec(&mut tab, "var b=document.getElementById('pg').getBBox();[b.x,b.y,b.width,b.height]");
        assert_close(b_pg[0], 10.0, 1e-4, "polygon x");
        assert_close(b_pg[1], 10.0, 1e-4, "polygon y");
        assert_close(b_pg[2], 50.0, 1e-4, "polygon w");
        assert_close(b_pg[3], 60.0, 1e-4, "polygon h");

        let b_pl = eval_f64_vec(&mut tab, "var b=document.getElementById('pl').getBBox();[b.x,b.y,b.width,b.height]");
        assert_close(b_pl[0], 5.0, 1e-4, "polyline x");
        assert_close(b_pl[1], 5.0, 1e-4, "polyline y");
        assert_close(b_pl[2], 40.0, 1e-4, "polyline w");
        assert_close(b_pl[3], 30.0, 1e-4, "polyline h");

        let b_pa = eval_f64_vec(&mut tab, "var b=document.getElementById('p_abs').getBBox();[b.x,b.y,b.width,b.height]");
        assert_close(b_pa[0], 0.5, 1e-3, "tight path min_x");
        assert_close(b_pa[1], -20.0, 1e-3, "tight path min_y");
        assert_close(b_pa[2], 49.5, 1e-3, "tight path w");
        assert_close(b_pa[3], 60.0, 1e-3, "tight path h");

        let b_pc = eval_f64_vec(&mut tab, "var b=document.getElementById('p_curve').getBBox();[b.x,b.y,b.width,b.height]");
        assert!(b_pc[0] <= 0.01 && b_pc[2] >= 259.5 && b_pc[3] > 30.0, "curve bbox={b_pc:?}");

        let b_pe = eval_f64_vec(&mut tab, "var b=document.getElementById('p_empty').getBBox();[b.x,b.y,b.width,b.height]");
        assert_eq!(b_pe, vec![0.0, 0.0, 0.0, 0.0]);

        let b_fo = eval_f64_vec(&mut tab, "var b=document.getElementById('fo').getBBox();[b.x,b.y,b.width,b.height]");
        assert_eq!(b_fo, vec![12.0, 18.0, 120.0, 44.0]);

        let b_fo_auto = eval_f64_vec(&mut tab, "var b=document.getElementById('fo_auto').getBBox();[b.x,b.y,b.width,b.height]");
        assert!(b_fo_auto[2] > 20.0 && b_fo_auto[3] > 10.0, "fo_auto={b_fo_auto:?}");

        let b_ge = eval_f64_vec(&mut tab, "var b=document.getElementById('g_empty').getBBox();[b.x,b.y,b.width,b.height]");
        assert_eq!(b_ge, vec![0.0, 0.0, 0.0, 0.0]);

        let b_gt = eval_f64_vec(&mut tab, "var b=document.getElementById('g_tx').getBBox();[b.x,b.y,b.width,b.height]");
        let exp_max_x = (tx + 20.0).max(20.0);
        let exp_max_y = (ty + 10.0).max(20.0);
        assert_close(b_gt[0], 0.0, 1e-4, "g_tx x");
        assert_close(b_gt[1], 0.0, 1e-4, "g_tx y");
        assert_close(b_gt[2], exp_max_x, 1e-3, "g_tx w");
        assert_close(b_gt[3], exp_max_y, 1e-3, "g_tx h");

        let b_gr = eval_f64_vec(&mut tab, "var b=document.getElementById('g_rot').getBBox();[b.x,b.y,b.width,b.height]");
        assert_close(b_gr[0], 30.0, 1e-3, "g_rot x");
        assert_close(b_gr[1], 10.0, 1e-3, "g_rot y");
        assert_close(b_gr[2], 20.0, 1e-3, "g_rot w");
        assert_close(b_gr[3], 40.0, 1e-3, "g_rot h");

        let b_u = eval_f64_vec(&mut tab, "var b=document.getElementById('u1').getBBox();[b.x,b.y,b.width,b.height]");
        assert_eq!(b_u, vec![5.0, 7.0, 999.0, 999.0]);

        let b_gp = eval_f64_vec(&mut tab, "var b=document.getElementById('g_path').getBBox();[b.x,b.y,b.width,b.height]");
        assert_close(b_gp[2], pw, 1e-3, "implicit relative l width");
        assert_close(b_gp[3], ph, 1e-3, "implicit relative l height");
    }
}

#[test]
fn svg_text_metrics_and_tspan_scaling_laws() {
    let mut rng = 0x7EC7_55AA_3311_9900u64;
    let extra_len = (splitmix64(&mut rng) % 10 + 5) as usize;
    let long_suffix: String = (0..extra_len)
        .map(|i| (b'a' + ((splitmix64(&mut rng) + i as u64) % 26) as u8) as char)
        .collect();
    let short_txt = "Hi";
    let long_txt = format!("Hello world {long_suffix}");

    let svg = format!(
        r#"<svg width="800" height="400">
            <text id="t_empty" x="10" y="20"></text>
            <text id="t_short" x="10" y="20" font-size="16">{short_txt}</text>
            <text id="t_long" x="10" y="20" font-size="16">{long_txt}</text>
            <text id="t_big" x="10" y="20" style="font-size: 32px">{short_txt}</text>
            <text id="t_pt" x="10" y="20" font-size="18pt">{short_txt}</text>
            <text id="t_mid" x="100" y="40" font-size="16" text-anchor="middle">{short_txt}</text>
            <text id="t_end" x="100" y="40" font-size="16" text-anchor="end">{short_txt}</text>
            <g font-size="24">
                <text id="t_inh" x="0" y="30">{short_txt}</text>
                <text id="t_em" x="0" y="30" font-size="1.5em">{short_txt}</text>
            </g>
            <text id="t_lines" x="5" y="20" font-size="16"><tspan x="5" y="20">One</tspan><tspan x="5" y="40">Two longer</tspan></text>
        </svg>"#
    );
    let mut tab = load_svg_tab(&svg);
    let vals = eval_f64_vec(
        &mut tab,
        "[
            document.getElementById('t_empty').getComputedTextLength(),
            document.getElementById('t_short').getComputedTextLength(),
            document.getElementById('t_long').getComputedTextLength(),
            document.getElementById('t_big').getComputedTextLength(),
            document.getElementById('t_pt').getComputedTextLength(),
            document.getElementById('t_inh').getComputedTextLength(),
            document.getElementById('t_em').getComputedTextLength(),
            document.getElementById('t_short').getBBox().width,
            document.getElementById('t_short').getBBox().height,
            document.getElementById('t_lines').getBBox().height,
            document.getElementById('t_mid').getBBox().x,
            document.getElementById('t_end').getBBox().x,
            document.getElementById('t_empty').getBBox().width
        ]",
    );
    let [w_empty, w_short, w_long, w_big, w_pt, w_inh, w_em, bb_short_w, bb_short_h, bb_lines_h, mid_x, end_x, bb_empty_w] =
        vals[..]
    else {
        panic!("unexpected len: {vals:?}");
    };
    assert_eq!(w_empty, 0.0);
    assert_eq!(bb_empty_w, 0.0);
    assert_ne!(w_short, w_long);
    assert!(w_short > 0.0 && w_long > w_short * 2.0, "short={w_short} long={w_long}");
    assert_close(w_big, w_short * 2.0, 1e-3, "32px == 2 * 16px");
    assert_close(w_pt, w_inh, 1e-3, "18pt == 24px");
    assert_close(w_em, w_inh * 1.5, 1e-3, "1.5em of 24px == 36px");
    assert_close(bb_short_w, w_short, 1e-4, "bbox.width matches getComputedTextLength");
    assert_close(bb_short_h, 19.2, 1e-3, "1 line height at 16px");
    assert_close(bb_lines_h, 38.4, 1e-3, "2 tspan lines height at 16px");
    assert_close(mid_x, 100.0 - w_short * 0.5, 1e-3, "text-anchor middle");
    assert_close(end_x, 100.0 - w_short, 1e-3, "text-anchor end");
}

#[test]
fn svg_total_length_and_point_at_length_laws() {
    let mut rng = 0x9911_2233_4455_6677u64;
    let dx = rand_range(&mut rng, 10, 60);
    let dy = rand_range(&mut rng, 10, 60);
    let rw = rand_range(&mut rng, 20, 80);
    let rh = rand_range(&mut rng, 15, 70);
    let r = rand_range(&mut rng, 10, 40);

    let svg = format!(
        r#"<svg width="500" height="500">
            <line id="ln" x1="10" y1="20" x2="{}" y2="{}"/>
            <rect id="rc" x="5" y="10" width="{rw}" height="{rh}"/>
            <circle id="ci" cx="50" cy="60" r="{r}"/>
            <ellipse id="el" cx="0" cy="0" rx="30" ry="20"/>
            <polyline id="pl" points="0,0 30,0 30,40"/>
            <polygon id="pg" points="0,0 30,0 30,40"/>
            <path id="pa" d="M0 0 L40 0 L40 30"/>
            <path id="pa_curve" d="M0 0 C0 50 100 50 100 0"/>
            <path id="pa_multi" d="M0 0 L10 0 M100 0 L120 0"/>
        </svg>"#,
        10.0 + dx,
        20.0 + dy,
    );
    let mut tab = load_svg_tab(&svg);

    let line_res = eval_f64_vec(
        &mut tab,
        "var e=document.getElementById('ln'), L=e.getTotalLength(), p0=e.getPointAtLength(0), pm=e.getPointAtLength(L/2), p1=e.getPointAtLength(L), p_neg=e.getPointAtLength(-5), p_hi=e.getPointAtLength(L+99), p_nan=e.getPointAtLength(NaN); [L,p0.x,p0.y,pm.x,pm.y,p1.x,p1.y,p_neg.x,p_hi.x,p_nan.x]",
    );
    assert_close(line_res[0], dx.hypot(dy), 1e-4, "line len");
    assert_ne!((line_res[1], line_res[2]), (line_res[3], line_res[4]));
    assert_ne!((line_res[3], line_res[4]), (line_res[5], line_res[6]));
    assert_close(line_res[3], 10.0 + dx * 0.5, 1e-4, "line mid x");
    assert_close(line_res[4], 20.0 + dy * 0.5, 1e-4, "line mid y");
    assert_close(line_res[7], 10.0, 1e-4, "clamp negative");
    assert_close(line_res[8], 10.0 + dx, 1e-4, "clamp overflow");
    assert_close(line_res[9], 10.0, 1e-4, "clamp NaN");

    let rect_res = eval_f64_vec(
        &mut tab,
        "var e=document.getElementById('rc'), L=e.getTotalLength(), p0=e.getPointAtLength(0), pm=e.getPointAtLength(L/2), p1=e.getPointAtLength(L); [L,p0.x,p0.y,pm.x,pm.y,p1.x,p1.y]",
    );
    assert_close(rect_res[0], 2.0 * (rw + rh), 1e-4, "rect len");
    assert_close(rect_res[1], 5.0, 1e-4, "rect p0 x");
    assert_close(rect_res[2], 10.0, 1e-4, "rect p0 y");
    assert_close(rect_res[3], 5.0 + rw, 1e-4, "rect pm x");
    assert_close(rect_res[4], 10.0 + rh, 1e-4, "rect pm y");
    assert_close(rect_res[5], 5.0, 1e-4, "rect p1 x");
    assert_close(rect_res[6], 10.0, 1e-4, "rect p1 y");

    let circ_res = eval_f64_vec(
        &mut tab,
        "var e=document.getElementById('ci'), L=e.getTotalLength(), p0=e.getPointAtLength(0), pm=e.getPointAtLength(L/2), p1=e.getPointAtLength(L); [L,p0.x,p0.y,pm.x,pm.y,p1.x,p1.y]",
    );
    assert_close(circ_res[0], 2.0 * std::f64::consts::PI * r, 1e-4, "circle len");
    assert_close(circ_res[1], 50.0 + r, 1e-4, "circle p0 x");
    assert_close(circ_res[3], 50.0 - r, 1e-4, "circle pm x");
    assert_close(circ_res[5], 50.0 + r, 1e-4, "circle p1 x");

    let el_len = eval_f64_vec(
        &mut tab,
        "var e=document.getElementById('el'), L=e.getTotalLength(), p0=e.getPointAtLength(0), pm=e.getPointAtLength(L/2); [L,p0.x,pm.x]",
    );
    assert_close(el_len[0], 158.6544, 1e-2, "ellipse Ramanujan perimeter");
    assert_close(el_len[1], 30.0, 1e-2, "ellipse p0 x");
    assert_close(el_len[2], -30.0, 0.2, "ellipse pm x");

    let poly_res = eval_f64_vec(
        &mut tab,
        "var pl=document.getElementById('pl'), pg=document.getElementById('pg'), pa=document.getElementById('pa'), pc=document.getElementById('pa_curve'), pm=document.getElementById('pa_multi'); [pl.getTotalLength(), pg.getTotalLength(), pa.getTotalLength(), pa.getPointAtLength(0).x, pa.getPointAtLength(40).x, pa.getPointAtLength(40).y, pa.getPointAtLength(70).y, pc.getTotalLength(), pm.getTotalLength()]",
    );
    assert_close(poly_res[0], 70.0, 1e-4, "polyline len");
    assert_close(poly_res[1], 120.0, 1e-4, "polygon closed len");
    assert_close(poly_res[2], 70.0, 1e-4, "path L len");
    assert_close(poly_res[3], 0.0, 1e-4, "path p0 x");
    assert_close(poly_res[4], 40.0, 1e-4, "path p40 x");
    assert_close(poly_res[5], 0.0, 1e-4, "path p40 y");
    assert_close(poly_res[6], 30.0, 1e-4, "path p70 y");
    assert!(poly_res[7] > 105.0 && poly_res[7] < 180.0, "bezier len={}", poly_res[7]);
    assert_close(poly_res[8], 30.0, 1e-4, "multi-subpath ignores jump");
}

#[test]
fn html_and_mismatched_svg_elements_reject_svg_geom_methods() {
    let svg = "<svg width=\"100\" height=\"100\"><g id=\"grp\"><rect id=\"rc\" width=\"10\" height=\"10\"/></g></svg>";
    let mut tab = load_svg_tab(svg);
    for expr in [
        "document.getElementById('plain').getBBox()",
        "document.getElementById('plain').getTotalLength()",
        "document.getElementById('plain').getPointAtLength(0)",
        "document.getElementById('plain').getComputedTextLength()",
        "document.getElementById('grp').getTotalLength()",
        "document.getElementById('rc').getComputedTextLength()",
    ] {
        let res = tab.eval_zerojs(expr);
        assert!(res.is_err(), "expected TypeError for `{expr}`, got {res:?}");
    }
}
