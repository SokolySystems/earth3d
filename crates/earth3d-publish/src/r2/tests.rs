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
