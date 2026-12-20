use blindbrowser::{BrowserTab, JsPolicy, JsVal};
use std::io::Write;
use std::process::{Command, Stdio};

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn make_payload(seed: u64, len: usize) -> Vec<u8> {
    let mut s = seed;
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        if i % 5 == 0 {
            s = splitmix64(s);
            out.push((b'a') + ((s % 26) as u8));
        } else {
            // Mix compressible runs with pseudo-random bytes so dynamic Huffman + LZ77 both fire.
            let pat = b"nuxt-shiki-payload-section-";
            out.push(pat[i % pat.len()]);
        }
    }
    out
}

fn py_compress(mode: &str, data: &[u8]) -> Vec<u8> {
    let script = match mode {
        "gzip-stored" => "import sys, gzip; sys.stdout.buffer.write(gzip.compress(sys.stdin.buffer.read(), compresslevel=0))",
        "gzip-dyn" => "import sys, gzip; sys.stdout.buffer.write(gzip.compress(sys.stdin.buffer.read(), compresslevel=9))",
        "gzip-concat" => "import sys, gzip; d=sys.stdin.buffer.read(); m=len(d)//2; sys.stdout.buffer.write(gzip.compress(d[:m], compresslevel=0)+gzip.compress(d[m:], compresslevel=9))",
        "gzip-hdr-extra" => "import sys, io, gzip, struct; d=sys.stdin.buffer.read(); b=io.BytesIO(); gz=gzip.GzipFile(filename='meta.js', mode='wb', fileobj=b, compresslevel=6); gz.write(d); gz.close(); raw=bytearray(b.getvalue()); raw[3]|=0x14; p=10; ext=struct.pack('<H',3)+b'XYZ'; n1=raw.index(0,p)+1; cmt=b'note\\x00'; out=bytes(raw[:p])+ext+bytes(raw[p:n1])+cmt+bytes(raw[n1:]); sys.stdout.buffer.write(out)",
        "deflate" => "import sys, zlib; sys.stdout.buffer.write(zlib.compress(sys.stdin.buffer.read(), level=9))",
        "deflate-raw" => "import sys, zlib; c=zlib.compressobj(level=9, wbits=-15); sys.stdout.buffer.write(c.compress(sys.stdin.buffer.read())+c.flush())",
        "gzip-bomb-18mb" => "import sys, gzip; sys.stdout.buffer.write(gzip.compress(b'\\x00'*(18*1024*1024), compresslevel=9))",
        _ => panic!("unknown mode {mode}"),
    };
    let mut child = Command::new("python3")
        .args(["-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn python3");
    child.stdin.as_mut().unwrap().write_all(data).unwrap();
    let out = child.wait_with_output().expect("python3 output");
    assert!(
        out.status.success(),
        "python3 compress failed for {mode}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn bytes_js_array(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 4 + 16);
    s.push('[');
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&b.to_string());
    }
    s.push(']');
    s
}

fn new_tab() -> BrowserTab {
    let mut tab = BrowserTab::new(800, 600);
    tab.load_page(
        "https://decompress.test/",
        "<!doctype html><html><body><div id='out'></div></body></html>",
        "",
        JsPolicy::browser_default(),
    )
    .unwrap();
    tab
}

fn eval_str(tab: &mut BrowserTab, js: &str) -> String {
    match tab.eval_zerojs(js).expect("eval_zerojs") {
        JsVal::Str(s) => s,
        other => panic!("expected JsVal::Str, got {other:?}"),
    }
}

fn run_decompress_bytes(tab: &mut BrowserTab, format: &str, compressed: &[u8], expr: &str) -> String {
    let arr = bytes_js_array(compressed);
    let js = format!(
        "(() => {{\n\
           const w = new Uint8Array({arr});\n\
           const fmt = '{format}';\n\
           window.__res = 'PENDING';\n\
           {expr}\n\
         }})()"
    );
    tab.eval_zerojs(&js).expect("eval_zerojs");
    eval_str(tab, "window.__res")
}

