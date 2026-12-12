//! Embeds the probe builds of this OS (architecture.md «Поставка», batch 15).
//!
//! `GUIRO_EMBED_PROBES=<dir>` names a directory laid out as the probe
//! directories are (`qt5/5.9/libguiro_qt5_probe.so`); every file under it is
//! compressed (deflate) into the binary with its sha256. Without the
//! variable (a development build, `cargo test`) nothing is embedded and
//! guiro looks for builds on disk only. The release workflow builds the
//! probes first and sets the variable.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// Owner's limit: more than this compressed for one OS is a question to the
/// owner, not a release (architecture.md «Поставка»).
const LIMIT: usize = 2 * 1024 * 1024;

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        panic!("GUIRO_EMBED_PROBES: cannot read {}", dir.display());
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files(&path, out);
        } else {
            out.push(path);
        }
    }
}

fn main() {
    println!("cargo:rerun-if-env-changed=GUIRO_EMBED_PROBES");
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let mut code = String::from("pub static PROBES: &[Embedded] = &[\n");
    if let Some(root) = std::env::var_os("GUIRO_EMBED_PROBES").filter(|v| !v.is_empty()) {
        let root = PathBuf::from(root);
        println!("cargo:rerun-if-changed={}", root.display());
        let mut found = Vec::new();
        files(&root, &mut found);
        found.sort();
        let mut total = 0;
        for (i, path) in found.iter().enumerate() {
            println!("cargo:rerun-if-changed={}", path.display());
            let data = std::fs::read(path).expect("read a probe build");
            let packed = miniz_oxide::deflate::compress_to_vec(&data, 10);
            total += packed.len();
            let sha: String = Sha256::digest(&data)
                .iter()
                .fold(String::new(), |mut s, b| {
                    let _ = write!(s, "{b:02x}");
                    s
                });
            let file = out_dir.join(format!("probe-{i}.deflate"));
            std::fs::write(&file, &packed).expect("write a compressed probe");
            let rel = path
                .strip_prefix(&root)
                .expect("under the root")
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let _ = writeln!(
                code,
                "    Embedded {{ path: {rel:?}, size: {}, sha256: {sha:?}, data: include_bytes!({:?}) }},",
                data.len(),
                file.display().to_string()
            );
            println!(
                "cargo:warning=embedded probe {rel}: {} bytes, {} compressed",
                data.len(),
                packed.len()
            );
        }
        assert!(
            total <= LIMIT,
            "the probes of this OS are {total} bytes compressed, over the 2 MiB the owner allowed \
             (architecture.md «Поставка»): ask the owner (download them like the OCR models?)"
        );
    }
    code.push_str("];\n");
    std::fs::write(out_dir.join("embedded_probes.rs"), code).expect("write embedded_probes.rs");
}
