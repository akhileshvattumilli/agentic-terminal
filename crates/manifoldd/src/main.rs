//! `manifoldd` — Manifold's session daemon. See the crate docs in `lib.rs` for the design and
//! the spike findings it is built around.

fn main() {
    std::process::exit(manifoldd::cli::run(std::env::args().skip(1).collect()));
}
