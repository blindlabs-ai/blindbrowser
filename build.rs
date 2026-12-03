#![forbid(unsafe_code)]

#[path = "build_webidl/mod.rs"]
mod build_webidl;

fn main() {
    build_webidl::run();
}
