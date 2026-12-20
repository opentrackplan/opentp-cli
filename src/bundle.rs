//! Lazily unpack each verified UI asset once. CLI commands that do not
//! display the reference never allocate the template or the live bundle.
type Asset = std::sync::LazyLock<Vec<u8>>;

#[cfg(feature = "embed-ui")]
include!(concat!(env!("OUT_DIR"), "/assets.rs"));
#[cfg(not(feature = "embed-ui"))]
pub const DIGEST: &str = "";
#[cfg(not(feature = "embed-ui"))]
pub static ASSETS: &[(&str, &str, Asset)] = &[];

#[cfg(feature = "embed-ui")]
fn unpack(compressed: &[u8], length: usize) -> Vec<u8> {
    let bytes = miniz_oxide::inflate::decompress_to_vec_with_limit(compressed, length)
        .expect("verified embedded UI asset");
    assert_eq!(bytes.len(), length);
    bytes
}

#[cfg(all(test, feature = "embed-ui"))]
#[test]
fn unpacked_assets_match_the_shared_manifest() {
    use sha2::{Digest, Sha256};
    let manifest = include_str!("../ui/dist/opentp.json");
    let parsed: serde_json::Value = serde_json::from_str(manifest).unwrap();
    assert_eq!(format!("{:x}", Sha256::digest(manifest)), DIGEST);
    assert_eq!(parsed["assets"].as_object().unwrap().len(), ASSETS.len());
    for (path, _, bytes) in &ASSETS {
        assert_eq!(
            format!("{:x}", Sha256::digest(&**bytes)),
            parsed["assets"][&path[1..]]
        );
    }
    assert_eq!(
        format!("{:x}", Sha256::digest(&*TEMPLATE)),
        parsed["site"]["site.template"]
    );
}
