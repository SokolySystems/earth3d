//! Parsing of `ListObjectsV2` responses.

/// One stored object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredObject {
    /// Full object key.
    pub key: String,
    /// Size in bytes.
    pub size_bytes: u64,
    /// The store's entity tag without its quotes: the lowercase hex MD5 of the body for an
    /// object stored by a single upload.
    pub etag: Option<String>,
}

/// One page of a listing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct ListPage {
    pub objects: Vec<StoredObject>,
    /// Key prefixes rolled up by the request's delimiter.
    pub common_prefixes: Vec<String>,
    /// Token of the following page; `None` on the last one.
    pub next_token: Option<String>,
}

/// Text of the first `<tag>` element in `xml`, entities decoded.
fn element(xml: &str, tag: &str) -> Option<String> {
    let (_, tail) = xml.split_once(&format!("<{tag}>"))?;
    let (text, _) = tail.split_once(&format!("</{tag}>"))?;
    Some(unescape(text))
}

/// Bodies of every `<tag>` element in `xml`, in document order.
fn blocks<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some((_, tail)) = rest.split_once(&open) {
        let Some((body, after)) = tail.split_once(&close) else {
            break;
        };
        out.push(body);
        rest = after;
    }
    out
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Reads one `ListBucketResult` document. A truncated page without a continuation token is
/// rejected: accepting it would pass a partial listing off as complete, and pruning against a
/// partial listing keeps orphans while a catalog built from it drops regions.
pub(super) fn parse_list_page(xml: &str) -> Result<ListPage, String> {
    if !xml.contains("<ListBucketResult") {
        return Err("response is not a ListBucketResult document".to_string());
    }
    let mut page = ListPage::default();
    for body in blocks(xml, "Contents") {
        let key = element(body, "Key").ok_or("object without a Key")?;
        let size_bytes = element(body, "Size")
            .and_then(|size| size.trim().parse::<u64>().ok())
            .ok_or_else(|| format!("object '{key}' without a numeric Size"))?;
        let etag = element(body, "ETag").map(|tag| tag.trim().trim_matches('"').to_string());
        page.objects.push(StoredObject {
            key,
            size_bytes,
            etag,
        });
    }
    for body in blocks(xml, "CommonPrefixes") {
        if let Some(prefix) = element(body, "Prefix") {
            page.common_prefixes.push(prefix);
        }
    }
    let truncated = element(xml, "IsTruncated").is_some_and(|flag| flag.trim() == "true");
    if truncated {
        let token = element(xml, "NextContinuationToken")
            .filter(|token| !token.is_empty())
            .ok_or("truncated listing without NextContinuationToken")?;
        page.next_token = Some(token);
    }
    Ok(page)
}
