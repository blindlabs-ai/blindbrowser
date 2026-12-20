//! Multi-step interactive end-to-end SPA action journeys over BrowserTab,
//! verifying real DOM, event, WebAPI, CSS layout, and PaintCmd deltas.

#![forbid(unsafe_code)]

use blindbrowser::{AgentAction, BrowserTab, JsPolicy, JsVal, PaintCmd};

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn range_u32(&mut self, lo: u32, hi: u32) -> u32 {
        lo + (self.next_u64() % u64::from(hi - lo + 1)) as u32
    }
}

fn boot_tab(url: &str, html: &str, css: &str, async_net: bool) -> BrowserTab {
    let mut tab = BrowserTab::new(1024, 768);
    if async_net {
        tab.set_async_fetch_enabled(true);
        tab.set_cooperative_event_loop(true);
    }
    tab.load_page(url, html, css, JsPolicy::default())
        .expect("load_page");
    assert!(
        tab.load_page_faults().is_empty(),
        "unexpected load faults: {:?}",
        tab.load_page_faults()
    );
    tab
}

fn eval_str(tab: &mut BrowserTab, js: &str) -> String {
    match tab.eval_zerojs(js).expect("eval_zerojs") {
        JsVal::Str(s) => s,
        other => format!("{other:?}"),
    }
}

fn elem_bounds(tab: &BrowserTab, id: &str) -> (u32, u32, u32, u32) {
    let nid = tab
        .document()
        .get_element_by_id(id)
        .unwrap_or_else(|| panic!("missing element #{id}"));
    tab.layout()
        .bounds_of(nid)
        .unwrap_or_else(|| panic!("missing layout bounds for #{id}"))
}

fn text_runs(tab: &BrowserTab) -> Vec<(u32, u32, String)> {
    tab.layout()
        .paint_cmds
        .iter()
        .filter_map(|cmd| match cmd {
            PaintCmd::TextRun { x, y, text, .. } => Some((*x, *y, text.clone())),
            _ => None,
        })
        .collect()
}

fn text_pos(tab: &BrowserTab, needle: &str) -> Option<(u32, u32)> {
    text_runs(tab)
        .into_iter()
        .find(|(_, _, t)| t.contains(needle))
        .map(|(x, y, _)| (x, y))
}

fn render_digest(tab: &BrowserTab) -> ([u8; 32], Vec<PaintCmd>, Vec<String>) {
    let runs = text_runs(tab).into_iter().map(|(_, _, t)| t).collect();
    (tab.state_sha256(), tab.layout().paint_cmds.clone(), runs)
}

