mod batches;
pub(crate) mod stub_store;

use std::path::PathBuf;

use super::client::{check_r2_credential_shape, resolve_target, s3_error_code};
use super::listing::{StoredObject, parse_list_page};
use super::sigv4::{
    EMPTY_PAYLOAD_SHA256, RequestToSign, canonical_query, encode_path, sigv4_signature,
};
use super::sync::{check_prune_scope, orphan_keys, upload_order};
use super::*;

const DOC_SECRET: &str = "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY";
const R2_HOST: &str = "acct.r2.cloudflarestorage.com";

fn target(endpoint: &str, bucket: &str) -> (String, String, String) {
    let t = resolve_target(endpoint, bucket);
    (t.origin, t.host, t.bucket_path)
}

fn item(key: &str) -> R2UploadItem {
    R2UploadItem {
        key: key.to_string(),
        local_path: PathBuf::new(),
        content_type: String::new(),
        cache_control: String::new(),
        size_bytes: 0,
        sha256_hex: String::new(),
    }
}

fn stored(key: &str) -> StoredObject {
    StoredObject {
        key: key.to_string(),
        size_bytes: 1,
        etag: None,
    }
}

/// Signature at the timestamp of the Amazon S3 SigV4 documentation examples.
fn doc_signature(
    method: &str,
    host: &str,
    uri: &str,
    query: &str,
    region: &str,
    payload: &str,
) -> String {
    let request = RequestToSign {
        method,
        host,
        canonical_uri: uri,
        canonical_query: query,
        region,
        payload_sha256: payload,
    };
    sigv4_signature(&request, DOC_SECRET, "20130524", "20130524T000000Z").expect("signature")
}

#[test]
fn bare_endpoint_gets_the_bucket_appended() {
    assert_eq!(
        target("https://acct.r2.cloudflarestorage.com/", "tiles"),
        (
            "https://acct.r2.cloudflarestorage.com".into(),
            R2_HOST.into(),
            "/tiles".into()
        )
    );
}

#[test]
fn endpoint_that_already_names_the_bucket_is_not_doubled() {
    let (_, host, path) = target(" https://acct.r2.cloudflarestorage.com/tiles\n", "tiles");
    assert_eq!(host, R2_HOST);
    assert_eq!(path, "/tiles");
}

#[test]
fn unrelated_endpoint_path_is_kept_in_the_signed_path() {
    let (origin, _, path) = target("http://127.0.0.1:9000/s3", "tiles");
    assert_eq!(origin, "http://127.0.0.1:9000");
    assert_eq!(path, "/s3/tiles");
    assert_eq!(target("https://h/mytiles", "tiles").2, "/mytiles/tiles");
}

#[test]
fn error_body_is_reduced_to_its_code() {
    let body = "<Error><Code>SignatureDoesNotMatch</Code><Message>secret detail</Message></Error>";
    assert_eq!(s3_error_code(body), "(SignatureDoesNotMatch)");
    assert_eq!(s3_error_code("not xml"), "");
}

#[test]
fn signatures_reproduce_the_amazon_s3_documentation_examples() {
    // "GET Bucket (List Objects)" and "GET Bucket Lifecycle" of the Amazon S3 SigV4
    // documentation, which sign the same three headers as this client.
    let host = "examplebucket.s3.amazonaws.com";
    let list = canonical_query(&[("prefix", "J"), ("max-keys", "2")]);
    assert_eq!(list, "max-keys=2&prefix=J");
    assert_eq!(
        doc_signature("GET", host, "/", &list, "us-east-1", EMPTY_PAYLOAD_SHA256),
        "34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7"
    );
    let lifecycle = canonical_query(&[("lifecycle", "")]);
    assert_eq!(
        doc_signature(
            "GET",
            host,
            "/",
            &lifecycle,
            "us-east-1",
            EMPTY_PAYLOAD_SHA256
        ),
        "fea454ca298b7da1c68078a5d1bdbfbbe0d65c699e0f91ac7a200a0136783543"
    );
}

