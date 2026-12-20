//! Build-time zero-dependency WHATWG/W3C WebIDL compiler driver.

mod ast;
mod emit;
mod lex;
mod parse;
mod validate;

use ast::ParsedIdl;
use std::env;
use std::fs;
use std::path::PathBuf;

pub fn run() {
    println!("cargo:rerun-if-changed=specs/webidl_upstream");
    println!("cargo:rerun-if-changed=build_webidl");
    let spec_dir = PathBuf::from("specs/webidl_upstream");
    let mut idl_files: Vec<PathBuf> = fs::read_dir(&spec_dir)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", spec_dir.display()))
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("idl"))
        .collect();
    idl_files.sort();
    assert!(!idl_files.is_empty(), "no .idl files found in specs/webidl_upstream");

    let mut parsed = ParsedIdl::empty();
    for path in &idl_files {
        let disp = path.display().to_string();
        println!("cargo:rerun-if-changed={disp}");
        let src = fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("failed to read {disp}: {e}"));
        let toks = lex::tokenize(&disp, &src);
        parse::parse_file(&disp, &toks, &mut parsed);
    }

    let validated = validate::validate(parsed);
    let generated = emit::emit(&validated);

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR unset"));
    let out_path = out_dir.join("webidl_gen.rs");
    fs::write(&out_path, generated)
        .unwrap_or_else(|e| panic!("failed to write {}: {e}", out_path.display()));
}
