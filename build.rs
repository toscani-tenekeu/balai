//! Embeds the built web interface (web/dist, built by Vite and gzipped by web/scripts/finish.ts)
//! in the binary, so Balai is one file with nothing else to install.
use std::path::Path;

fn mime(p: &str) -> &'static str {
    match p.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "json" => "application/json",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, String)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, root, out);
        } else if let Some(s) = p.to_str().filter(|s| s.ends_with(".gz")) {
            let rel = p.strip_prefix(root).unwrap().to_str().unwrap().trim_end_matches(".gz").to_string();
            out.push((format!("/{rel}"), s.to_string()));
        }
    }
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("web/dist");
    println!("cargo:rerun-if-changed=web/dist");
    let mut files = Vec::new();
    walk(&root, &root, &mut files);
    files.sort();
    let mut code = String::from("pub static ASSETS: &[(&str, &str, &[u8])] = &[\n");
    for (url, path) in &files {
        code.push_str(&format!("    ({url:?}, {:?}, include_bytes!({path:?})),\n", mime(url)));
    }
    code.push_str("];\n");
    std::fs::write(Path::new(&std::env::var("OUT_DIR").unwrap()).join("assets.rs"), code).unwrap();

    // The commit the binary was built from, shown next to the version.
    let commit = std::env::var("GITHUB_SHA")
        .ok()
        .or_else(|| {
            std::process::Command::new("git")
                .args(["rev-parse", "HEAD"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        })
        .unwrap_or_default();
    println!("cargo:rustc-env=BALAI_COMMIT={}", commit.chars().take(7).collect::<String>());
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
}