#[test]
fn path_style_requests_match_an_independent_sigv4_implementation() {
    // Reference values from a separate implementation that reproduces the documentation
    // examples above.
    let put = doc_signature(
        "PUT",
        R2_HOST,
        "/tiles/earth3d/x/buildings.pmtiles",
        "",
        "auto",
        "44ce7dd67c959e0d3524ffac1771dfbba87d2b6b4b4e99e42034a8b803f8b072",
    );
    assert_eq!(
        put,
        "ffd5865499e7eb539fd465d62b879df6acdc074573cdf83adefbbd4bb1d35890"
    );

    let page = canonical_query(&[
        ("list-type", "2"),
        ("prefix", "earth3d/rotterdam-centre/"),
        (
            "continuation-token",
            "1ueGcxLPRx1Tr/XYExHnhbYLgveDs2J/wm36Hy4vbOwM=+a b",
        ),
    ]);
    assert_eq!(
        page,
        "continuation-token=1ueGcxLPRx1Tr%2FXYExHnhbYLgveDs2J%2Fwm36Hy4vbOwM%3D%2Ba%20b\
         &list-type=2&prefix=earth3d%2Frotterdam-centre%2F"
    );
    assert_eq!(
        doc_signature(
            "GET",
            R2_HOST,
            "/tiles",
            &page,
            "auto",
            EMPTY_PAYLOAD_SHA256
        ),
        "7bf56f5e288dfc1008d72cac248aac883890e2c540d70fe68832224ae869edf9"
    );

    let dirs = canonical_query(&[
        ("list-type", "2"),
        ("prefix", "earth3d/"),
        ("delimiter", "/"),
    ]);
    assert_eq!(dirs, "delimiter=%2F&list-type=2&prefix=earth3d%2F");
    assert_eq!(
        doc_signature(
            "GET",
            R2_HOST,
            "/tiles",
            &dirs,
            "auto",
            EMPTY_PAYLOAD_SHA256
        ),
        "8d485c904a2159f12e413934fa5eb0147024ef880159c1e7facc6889e6aaa63f"
    );
}

#[test]
fn object_requests_sign_the_percent_encoded_key() {
    let old = format!(
        "/tiles/{}",
        encode_path("earth3d/rotterdam-centre/3dtiles/tiles/old 7.glb")
    );
    assert_eq!(
        old,
        "/tiles/earth3d/rotterdam-centre/3dtiles/tiles/old%207.glb"
    );
    assert_eq!(
        doc_signature("DELETE", R2_HOST, &old, "", "auto", EMPTY_PAYLOAD_SHA256),
        "a9e58402f378e48c78233eafbbb46a75cac7596383830a9d6f157585ff0145bf"
    );
    assert_eq!(
        doc_signature(
            "GET",
            R2_HOST,
            "/tiles/earth3d/rotterdam-centre/manifest.json",
            "",
            "auto",
            EMPTY_PAYLOAD_SHA256
        ),
        "b247b6f90b5f34f32c84516ea062d97e8d9c941e7bfd5afcc5b17b9aa5118e3e"
    );
}

#[test]
fn r2_credentials_of_the_wrong_shape_are_named_before_any_upload() {
    let id = "0123456789abcdef0123456789abcdef";
    let secret = id.repeat(2);
    assert!(check_r2_credential_shape(R2_HOST, R2_HOST, id, &secret).is_ok());
    let token_as_secret = check_r2_credential_shape(
        R2_HOST,
        R2_HOST,
        id,
        "AbCdEf-token_value_40_chars_long_xxxxxxxx",
    );
    assert!(format!("{token_as_secret:?}").contains("R2_SECRET_ACCESS_KEY"));
    let bad_id = check_r2_credential_shape(R2_HOST, R2_HOST, "short", &secret);
    assert!(format!("{bad_id:?}").contains("R2_ACCESS_KEY_ID"));
    // Other S3-compatible stores use other key formats.
    assert!(check_r2_credential_shape("s3.example.com", "x", "AKIAEXAMPLE", "any").is_ok());
}

