//! Wave H19 Lane 3 counterfactual laws:
//! - CSSOM View `Element.prototype.scroll` / `scrollTo` / `scrollBy` stateful
//!   `scrollLeft` / `scrollTop` updates (`(x, y)` and `{ left, top, behavior }`)
//! - Complete WHATWG HTML Sec 4.9 `HTMLTableElement`, `HTMLTableSectionElement`,
//!   and `HTMLTableRowElement` method family (all 11 methods mutating live DOM)
//! - Pointer capture and `HTMLDialogElement` `show` / `showModal` / `close`
//! - SplitMix64 randomized table construction verified against live DOM serialization

#![forbid(unsafe_code)]

use blindbrowser::html5_tree::parse_html5;
use blindbrowser::reg_vm::RegVm;
use blindbrowser::zero_js_ast::JsPolicy;

fn new_vm_and_doc(html: &str) -> (RegVm, blindbrowser::html_dom::Document) {
    let doc = parse_html5(html);
    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();
    (vm, doc)
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[test]
fn element_scroll_methods_stateful_options_and_floor_counterfactuals() {
    let (mut vm, mut doc) = new_vm_and_doc(
        r#"<!doctype html><html><body><div id="a"></div><div id="b"></div></body></html>"#,
    );
    let out_w = vm
        .eval_ts_with_doc(
            r#"
            const a = document.getElementById("a");
            const b = document.getElementById("b");
            const r0 = a.scrollTo(10, 20);
            const s1 = [a.scrollLeft, a.scrollTop];
            const r1 = a.scrollBy(5, 7);
            const s2 = [a.scrollLeft, a.scrollTop];
            a.scrollBy({ left: -20, top: 3, behavior: "smooth" });
            const s3 = [a.scrollLeft, a.scrollTop];
            a.scroll({ left: 100, top: -50, behavior: "instant" });
            const s4 = [a.scrollLeft, a.scrollTop];
            a.scrollTo({ top: 42 });
            const s5 = [a.scrollLeft, a.scrollTop];
            a.scrollBy({ left: 9 });
            const s6 = [a.scrollLeft, a.scrollTop];
            const b0 = [b.scrollLeft, b.scrollTop];
            b.scrollBy(3, 4);
            const b1 = [b.scrollLeft, b.scrollTop];
            b.scrollTo(-10, -25);
            const b2 = [b.scrollLeft, b.scrollTop];
            JSON.stringify({
                r0_undef: r0 === undefined,
                r1_undef: r1 === undefined,
                s1, s2, s3, s4, s5, s6, b0, b1, b2
            })
            "#,
            Some(&mut doc),
        )
        .expect("element scroll eval should succeed");
    let out = vm.format_word(out_w);

    let expected = concat!(
        r#"{"r0_undef":true,"r1_undef":true,"#,
        r#""s1":[10,20],"s2":[15,27],"s3":[0,30],"#,
        r#""s4":[100,0],"s5":[100,42],"s6":[109,42],"#,
        r#""b0":[0,0],"b1":[3,4],"b2":[0,0]}"#
    );
    assert_eq!(out, expected);
    assert_ne!(out.contains("[0,0],\"b1\":[0,0]"), true);
}

#[test]
fn html_table_quarto_sequence_sections_ordering_and_deletes() {
    let (mut vm, mut doc) =
        new_vm_and_doc(r#"<!doctype html><html><body><div id="host"></div></body></html>"#);
    let out_w = vm
        .eval_ts_with_doc(
            r#"
            const host = document.getElementById("host");
            const t = document.createElement("table");
            host.appendChild(t);

            // Quarto populateDownloadTable sequence
            const th1 = t.createTHead();
            const th2 = t.createTHead();
            const headRow = th1.insertRow();
            headRow.insertCell().textContent = "OS";
            headRow.insertCell().textContent = "Package";

            const tb1 = t.createTBody();
            const bRowA = tb1.insertRow();
            bRowA.insertCell().textContent = "Linux";
            bRowA.insertCell().textContent = "deb";

            const tb2 = t.createTBody();
            const bRowB = tb2.insertRow();
            bRowB.insertCell().textContent = "macOS";
            bRowB.insertCell().textContent = "pkg";

            const tf1 = t.createTFoot();
            const tf2 = t.createTFoot();
            const fRow = tf1.insertRow();
            fRow.insertCell().textContent = "Total";

            const cap1 = t.createCaption();
            const cap2 = t.createCaption();
            cap1.textContent = "Downloads";

            const htmlFull = t.innerHTML;
            const fullRows = t.rows.length;
            const fullBodies = t.tBodies.length;

            // insertRow(0) vs insertRow(-1) counterfactual ordering on table
            const topRow = t.insertRow(0);
            topRow.insertCell(0).textContent = "FIRST";
            const endRow = t.insertRow(-1);
            endRow.insertCell().textContent = "LAST";
            const htmlInserted = t.innerHTML;

            // insertCell(0) vs insertCell(-1) counterfactual ordering
            const cell0 = bRowA.insertCell(0);
            cell0.textContent = "C0";
            const bRowACells = bRowA.cells.length;
            const bRowAHtmlBefore = bRowA.innerHTML;
            bRowA.deleteCell(0);
            bRowA.deleteCell(-1);
            const bRowAHtmlAfter = bRowA.innerHTML;

            // Delete operations mutate real DOM
            t.deleteRow(0); // removes FIRST
            t.deleteRow(-1); // removes Total (last in table row order: tfoot)
            const htmlAfterRowDel = t.innerHTML;
            const rowsAfterRowDel = t.rows.length;

            tb2.deleteRow(-1);
            const htmlAfterSecDel = t.innerHTML;

            t.deleteTHead();
            t.deleteTFoot();
            t.deleteCaption();
            const htmlAfterSecRem = t.innerHTML;

            // Idempotent deletes on absent sections are no-ops returning undefined
            const d1 = t.deleteTHead() === undefined;
            const d2 = t.deleteTFoot() === undefined;
            const d3 = t.deleteCaption() === undefined;

            // Order check: caption first, then thead, tb1, tb2, tfoot
            const cOrd = t.createCaption();
            const cg = document.createElement("colgroup");
            t.insertBefore(cg, t.firstChild.nextSibling);
            const hOrd = t.createTHead();
            const fOrd = t.createTFoot();
            const ordTags = [];
            let cur = t.firstChild;
            while (cur) { ordTags.push(cur.tagName); cur = cur.nextSibling; }

            JSON.stringify({
                same_head: th1 === th2,
                same_foot: tf1 === tf2,
                same_cap: cap1 === cap2,
                diff_bodies: tb1 !== tb2,
                fullRows,
                fullBodies,
                htmlFull,
                htmlInserted,
                bRowACells,
                bRowAHtmlBefore,
                bRowAHtmlAfter,
                rowsAfterRowDel,
                htmlAfterRowDel,
                htmlAfterSecDel,
                htmlAfterSecRem,
                d_undef: d1 && d2 && d3,
                ordTags,
                h_ok: hOrd.tagName === "THEAD" && cOrd.tagName === "CAPTION" && fOrd.tagName === "TFOOT"
            })
            "#,
            Some(&mut doc),
        )
        .expect("html table eval should succeed");
    let out = vm.format_word(out_w);

    assert!(out.contains(r#""same_head":true"#), "out={out}");
    assert!(out.contains(r#""same_foot":true"#), "out={out}");
    assert!(out.contains(r#""same_cap":true"#), "out={out}");
    assert!(out.contains(r#""diff_bodies":true"#), "out={out}");
    assert!(out.contains(r#""fullRows":4"#), "out={out}");
    assert!(out.contains(r#""fullBodies":2"#), "out={out}");
    assert!(out.contains(r#""bRowACells":3"#), "out={out}");
    assert!(out.contains(r#""rowsAfterRowDel":4"#), "out={out}");
    assert!(out.contains(r#""d_undef":true"#), "out={out}");
    assert!(out.contains(r#""h_ok":true"#), "out={out}");
    assert!(
        out.contains(r#""ordTags":["CAPTION","COLGROUP","THEAD","TBODY","TBODY","TFOOT"]"#),
        "unexpected section ordering: {out}"
    );
    assert!(
        out.contains(r#"<caption>Downloads</caption><thead><tr><td>OS</td><td>Package</td></tr></thead><tbody><tr><td>Linux</td><td>deb</td></tr></tbody><tbody><tr><td>macOS</td><td>pkg</td></tr></tbody><tfoot><tr><td>Total</td></tr></tfoot>"#),
        "unexpected full table HTML: {out}"
    );
    assert!(
        out.contains(r#""bRowAHtmlBefore":"<td>C0</td><td>Linux</td><td>deb</td>""#),
        "out={out}"
    );
    assert!(
        out.contains(r#""bRowAHtmlAfter":"<td>Linux</td>""#),
        "out={out}"
    );
    assert!(out.contains("<td>FIRST</td>") && out.contains("<td>LAST</td>"), "out={out}");
    assert!(
        out.contains(r#""htmlAfterRowDel":"<caption>Downloads</caption><thead><tr><td>OS</td><td>Package</td></tr></thead><tbody><tr><td>Linux</td></tr></tbody><tbody><tr><td>macOS</td><td>pkg</td></tr><tr><td>LAST</td></tr></tbody><tfoot></tfoot>"#),
        "unexpected htmlAfterRowDel: {out}"
    );
    assert!(
        out.contains(r#""htmlAfterSecDel":"<caption>Downloads</caption><thead><tr><td>OS</td><td>Package</td></tr></thead><tbody><tr><td>Linux</td></tr></tbody><tbody><tr><td>macOS</td><td>pkg</td></tr></tbody><tfoot></tfoot>"#),
        "unexpected htmlAfterSecDel: {out}"
    );
    assert!(
        out.contains(r#""htmlAfterSecRem":"<tbody><tr><td>Linux</td></tr></tbody><tbody><tr><td>macOS</td><td>pkg</td></tr></tbody>""#),
        "unexpected htmlAfterSecRem: {out}"
    );
}

#[test]
fn html_table_bounds_errors_wrong_receiver_and_dialog_pointer_methods() {
    let (mut vm, mut doc) = new_vm_and_doc(r#"<!doctype html><html><body></body></html>"#);
    let out_w = vm
        .eval_ts_with_doc(
            r#"
            function threw(fn) {
                try { fn(); return false; } catch (e) { return true; }
            }
            const t = document.createElement("table");
            const empty_del_neg = t.deleteRow(-1) === undefined;
            const empty_del_neg2 = threw(() => t.deleteRow(-2));
            const empty_del_zero = threw(() => t.deleteRow(0));
            const ins_neg2 = threw(() => t.insertRow(-2));
            const ins_oob = threw(() => t.insertRow(1));

            // insertRow(0) on empty table auto-creates tbody + tr
            const r0 = t.insertRow(0);
            const r0_html = t.innerHTML;
            const c_neg2 = threw(() => r0.insertCell(-2));
            const c_oob = threw(() => r0.insertCell(1));
            const c_del_empty = r0.deleteCell(-1) === undefined;
            const c_del_empty_zero = threw(() => r0.deleteCell(0));
            const c0 = r0.insertCell(0);
            c0.textContent = "A";
            const c_del_oob = threw(() => r0.deleteCell(1));

            // Wrong receiver throws TypeError
            const div = document.createElement("div");
            const div_thead = threw(() => div.createTHead());
            const div_row = threw(() => div.insertRow());
            const div_cell = threw(() => div.insertCell());
            const div_show = threw(() => div.showModal());

            // Pointer capture safe defaults
            const pc_set = div.setPointerCapture(1) === undefined;
            const pc_rel = div.releasePointerCapture(1) === undefined;
            const pc_has = div.hasPointerCapture(1) === false;

            // Dialog open attribute toggling
            const dlg = document.createElement("dialog");
            const dlg0 = dlg.hasAttribute("open");
            dlg.showModal();
            const dlg1 = dlg.hasAttribute("open");
            dlg.close();
            const dlg2 = dlg.hasAttribute("open");
            dlg.show();
            const dlg3 = dlg.hasAttribute("open");

            // insertRow / deleteRow with undefined defaults
            const tb = t.createTBody();
            const rx = tb.insertRow(undefined);
            rx.insertCell(undefined).textContent = "U";
            const rx_rows = tb.children.length;
            tb.deleteRow(undefined);
            const rx_rows_after = tb.children.length;

            // table.insertRow(-1) with thead + tfoot and NO tbody must auto-create tbody
            const t2 = document.createElement("table");
            const h2 = t2.createTHead();
            h2.insertRow().insertCell().textContent = "H";
            const f2 = t2.createTFoot();
            f2.insertRow().insertCell().textContent = "F";
            const autoBodyRow = t2.insertRow(-1);
            autoBodyRow.insertCell().textContent = "B";
            const t2_html = t2.innerHTML;

            // tr.insertCell indexes across both th and td while creating td
            const thRow = document.createElement("tr");
            const th0 = document.createElement("th");
            th0.textContent = "HDR";
            thRow.appendChild(th0);
            const mid = thRow.insertCell(0);
            mid.textContent = "TD";
            const thRowHtml = thRow.innerHTML;

            JSON.stringify({
                errs: [empty_del_neg2, empty_del_zero, ins_neg2, ins_oob, c_neg2, c_oob, c_del_empty_zero, c_del_oob, div_thead, div_row, div_cell, div_show],
                noops: [empty_del_neg, c_del_empty],
                r0_html,
                pc: [pc_set, pc_rel, pc_has],
                dlg: [dlg0, dlg1, dlg2, dlg3],
                rx: [rx_rows, rx_rows_after],
                t2_html,
                thRowHtml
            })
            "#,
            Some(&mut doc),
        )
        .expect("bounds and dialog test should succeed");
    let out = vm.format_word(out_w);

    assert!(
        out.contains(r#""errs":[true,true,true,true,true,true,true,true,true,true,true,true]"#),
        "out={out}"
    );
    assert!(out.contains(r#""noops":[true,true]"#), "out={out}");
    assert!(
        out.contains(r#""r0_html":"<tbody><tr></tr></tbody>""#),
        "out={out}"
    );
    assert!(out.contains(r#""pc":[true,true,true]"#), "out={out}");
    assert!(out.contains(r#""dlg":[false,true,false,true]"#), "out={out}");
    assert!(out.contains(r#""rx":[1,0]"#), "out={out}");
    assert!(
        out.contains(r#""t2_html":"<thead><tr><td>H</td></tr></thead><tfoot><tr><td>F</td></tr></tfoot><tbody><tr><td>B</td></tr></tbody>""#),
        "out={out}"
    );
    assert!(
        out.contains(r#""thRowHtml":"<td>TD</td><th>HDR</th>""#),
        "out={out}"
    );
}

#[test]
fn splitmix64_randomized_table_builds_match_live_dom_serialization() {
    let mut rng = 0xD1B5_4A32_D192_ED03_u64;
    let mut prev_html = String::new();
    for trial in 0..16u64 {
        let mut js = String::from(r#"const t = document.createElement("table");"#);
        let mut expected_head: Vec<Vec<String>> = Vec::new();
        let mut expected_body: Vec<Vec<String>> = Vec::new();
        let mut has_head = false;
        let has_body = true;
        let ops = 6 + (splitmix64(&mut rng) % 8) as usize;
        js.push_str(r#"const tb = t.createTBody();"#);

        for step in 0..ops {
            let pick = splitmix64(&mut rng) % 4;
            let label = format!("T{trial}S{step}V{}", splitmix64(&mut rng) % 99);
            match pick {
                0 => {
                    js.push_str("const th = t.createTHead();");
                    has_head = true;
                    let at_front = (splitmix64(&mut rng) & 1) == 0 && !expected_head.is_empty();
                    let row_idx = if at_front { "0" } else { "-1" };
                    js.push_str(&format!(
                        r#"{{ const r = th.insertRow({row_idx}); r.insertCell().textContent = "{label}"; }}"#
                    ));
                    if at_front {
                        expected_head.insert(0, vec![label]);
                    } else {
                        expected_head.push(vec![label]);
                    }
                }
                1 => {
                    let at_front = (splitmix64(&mut rng) & 1) == 0 && !expected_body.is_empty();
                    let row_idx = if at_front { "0" } else { "-1" };
                    js.push_str(&format!(
                        r#"{{ const r = tb.insertRow({row_idx}); r.insertCell().textContent = "{label}"; }}"#
                    ));
                    if at_front {
                        expected_body.insert(0, vec![label]);
                    } else {
                        expected_body.push(vec![label]);
                    }
                }
                2 if !expected_body.is_empty() => {
                    let del_last = (splitmix64(&mut rng) & 1) == 0;
                    if del_last {
                        js.push_str("tb.deleteRow(-1);");
                        expected_body.pop();
                    } else {
                        js.push_str("tb.deleteRow(0);");
                        expected_body.remove(0);
                    }
                }
                _ => {
                    if !expected_body.is_empty() {
                        let at_front = (splitmix64(&mut rng) & 1) == 0;
                        let cell_idx = if at_front { "0" } else { "-1" };
                        js.push_str(&format!(
                            r#"{{ const r = tb.firstChild; r.insertCell({cell_idx}).textContent = "{label}"; }}"#
                        ));
                        if at_front {
                            expected_body[0].insert(0, label);
                        } else {
                            expected_body[0].push(label);
                        }
                    } else {
                        js.push_str(&format!(
                            r#"{{ const r = tb.insertRow(); r.insertCell().textContent = "{label}"; }}"#
                        ));
                        expected_body.push(vec![label]);
                    }
                }
            }
        }
        js.push_str("t.innerHTML");

        let mut expected = String::new();
        if has_head {
            expected.push_str("<thead>");
            for r in &expected_head {
                expected.push_str("<tr>");
                for c in r {
                    expected.push_str("<td>");
                    expected.push_str(c);
                    expected.push_str("</td>");
                }
                expected.push_str("</tr>");
            }
            expected.push_str("</thead>");
        }
        if has_body {
            expected.push_str("<tbody>");
            for r in &expected_body {
                expected.push_str("<tr>");
                for c in r {
                    expected.push_str("<td>");
                    expected.push_str(c);
                    expected.push_str("</td>");
                }
                expected.push_str("</tr>");
            }
            expected.push_str("</tbody>");
        }

        let (mut vm, mut doc) = new_vm_and_doc("<!doctype html><html><body></body></html>");
        let got_w = vm
            .eval_ts_with_doc(&js, Some(&mut doc))
            .expect("randomized table build should succeed");
        let got = vm.format_word(got_w);
        assert_eq!(got, expected, "trial={trial} js={js}");
        if !prev_html.is_empty() {
            assert_ne!(got, prev_html, "distinct PRNG seeds must produce distinct tables");
        }
        prev_html = got;
    }
}
