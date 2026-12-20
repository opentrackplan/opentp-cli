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
// Only pack bytes verified against the shared manifest. Use an ordinal for
// the output path so no asset name can affect the build directory layout.
fn pack(dist: &Path, name: &str, expected: &serde_json::Value, index: usize) -> String {
    let bytes = fs::read(dist.join(name)).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(&bytes)),
        *expected,
        "changed asset {name}"
    );
    #[cfg(feature = "embed-ui")]
    {
        let packed = miniz_oxide::deflate::compress_to_vec(&bytes, 9);
        let path = format!("asset-{index}.deflate");
        fs::write(
            PathBuf::from(env::var_os("OUT_DIR").unwrap()).join(&path),
            packed,
        )
        .unwrap();
        format!(
            "Asset::new(|| unpack(include_bytes!({path:?}), {}))",
            bytes.len()
        )
    }
    #[cfg(not(feature = "embed-ui"))]
    unreachable!("asset {index} requested without embed-ui")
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
    let template = pack(&dist, "site.template", &data["site"]["site.template"], 0);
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
        "pub const DIGEST:&str={fingerprint:?};\npub static TEMPLATE:Asset={template};\npub static ASSETS:[(&str, &str, Asset); {}]=[\n",
        assets.len()
    );
    for (index, name) in assets.into_iter().enumerate() {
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
        let packed = pack(&dist, &name, &data["assets"][&name], index + 1);
        writeln!(code, "({:?}, {mime:?}, {packed}),", format!("/{name}"),).unwrap();
    }
    code.push_str("];\n");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("assets.rs"),
        code,
    )
    .unwrap();
}
