#[path = "../scripts/build/steps.rs"]
mod steps;

use std::{env, fs, path::PathBuf};

fn main() -> Result<(), String> {
    let path = "guides/fixup.md";
    println!("cargo:rerun-if-changed={path}");
    let source = fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let (_, lesson) = steps::compile_guide("fixup", steps::FIXUP_STEPS, &source)
        .map_err(|e| format!("{path}: {e}"))?;
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("fixup.rs");
    fs::write(&out, lesson).map_err(|e| format!("{}: {e}", out.display()))
}
