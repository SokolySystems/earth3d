use super::*;

fn target(endpoint: &str, bucket: &str) -> (String, String, String) {
    let t = resolve_target(endpoint, bucket);
    (t.origin, t.host, t.bucket_path)
}

#[test]
fn bare_endpoint_gets_the_bucket_appended() {
    assert_eq!(
        target("https://acct.r2.cloudflarestorage.com/", "tiles"),
        (
            "https://acct.r2.cloudflarestorage.com".into(),
            "acct.r2.cloudflarestorage.com".into(),
            "/tiles".into()
        )
    );
}

#[test]
fn endpoint_that_already_names_the_bucket_is_not_doubled() {
    let (_, host, path) = target(" https://acct.r2.cloudflarestorage.com/tiles\n", "tiles");
    assert_eq!(host, "acct.r2.cloudflarestorage.com");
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
fn put_signature_matches_an_independent_sigv4_implementation() {
    // Reference value from a separate implementation that reproduces the PUT Object example
    // signature in the Amazon S3 SigV4 documentation.
    let sig = sigv4_put_signature(
        "acct.r2.cloudflarestorage.com",
        "/tiles/earth3d/x/buildings.pmtiles",
        "auto",
        "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
        "44ce7dd67c959e0d3524ffac1771dfbba87d2b6b4b4e99e42034a8b803f8b072",
        "20130524",
        "20130524T000000Z",
    )
    .expect("signature");
    assert_eq!(
        sig,
        "ffd5865499e7eb539fd465d62b879df6acdc074573cdf83adefbbd4bb1d35890"
    );
}

#[test]
fn r2_credentials_of_the_wrong_shape_are_named_before_any_upload() {
    let host = "acct.r2.cloudflarestorage.com";
    let id = "0123456789abcdef0123456789abcdef";
    let secret = id.repeat(2);
    assert!(check_r2_credential_shape(host, host, id, &secret).is_ok());
    let token_as_secret =
        check_r2_credential_shape(host, host, id, "AbCdEf-token_value_40_chars_long_xxxxxxxx");
    assert!(format!("{token_as_secret:?}").contains("R2_SECRET_ACCESS_KEY"));
    let bad_id = check_r2_credential_shape(host, host, "short", &secret);
    assert!(format!("{bad_id:?}").contains("R2_ACCESS_KEY_ID"));
    // Other S3-compatible stores use other key formats.
    assert!(check_r2_credential_shape("s3.example.com", "x", "AKIAEXAMPLE", "any").is_ok());
}
