use super::*;
use crate::agent_dom::BrowserTab;
use crate::html5_tree::parse_html5;
use crate::reg_vm::RegVm;
use crate::zero_js_dom::{JsPolicy, JsVal};

#[test]
fn ytd_card_shadow_slot_composed_iter_counterfactual() {
    let mut doc = parse_html5(
        "<div id=\"feed\"><ytd-card id=\"c1\">\
         <span slot=\"title\">Feynman</span><p>Optics</p></ytd-card></div>",
    );
    let card = doc.get_element_by_id("c1").expect("ytd-card");
    let light_composed: Vec<NodeId> = doc.composed_tree(card).collect();
    let light_children = doc.composed_children(card);
    let light_text = doc.composed_text_content(card);
    assert_eq!(light_text, "FeynmanOptics");

    let sr = doc.attach_shadow(card, ShadowMode::Open).expect("attachShadow");
    doc.set_inner_html(
        sr,
        "<div class=\"shell\"><header><slot name=\"title\">Fallback</slot></header>\
         <main><slot></slot></main><aside><slot name=\"badge\">Live</slot></aside></div>",
    )
    .expect("shadow innerHTML");

    let shadow_composed: Vec<NodeId> = doc.composed_tree(card).collect();
    let shadow_children = doc.composed_children(card);
    let shadow_text = doc.composed_text_content(card);

    assert_ne!(shadow_composed, light_composed);
    assert_ne!(shadow_children, light_children);
    assert_eq!(shadow_children.len(), 1);
    assert_eq!(
        doc.element(*shadow_children.first().expect("shell"))
            .map(|e| e.tag.as_str()),
        Some("div")
    );
    assert_eq!(shadow_text, "FeynmanOpticsLive");

    let title_span = doc.query_selector("span").expect("span");
    let slot_id = doc
        .node(title_span)
        .and_then(|n| n.assigned_slot)
        .expect("assigned slot");
    assert_eq!(doc.assigned_nodes(slot_id), vec![title_span]);
}

#[test]
fn mutation_observer_fires_on_all_four_ops_and_document_fragment() {
    let mut doc = parse_html5("<div id=\"app\"><p id=\"seed\">Init</p></div>");
    let app = doc.get_element_by_id("app").expect("app");
    let seed = doc.get_element_by_id("seed").expect("seed");

    let obs = doc.create_mutation_observer();
    doc.observe_mutations(
        obs,
        app,
        MutationObserverInit {
            child_list: true,
            attributes: true,
            character_data: true,
            subtree: true,
            attribute_old_value: true,
            character_data_old_value: true,
            attribute_filter: Vec::new(),
        },
    )
    .expect("observe");

    // 1. Insert via DocumentFragment + insertBefore
    let frag = doc.create_document_fragment();
    let a = doc.create_element("span");
    let b = doc.create_element("em");
    let _ = doc.append_child(frag, a);
    let _ = doc.append_child(frag, b);
    assert_eq!(doc.node(frag).map(|n| n.children.len()), Some(2));
    doc.insert_before(app, frag, Some(seed)).expect("insertBefore frag");
    assert_eq!(doc.node(frag).map(|n| n.children.len()), Some(0));

    // 2. SetAttr via classList + dataset
    assert!(doc.class_list_add(a, "card"));
    assert!(doc.class_list_contains(a, "card"));
    assert!(!doc.class_list_toggle(a, "card", None));
    assert!(doc.dataset_set(a, "videoId", "abc123"));
    assert_eq!(doc.dataset_get(a, "videoId"), Some("abc123"));

    // 3. SetText
    assert!(doc.set_text_content(seed, "Updated"));

    // 4. Remove + replaceChild + cloneNode
    let cloned = doc.clone_node(b, true).expect("cloneNode");
    assert_ne!(cloned, b);
    let replaced = doc.replace_child(app, cloned, b).expect("replaceChild");
    assert_eq!(replaced, b);
    let removed = doc.remove_child(app, cloned).expect("removeChild");
    assert_eq!(removed, cloned);

    let records = doc.take_mutation_records(obs);
    let has_insert = records.iter().any(|r| r.op == MutationOpKind::Insert);
    let has_attr = records.iter().any(|r| {
        r.op == MutationOpKind::SetAttr && r.attribute_name.as_deref() == Some("data-video-id")
    });
    let has_text = records.iter().any(|r| {
        r.op == MutationOpKind::SetText && r.old_value.as_deref() == Some("Init")
    });
    let has_remove = records.iter().any(|r| r.op == MutationOpKind::Remove);
    assert!(has_insert && has_attr && has_text && has_remove);

    // Counterfactual: disconnected observer collects zero records
    doc.disconnect_mutation_observer(obs);
    assert!(doc.set_attr(a, "title", "muted"));
    let after_disconnect = doc.take_mutation_records(obs);
    assert_ne!(records.len(), after_disconnect.len());
    assert!(after_disconnect.is_empty());
}