#[test]
fn listing_pages_yield_objects_prefixes_and_the_continuation_token() {
    let first = "<?xml version=\"1.0\"?><ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\
        <Name>tiles</Name><Prefix>earth3d/</Prefix><KeyCount>2</KeyCount><IsTruncated>true</IsTruncated>\
        <Contents><Key>earth3d/a/manifest.json</Key><Size>120</Size><ETag>&quot;x&quot;</ETag></Contents>\
        <Contents><Key>earth3d/a/R&amp;D &lt;1&gt;.glb</Key><Size>7</Size></Contents>\
        <CommonPrefixes><Prefix>earth3d/a/</Prefix></CommonPrefixes>\
        <CommonPrefixes><Prefix>earth3d/data/</Prefix></CommonPrefixes>\
        <NextContinuationToken>1ue+/=</NextContinuationToken></ListBucketResult>";
    let page = parse_list_page(first).expect("page");
    assert_eq!(
        page.objects,
        [
            StoredObject {
                key: "earth3d/a/manifest.json".into(),
                size_bytes: 120,
                etag: Some("x".into()),
            },
            StoredObject {
                key: "earth3d/a/R&D <1>.glb".into(),
                size_bytes: 7,
                etag: None,
            },
        ]
    );
    assert_eq!(page.common_prefixes, ["earth3d/a/", "earth3d/data/"]);
    assert_eq!(page.next_token.as_deref(), Some("1ue+/="));

    let last = "<ListBucketResult><IsTruncated>false</IsTruncated><KeyCount>0</KeyCount></ListBucketResult>";
    assert_eq!(parse_list_page(last).expect("last"), Default::default());

    let no_token = "<ListBucketResult><IsTruncated>true</IsTruncated></ListBucketResult>";
    assert!(
        parse_list_page(no_token).is_err(),
        "a partial listing must not pass as complete"
    );
    assert!(parse_list_page("<Error><Code>AccessDenied</Code></Error>").is_err());
    assert!(
        parse_list_page("<ListBucketResult><Contents><Key>k</Key></Contents></ListBucketResult>")
            .is_err()
    );
}

#[test]
fn pointer_documents_are_uploaded_after_the_data_they_name() {
    let items = [
        item("earth3d/x/release.json"),
        item("earth3d/x/manifest.json"),
        item("earth3d/x/buildings.pmtiles"),
        item("earth3d/data/catalog.json"),
        item("earth3d/x/3dtiles/tileset.json"),
        item("earth3d/x/citymodel/mesh/part-0.json"),
        item("earth3d/styles/x.json"),
        item("earth3d/x/3dtiles/tiles/0.glb"),
    ];
    let order: Vec<&str> = upload_order(&items)
        .iter()
        .map(|i| i.key.as_str())
        .collect();
    assert_eq!(
        order,
        [
            "earth3d/x/buildings.pmtiles",
            "earth3d/styles/x.json",
            "earth3d/x/3dtiles/tiles/0.glb",
            "earth3d/x/citymodel/mesh/part-0.json",
            "earth3d/x/3dtiles/tileset.json",
            "earth3d/x/manifest.json",
            "earth3d/data/catalog.json",
            "earth3d/x/release.json",
        ]
    );
}

#[test]
fn orphans_are_listed_objects_inside_the_scope_that_were_not_published() {
    let listed = [
        stored("earth3d/nyc/manifest.json"),
        stored("earth3d/nyc/3dtiles/tiles/0.glb"),
        stored("earth3d/nyc/3dtiles/tiles/9.glb"),
        stored("earth3d/nyc/buildings.3tz"),
        // A neighbour whose name starts with the same letters is outside `earth3d/nyc/`.
        stored("earth3d/nyc-harbor/manifest.json"),
    ];
    let kept = [
        item("earth3d/nyc/manifest.json"),
        item("earth3d/nyc/3dtiles/tiles/0.glb"),
    ];
    assert_eq!(
        orphan_keys(&listed, &kept, "earth3d/nyc/"),
        [
            "earth3d/nyc/3dtiles/tiles/9.glb",
            "earth3d/nyc/buildings.3tz"
        ]
    );
    assert!(orphan_keys(&listed, &kept, "earth3d/other/").is_empty());
}

