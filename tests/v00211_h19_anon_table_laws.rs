//! Wave H19 Lane 5 counterfactual laws:
//! CSS 2.1 Sec 17.2.1 anonymous table box synthesis for `display: inline-block`
//! and `display: block` containers holding table-internal children.

#![forbid(unsafe_code)]

use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::css_cascade::MediaEnv;
use blindbrowser::html5_tree::parse_html5;

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[test]
fn inline_block_table_synthesizes_horizontal_columns_vs_div_counterfactual() {
    let css = ".doc table:not([class]) { display: inline-block; max-width: 100%; overflow: auto; }";
    let html = r#"<!doctype html><html><body class="doc">
        <table id="tbl">
            <thead><tr><th id="th1">Guide</th><th id="th2">Description</th></tr></thead>
            <tbody><tr><td id="td1">Quickstart</td><td id="td2">Run your first notebook</td></tr></tbody>
        </table>
        <div id="cf" style="display: inline-block;">
            <div id="cf1">Guide</div>
            <div id="cf2">Description</div>
        </div>
    </body></html>"#;
    let doc = parse_html5(html);
    let scene = layout_document_v2(&doc, css, &MediaEnv::new(1024, 768));

    let tbl = scene.bounds_of(doc.get_element_by_id("tbl").expect("tbl")).expect("tbl bounds");
    let th1 = scene.bounds_of(doc.get_element_by_id("th1").expect("th1")).expect("th1 bounds");
    let th2 = scene.bounds_of(doc.get_element_by_id("th2").expect("th2")).expect("th2 bounds");
    let td1 = scene.bounds_of(doc.get_element_by_id("td1").expect("td1")).expect("td1 bounds");
    let td2 = scene.bounds_of(doc.get_element_by_id("td2").expect("td2")).expect("td2 bounds");
    let cf1 = scene.bounds_of(doc.get_element_by_id("cf1").expect("cf1")).expect("cf1 bounds");
    let cf2 = scene.bounds_of(doc.get_element_by_id("cf2").expect("cf2")).expect("cf2 bounds");

    assert!(th2.0 > th1.0, "expected th2 right of th1: th1={th1:?} th2={th2:?}");
    assert_eq!(th1.1, th2.1, "expected th1 and th2 on same row: th1={th1:?} th2={th2:?}");
    assert!(td2.0 > td1.0, "expected td2 right of td1: td1={td1:?} td2={td2:?}");
    assert_eq!(td1.1, td2.1, "expected td1 and td2 on same row: td1={td1:?} td2={td2:?}");
    assert!(td1.1 > th1.1, "expected tbody row below thead row: th1={th1:?} td1={td1:?}");
    assert_eq!(th1.0, td1.0, "expected column 0 aligned: th1={th1:?} td1={td1:?}");
    assert_eq!(th2.0, td2.0, "expected column 1 aligned: th2={th2:?} td2={td2:?}");
    assert!(
        tbl.2 >= th1.2 + th2.2,
        "expected inline-block table wide enough for both columns: tbl={tbl:?} th1={th1:?} th2={th2:?}"
    );
    assert!(tbl.2 < 1024, "expected inline-block table shrink-to-fit < viewport: tbl={tbl:?}");

    // Counterfactual: plain nested divs must stay vertically stacked.
    assert!(cf2.1 > cf1.1, "expected div counterfactual stacked vertically: cf1={cf1:?} cf2={cf2:?}");
    assert_eq!(cf1.0, cf2.0, "expected div counterfactual aligned at same x: cf1={cf1:?} cf2={cf2:?}");
    assert_ne!(th2.0 > th1.0, cf2.0 > cf1.0, "table vs div horizontal progression must differ");
    assert_ne!(th2.1 > th1.1, cf2.1 > cf1.1, "table vs div vertical progression must differ");
}