#[test]
fn custom_elements_define_get_when_defined_and_shadow_upgrade() {
    let mut doc = parse_html5(
        "<section><ytd-card id=\"c1\" theme=\"dark\">\
         <span slot=\"title\">Title</span></ytd-card></section>",
    );
    let card = doc.get_element_by_id("c1").expect("card");
    let before_composed: Vec<NodeId> = doc.composed_tree(card).collect();

    let waiter = doc
        .when_custom_element_defined("ytd-card")
        .expect("whenDefined");
    let ticket = match waiter {
        WhenDefinedStatus::Pending(t) => t,
        WhenDefinedStatus::Resolved(_) => panic!("expected pending waiter"),
    };
    assert!(!doc.custom_elements.is_waiter_resolved(ticket));
    assert!(doc.get_custom_element("ytd-card").is_none());

    let resolved = doc
        .define_custom_element(CustomElementDef {
            name: "ytd-card".to_string(),
            ctor_tag: "YtdCard".to_string(),
            observed_attrs: vec!["theme".to_string()],
            shadow_template_html: Some(
                "<style>.host{color:#fff}</style>\
                 <div class=\"ytd\"><slot name=\"title\"></slot></div>"
                    .to_string(),
            ),
            shadow_mode: Some(ShadowMode::Open),
        })
        .expect("define");
    assert_eq!(resolved, vec![ticket]);
    assert!(doc.custom_elements.is_waiter_resolved(ticket));
    assert!(doc.get_custom_element("ytd-card").is_some());
    assert!(doc.custom_elements.is_upgraded(card));
    assert!(doc.shadow_root_of(card).is_some());
    assert_eq!(doc.shadow_styles.len(), 1);
    assert!(doc.styles.is_empty());

    let after_composed: Vec<NodeId> = doc.composed_tree(card).collect();
    assert_ne!(before_composed, after_composed);

    assert!(doc.set_attr(card, "theme", "light"));
    let evs = doc.custom_elements.take_events();
    assert!(evs.iter().any(|e| matches!(e.kind, CustomElementEventKind::Upgraded)));
    assert!(evs.iter().any(|e| matches!(e.kind, CustomElementEventKind::Connected)));
    assert!(evs.iter().any(|e| matches!(
        &e.kind,
        CustomElementEventKind::AttributeChanged { name, new_value, .. }
        if name == "theme" && new_value.as_deref() == Some("light")
    )));
}

