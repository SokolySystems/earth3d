use super::*;

#[test]
fn rgba_cost_follows_the_capped_mip_chain_in_both_dimensions() {
    assert_eq!(texture_bytes(1, 1), 4);
    assert_eq!(texture_bytes(7, 1), (7 + 3 + 1) * 4);
    assert_eq!(texture_bytes(3, 9), (27 + 4 + 2 + 1) * 4);
    assert_eq!(texture_bytes(256, 256), 348_160);
    assert_eq!(texture_bytes(512, 512), 1_396_736);
    assert_eq!(texture_bytes(u32::MAX, u32::MAX), u64::MAX);
}