#[test]
fn journey1_click_capture_bubble_stop_prevent_and_relayout() {
    let html = r#"<!doctype html><html><body style="margin:0;">
      <div id="outer">
        <div id="mid">
          <button id="btn">Toggle</button>
          <a id="nav-link" href="https://spa.blindlabs.test/next">Nav</a>
        </div>
      </div>
      <div id="card" class="card">Card</div>
      <div id="badge">Badge</div>
      <div id="log">idle</div>
      <script>
        window.__events = [];
        window.__stopMid = false;
        const outer = document.getElementById("outer");
        const mid = document.getElementById("mid");
        const btn = document.getElementById("btn");
        const link = document.getElementById("nav-link");
        const card = document.getElementById("card");
        const logEl = document.getElementById("log");

        outer.addEventListener("click", (e) => {
          window.__events.push("outer-cap:" + e.eventPhase);
        }, true);
        mid.addEventListener("click", (e) => {
          window.__events.push("mid-cap:" + e.eventPhase);
        }, true);
        btn.addEventListener("click", (e) => {
          window.__events.push("btn-target:" + e.eventPhase);
          card.classList.toggle("expanded");
          logEl.textContent = "clicks:" + window.__events.length;
        });
        mid.addEventListener("click", (e) => {
          window.__events.push("mid-bub:" + e.eventPhase);
          if (window.__stopMid) e.stopPropagation();
        });
        outer.addEventListener("click", (e) => {
          window.__events.push("outer-bub:" + e.eventPhase);
        });
        window.__cancelNext = true;
        link.addEventListener("click", (e) => {
          if (window.__cancelNext) e.preventDefault();
        });
      </script>
    </body></html>"#;
    let css = r#"
      .card { width: 140px; height: 30px; background: #e2e8f0; }
      .card.expanded { width: 320px; height: 90px; background: #bfdbfe; }
    "#;

    let mut tab = boot_tab("https://spa.blindlabs.test/j1", html, css, false);
    let card_before = elem_bounds(&tab, "card");
    let badge_before = elem_bounds(&tab, "badge");
    let (_, paint_before, _) = render_digest(&tab);
    assert_eq!(card_before.2, 140);
    assert_eq!(card_before.3, 30);
    assert!(text_pos(&tab, "idle").is_some());

    let flow = eval_str(
        &mut tab,
        r#"
        const ev = new MouseEvent("click", { bubbles: true, cancelable: true });
        document.getElementById("btn").dispatchEvent(ev);
        window.__events.join("|")
        "#,
    );
    assert_eq!(
        flow,
        "outer-cap:1|mid-cap:1|btn-target:2|mid-bub:3|outer-bub:3"
    );

    let card_after = elem_bounds(&tab, "card");
    let badge_after = elem_bounds(&tab, "badge");
    let (_, paint_after, _) = render_digest(&tab);
    assert_eq!(card_after.2, 320);
    assert_eq!(card_after.3, 90);
    assert!(badge_after.1 > badge_before.1, "badge must move down");
    assert_ne!(paint_before, paint_after);
    assert!(text_pos(&tab, "clicks:3").is_some());

    let stopped = eval_str(
        &mut tab,
        r#"
        window.__events = [];
        window.__stopMid = true;
        document.getElementById("btn").click();
        window.__events.join("|")
        "#,
    );
    assert_eq!(stopped, "outer-cap:1|mid-cap:1|btn-target:2|mid-bub:3");
    let card_collapsed = elem_bounds(&tab, "card");
    assert_eq!(card_collapsed.2, 140);
    assert_eq!(card_collapsed.3, 30);
    assert_ne!(card_collapsed, card_after);

    let pd = eval_str(
        &mut tab,
        r#"
        const l = document.getElementById("nav-link");
        const e1 = new MouseEvent("click", { bubbles: true, cancelable: true });
        const d1 = l.dispatchEvent(e1);
        window.__cancelNext = false;
        const e2 = new MouseEvent("click", { bubbles: true, cancelable: true });
        const d2 = l.dispatchEvent(e2);
        [d1, e1.defaultPrevented, d2, e2.defaultPrevented].join("|")
        "#,
    );
    assert_eq!(pd, "false|true|true|false");

    let (bx, by, bw, bh) = elem_bounds(&tab, "btn");
    let receipt = tab
        .act(AgentAction::ClickXY(bx + bw / 2, by + bh / 2))
        .expect("ClickXY on #btn");
    assert!(receipt.handlers_fired >= 1);
    let card_third = elem_bounds(&tab, "card");
    assert_ne!(card_third, card_collapsed);
    assert_eq!(card_third.2, 320);
}

#[test]
fn journey2_interactive_form_validation_and_visual_text_runs() {
    let html = r#"<!doctype html><html><body style="margin:0;">
      <form id="signup">
        <input id="uname" name="uname" type="text" value="" />
        <textarea id="bio" name="bio">draft</textarea>
        <select id="plan" name="plan">
          <option value="free" selected>Free</option>
          <option value="pro">Pro</option>
        </select>
        <input id="agree" name="agree" type="checkbox" />
        <button id="sub" type="submit">Apply</button>
      </form>
      <div id="validation">pending</div>
      <div id="summary">none</div>
      <script>
        const form = document.getElementById("signup");
        const uname = document.getElementById("uname");
        const bio = document.getElementById("bio");
        const plan = document.getElementById("plan");
        const agree = document.getElementById("agree");
        const valEl = document.getElementById("validation");
        const sumEl = document.getElementById("summary");
        window.__formLog = [];

        function validate() {
          const u = uname.value.trim();
          const b = bio.value.trim();
          const ok = u.length >= 3 && b.length >= 4 && agree.checked;
          valEl.textContent = ok ? "VALID" : "ERR:invalid";
          sumEl.textContent = ok
            ? "OK:" + plan.value + ":" + u + ":" + b
            : "BLOCKED:" + plan.value;
          return ok;
        }
        uname.addEventListener("input", () => {
          window.__formLog.push("input");
          validate();
        });
        plan.addEventListener("change", () => {
          window.__formLog.push("change");
          validate();
        });
        form.addEventListener("submit", (e) => {
          e.preventDefault();
          window.__formLog.push("submit:" + validate());
        });
      </script>
    </body></html>"#;

    let mut tab = boot_tab("https://spa.blindlabs.test/form", html, "", false);
    assert!(text_pos(&tab, "pending").is_some());

    eval_str(
        &mut tab,
        r#"document.getElementById("signup").dispatchEvent(
             new Event("submit", { bubbles: true, cancelable: true })
           );"#,
    );
    let (_, paint_invalid, _) = render_digest(&tab);
    assert!(text_pos(&tab, "ERR:invalid").is_some());
    assert!(text_pos(&tab, "BLOCKED:free").is_some());

    let uname_aid = tab
        .agent_snapshot()
        .nodes
        .iter()
        .find(|n| n.dom_id == "uname")
        .expect("uname action node")
        .action_id;
    tab.act(AgentAction::Type {
        target: uname_aid,
        text: "alice".to_string(),
    })
    .expect("type uname");

    let out = eval_str(
        &mut tab,
        r#"
        const bio = document.getElementById("bio");
        const plan = document.getElementById("plan");
        const agree = document.getElementById("agree");
        bio.value = "systems";
        plan.value = "pro";
        plan.dispatchEvent(new Event("change", { bubbles: true }));
        agree.checked = true;
        const subEv = new Event("submit", { bubbles: true, cancelable: true });
        const ret = document.getElementById("signup").dispatchEvent(subEv);
        [ret, subEv.defaultPrevented, window.__formLog.join("|")].join("~")
        "#,
    );
    assert_eq!(out, "false~true~submit:false|input|change|submit:true");

    let (_, paint_valid, _) = render_digest(&tab);
    assert_ne!(paint_invalid, paint_valid);
    assert!(text_pos(&tab, "VALID").is_some());
    assert!(text_pos(&tab, "OK:pro:alice:systems").is_some());
}

#[test]
fn journey3_async_fetch_headers_request_response_and_list_render() {
    let html = r#"<!doctype html><html><body style="margin:0;">
      <div id="hdr-out">hdr-pending</div>
      <ul id="feed"></ul>
      <script>
        const hdrs = new Headers([["X-Trace", "t1"]]);
        hdrs.append("X-Trace", "t2");
        hdrs.set("Accept", "application/json");
        const req = new Request("https://api.blindlabs.test/feed", {
          method: "POST",
          headers: hdrs,
          body: '{"page":2}'
        });
        req.clone().json().then((b) => {
          document.getElementById("hdr-out").textContent =
            req.method + "|" + req.headers.get("x-trace") + "|p=" + b.page;
        });
        const localResp = new Response('{"ping":"pong"}', {
          status: 201,
          headers: { "X-Local": "ok" }
        });
        window.__localEcho = "";
        localResp.clone().json().then((j) => { window.__localEcho = j.ping; });

        fetch(req)
          .then((resp) => {
            if (!resp.ok) throw new Error("http:" + resp.status);
            return resp.json();
          })
          .then((items) => {
            const ul = document.getElementById("feed");
            for (const item of items) {
              const li = document.createElement("li");
              li.id = "item-" + item.id;
              li.classList.add("feed-item");
              li.classList.add(item.tier);
              li.dataset.itemId = String(item.id);
              li.textContent = item.label;
              ul.appendChild(li);
            }
          });
      </script>
    </body></html>"#;

    let mut tab = boot_tab("https://spa.blindlabs.test/feed", html, "", true);
    assert!(text_pos(&tab, "AlphaRow").is_none());
    let pending = tab.take_pending_fetches();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].method, "POST");
    assert_eq!(pending[0].url, "https://api.blindlabs.test/feed");

    let body = concat!(
        r#"[{"id":10,"tier":"gold","label":"AlphaRow"},"#,
        r#"{"id":20,"tier":"silver","label":"BetaRow"}]"#
    );
    tab.resolve_fetch(
        pending[0].id,
        200,
        vec![("Content-Type".to_string(), "application/json".to_string())],
        body.as_bytes().to_vec(),
    );
    let _ = tab.tick_event_loop(10, 1024.0, 768.0, 8_000);

    let state = eval_str(
        &mut tab,
        r#"
        const i1 = document.getElementById("item-10");
        const i2 = document.getElementById("item-20");
        [
          window.__localEcho,
          document.getElementById("hdr-out").textContent,
          i1.classList.contains("gold"),
          i1.dataset.itemId,
          i2.classList.contains("silver"),
          i2.dataset.itemId
        ].join("|")
        "#,
    );
    assert_eq!(state, "pong|POST|t1, t2|p=2|true|10|true|20");

    let p1 = text_pos(&tab, "AlphaRow").expect("AlphaRow painted");
    let p2 = text_pos(&tab, "BetaRow").expect("BetaRow painted");
    assert!(p2.1 > p1.1, "list items must render on distinct vertical lines");
    assert!(text_pos(&tab, "POST|t1, t2|p=2").is_some());
}

