use super::*;

#[test]
fn only_the_selected_digest_and_bounded_ranges_are_readable() {
    let url = "https://sim.earth3d/data/a/abc.pmtiles";
    let header = ByteRange {
        offset: 0,
        length: 127,
    };
    assert_eq!(checked_range(url, url, header), Some(127));
    for other in [
        "https://sim.earth3d/data/b/abc.pmtiles",
        "https://sim.earth3d/data/a/def.pmtiles",
        "https://sim.earth3d/data/a/abc.pmtiles?key=x",
        "file:///tmp/abc.pmtiles",
    ] {
        assert_eq!(checked_range(other, url, header), None);
    }
    for range in [
        ByteRange {
            offset: u64::MAX,
            length: 1,
        },
        ByteRange {
            offset: 0,
            length: 0,
        },
        ByteRange {
            offset: 0,
            length: MAX_RANGE + 1,
        },
    ] {
        assert_eq!(checked_range(url, url, range), None);
    }
}
