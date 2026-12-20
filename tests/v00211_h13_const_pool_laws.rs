//! Counterfactual laws for Compiler string & BigInt constant-pool interning.
//! Proves repeated literals deduplicate into shared pool slots while distinct
//! constants still fail closed at the u16 per-function constant-pool limit.

#![forbid(unsafe_code)]

use blindbrowser::reg_compiler::measure_compile;
use blindbrowser::{JsPolicy, JsTrap, RegVm};

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

fn new_vm() -> RegVm {
    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();
    vm
}

#[test]
fn repeated_70k_string_literals_compile_and_eval_cleanly() {
    let mut src = String::with_capacity(70_000 * 6 + 128);
    src.push_str("var a = [");
    for i in 0..70_000 {
        if i > 0 {
            src.push(',');
        }
        src.push_str("\"dup\"");
    }
    src.push_str("]; [a.length, a[0], a[35000], a[69999]].join('|');");

    let stats = measure_compile(&src, true).expect("70k repeated strings must compile");
    assert!(stats.ops >= 70_000);

    let mut vm = new_vm();
    let res = vm.eval_ts(&src).expect("70k repeated strings must eval");
    assert_eq!(vm.format_word(res), "70000|dup|dup|dup");
}

#[test]
fn repeated_10k_distinct_x10_splitmix64_counterfactual() {
    fn run_seed(seed: u64) -> (String, String, String, String) {
        let mut rng = SplitMix64(seed);
        let distinct: Vec<String> = (0..10_000)
            .map(|i| format!("k{i}_{:016x}", rng.next_u64()))
            .collect();
        let mut src = String::with_capacity(100_000 * 24 + 256);
        src.push_str("var a = [");
        for rep in 0..10 {
            for (i, item) in distinct.iter().enumerate() {
                if rep > 0 || i > 0 {
                    src.push(',');
                }
                src.push('"');
                src.push_str(item);
                src.push('"');
            }
        }
        src.push_str("]; [a.length, a[0], a[12345], a[99999], a[0] === a[10000], a[4321] === a[94321]].join('|');");

        let mut vm = new_vm();
        let out = vm.eval_ts(&src).expect("10k distinct x10 must compile and eval");
        (
            vm.format_word(out),
            distinct[0].clone(),
            distinct[2345].clone(),
            distinct[9999].clone(),
        )
    }

    let (out1, d1_0, d1_2345, d1_9999) = run_seed(0xA11C_E001_0000_0001);
    let (out2, d2_0, d2_2345, d2_9999) = run_seed(0xB22D_F002_0000_0002);

    assert_eq!(out1, format!("100000|{d1_0}|{d1_2345}|{d1_9999}|true|true"));
    assert_eq!(out2, format!("100000|{d2_0}|{d2_2345}|{d2_9999}|true|true"));
    assert_ne!(out1, out2);
}

#[test]
fn repeated_70k_bigint_literals_compile_and_eval_cleanly() {
    let mut src = String::with_capacity(70_000 * 32 + 256);
    src.push_str("var b = [");
    let pool = [
        "0n",
        "123456789012345678901234567890n",
        "98765432109876543210987654321n",
        "42n",
    ];
    for i in 0..70_000 {
        if i > 0 {
            src.push(',');
        }
        src.push_str(pool[i % pool.len()]);
    }
    src.push_str(
        "]; var neg = -98765432109876543210987654321n; \
        [b.length, b[0].toString(), b[1].toString(), b[2].toString(), b[69999].toString(), b[1] === b[69997], neg.toString()].join('|');",
    );

    let mut vm = new_vm();
    let out = vm.eval_ts(&src).expect("70k repeated bigints must compile and eval");
    assert_eq!(
        vm.format_word(out),
        "70000|0|123456789012345678901234567890|98765432109876543210987654321|42|true|-98765432109876543210987654321"
    );
}

#[test]
fn empty_utf8_surrogates_and_templates_dedup_without_aliasing() {
    let mut src = String::from("var x = [");
    let literals = [
        "\"\"",
        "\"alpha\"",
        "\"caf\\u00e9\"",
        "\"\\u{1F600}\"",
        "\"\\uD83D\"",
        "\"\\uDE00\"",
        "\"\\uD83D\\uDE00\"",
    ];
    for i in 0..70_000 {
        if i > 0 {
            src.push(',');
        }
        src.push_str(literals[i % literals.len()]);
    }
    src.push_str(
        "]; \
        var sameEmoji = (x[3] === x[6]); \
        var distinctSur = (x[4] !== x[5]) && (x[4] !== x[3]) && (x[5] !== x[3]); \
        var emptyOk = (x[0] === '' && x[0].length === 0); \
        var utf8Ok = (x[2] === 'caf\\u00e9'); \
        var t = ''; for (var j = 0; j < 200; j++) { t = `hdr-${j}-tail`; } \
        [x.length, sameEmoji, distinctSur, emptyOk, utf8Ok, t].join('|');",
    );

    let mut vm = new_vm();
    let out = vm.eval_ts(&src).expect("utf8/surrogate/template dedup");
    assert_eq!(vm.format_word(out), "70000|true|true|true|true|hdr-199-tail");
}

#[test]
fn distinct_66k_strings_still_overflow_const_pool() {
    let mut src = String::with_capacity(66_000 * 12 + 32);
    src.push_str("var a = [");
    for i in 0..66_000 {
        if i > 0 {
            src.push(',');
        }
        src.push('"');
        src.push('s');
        src.push_str(&i.to_string());
        src.push('"');
    }
    src.push_str("];");

    let err = measure_compile(&src, true).expect_err("66k distinct strings must fail closed");
    assert_eq!(err, JsTrap::RuntimeError("const pool full".to_string()));
}

#[test]
fn distinct_66k_bigints_still_overflow_const_pool() {
    let mut src = String::with_capacity(66_000 * 10 + 32);
    src.push_str("var a = [");
    for i in 0..66_000 {
        if i > 0 {
            src.push(',');
        }
        src.push_str(&i.to_string());
        src.push('n');
    }
    src.push_str("];");

    let err = measure_compile(&src, true).expect_err("66k distinct bigints must fail closed");
    assert_eq!(err, JsTrap::RuntimeError("const pool full".to_string()));
}