#[test]
fn block_table_with_thead_tbody_tfoot_and_anon_cell_row() {
    let html = r#"<!doctype html><html><body>
        <table id="bt" style="display: block;">
            <thead><tr><th id="bh1">ColA</th><th id="bh2">ColB</th><th id="bh3">ColC</th></tr></thead>
            <tbody><tr><td id="bb1">V1</td><td id="bb2">V2</td><td id="bb3">V3</td></tr></tbody>
            <tfoot><tr><td id="bf1">Sum1</td><td id="bf2">Sum2</td><td id="bf3">Sum3</td></tr></tfoot>
        </table>
        <div id="ar" style="display: block;">
            <span id="ac1" style="display: table-cell;">Cell1</span>
            <span id="ac2" style="display: table-cell;">Cell2</span>
        </div>
        <div id="cf" style="display: block;">
            <div id="cf1">One</div>
            <div id="cf2">Two</div>
        </div>
    </body></html>"#;
    let doc = parse_html5(html);
    let scene = layout_document_v2(&doc, "", &MediaEnv::new(960, 640));

    let bh1 = scene.bounds_of(doc.get_element_by_id("bh1").expect("bh1")).expect("bh1 b");
    let bh2 = scene.bounds_of(doc.get_element_by_id("bh2").expect("bh2")).expect("bh2 b");
    let bh3 = scene.bounds_of(doc.get_element_by_id("bh3").expect("bh3")).expect("bh3 b");
    let bb1 = scene.bounds_of(doc.get_element_by_id("bb1").expect("bb1")).expect("bb1 b");
    let bf1 = scene.bounds_of(doc.get_element_by_id("bf1").expect("bf1")).expect("bf1 b");
    assert!(bh1.0 < bh2.0 && bh2.0 < bh3.0, "header cols must ascend: {bh1:?} {bh2:?} {bh3:?}");
    assert_eq!(bh1.1, bh2.1);
    assert_eq!(bh2.1, bh3.1);
    assert!(bh1.1 < bb1.1 && bb1.1 < bf1.1, "thead < tbody < tfoot: {bh1:?} {bb1:?} {bf1:?}");

    let ac1 = scene.bounds_of(doc.get_element_by_id("ac1").expect("ac1")).expect("ac1 b");
    let ac2 = scene.bounds_of(doc.get_element_by_id("ac2").expect("ac2")).expect("ac2 b");
    assert!(ac2.0 > ac1.0, "direct table-cell children must sit horizontally: {ac1:?} {ac2:?}");
    assert_eq!(ac1.1, ac2.1, "direct table-cell children must share row y: {ac1:?} {ac2:?}");

    let cf1 = scene.bounds_of(doc.get_element_by_id("cf1").expect("cf1")).expect("cf1 b");
    let cf2 = scene.bounds_of(doc.get_element_by_id("cf2").expect("cf2")).expect("cf2 b");
    assert!(cf2.1 > cf1.1 && cf2.0 == cf1.0);
    assert_ne!(ac2.0, cf2.0);
}

#[test]
fn splitmix64_random_ncol_table_display_commutator() {
    let mut seed: u64 = 0x5EED_1721_A007_0019;
    let labels = ["Alpha", "Beta", "Gamma", "Delta", "Epsilon", "Zeta", "Eta", "Theta"];
    for trial in 0..24u64 {
        let r = splitmix64(&mut seed);
        let cols = ((r % 5) + 2) as usize;
        let rows = (((r >> 8) % 3) + 1) as usize;
        let disp = if ((r >> 16) & 1) == 0 {
            "inline-block"
        } else {
            "block"
        };

        let mut html = format!(
            "<!doctype html><html><body><table id=\"t\" style=\"display: {disp};\"><thead><tr>"
        );
        for c in 0..cols {
            let lbl = labels[(c + trial as usize) % labels.len()];
            html.push_str(&format!("<th id=\"h{c}\">{lbl}</th>"));
        }
        html.push_str("</tr></thead><tbody>");
        for rw in 0..rows {
            html.push_str("<tr>");
            for c in 0..cols {
                let lbl = labels[(c + rw + trial as usize) % labels.len()];
                html.push_str(&format!("<td id=\"d{rw}_{c}\">{lbl}{rw}</td>"));
            }
            html.push_str("</tr>");
        }
        html.push_str("</tbody></table><div id=\"cf\" style=\"display: ");
        html.push_str(disp);
        html.push_str(";\">");
        for c in 0..cols {
            html.push_str(&format!("<div id=\"v{c}\">{}</div>", labels[c % labels.len()]));
        }
        html.push_str("</div></body></html>");

        let doc = parse_html5(&html);
        let scene = layout_document_v2(&doc, "", &MediaEnv::new(1280, 720));

        let mut prev_h = scene
            .bounds_of(doc.get_element_by_id("h0").expect("h0"))
            .expect("h0 b");
        let mut prev_v = scene
            .bounds_of(doc.get_element_by_id("v0").expect("v0"))
            .expect("v0 b");
        for c in 1..cols {
            let cur_h = scene
                .bounds_of(doc.get_element_by_id(&format!("h{c}")).expect("hc"))
                .expect("hc b");
            let cur_v = scene
                .bounds_of(doc.get_element_by_id(&format!("v{c}")).expect("vc"))
                .expect("vc b");
            assert!(
                cur_h.0 > prev_h.0 && cur_h.1 == prev_h.1,
                "trial {trial} disp={disp} col {c}: prev={prev_h:?} cur={cur_h:?}"
            );
            assert!(
                cur_v.1 > prev_v.1 && cur_v.0 == prev_v.0,
                "trial {trial} cf col {c}: prev={prev_v:?} cur={cur_v:?}"
            );
            assert_ne!(cur_h.0 > prev_h.0, cur_v.0 > prev_v.0);
            prev_h = cur_h;
            prev_v = cur_v;
        }
        let mut prev_row_y = prev_h.1;
        for rw in 0..rows {
            let first = scene
                .bounds_of(doc.get_element_by_id(&format!("d{rw}_0")).expect("d0"))
                .expect("d0 b");
            assert!(first.1 > prev_row_y, "trial {trial} row {rw} below previous row");
            let mut prev_c = first;
            for c in 1..cols {
                let cur = scene
                    .bounds_of(doc.get_element_by_id(&format!("d{rw}_{c}")).expect("dc"))
                    .expect("dc b");
                assert!(cur.0 > prev_c.0 && cur.1 == prev_c.1);
                prev_c = cur;
            }
            prev_row_y = first.1;
        }
    }
}
