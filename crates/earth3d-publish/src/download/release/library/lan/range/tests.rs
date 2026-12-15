use super::*;

#[test]
fn canonical_requests_only_accept_whole_signed_chunks() {
    let sha = "a".repeat(64);
    let valid = Block::new(&sha, 1, 7).unwrap().request(&sha);
    let total = BYTES + 7;
    let (id, last) = Block::parse(&valid, total).unwrap();
    assert_eq!((id, last.index, last.len), (sha.as_str(), 1, 7));
    for invalid in [
        valid.replace(&sha, "../private"),
        valid.replace("1048576", "1048577"),
        valid.replace("1048582", "1048581"),
        valid.replace("1048582", "1048582,0-5"),
        valid.replace("Connection:", "Content-Length: 1\r\nConnection:"),
        valid.replace("Connection:", "Range: bytes=0-1\r\nConnection:"),
    ] {
        assert!(Block::parse(&invalid, total).is_err());
    }
    assert!(Block::new(&sha, u64::MAX, 1).is_err());
    assert!(header_blocking(&mut &[b'a'; 513][..]).is_err());
}

#[test]
fn range_response_must_match_position_length_and_end_of_short_block() {
    let block = Block::new(&"a".repeat(64), 1, 7).unwrap();
    let valid = block.response(BYTES + 7);
    block.validate_response(&valid).unwrap();
    for invalid in [
        block.response(BYTES + 6),
        block.response(BYTES + 8),
        valid.replace("206", "200"),
        valid.replace("1048576", "0"),
        valid.replace("Length: 7", "Length: 8"),
        valid.replace("Connection:", "Transfer-Encoding: chunked\r\nConnection:"),
    ] {
        assert!(block.validate_response(&invalid).is_err());
    }
}