#[test]
fn journey4_spa_history_push_replace_popstate_routing() {
    let html = r#"<!doctype html><html><body style="margin:0;">
      <header id="crumb">/home</header>
      <main id="view" style="width:200px;height:40px;">HomeDashboard</main>
      <div id="footer">Footer</div>
      <script>
        window.__routeLog = [];
        function renderRoute(tag) {
          const path = location.pathname + location.search;
          document.getElementById("crumb").textContent = path;
          const view = document.getElementById("view");
          if (location.pathname === "/items") {
            view.style.height = "120px";
            view.textContent = "ItemsView:" + location.search;
          } else if (location.pathname === "/settings") {
            view.style.height = "80px";
            view.textContent = "SettingsView:" + location.search;
          } else {
            view.style.height = "40px";
            view.textContent = "HomeDashboard";
          }
          window.__routeLog.push(tag + ":" + path);
        }
        window.addEventListener("popstate", (ev) => {
          const st = ev && ev.state ? ev.state.page : "none";
          renderRoute("pop(" + st + ")");
        });
      </script>
    </body></html>"#;

    let mut tab = boot_tab("https://spa.blindlabs.test/home", html, "", false);
    let view_home = elem_bounds(&tab, "view");
    let foot_home = elem_bounds(&tab, "footer");
    assert!(text_pos(&tab, "HomeDashboard").is_some());

    let push_res = eval_str(
        &mut tab,
        r#"
        const l0 = history.length;
        history.pushState({ page: "items" }, "", "/items?sort=asc");
        renderRoute("push");
        [l0, history.length, location.pathname, location.search].join("|")
        "#,
    );
    assert_eq!(push_res, "1|2|/items|?sort=asc");
    let view_items = elem_bounds(&tab, "view");
    let foot_items = elem_bounds(&tab, "footer");
    assert_eq!(view_items.3, 120);
    assert!(foot_items.1 > foot_home.1);
    assert!(text_pos(&tab, "ItemsView:?sort=asc").is_some());

    let rep_res = eval_str(
        &mut tab,
        r#"
        history.replaceState({ page: "settings" }, "", "/settings?tab=sec");
        renderRoute("replace");
        [history.length, location.pathname, location.search].join("|")
        "#,
    );
    assert_eq!(rep_res, "2|/settings|?tab=sec");
    assert_eq!(elem_bounds(&tab, "view").3, 80);
    assert!(text_pos(&tab, "SettingsView:?tab=sec").is_some());

    let pop_res = eval_str(
        &mut tab,
        r#"
        history.back();
        window.dispatchEvent(new PopStateEvent("popstate", { state: history.state }));
        [location.pathname, location.search, window.__routeLog.join(" -> ")].join("|")
        "#,
    );
    assert!(
        pop_res.starts_with("/home||push:/items?sort=asc -> replace:/settings?tab=sec -> pop(")
    );
    assert_eq!(elem_bounds(&tab, "view"), view_home);
    assert!(text_pos(&tab, "HomeDashboard").is_some());
}

