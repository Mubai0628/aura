use aura_memory_embedding::local::LocalCatalog;

#[test]
fn released_model_supplies_file_licenses_and_measured_footprint() {
    assert!(LocalCatalog::release().is_ok());
    let manifest = manifest();
    assert_eq!(manifest["version"], 3);
    let package = &manifest["packages"][0];
    assert_eq!(package["memory"]["loaded_bytes"], 425_721_856);
    assert_eq!(package["memory"]["peak_bytes"], 513_802_240);
    for file in package["files"].as_array().expect("download files") {
        assert_eq!(
            file["license"],
            if file["path"] == "onnxruntime.dll" { "MIT" } else { "Apache-2.0" }
        );
    }
    assert!(package.get("license").is_none());
}

#[test]
fn follows_only_the_published_download_hosts_for_both_hugging_face_files() {
    let mut expected = [
        "aws.cdn.hf.co",
        "us.aws.cdn.hf.co",
        "us-east-1.aws.cdn.hf.co",
        "us-west-2.aws.cdn.hf.co",
        "eu-west-3.aws.cdn.hf.co",
        "ap-southeast-1.aws.cdn.hf.co",
        "us.gcp.cdn.hf.co",
        "us-east1.us.gcp.cdn.hf.co",
        "us-central1.us.gcp.cdn.hf.co",
        "us-west4.us.gcp.cdn.hf.co",
        "europe-west4.us.gcp.cdn.hf.co",
        "asia-southeast1.us.gcp.cdn.hf.co",
        "cdn-lfs.hf.co",
        "cdn-lfs-us-1.hf.co",
        "cdn-lfs-eu-1.hf.co",
        "transfer.xethub.hf.co",
        "transfer.xethub-eu.hf.co",
    ];
    expected.sort_unstable();
    let manifest = manifest();
    for file in manifest["packages"][0]["files"].as_array().expect("download files") {
        let mut allowed = file["download"]["redirect_hosts"]
            .as_array()
            .expect("explicit exact-host allowlist")
            .iter()
            .map(|host| host.as_str().expect("host"))
            .collect::<Vec<_>>();
        allowed.sort_unstable();
        if file["path"] == "onnxruntime.dll" {
            assert!(allowed.is_empty());
        } else {
            assert_eq!(allowed, expected);
        }
    }
}

fn manifest() -> serde_json::Value {
    serde_json::from_str(include_str!("../../../../resources/models/memory-embeddings.v3.json"))
        .expect("release catalog JSON")
}
