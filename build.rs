#![forbid(unsafe_code)]

#[path = "build_entities/mod.rs"]
mod build_entities;
#[path = "build_webidl/mod.rs"]
mod build_webidl;

fn main() {
    build_entities::generate_entities_trie();
    build_webidl::run();
}