#[test]
fn law1_nuxt_blob_stream_response_bytes_and_counterfactual_seeds() {
    let mut tab = new_tab();
    let p1 = make_payload(0x1122_3344_5566_7788, 2048);
    let p2 = make_payload(0xDEAD_BEEF_CAFE_BABE, 2048);
    assert_ne!(p1, p2);

    for mode in ["gzip-stored", "gzip-dyn", "gzip-concat", "gzip-hdr-extra"] {
        let g1 = py_compress(mode, &p1);
        let g2 = py_compress(mode, &p2);
        assert_ne!(g1, g2, "compressed counterfactual must differ for {mode}");
        assert_ne!(g1, p1, "compressed bytes must differ from plaintext for {mode}");

        let out1 = run_decompress_bytes(
            &mut tab,
            "gzip",
            &g1,
            "new Response(new Blob([w]).stream().pipeThrough(new DecompressionStream(fmt))).bytes()\
               .then((u) => { window.__res = Array.from(u).join(','); })\
               .catch((e) => { window.__res = 'ERR:' + String(e); });",
        );
        let out2 = run_decompress_bytes(
            &mut tab,
            "gzip",
            &g2,
            "new Response(new Blob([w]).stream().pipeThrough(new DecompressionStream(fmt))).bytes()\
               .then((u) => { window.__res = Array.from(u).join(','); })\
               .catch((e) => { window.__res = 'ERR:' + String(e); });",
        );
        let exp1 = p1.iter().map(u8::to_string).collect::<Vec<_>>().join(",");
        let exp2 = p2.iter().map(u8::to_string).collect::<Vec<_>>().join(",");
        assert_eq!(out1, exp1, "exact byte mismatch for mode {mode} seed 1");
        assert_eq!(out2, exp2, "exact byte mismatch for mode {mode} seed 2");
        assert_ne!(out1, out2, "decompressed outputs must differ for mode {mode}");
    }
}

#[test]
fn law2_all_three_formats_text_arraybuffer_reader_and_multichunk() {
    let mut tab = new_tab();
    let plain = make_payload(0xABCD_1234_5678_EF01, 4096);
    let plain_str = String::from_utf8(plain.clone()).expect("ascii payload");

    for (fmt, py_mode) in [
        ("gzip", "gzip-dyn"),
        ("deflate", "deflate"),
        ("deflate-raw", "deflate-raw"),
    ] {
        let comp = py_compress(py_mode, &plain);
        assert_ne!(comp, plain);

        // Response.text()
        let txt = run_decompress_bytes(
            &mut tab,
            fmt,
            &comp,
            "new Response(new Blob([w]).stream().pipeThrough(new DecompressionStream(fmt))).text()\
               .then((t) => { window.__res = t; })\
               .catch((e) => { window.__res = 'ERR:' + String(e); });",
        );
        assert_eq!(txt, plain_str, "Response.text mismatch for {fmt}");

        // Response.arrayBuffer()
        let ab_len = run_decompress_bytes(
            &mut tab,
            fmt,
            &comp,
            "new Response(new Blob([w]).stream().pipeThrough(new DecompressionStream(fmt))).arrayBuffer()\
               .then((ab) => { window.__res = String(ab.byteLength); })\
               .catch((e) => { window.__res = 'ERR:' + String(e); });",
        );
        assert_eq!(ab_len, plain.len().to_string(), "arrayBuffer len mismatch for {fmt}");

        // Multi-chunk manual writer split into 7-byte pieces + getReader().read()
        let multi = run_decompress_bytes(
            &mut tab,
            fmt,
            &comp,
            "const ds = new DecompressionStream(fmt);\n\
             const writer = ds.writable.getWriter();\n\
             for (let i = 0; i < w.length; i += 7) {\n\
               writer.write(w.subarray(i, Math.min(i + 7, w.length)));\n\
             }\n\
             writer.close();\n\
             const r = ds.readable.pipeThrough(new TextDecoderStream()).getReader();\n\
             let acc = '';\n\
             (async () => {\n\
               for (;;) {\n\
                 const { value, done } = await r.read();\n\
                 if (done) break;\n\
                 acc += value;\n\
               }\n\
               window.__res = acc;\n\
             })().catch((e) => { window.__res = 'ERR:' + String(e); });",
        );
        assert_eq!(multi, plain_str, "multi-chunk reader mismatch for {fmt}");
    }

    // Empty gzipped payload succeeds with 0 bytes.
    let empty_gz = py_compress("gzip-dyn", b"");
    let empty_out = run_decompress_bytes(
        &mut tab,
        "gzip",
        &empty_gz,
        "new Response(new Blob([w]).stream().pipeThrough(new DecompressionStream(fmt))).bytes()\
           .then((u) => { window.__res = String(u.length); })\
           .catch((e) => { window.__res = 'ERR:' + String(e); });",
    );
    assert_eq!(empty_out, "0");

    // WebAssembly exclusion regression guard.
    let wasm_type = eval_str(&mut tab, "typeof WebAssembly");
    assert_eq!(wasm_type, "undefined");
}

