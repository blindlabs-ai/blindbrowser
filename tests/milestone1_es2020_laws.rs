//! Counterfactual Milestone-1 ES2020 + Browser Globals + External Script & Fetch Laws.

use blindbrowser::{BrowserTab, FetchHook, JsPolicy, JsTrap, JsVal, JsWord, PaintCmd, RegVm};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

fn paint_texts(tab: &BrowserTab) -> Vec<String> {
    tab.layout()
        .paint_cmds
        .iter()
        .filter_map(|c| match c {
            PaintCmd::TextRun { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn class_extends_super_ctor_and_super_method_counterfactual() {
    let mut vm = RegVm::new(JsPolicy::default());
    let src = r#"
class Animal {
  constructor(name) {
    this.name = name;
  }
  describe() {
    return "Animal:" + this.name;
  }
}
class Dog extends Animal {
  constructor(name, breed) {
    super(name);
    this.breed = breed;
  }
  describe() {
    return super.describe() + "/" + this.breed;
  }
}
const base = new Animal("Rex");
const sub = new Dog("Rex", "Malinois");
[base.describe(), sub.describe()].join("|")
"#;
    let out = vm.eval_ts(src).expect("class extends + super must evaluate");
    let text = vm.word_to_jsval(out);
    assert_eq!(text, JsVal::Str("Animal:Rex|Animal:Rex/Malinois".to_string()));

    let mut vm_base = RegVm::new(JsPolicy::default());
    let base_only = vm_base
        .eval_ts(r#"class Animal { constructor(n) { this.n = n; } describe() { return "Animal:" + this.n; } } new Animal("Rex").describe()"#)
        .expect("base class");
    assert_ne!(vm.word_to_jsval(out), vm_base.word_to_jsval(base_only));
}

#[test]
fn try_catch_finally_throw_and_security_traps_fail_closed() {
    let mut vm_throw = RegVm::new(JsPolicy::default());
    let thrown = vm_throw
        .eval_ts(r#"
let trace = "start";
try {
  trace = trace + ">try";
  throw "boom_42";
  trace = trace + ">unreachable";
} catch (e) {
  trace = trace + ">catch:" + e;
} finally {
  trace = trace + ">finally";
}
trace
"#)
        .expect("try/catch/finally throw");

    let mut vm_clean = RegVm::new(JsPolicy::default());
    let clean = vm_clean
        .eval_ts(r#"
let trace = "start";
try {
  trace = trace + ">try";
} catch (e) {
  trace = trace + ">catch:" + e;
} finally {
  trace = trace + ">finally";
}
trace
"#)
        .expect("try/catch/finally clean");

    let s_throw = vm_throw.word_to_jsval(thrown);
    let s_clean = vm_clean.word_to_jsval(clean);
    assert_eq!(s_throw, JsVal::Str("start>try>catch:boom_42>finally".to_string()));
    assert_eq!(s_clean, JsVal::Str("start>try>finally".to_string()));
    assert_ne!(s_throw, s_clean);

    // Security traps MUST remain uncatchable
    let mut vm_fuel = RegVm::new(JsPolicy { max_fuel: 200, ..JsPolicy::default() });
    let fuel_res = vm_fuel.eval_ts("try { while (true) {} } catch (e) { 'escaped'; }");
    assert_eq!(fuel_res, Err(JsTrap::FuelExhausted));

    let mut vm_proto = RegVm::new(JsPolicy::default());
    let proto_res = vm_proto.eval_ts(r#"try { const o = {}; o["__proto__"] = 1; } catch (e) { "escaped"; }"#);
    assert_eq!(proto_res, Err(JsTrap::PrototypePollutionBlocked));

    let mut vm_eval = RegVm::new(JsPolicy::default());
    assert_eq!(vm_eval.eval_ts(r#"window["eval"] = 1;"#), Err(JsTrap::DynamicCodeForbidden));
    assert_eq!(
        vm_eval.eval_ts(r#"try { window["eval"] = 1; } finally { 1; }"#),
        Err(JsTrap::DynamicCodeForbidden)
    );
    assert_eq!(
        vm_eval.eval_ts(r#"let caught = false; try { window["eval"] = 1; } catch (e) { caught = e instanceof EvalError; } caught;"#),
        Ok(JsWord::TRUE)
    );
    assert_eq!(vm_eval.eval_ts("eval('1+1')"), Err(JsTrap::DynamicCodeForbidden));
}

#[test]
fn promise_then_catch_sync_throw_and_promise_all_counterfactual() {
    let mut vm = RegVm::new(JsPolicy::default());
    let res = vm
        .eval_ts(r#"
let resolved = 0;
let caught = "";
let syncCaught = "";
let allSum = 0;

new Promise((resolve) => resolve(21))
  .then((v) => v * 2)
  .then((v) => { resolved = v; });

new Promise((_, reject) => reject("bad_net"))
  .catch((e) => { caught = "rec:" + e; });

new Promise(() => { throw "ctor_boom"; })
  .catch((e) => { syncCaught = "sync:" + e; });

Promise.all([Promise.resolve(10), Promise.resolve(20), 12])
  .then((arr) => { allSum = arr[0] + arr[1] + arr[2]; });
"#)
        .expect("promise chains + Promise.all");
    let _ = res;
    let summary = vm
        .eval_ts(r#"resolved + "|" + caught + "|" + syncCaught + "|" + allSum"#)
        .expect("read settled promise globals");
    let got = vm.word_to_jsval(summary);
    assert_eq!(got, JsVal::Str("42|rec:bad_net|sync:ctor_boom|42".to_string()));

    // Counterfactual: rejected Promise never runs .then handler
    let mut vm_rej = RegVm::new(JsPolicy::default());
    vm_rej
        .eval_ts(r#"
let ranThen = false;
let ranCatch = false;
Promise.reject("nope")
  .then(() => { ranThen = true; })
  .catch(() => { ranCatch = true; });
"#)
        .expect("rejected promise");
    let flags = vm_rej.eval_ts(r#"ranThen + ":" + ranCatch"#).expect("flags");
    assert_eq!(vm_rej.word_to_jsval(flags), JsVal::Str("false:true".to_string()));
    assert_ne!(got, vm_rej.word_to_jsval(flags));
}

#[test]
fn object_define_property_and_const_reassignment_traps() {
    let mut vm = RegVm::new(JsPolicy::default());
    let defined = vm
        .eval_ts(r#"
const o = { a: 1 };
Object.defineProperty(o, "score", { value: 99 });
o.a + o.score
"#)
        .expect("Object.defineProperty value");
    assert_eq!(vm.word_to_jsval(defined), JsVal::Num(100.0));

    let mut vm_before = RegVm::new(JsPolicy::default());
    let plain = vm_before.eval_ts(r#"const o = { a: 1 }; o.a"#).expect("plain");
    assert_ne!(vm.word_to_jsval(defined), vm_before.word_to_jsval(plain));

    let own_proto = vm.eval_ts(
        r#"
        const dp = {};
        Object.defineProperty(dp, "__proto__", { value: 1 });
        Object.hasOwn(dp, "__proto__")
            && dp["__proto__"] === 1
            && Object.getPrototypeOf(dp) === Object.prototype
            && typeof ({}).polluted === "undefined";
        "#,
    );
    assert_eq!(own_proto, Ok(JsWord::TRUE));
    let proto_err = vm.eval_ts(
        r#"Object.defineProperty(Object.prototype, "__proto__", { value: 1 })"#,
    );
    assert_eq!(proto_err, Err(JsTrap::PrototypePollutionBlocked));

    let eval_err = vm.eval_ts(r#"Object.defineProperty(window, "eval", { value: 1 })"#);
    assert_eq!(eval_err, Err(JsTrap::DynamicCodeForbidden));

    let const_err = vm.eval_ts("const TOP_CONST = 7; TOP_CONST = 8;");
    assert!(
        matches!(const_err, Err(JsTrap::TypeError(_))),
        "reassigning top-level const must trap: {const_err:?}"
    );
}

#[test]
fn browser_globals_location_navigator_timers_and_multishare_scripts() {
    let mut vm_a = RegVm::new(JsPolicy::default());
    vm_a.set_page_url("https://app.blindlabs.test/dash/v1?mode=pro#metrics");
    let info_a = vm_a
        .eval_ts(r#"
let order = "";
queueMicrotask(() => { order = order + "M"; });
setTimeout(() => { order = order + "T"; }, 0);
console.log("ua=" + navigator.userAgent);
const same = (window === globalThis && globalThis === self);
same + "|" + location.origin + "|" + location.hostname + "|" + location.pathname + "|" + location.search + "|" + location.hash
"#)
        .expect("browser globals eval");
    let order_a = vm_a.eval_ts("order").expect("drained timers");
    assert_eq!(
        vm_a.word_to_jsval(info_a),
        JsVal::Str("true|https://app.blindlabs.test|app.blindlabs.test|/dash/v1|?mode=pro|#metrics".to_string())
    );
    assert_eq!(vm_a.word_to_jsval(order_a), JsVal::Str("MT".to_string()));
    assert!(vm_a.console_logs().iter().any(|l| l.contains("BlindBrowser")));

    let mut vm_b = RegVm::new(JsPolicy::default());
    vm_b.set_page_url("https://other.example/home");
    let info_b = vm_b.eval_ts("location.origin + location.pathname").expect("other url");
    assert_ne!(vm_a.word_to_jsval(info_a), vm_b.word_to_jsval(info_b));

    // Multi-script shared top-level globals in BrowserTab
    let html_multi = r#"<!doctype html><html><body>
      <div id="sum">0</div>
      <script>var sharedX = 1; let sharedY = 40;</script>
      <script>
        const out = document.getElementById("sum");
        out.textContent = "TOTAL=" + (window.sharedX + sharedY + 1);
      </script>
    </body></html>"#;
    let mut tab_multi = BrowserTab::new(640, 480);
    let rep_multi = tab_multi
        .load_page("https://app.blindlabs.test/", html_multi, "", JsPolicy::default())
        .expect("multi-script load");
    assert_eq!(rep_multi.scripts_executed, 2);
    let texts_multi = paint_texts(&tab_multi);
    assert!(texts_multi.iter().any(|t| t == "TOTAL=42"), "missing shared global sum: {texts_multi:?}");

    // Counterfactual: second script alone lacks first script's globals
    let html_single = r#"<!doctype html><html><body>
      <div id="sum">0</div>
      <script>
        const out = document.getElementById("sum");
        out.textContent = "TOTAL=" + (window.sharedX ? 42 : 0);
      </script>
    </body></html>"#;
    let mut tab_single = BrowserTab::new(640, 480);
    let _ = tab_single.load_page("https://app.blindlabs.test/", html_single, "", JsPolicy::default());
    let texts_single = paint_texts(&tab_single);
    assert_ne!(texts_multi, texts_single);
}

#[test]
fn external_script_and_fetch_render_dom_cards_and_audit_egress_traps() {
    let html = r#"<!doctype html><html><body>
      <div id="app">STATIC_LOADING</div>
      <script src="/app.js"></script>
      <script src="https://evil.test/tok_secret.js"></script>
      <script src="../escape.js"></script>
    </body></html>"#;

    let app_js = r##"
class Card {
  constructor(name) { this.name = name; }
  render() { return "ITEM:" + this.name; }
}
class LiveCard extends Card {
  constructor(name, rank) { super(name); this.rank = rank; }
  render() { return super.render() + "#" + this.rank; }
}
fetch("/api/cards.json")
  .then((r) => r.json())
  .then((rows) => {
    const root = document.getElementById("app");
    root.textContent = "HYDRATED";
    rows.forEach((row) => {
      const c = new LiveCard(row.name, row.rank);
      const p = document.createElement("p");
      p.textContent = c.render();
      root.appendChild(p);
    });
  });
"##;
    let cards_json = r#"[{"name":"Vector","rank":1},{"name":"Airlock","rank":2}]"#;

    let loader_calls = Arc::new(AtomicUsize::new(0));
    let loader_calls_clone = Arc::clone(&loader_calls);
    let script_hook = FetchHook::new(move |url: &str| {
        loader_calls_clone.fetch_add(1, Ordering::AcqRel);
        if url == "https://portal.test/app.js" {
            Ok(app_js.to_string())
        } else {
            Err(format!("unexpected script url: {url}"))
        }
    });
    let fetch_hook = FetchHook::new(move |url: &str| {
        if url == "https://portal.test/api/cards.json" {
            Ok(cards_json.to_string())
        } else {
            Err(format!("unexpected fetch url: {url}"))
        }
    });

    let mut tab_on = BrowserTab::new(800, 600);
    tab_on.set_script_loader(script_hook);
    tab_on.set_fetch_hook(fetch_hook);
    let rep_on = tab_on
        .load_page("https://portal.test/", html, "", JsPolicy::default())
        .expect("load external script + fetch SPA");

    assert_eq!(rep_on.scripts_executed, 1, "only /app.js should execute: {rep_on:?}");
    assert_eq!(
        loader_calls.load(Ordering::Acquire),
        1,
        "script_loader must NEVER be invoked for tok_ or .. URLs"
    );
    assert!(
        rep_on.egress_attempts.iter().any(|u| u.contains("tok_secret.js")),
        "missing tok_ egress audit record: {:?}",
        rep_on.egress_attempts
    );
    assert!(
        rep_on.egress_attempts.iter().any(|u| u.contains("escape.js")),
        "missing path-traversal egress audit record: {:?}",
        rep_on.egress_attempts
    );
    let egress_blocks = rep_on
        .blocked_traps
        .iter()
        .filter(|t| matches!(t, JsTrap::EgressBlocked(_)))
        .count();
    assert!(egress_blocks >= 2, "expected >=2 EgressBlocked traps, got {:?}", rep_on.blocked_traps);

    let texts_on = paint_texts(&tab_on);
    assert!(texts_on.iter().any(|t| t == "HYDRATED"), "missing HYDRATED: {texts_on:?}");
    assert!(texts_on.iter().any(|t| t == "ITEM:Vector#1"), "missing card 1: {texts_on:?}");
    assert!(texts_on.iter().any(|t| t == "ITEM:Airlock#2"), "missing card 2: {texts_on:?}");

    // Counterfactual: no hooks leaves static placeholder untouched
    let mut tab_off = BrowserTab::new(800, 600);
    let rep_off = tab_off
        .load_page("https://portal.test/", html, "", JsPolicy::default())
        .expect("load counterfactual tab");
    assert_eq!(rep_off.scripts_executed, 0);
    let texts_off = paint_texts(&tab_off);
    assert_ne!(texts_on, texts_off);
    assert!(texts_off.iter().any(|t| t == "STATIC_LOADING"));
    assert!(!texts_off.iter().any(|t| t == "ITEM:Vector#1"));

    // Allowlist enforcement blocks non-allowlisted external script host before loader runs
    let blocked_calls = Arc::new(AtomicUsize::new(0));
    let blocked_calls_clone = Arc::clone(&blocked_calls);
    let mut policy_allow = JsPolicy::default();
    policy_allow.net.allowed_hosts = vec!["allowed.test".to_string()];
    let mut tab_allow = BrowserTab::new(800, 600);
    tab_allow.set_script_loader(FetchHook::new(move |_| {
        blocked_calls_clone.fetch_add(1, Ordering::AcqRel);
        Ok("window.pwn = 1;".to_string())
    }));
    let rep_allow = tab_allow
        .load_page(
            "https://allowed.test/",
            r#"<body><script src="https://unlisted.test/x.js"></script></body>"#,
            "",
            policy_allow,
        )
        .expect("allowlist check");
    assert_eq!(rep_allow.scripts_executed, 0);
    assert_eq!(blocked_calls.load(Ordering::Acquire), 0);
    assert!(rep_allow.blocked_traps.iter().any(|t| matches!(t, JsTrap::EgressBlocked(_))));
}

#[test]
fn class_static_extends_es5_ctor_bound_error_and_signal2_traps() {
    let mut vm = RegVm::new(JsPolicy::default());
    let res = vm
        .eval_ts(r#"
class Base {
  static tag = "BASE";
  static greet(x) { return this.tag + ":" + x; }
  static shadow() { return "base_s"; }
}
class Sub extends Base {
  static shadow() { return "sub_s"; }
}
const tear = Sub.greet;
let tearErr = "";
try { tear("hi"); } catch (e) { tearErr = e.name + ":" + (e instanceof TypeError); }
const inst = new Sub();
const ns = {
  BaseFn: function(v) { this.v = v; }
};
ns.BaseFn.prototype.read = function() { return "es5:" + this.v; };
class FromEs5 extends ns.BaseFn {
  constructor(v, extra) { super(v); this.extra = extra; }
}
const e5 = new FromEs5(7, "ok");

class MyErr extends Error {
  constructor(m, code) { super(m); this.code = code; }
}
const err = new MyErr("boom", 503);

class BoundBase {
  constructor(a, b) { this.sum = a + b; }
}
const BoundCtor = BoundBase.bind(null, 10);
class FromBound extends BoundCtor {
  constructor(b) { super(b); }
}
const eb = new FromBound(32);

const fnCtx = { val: 99 };
function readVal(k) { return this.val + k; }
const boundByApply = readVal.call.apply(readVal.bind, [readVal, fnCtx]);

[
  Sub.tag,
  Sub.shadow(),
  Sub.greet("hi"),
  tearErr,
  String(inst.m === undefined),
  String(inst.constructor === Sub),
  e5.read() + "/" + e5.extra,
  String(e5 instanceof ns.BaseFn && e5 instanceof FromEs5),
  err.name + ":" + err.message + ":" + err.code + ":" + (err instanceof Error),
  String(eb.sum),
  String(boundByApply(1)),
  new Date(1970, 1, 1).toUTCString()
].join("|")
"#)
        .expect("class static, extends es5/Error/bound, and Date.toUTCString");
    assert_eq!(
        vm.word_to_jsval(res),
        JsVal::Str("BASE|sub_s|BASE:hi|TypeError:true|true|true|es5:7/ok|true|Error:boom:503:true|42|100|Sun, 01 Feb 1970 00:00:00 GMT".to_string())
    );

    // Signal-2 immutable prototype and __proto__ mutation traps
    for trap_src in [
        "class C {} C.__proto__ = {};",
        "Error.prototype.polluted = 1;",
        "class D extends Error {} D.prototype; Error.prototype.x = 2;",
    ] {
        let mut trap_vm = RegVm::new(JsPolicy::default());
        assert_eq!(
            trap_vm.eval_ts(trap_src),
            Err(JsTrap::PrototypePollutionBlocked),
            "must block Signal-2 mutation: {trap_src}"
        );
    }
}

#[test]
fn elem_method_tearoff_expando_shadow_and_async_rejection_contract() {
    let mut doc = blindbrowser::parse_html5("<!doctype html><html><body><div id='b'>hi</div></body></html>");
    let mut vm = RegVm::new(JsPolicy::default());
    let out = vm
        .eval_ts_with_doc(
            r#"
const el = document.getElementById("b");
let hits = 0;
const tBefore = typeof el.addEventListener;
if (el.addEventListener) {
  el.addEventListener("click", () => { hits += 1; });
}
const detached = el.addEventListener;
// WebIDL Sec 3.7.4: unbound prototype tear-off must not auto-bind to `el`.
detached("click", () => { hits += 10; });
el.dispatchEvent("click");
const detachedHits = hits;

hits = 0;
detached.call(el, "click", () => { hits += 10; });
el.dispatchEvent("click");
const boundCallHits = hits;

el.addEventListener = 42;
const shadowed = el.addEventListener;

let asyncCaught = "";
async function failSoft() {
  throw Error("enum_soft");
}
failSoft().catch((e) => { asyncCaught = e.message; });

tBefore + "|" + detachedHits + "|" + boundCallHits + "|" + shadowed
"#,
            Some(&mut doc),
        )
        .expect("elem tearoff + async rejection");
    let caught_w = vm
        .eval_ts_with_doc("asyncCaught", Some(&mut doc))
        .expect("read asyncCaught after microtask drain");
    let summary = match vm.word_to_jsval(out) {
        JsVal::Str(s) => s,
        other => panic!("expected string summary, got {other:?}"),
    };
    let parts: Vec<&str> = summary.split('|').collect();
    assert_eq!(parts.len(), 4, "summary={summary}");
    assert_eq!(parts[0], "function");
    assert_ne!(parts[1], parts[2], "unbound tear-off must differ from .call(el, ...)");
    assert_eq!(summary, "function|1|11|42");
    assert_eq!(vm.word_to_jsval(caught_w), JsVal::Str("enum_soft".to_string()));

    let mut sec_vm = RegVm::new(JsPolicy::default());
    assert_eq!(
        sec_vm.eval_ts_with_doc(
            r#"const el = document.getElementById("b"); el.__proto__ = {};"#,
            Some(&mut doc),
        ),
        Err(JsTrap::PrototypePollutionBlocked)
    );
    let mut fuel_vm = RegVm::new(JsPolicy { max_fuel: 200, ..JsPolicy::default() });
    assert_eq!(
        fuel_vm.eval_ts("async function spin() { while (true) {} } spin();"),
        Err(JsTrap::FuelExhausted)
    );
}