#[test]
fn sanitized_inner_html_and_react_event_delegation_capture_bubble_retarget() {
    let mut doc = parse_html5("<div id=\"root\"><ytd-card id=\"card\"></ytd-card></div>");
    let root = doc.get_element_by_id("root").expect("root");
    let card = doc.get_element_by_id("card").expect("card");
    let sr = doc.attach_shadow(card, ShadowMode::Open).expect("shadow");
    doc.set_inner_html(
        sr,
        "<script>pwn()</script><iframe src=\"x\"></iframe>\
         <a href=\"javascript:evil()\" onclick=\"bad()\">Link</a>\
         <button id=\"like\">Like</button>",
    )
    .expect("sanitized innerHTML");
    assert!(doc.scripts.is_empty());
    assert!(doc.stats.stripped_tags >= 1);
    assert!(doc.stats.stripped_attrs >= 1);
    assert!(doc.stats.stripped_urls >= 1);

    let btn = doc.get_element_by_id("like").expect("like btn");
    let _ = doc.add_event_listener(root, "click", true, false, "root-capture");
    let _ = doc.add_event_listener(btn, "click", false, false, "btn-target");
    let _ = doc.add_event_listener(card, "click", false, false, "card-bubble");
    let _ = doc.add_event_listener(root, "click", false, false, "react-root-bubble");

    let mut ev_full = DomEvent::new("click", btn, true, true, true);
    let res_full = doc.dispatch_event_with(&mut ev_full, |_ev, _tag| {});
    let tags_full: Vec<&str> = res_full.trace.iter().map(|t| t.handler_tag.as_str()).collect();
    assert_eq!(
        tags_full,
        vec!["root-capture", "btn-target", "card-bubble", "react-root-bubble"]
    );
    let root_entry = res_full.trace.last().expect("root bubble");
    assert_eq!(root_entry.retargeted_target, card);
    assert_ne!(root_entry.retargeted_target, btn);

    let mut ev_stop = DomEvent::new("click", btn, true, true, true);
    let res_stop = doc.dispatch_event_with(&mut ev_stop, |ev, tag| {
        if tag == "btn-target" {
            ev.prevent_default();
        }
        if tag == "card-bubble" {
            ev.stop_propagation();
        }
    });
    assert!(res_stop.default_prevented);
    assert!(res_stop.propagation_stopped);
    assert_ne!(res_full.trace.len(), res_stop.trace.len());
    assert_eq!(res_stop.trace.len(), 3);
}

#[test]
fn zerojs_and_browser_tab_shadow_delegation_end_to_end() {
    let mut doc = parse_html5(
        "<div id=\"root\"><ytd-card id=\"card\">\
         <span slot=\"t\">Hi</span></ytd-card></div>",
    );
    let mut vm = RegVm::new(JsPolicy::default());
    let out = vm
        .eval_ts_with_doc(
            "let c = document.getElementById('card');\
             let sr = c.attachShadow({ mode: 'open' });\
             sr.innerHTML = '<div class=\"in\"><slot name=\"t\"></slot></div>';\
             c.classList.add('active');\
             c.dataset.itemId = 'v42';\
             let f = document.createDocumentFragment();\
             let n = document.createElement('p');\
             n.textContent = 'Tail';\
             f.appendChild(n);\
             c.appendChild(f);\
             c.dataset.itemId;",
            Some(&mut doc),
        )
        .expect("regvm shadow");
    assert_eq!(vm.word_to_jsval(out), JsVal::Str("v42".to_string()));
    assert!(doc.class_list_contains(doc.get_element_by_id("card").expect("card"), "active"));

    let mut tab = BrowserTab::new(1024, 768);
    let html = "<div id=\"root\"><ytd-card id=\"card\">\
        <template shadowrootmode=\"open\"><button id=\"inner\">Go</button></template>\
        </ytd-card></div>\
        <script>let hits = 0; document.getElementById('root').addEventListener('click', \
        function() { hits = hits + 1; console.log('react-delegated:' + hits); });</script>";
    let _ = tab
        .load_page("https://blindlabs.ai/app", html, "", JsPolicy::default())
        .expect("load_page");
    let inner_btn = tab.document().get_element_by_id("inner").expect("inner button");
    let receipt = tab.click_node(inner_btn).expect("click inner shadow button");
    assert_eq!(receipt.handlers_fired, 1);
    assert!(receipt.console_logs.iter().any(|l| l == "react-delegated:1"));
}
