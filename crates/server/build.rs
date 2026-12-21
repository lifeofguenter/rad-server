//! Embeds uap-core's rules for naming browsers and systems, which npm keeps up to date.

use std::path::Path;
use std::{env, fs};

fn main() {
    let manifest = env::var("CARGO_MANIFEST_DIR").expect("set by cargo");
    let source = Path::new(&manifest).join("../../node_modules/uap-core/regexes.yaml");
    println!("cargo::rerun-if-changed={}", source.display());
    let yaml = fs::read_to_string(&source).unwrap_or_else(|error| {
        panic!("{}: {error}. Run `npm ci` first, it brings uap-core.", source.display())
    });
    let rules: serde_json::Value =
        serde_saphyr::from_str(&yaml).expect("uap-core's rules are YAML");
    let target = Path::new(&env::var("OUT_DIR").expect("set by cargo")).join("regexes.json");
    fs::write(target, serde_json::to_string(&rules).expect("JSON")).expect("written");
}
