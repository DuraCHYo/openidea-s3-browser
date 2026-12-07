//! Minimal XML helpers for S3 responses (ListAllMyBucketsResult,
//! ListBucketResult). No external dependency; just enough for S3's small,
//! consistently-shaped documents.

/// Finds the content of the `<name>…</name>` element starting at or after
/// `from`, handling an optional namespace prefix (`<s3:Name>`). Returns
/// `(content_start, content_end)` byte offsets into `xml`.
fn tag_range(xml: &str, name: &str, from: usize) -> Option<(usize, usize)> {
    let rest = xml.get(from..)?;
    let open = rest.find('<')?;
    let after = &rest[open + 1..];
    let mut i = 0;
    while i < after.len() {
        let c = after.as_bytes()[i];
        if c == b'>' || c == b'/' || c == b' ' || c == b'\t' || c == b'\n' || c == b'\r' {
            break;
        }
        i += 1;
    }
    let raw_name = &after[..i];
    let local = raw_name.rsplit(':').next().unwrap_or(raw_name);
    if local != name {
        return None;
    }
    let gt = after[i..].find('>')?;
    let content_start = from + open + 1 + i + gt + 1;
    let close = format!("</{raw_name}>");
    let content_end = xml[content_start..].find(&close)? + content_start;
    Some((content_start, content_end))
}

fn unescape(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

/// The content of every `<name>…</name>` element.
pub fn blocks(xml: &str, name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(lt) = xml.get(from..).and_then(|r| r.find('<')) {
        match tag_range(xml, name, from + lt) {
            Some((s, e)) => {
                out.push(unescape(&xml[s..e]));
                from = e + 1;
            }
            None => from += lt + 1,
        }
    }
    out
}

/// The content of the first `<name>…</name>` element (searching the whole
/// document, past non-matching tags).
pub fn first(xml: &str, name: &str) -> Option<String> {
    let mut from = 0;
    while let Some(lt) = xml.get(from..).and_then(|r| r.find('<')) {
        match tag_range(xml, name, from + lt) {
            Some((s, e)) => return Some(unescape(&xml[s..e])),
            None => from += lt + 1,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST_BUCKETS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<ListAllMyBucketsResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Buckets>
    <Bucket><Name>alpha</Name><CreationDate>2023-01-01T00:00:00Z</CreationDate></Bucket>
    <Bucket><Name>beta</Name><CreationDate>2024-02-02T00:00:00Z</CreationDate></Bucket>
  </Buckets>
</ListAllMyBucketsResult>"#;

    #[test]
    fn extracts_bucket_blocks() {
        let buckets = blocks(LIST_BUCKETS, "Bucket");
        assert_eq!(buckets.len(), 2);
        assert_eq!(first(&buckets[0], "Name").as_deref(), Some("alpha"));
        assert_eq!(first(&buckets[1], "Name").as_deref(), Some("beta"));
        assert_eq!(
            first(&buckets[1], "CreationDate").as_deref(),
            Some("2024-02-02T00:00:00Z")
        );
    }

    #[test]
    fn extracts_objects_and_common_prefixes() {
        let xml = r#"<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Name>b</Name><Prefix>dir/</Prefix>
  <Contents><Key>dir/a.txt</Key><Size>12</Size><LastModified>2024-01-01T00:00:00Z</LastModified></Contents>
  <Contents><Key>root.txt</Key><Size>3</Size></Contents>
  <CommonPrefixes><Prefix>dir/</Prefix></CommonPrefixes>
  <CommonPrefixes><Prefix>other/</Prefix></CommonPrefixes>
  <IsTruncated>false</IsTruncated>
</ListBucketResult>"#;
        let prefixes = blocks(xml, "CommonPrefixes")
            .into_iter()
            .filter_map(|b| first(&b, "Prefix"))
            .collect::<Vec<_>>();
        assert_eq!(prefixes, vec!["dir/".to_owned(), "other/".to_owned()]);

        let objects = blocks(xml, "Contents");
        assert_eq!(objects.len(), 2);
        assert_eq!(first(&objects[0], "Key").as_deref(), Some("dir/a.txt"));
        assert_eq!(first(&objects[0], "Size").as_deref(), Some("12"));
        assert_eq!(first(xml, "IsTruncated").as_deref(), Some("false"));
    }

    #[test]
    fn handles_entities_and_namespace_prefix() {
        let xml = r#"<root><s3:Key>a&amp;b &lt;c&gt;</s3:Key></root>"#;
        assert_eq!(first(xml, "Key").as_deref(), Some("a&b <c>"));
    }
}