#[test]
fn journey5_mutation_observer_batch_records_and_reactive_counter() {
    let html = r#"<!doctype html><html><body style="margin:0;">
      <div id="obs-root" data-phase="init">initial_text</div>
      <div id="counter">obs=0</div>
      <script>
        window.__batches = [];
        window.__totalRecs = 0;
        const root = document.getElementById("obs-root");
        const counter = document.getElementById("counter");
        const mo = new MutationObserver((records) => {
          const kinds = records.map((r) => {
            if (r.type === "attributes") return "attr:" + r.attributeName + ":" + r.oldValue;
            if (r.type === "characterData") return "char:" + r.oldValue;
            return "child:" + r.addedNodes.length;
          });
          window.__totalRecs += records.length;
          window.__batches.push(kinds.join(","));
          counter.textContent = "obs=" + window.__totalRecs + "|" + kinds.join("+");
        });
        mo.observe(root, {
          childList: true,
          attributes: true,
          characterData: true,
          subtree: true,
          attributeOldValue: true,
          characterDataOldValue: true
        });
        setTimeout(() => {
          root.setAttribute("data-phase", "active");
          root.firstChild.data = "updated_text";
          const badge = document.createElement("span");
          badge.textContent = "LIVE";
          root.appendChild(badge);
        }, 5);
      </script>
    </body></html>"#;

    let mut tab = boot_tab("https://spa.blindlabs.test/mo", html, "", true);
    let (_, paint_before, _) = render_digest(&tab);
    assert!(text_pos(&tab, "obs=0").is_some());

    let tick = tab.tick_event_loop(10, 1024.0, 768.0, 8_000);
    assert!(tick.mutations_delivered >= 3);

    let (_, paint_after, _) = render_digest(&tab);
    assert_ne!(paint_before, paint_after);
    let batch = eval_str(&mut tab, "window.__batches.join(';')");
    assert!(batch.contains("attr:data-phase:"), "missing attr record: {batch}");
    assert!(batch.contains("char:"), "missing characterData record: {batch}");
    assert!(batch.contains("child:1"), "missing childList record: {batch}");
    assert!(text_pos(&tab, "obs=3|").is_some());
    assert!(text_pos(&tab, "LIVE").is_some());

    eval_str(
        &mut tab,
        r#"
        mo.disconnect();
        document.getElementById("obs-root").setAttribute("data-phase", "closed");
        "#,
    );
    let _ = tab.tick_event_loop(20, 1024.0, 768.0, 8_000);
    assert_eq!(eval_str(&mut tab, "String(window.__totalRecs)"), "3");
}

