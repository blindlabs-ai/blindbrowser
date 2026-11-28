#![forbid(unsafe_code)]

use blindbrowser::{BrowserTab, JsPolicy, PaintCmd};

fn scene_texts(tab: &BrowserTab) -> Vec<String> {
    tab.layout()
        .paint_cmds
        .iter()
        .filter_map(|cmd| match cmd {
            PaintCmd::TextRun { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn click_node_dispatches_zerojs_listener_and_mutates_painted_scene() {
    let html = r#"
        <!doctype html>
        <html>
          <body>
            <button id="inc">Increment</button>
            <div id="status">count=0</div>
            <button id="arrow_btn">Toggle</button>
            <div id="flag">flag=off</div>
            <script>
              let n = 0;
              function onHit() {
                n = n + 1;
                document.getElementById("status").setText("count=" + n);
              }
              document.getElementById("inc").addEventListener("click", onHit);
              document.getElementById("arrow_btn").addEventListener("click", () => {
                document.getElementById("flag").setText("flag=on");
              });
            </script>
          </body>
        </html>
    "#;
    let mut tab = BrowserTab::new(900, 600);
    let report = tab
        .load_page("https://blindlabs.ai/app", html, "", JsPolicy::default())
        .expect("load interactive page");
    assert_eq!(report.scripts_executed, 1);

    let before_cmds = tab.layout().paint_cmds.clone();
    let before_texts = scene_texts(&tab);
    assert!(before_texts.iter().any(|t| t.contains("count=0")));
    assert!(!before_texts.iter().any(|t| t.contains("count=1")));

    let btn_nid = tab
        .document()
        .get_element_by_id("inc")
        .expect("missing #inc button");
    let receipt = tab.click_node(btn_nid).expect("click_node #inc");
    assert_eq!(receipt.handlers_fired, 1);
    assert_eq!(receipt.target_node, btn_nid);

    let after_cmds = tab.layout().paint_cmds.clone();
    let after_texts = scene_texts(&tab);
    assert_ne!(before_cmds, after_cmds, "clicking #inc must mutate LayoutScene paint_cmds");
    assert!(after_texts.iter().any(|t| t.contains("count=1")));

    let receipt2 = tab.click_node(btn_nid).expect("second click_node #inc");
    assert_eq!(receipt2.handlers_fired, 1);
    assert!(scene_texts(&tab).iter().any(|t| t.contains("count=2")));

    let arrow_nid = tab
        .document()
        .get_element_by_id("arrow_btn")
        .expect("missing #arrow_btn");
    let receipt3 = tab.click_node(arrow_nid).expect("click_node #arrow_btn");
    assert_eq!(receipt3.handlers_fired, 1);
    assert!(scene_texts(&tab).iter().any(|t| t.contains("flag=on")));

    assert!(tab.click_node(999_999).is_err(), "invalid NodeId must fail closed");
}

#[test]
fn set_input_value_and_form_submit_url_encode_query() {
    let html = r#"
        <!doctype html>
        <html>
          <body>
            <form action="https://www.youtube.com/results" method="get">
              <input id="q" type="text" name="search_query" value="" placeholder="Search YouTube">
              <input type="hidden" name="sp" value="EgIQAQ">
              <button id="go" type="submit">Search</button>
            </form>
          </body>
        </html>
    "#;
    let mut tab = BrowserTab::new(900, 600);
    tab.load_page("https://www.youtube.com/", html, "", JsPolicy::default())
        .expect("load search form");

    let before_cmds = tab.layout().paint_cmds.clone();
    let q_nid = tab.document().get_element_by_id("q").expect("missing #q");
    let go_nid = tab.document().get_element_by_id("go").expect("missing #go");

    assert!(tab.set_input_value(q_nid, "rust os & kernel"));
    let after_cmds = tab.layout().paint_cmds.clone();
    assert_ne!(before_cmds, after_cmds, "set_input_value must repaint input text");
    assert!(scene_texts(&tab).iter().any(|t| t.contains("rust os & kernel")));

    let url_from_input = tab.form_submit_url(q_nid).expect("submit url from input");
    let url_from_btn = tab.form_submit_url(go_nid).expect("submit url from button");
    assert_eq!(
        url_from_input,
        "https://www.youtube.com/results?search_query=rust+os+%26+kernel&sp=EgIQAQ"
    );
    assert_eq!(url_from_btn, url_from_input);
}