#[test]
fn prune_scopes_must_name_a_directory() {
    for ok in ["earth3d/nyc/", "nyc/", "a/b/c/"] {
        assert!(check_prune_scope(ok).is_ok(), "{ok}");
    }
    for bad in ["", "/", "earth3d/nyc", "earth3d//", "/nyc/"] {
        assert!(check_prune_scope(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn objects_at_stable_keys_are_never_marked_immutable() {
    for rel in [
        "buildings.pmtiles",
        "buildings.3tz",
        "3dtiles/tiles/0.glb",
        "3dtiles/tileset.json",
        "manifest.json",
        "data/catalog.json",
        "styles/x.json",
        "trees.json",
        "viewer.html",
    ] {
        let (_, cache) = object_headers(rel);
        assert!(!cache.contains("immutable"), "{rel}: {cache}");
    }
    assert_eq!(
        object_headers("buildings.pmtiles"),
        ("application/vnd.pmtiles", CACHE_DATA)
    );
    assert_eq!(
        object_headers("3dtiles/tiles/0.glb"),
        ("model/gltf-binary", CACHE_DATA)
    );
    assert_eq!(
        object_headers("manifest.json"),
        ("application/json", CACHE_POINTER)
    );
    assert_eq!(
        object_headers("3dtiles/tileset.json"),
        ("application/json", CACHE_POINTER)
    );
    assert_eq!(
        object_headers("data/coverage_regions.geojson").0,
        "application/geo+json"
    );
}

#[test]
fn city_model_layers_are_part_of_a_region_upload() {
    use earth3d_core::{NetworkStats, RegionManifest, RegionStats};

    let dir = std::env::temp_dir().join(format!("earth3d_r2_citymodel_{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    for rel in [
        "manifest.json",
        "citymodel/trees/tileset.json",
        "citymodel/trees/tiles/15/1/2.glb",
        "citymodel/trees/textures/ab.png",
    ] {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        std::fs::write(path, b"x").expect("file");
    }
    let manifest = RegionManifest {
        schema_version: 2,
        region_id: "x".to_string(),
        created_utc: "2026-12-04T00:00:00Z".to_string(),
        license: "ODbL-1.0".to_string(),
        attribution: "test".to_string(),
        bounds: [4.465, 51.903, 4.500, 51.925],
        footprint: Vec::new(),
        sources: Vec::new(),
        artifacts: Vec::new(),
        stats: RegionStats {
            building_count: 0,
            building_part_count: 0,
            airport_clipped_count: 0,
            max_height_m: 0.0,
            pmtiles_tile_count: 0,
            tiles3d_glb_count: 0,
            network: NetworkStats::default(),
        },
        vector_layers: Vec::new(),
        build: None,
        viewer: None,
    };
    let cfg = R2Config {
        endpoint: "https://store.example.test".to_string(),
        bucket: "b".to_string(),
        prefix: "earth3d/x".to_string(),
        region: "auto".to_string(),
    };
    let keys = |scope| -> Vec<String> {
        plan_r2_uploads(&dir, &manifest, &cfg, scope)
            .into_iter()
            .map(|item| item.key)
            .collect()
    };
    assert_eq!(
        keys(ServeScope::Full),
        [
            "earth3d/x/citymodel/trees/textures/ab.png",
            "earth3d/x/citymodel/trees/tiles/15/1/2.glb",
            "earth3d/x/citymodel/trees/tileset.json",
            "earth3d/x/manifest.json",
        ]
    );
    assert_eq!(keys(ServeScope::Streaming), keys(ServeScope::Full));
    assert_eq!(keys(ServeScope::Vector), ["earth3d/x/manifest.json"]);
    assert_eq!(
        object_headers("citymodel/trees/textures/ab.png"),
        ("image/png", CACHE_DATA)
    );
    std::fs::remove_dir_all(&dir).ok();
}