#[test]
fn journey6_xpath_treewalker_range_and_whatwg_named_entities() {
    let html = concat!(
        "<!doctype html><html><body style=\"margin:0;\">",
        "<section id=\"sec\">",
        "<p id=\"p1\">Alpha &copy; 2026 &mdash; Beta",
        "<p id=\"p2\">Gamma &NotEqualTilde; Delta &rarr; End",
        "</section>",
        "<div id=\"frag-mount\"></div>",
        "</body></html>"
    );
    let mut tab = boot_tab("https://spa.blindlabs.test/xpath", html, "", false);

    let res = eval_str(
        &mut tab,
        r#"
        const xp = new XPathEvaluator();
        const snap = xp.evaluate("//section[@id='sec']/p", document, null, 7, null);
        const cnt = document.evaluate("count(//p)", document, null, 1, null).numberValue;
        const p1 = snap.snapshotItem(0);
        const p2 = snap.snapshotItem(1);

        const sec = document.getElementById("sec");
        const twAll = document.createTreeWalker(sec, NodeFilter.SHOW_ALL, null, false);
        const allSeen = [];
        let cur = twAll.nextNode();
        while (cur !== null) {
          allSeen.push(cur.nodeType + ":" + (cur.id || cur.textContent));
          cur = twAll.nextNode();
        }

        const twTxt = document.createTreeWalker(
          sec,
          NodeFilter.SHOW_TEXT,
          { acceptNode(n) { return n.data.includes("Gamma") ? 1 : 3; } },
          false
        );
        const gammaNode = twTxt.nextNode();

        const rng = document.createRange();
        rng.selectNodeContents(p1);
        const cloned = rng.cloneRange();
        const frag = rng.createContextualFragment("<span id='frag'>Frag &mdash; &copy;</span>");
        const extracted = rng.extractContents();
        document.getElementById("frag-mount").appendChild(frag);

        [
          NodeFilter.SHOW_ALL === 4294967295,
          snap.snapshotLength,
          cnt,
          p1.id,
          p2.id,
          p1.textContent,
          p2.textContent,
          allSeen.length,
          gammaNode ? gammaNode.data : "missing",
          cloned.collapsed,
          extracted.nodeType
        ].join("|")
        "#,
    );

    let expected_p1 = "Alpha \u{00A9} 2026 \u{2014} Beta";
    let expected_p2 = "Gamma \u{2242}\u{0338} Delta \u{2192} End";
    assert!(res.starts_with("true|2|2|p1|p2|"));
    assert!(res.contains(expected_p1), "decoded &copy;/&mdash; missing: {res}");
    assert!(res.contains(expected_p2), "decoded &NotEqualTilde;/&rarr; missing: {res}");
    assert!(res.ends_with("|true|11"), "range check failed: {res}");
    assert!(text_pos(&tab, expected_p1).is_some());
    assert!(text_pos(&tab, expected_p2).is_some());
    assert!(text_pos(&tab, "Frag \u{2014} \u{00A9}").is_some());
}

