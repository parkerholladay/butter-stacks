#[path = "scripts/build/guides.rs"]
mod guides;

use std::{env, fs, path::PathBuf};

fn main() -> Result<(), String> {
    let dir = "education/guides";
    println!("cargo:rerun-if-changed={dir}");
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).map_err(|e| format!("{dir}: {e}"))? {
        let path = entry.map_err(|e| format!("{dir}: {e}"))?.path();
        if path.extension().is_some_and(|ext| ext == "md") {
            println!("cargo:rerun-if-changed={}", path.display());
            let source =
                fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            files.push((
                path.file_name().unwrap().to_string_lossy().into_owned(),
                source,
            ));
        }
    }
    let inputs = files
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect::<Vec<_>>();
    let generated = guides::compile(&inputs).map_err(|e| format!("{dir}/{e}"))?;
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("guides.rs");
    fs::write(&out, generated).map_err(|e| format!("{}: {e}", out.display()))
}