#[test]
fn law3_invalid_format_corrupt_streams_and_zip_bomb_fail_closed() {
    let mut tab = new_tab();

    let bad_fmt = eval_str(
        &mut tab,
        "(() => {\n\
           try { new DecompressionStream('brotli-bad'); return 'OK'; }\n\
           catch (e) { return 'THREW:' + (e && e.name ? e.name : String(e)); }\n\
         })()",
    );
    assert!(bad_fmt.starts_with("THREW:"), "invalid format must throw TypeError, got {bad_fmt}");

    let missing_fmt = eval_str(
        &mut tab,
        "(() => {\n\
           try { new DecompressionStream(); return 'OK'; }\n\
           catch (e) { return 'THREW:' + (e && e.name ? e.name : String(e)); }\n\
         })()",
    );
    assert!(missing_fmt.starts_with("THREW:"), "missing format must throw TypeError, got {missing_fmt}");

    let plain = make_payload(0x5555_AAAA_1234_9876, 1024);
    let good_gz = py_compress("gzip-dyn", &plain);

    let mut bad_crc = good_gz.clone();
    let crc_idx = bad_crc.len() - 6;
    bad_crc[crc_idx] ^= 0xFF;

    let mut bad_isize = good_gz.clone();
    let isize_idx = bad_isize.len() - 1;
    bad_isize[isize_idx] ^= 0x01;

    let mut bad_magic = good_gz.clone();
    bad_magic[0] = 0x00;

    let mut trailing = good_gz.clone();
    trailing.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);

    let truncated = good_gz[..good_gz.len() / 2].to_vec();

    for (label, bad) in [
        ("bad_crc", bad_crc),
        ("bad_isize", bad_isize),
        ("bad_magic", bad_magic),
        ("trailing", trailing),
        ("truncated", truncated),
    ] {
        let resp_res = run_decompress_bytes(
            &mut tab,
            "gzip",
            &bad,
            "new Response(new Blob([w]).stream().pipeThrough(new DecompressionStream(fmt))).bytes()\
               .then(() => { window.__res = 'RESOLVED'; })\
               .catch((e) => { window.__res = 'REJECTED:' + String(e); });",
        );
        assert!(
            resp_res.starts_with("REJECTED:"),
            "corrupt gzip ({label}) must reject Response.bytes(), got {resp_res}"
        );

        let reader_res = run_decompress_bytes(
            &mut tab,
            "gzip",
            &bad,
            "new Blob([w]).stream().pipeThrough(new DecompressionStream(fmt)).getReader().read()\
               .then(() => { window.__res = 'RESOLVED'; })\
               .catch((e) => { window.__res = 'REJECTED:' + String(e); });",
        );
        assert!(
            reader_res.starts_with("REJECTED:"),
            "corrupt gzip ({label}) must reject reader.read(), got {reader_res}"
        );
    }

    // Bad Adler-32 zlib stream must reject.
    let mut bad_zlib = py_compress("deflate", &plain);
    let last = bad_zlib.len() - 1;
    bad_zlib[last] ^= 0xFF;
    let zlib_res = run_decompress_bytes(
        &mut tab,
        "deflate",
        &bad_zlib,
        "new Response(new Blob([w]).stream().pipeThrough(new DecompressionStream(fmt))).bytes()\
           .then(() => { window.__res = 'RESOLVED'; })\
           .catch((e) => { window.__res = 'REJECTED:' + String(e); });",
    );
    assert!(
        zlib_res.starts_with("REJECTED:"),
        "corrupt zlib must reject, got {zlib_res}"
    );

    // 18 MiB zip bomb (> 16 MiB cap) must fail closed cleanly with zero panic/OOM.
    let bomb = py_compress("gzip-bomb-18mb", b"");
    assert!(bomb.len() < 64 * 1024, "zip bomb should be compact, got {}", bomb.len());
    let bomb_res = run_decompress_bytes(
        &mut tab,
        "gzip",
        &bomb,
        "new Response(new Blob([w]).stream().pipeThrough(new DecompressionStream(fmt))).bytes()\
           .then(() => { window.__res = 'RESOLVED'; })\
           .catch((e) => { window.__res = 'REJECTED:' + String(e); });",
    );
    assert!(
        bomb_res.starts_with("REJECTED:"),
        "18 MiB zip bomb must reject, got {bomb_res}"
    );
}