#[test]
fn journey7_utf8_streaming_pipeline_dom_and_local_storage() {
    let html = r#"<!doctype html><html><body style="margin:0;">
      <div id="stream-out">empty</div>
      <script>
        window.__streamDone = false;
        const chunks = [];
        const src = new ReadableStream({
          start(c) {
            c.enqueue("Wave-\u00e9-\u20ac!");
            c.close();
          }
        });
        const decoded = src
          .pipeThrough(new TextEncoderStream())
          .pipeThrough(new TextDecoderStream());
        const rdr = decoded.getReader();
        function pump() {
          return rdr.read().then((res) => {
            if (res.done) {
              const joined = chunks.join("");
              document.getElementById("stream-out").textContent = joined;
              localStorage.setItem("stream_key", joined);
              window.__streamDone = true;
              return joined;
            }
            chunks.push(res.value);
            return pump();
          });
        }
        pump();

        window.__splitUtf8 = "";
        new ReadableStream({
          start(c) {
            c.enqueue(new Uint8Array([0xF0, 0x9F]));
            c.enqueue(new Uint8Array([0x9A, 0x80, 0x20, 0xE2, 0x82, 0xAC]));
            c.close();
          }
        }).pipeThrough(new TextDecoderStream()).getReader().read().then((r) => {
          window.__splitUtf8 = r.value;
          localStorage.setItem("split_key", r.value);
        });
      </script>
    </body></html>"#;

    let mut tab = boot_tab("https://stream.blindlabs.test/pipe", html, "", true);
    let _ = tab.tick_event_loop(10, 1024.0, 768.0, 8_000);

    let out = eval_str(
        &mut tab,
        r#"
        const got = localStorage.getItem("stream_key");
        const splitGot = localStorage.getItem("split_key");
        const lenBefore = localStorage.length;
        localStorage.removeItem("stream_key");
        const afterRm = localStorage.getItem("stream_key");
        const lenAfter = localStorage.length;
        [
          window.__streamDone,
          got,
          splitGot,
          lenBefore,
          afterRm === null,
          lenAfter
        ].join("|")
        "#,
    );
    assert_eq!(
        out,
        "true|Wave-\u{00e9}-\u{20ac}!|\u{1F680} \u{20AC}|2|true|1"
    );
    assert!(text_pos(&tab, "Wave-\u{00e9}-\u{20ac}!").is_some());
}

