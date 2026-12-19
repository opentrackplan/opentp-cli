//! Native builds do not run npm. Release builders receive the exact same
//! prebuilt frontend and verify its sources and asset digests before embedding.
use sha2::{Digest, Sha256};
use std::{
    env,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
};

fn files(root: &Path, dir: &Path, out: &mut Vec<String>) {
    for item in fs::read_dir(dir).expect("missing UI directory") {
        let entry = item.unwrap();
        let kind = entry.file_type().unwrap();
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if kind.is_dir() {
            files(root, &path, out);
        } else {
            assert!(kind.is_file(), "unexpected link in UI files");
            let name = path
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .replace('\\', "/");
            out.push(name);
        }
    }
}
fn digest(path: impl AsRef<Path>) -> String {
    let path = path.as_ref();
    let data = fs::read(path).unwrap_or_else(|_| {
        panic!(
            "missing {}. Build ui first with npm ci and npm run build",
            path.display()
        )
    });
    format!("{:x}", Sha256::digest(data))
}
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var_os("CARGO_FEATURE_EMBED_UI").is_none() {
        return;
    }
    let ui = Path::new("ui");
    let dist = ui.join("dist");
    let manifest = dist.join("opentp.json");
    println!("cargo:rerun-if-changed=ui/src");
    println!("cargo:rerun-if-changed=ui/dist");
    let bytes = fs::read(&manifest)
        .expect("Run npm ci and npm run build in ui/ before building with --features embed-ui");
    println!("cargo:rerun-if-env-changed=OPENTP_UI_DIGEST");
    let fingerprint = digest(&manifest);
    if let Ok(expected) = env::var("OPENTP_UI_DIGEST") {
        assert_eq!(
            fingerprint, expected,
            "UI manifest differs from the shared build"
        );
    }
    let data: serde_json::Value = serde_json::from_slice(&bytes).expect("invalid UI manifest");
    let mut inputs = vec![];
    files(ui, &ui.join("src"), &mut inputs);
    for name in [
        "index.html",
        "package.json",
        "package-lock.json",
        "tsconfig.json",
        "vite.config.ts",
        "bundle.mjs",
    ] {
        println!("cargo:rerun-if-changed=ui/{name}");
        inputs.push(name.to_owned());
    }
    assert_eq!(
        inputs.len(),
        data["inputs"].as_object().unwrap().len(),
        "stale UI bundle"
    );
    for name in inputs {
        assert_eq!(
            digest(ui.join(&name)),
            data["inputs"][&name],
            "changed UI source {name}, rebuild the UI"
        );
    }
    let mut assets = vec![];
    files(&dist, &dist, &mut assets);
    assets.sort();
    // This file is verified by the shared manifest but never routed by serve.
    assert_eq!(data["site"].as_object().unwrap().len(), 1);
    assert_eq!(
        digest(dist.join("site.template")),
        data["site"]["site.template"],
        "changed offline template"
    );
    assets.retain(|name| !matches!(name.as_str(), "opentp.json" | "site.template"));
    assert_eq!(
        assets.len(),
        data["assets"].as_object().unwrap().len(),
        "unexpected UI asset list"
    );
    for suffix in ["index.html", ".js", ".css"] {
        assert!(
            assets.iter().any(|name| name.ends_with(suffix)),
            "incomplete UI bundle"
        );
    }
    let mut code = format!(
        "pub const DIGEST:&str={:?};\npub const ASSETS:&[(&str, &str, &[u8])]=&[\n",
        fingerprint
    );
    for name in assets {
        let mime = if name == "index.html" {
            "text/html; charset=utf-8"
        } else if name.starts_with("assets/") && name.ends_with(".js") {
            "text/javascript; charset=utf-8"
        } else if name.starts_with("assets/") && name.ends_with(".css") {
            "text/css; charset=utf-8"
        } else if name.starts_with("assets/") && name.ends_with(".woff2") {
            "font/woff2"
        } else {
            panic!("unexpected asset {name}")
        };
        assert_eq!(
            digest(dist.join(&name)),
            data["assets"][&name],
            "changed asset {name}"
        );
        writeln!(
            code,
            "({:?}, {:?}, include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), {:?}))),",
            format!("/{name}"),
            mime,
            format!("/ui/dist/{name}")
        )
        .unwrap();
    }
    code.push_str("];\n");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("assets.rs"),
        code,
    )
    .unwrap();
}
