use super::*;

mod tests;

const TAG: &str = r#""SignedBuildA""#;

fn tagged(f: &Shared, fields: &str) -> Reply {
    let mut release = Reply::release(f);
    release.fields = format!("ETag: {TAG}\r\n{fields}");
    release
}

fn unchanged(tag: &str, fields: &str) -> Reply {
    Reply {
        status: "304 Not Modified",
        fields: format!("ETag: {tag}\r\n{fields}"),
        bytes: Vec::new(),
    }
}

pub(super) fn check_mixed(dest: &Library, f: &Shared) {
    let t = dest.delivery_traffic();
    assert_eq!(t.releases.requests, 3);
    let size = fs::metadata(f.site.dist.join("release.json"))
        .unwrap()
        .len();
    assert_eq!(t.releases.body_bytes, 3 * size);
    assert_eq!(
        (t.archives.requests, t.range_requests, t.archives.body_bytes),
        (1, 1, LENGTH - BYTES)
    );
    assert_eq!(
        (t.mirror_requests, t.mirror_hits, t.mirror_bytes),
        (2, 1, BYTES)
    );
    assert_eq!(t.releases.failures + t.archives.failures, 0);
    assert!(t.mirror_us > 0);
    assert!(t.releases.headers_us > 0 && t.archives.read_us > 0);
    let costs = t.estimate(2., 0.05, Some(2.)).unwrap();
    assert!((costs.requests_usd - 8e-6).abs() < 1e-15);
    let bytes = 3 * size + LENGTH - BYTES;
    assert!((costs.egress_usd - bytes as f64 * 5e-11).abs() < 1e-15);
    assert_eq!(costs.usd_per_flight_hour, Some(costs.total_usd / 2.));
    assert_eq!(t.estimate(2., 0., None).unwrap().usd_per_flight_hour, None);
    for invalid in [-1., f64::INFINITY, f64::NAN] {
        assert!(t.estimate(invalid, 0., None).is_none());
        assert!(t.estimate(0., invalid, None).is_none());
        assert!(t.estimate(0., 0., Some(invalid)).is_none());
    }
    assert!(t.estimate(0., 0., Some(0.)).is_none());
    assert_eq!(
        f.library.delivery_traffic(),
        crate::library::DeliveryTraffic::default()
    );
}