#[test]
fn journey8_dynamic_css_table_and_grid_runtime_toggle() {
    let html = r#"<!doctype html><html><body style="margin:0;">
      <div id="tbl" class="as-table">
        <div id="c1" class="cell">ColA</div>
        <div id="c2" class="cell">ColB</div>
      </div>
      <div id="grid" class="grid-3">
        <div id="g1" class="tile">G1</div>
        <div id="g2" class="tile">G2</div>
        <div id="g3" class="tile">G3</div>
      </div>
    </body></html>"#;
    let css = r#"
      .as-table { display: table; width: 400px; }
      .as-table > .cell { display: table-cell; }
      .as-block { display: block; width: 400px; }
      .as-block > .cell { display: block; }
      .grid-3 { display: grid; grid-template-columns: repeat(3, 1fr); gap: 10px; width: 320px; }
      .grid-1 { display: block; width: 320px; }
      .tile { height: 24px; }
    "#;

    let mut tab = boot_tab("https://spa.blindlabs.test/layout", html, css, false);
    let c1_a = elem_bounds(&tab, "c1");
    let c2_a = elem_bounds(&tab, "c2");
    let g1_a = elem_bounds(&tab, "g1");
    let g2_a = elem_bounds(&tab, "g2");
    let g3_a = elem_bounds(&tab, "g3");
    let (_, paint_a, _) = render_digest(&tab);

    assert!(c2_a.0 > c1_a.0, "anonymous table row must place c2 right of c1");
    assert_eq!(c2_a.1, c1_a.1, "table cells must align horizontally");
    assert!(g1_a.0 < g2_a.0 && g2_a.0 < g3_a.0, "grid items must align across 3 cols");
    assert_eq!(g1_a.1, g2_a.1);
    assert_eq!(g2_a.1, g3_a.1);

    eval_str(
        &mut tab,
        r#"
        const tbl = document.getElementById("tbl");
        tbl.classList.remove("as-table");
        tbl.classList.add("as-block");
        const grid = document.getElementById("grid");
        grid.classList.remove("grid-3");
        grid.classList.add("grid-1");
        "#,
    );

    let c1_b = elem_bounds(&tab, "c1");
    let c2_b = elem_bounds(&tab, "c2");
    let g1_b = elem_bounds(&tab, "g1");
    let g2_b = elem_bounds(&tab, "g2");
    let g3_b = elem_bounds(&tab, "g3");
    let (_, paint_b, _) = render_digest(&tab);

    assert_ne!(paint_a, paint_b);
    assert_eq!(c1_b.0, c2_b.0, "block cells must share x");
    assert!(c2_b.1 > c1_b.1, "block c2 must stack below c1");
    assert!(g2_b.1 > g1_b.1 && g3_b.1 > g2_b.1, "block tiles must stack vertically");
    assert_ne!((c2_a, g3_a), (c2_b, g3_b));
}

#[test]
fn journey9_splitmix64_counterfactual_and_zeroed_history_knockout() {
    let mut rng = SplitMix64(0x5630_3032_3131_E2E9);
    let x1 = rng.range_u32(100, 499);
    let x2 = rng.range_u32(500, 999);
    assert_ne!(x1, x2);

    let run_journey = |seed: u32, perform_actions: bool| {
        let html = r#"<!doctype html><html><body style="margin:0;">
          <input id="q" type="text" value="" />
          <button id="add">Add</button>
          <div id="route">/init</div>
          <ul id="items"></ul>
          <script>
            const q = document.getElementById("q");
            const add = document.getElementById("add");
            const route = document.getElementById("route");
            const items = document.getElementById("items");
            add.addEventListener("click", () => {
              const li = document.createElement("li");
              li.textContent = "Row-" + q.value;
              items.appendChild(li);
              history.pushState({ q: q.value }, "", "/search?q=" + q.value);
              route.textContent = location.pathname + location.search;
            });
          </script>
        </body></html>"#;
        let mut tab = boot_tab("https://spa.blindlabs.test/app", html, "", false);
        if perform_actions {
            let input_aid = tab
                .agent_snapshot()
                .nodes
                .iter()
                .find(|n| n.dom_id == "q")
                .expect("q input")
                .action_id;
            tab.act(AgentAction::Type {
                target: input_aid,
                text: format!("S{seed}"),
            })
            .expect("type seed");
            let (bx, by, bw, bh) = elem_bounds(&tab, "add");
            tab.act(AgentAction::ClickXY(bx + bw / 2, by + bh / 2))
                .expect("click add");
        }
        (render_digest(&tab), elem_bounds(&tab, "items"))
    };

    let ((sha1, paint1, runs1), box1) = run_journey(x1, true);
    let ((sha2, paint2, runs2), box2) = run_journey(x2, true);
    let ((sha0, paint0, runs0), box0) = run_journey(x1, false);

    assert_ne!(sha1, sha2, "distinct inputs must produce distinct state hashes");
    assert_ne!(paint1, paint2, "distinct inputs must produce distinct paint_cmds");
    assert_ne!(runs1, runs2, "distinct inputs must produce distinct text_runs");
    assert_eq!(box1, box2, "parallel journeys have matching container geometry");

    assert_ne!(sha1, sha0, "zeroed-history knockout must differ in state hash");
    assert_ne!(paint1, paint0, "zeroed-history knockout must differ in paint_cmds");
    assert_ne!(runs1, runs0, "zeroed-history knockout must differ in text_runs");
    assert_ne!(box1, box0, "zeroed-history knockout must differ in container height");
}
