//! AWS Signature Version 4 (header-based auth) for S3, computed in pure Rust
//! (SHA-256 / HMAC-SHA256) so it runs inside the WASM component.

use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

type HmacSha256 = Hmac<Sha256>;

pub struct Credentials {
    pub access_key: String,
    pub secret_key: String,
    pub session_token: Option<String>,
    pub region: String,
}

pub struct SignedRequest {
    pub url: String,
    /// Headers to send (Authorization, x-amz-*), without `host`: the HTTP
    /// client sets `host` from the URL, matching what was signed here.
    pub headers: Vec<(String, String)>,
}

/// Lowercase hex of bytes.
pub fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// RFC 3986 percent-encoding. With `keep_slash`, `/` stays literal (S3 keys).
pub fn uri_encode(input: &str, keep_slash: bool) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b'/' if keep_slash => out.push('/'),
            _ => {
                out.push('%');
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 0x0f) as usize] as char);
            }
        }
    }
    out
}

fn sha256_hex(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

fn hmac(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(data);
    mac.finalize().into_bytes().into()
}

/// Current UTC time as `(amz_date, date_stamp)`:
/// `("20231207T101010Z", "20231207")`.
pub fn amz_timestamp() -> (String, String) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    let (h, m, s) = (tod / 3600, (tod % 3600) / 60, tod % 60);
    let (y, mo, d) = civil_from_days(days);
    (
        format!("{y:04}{mo:02}{d:02}T{h:02}{m:02}{s:02}Z"),
        format!("{y:04}{mo:02}{d:02}"),
    )
}

/// Days since the Unix epoch (1970-01-01 = 0) to `(year, month, day)`.
/// Howard Hinnant's `civil_from_days`.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Signs an S3 request.
///
/// * `method` — `"GET"`, `"PUT"` or `"DELETE"`.
/// * `scheme` / `authority` — the endpoint (`"http"`, `"localhost:9000"`).
/// * `path` — the percent-encoded path, starting with `/` (`"/"` for the root).
/// * `query` — raw query parameters (percent-encoded and sorted here).
/// * `body` — the request payload (empty for GET/DELETE).
#[allow(clippy::too_many_arguments)]
pub fn sign(
    method: &str,
    scheme: &str,
    authority: &str,
    path: &str,
    query: &[(String, String)],
    body: &[u8],
    creds: &Credentials,
    amz_date: &str,
    date_stamp: &str,
) -> SignedRequest {
    // Canonical query string: percent-encode, then sort by encoded key and value.
    let mut encoded_query: Vec<(String, String)> = query
        .iter()
        .map(|(k, v)| (uri_encode(k, false), uri_encode(v, false)))
        .collect();
    encoded_query.sort();
    let canonical_query = encoded_query
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&");

    let payload_hash = sha256_hex(body);

    // Headers to sign (lowercase names, sorted). `host` is signed but not sent.
    let mut signed: Vec<(String, String)> = vec![
        ("host".into(), authority.to_owned()),
        ("x-amz-content-sha256".into(), payload_hash.clone()),
        ("x-amz-date".into(), amz_date.to_owned()),
    ];
    if let Some(token) = &creds.session_token {
        signed.push(("x-amz-security-token".into(), token.clone()));
    }
    signed.sort_by(|a, b| a.0.cmp(&b.0));

    let canonical_headers = signed
        .iter()
        .map(|(k, v)| format!("{k}:{v}\n"))
        .collect::<String>();
    let signed_headers = signed
        .iter()
        .map(|(k, _)| k.as_str())
        .collect::<Vec<_>>()
        .join(";");

    let canonical_request = format!(
        "{method}\n{path}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    );

    let scope = format!("{date_stamp}/{}/s3/aws4_request", creds.region);
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );

    let k_date = hmac(
        format!("AWS4{}", creds.secret_key).as_bytes(),
        date_stamp.as_bytes(),
    );
    let k_region = hmac(&k_date, creds.region.as_bytes());
    let k_service = hmac(&k_region, b"s3");
    let k_signing = hmac(&k_service, b"aws4_request");
    let signature = hex(&hmac(&k_signing, string_to_sign.as_bytes()));

    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
        creds.access_key
    );

    let url = if canonical_query.is_empty() {
        format!("{scheme}://{authority}{path}")
    } else {
        format!("{scheme}://{authority}{path}?{canonical_query}")
    };

    let mut headers = vec![
        ("x-amz-date".into(), amz_date.to_owned()),
        ("x-amz-content-sha256".into(), payload_hash),
        ("Authorization".into(), authorization),
    ];
    if let Some(token) = &creds.session_token {
        headers.push(("x-amz-security-token".into(), token.clone()));
    }

    SignedRequest { url, headers }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_encodes_lowercase() {
        assert_eq!(hex(b"\x00\xff\x10"), "00ff10");
    }

    #[test]
    fn sha256_of_empty_payload() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn uri_encoding_keeps_unreserved_and_slashes() {
        assert_eq!(uri_encode("abc/def.txt", true), "abc/def.txt");
        assert_eq!(uri_encode("a b/c+d", true), "a%20b/c%2Bd");
        assert_eq!(uri_encode("a/b", false), "a%2Fb");
        assert_eq!(uri_encode("é/日", true), "%C3%A9/%E6%97%A5");
    }

    #[test]
    fn civil_days() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(1), (1970, 1, 2));
        assert_eq!(civil_from_days(19_723), (2024, 1, 1));
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
    }

    #[test]
    fn sign_sorts_query_and_signs_host() {
        let creds = Credentials {
            access_key: "AKIA".into(),
            secret_key: "secret".into(),
            session_token: None,
            region: "us-east-1".into(),
        };
        let signed = sign(
            "GET",
            "http",
            "localhost:9000",
            "/bucket",
            &[
                ("delimiter".into(), "/".into()),
                ("list-type".into(), "2".into()),
            ],
            b"",
            &creds,
            "20231207T101010Z",
            "20231207",
        );
        // delimiter=/ is percent-encoded and sorted before list-type.
        assert_eq!(
            signed.url,
            "http://localhost:9000/bucket?delimiter=%2F&list-type=2"
        );
        assert!(
            signed
                .headers
                .iter()
                .any(|(k, v)| k == "Authorization" && v.starts_with("AWS4-HMAC-SHA256 "))
        );
        assert!(signed.headers.iter().any(|(k, _)| k == "x-amz-date"));
        assert!(
            signed
                .headers
                .iter()
                .any(|(k, _)| k == "x-amz-content-sha256")
        );
        // `host` is signed but never sent as a header.
        assert!(!signed.headers.iter().any(|(k, _)| k == "host"));
    }

    /// Runs a signed request against a local silo/MinIO via `curl`, returning
    /// `(body, http_status)`.
    fn curl_signed(
        method: &str,
        path: &str,
        query: &[(String, String)],
        body: &[u8],
    ) -> (String, String) {
        use std::io::Write;
        use std::process::{Command, Stdio};

        let creds = Credentials {
            access_key: "minioadmin".into(),
            secret_key: "change-me-long-password".into(),
            session_token: None,
            region: "us-east-1".into(),
        };
        let (amz_date, date_stamp) = amz_timestamp();
        let signed = sign(
            method,
            "http",
            "localhost:9000",
            path,
            query,
            body,
            &creds,
            &amz_date,
            &date_stamp,
        );

        let mut cmd = Command::new("curl");
        cmd.arg("-s")
            .arg("-X")
            .arg(method)
            .arg("-w")
            .arg("\n%{http_code}")
            .arg(&signed.url);
        for (k, v) in &signed.headers {
            cmd.arg("-H").arg(format!("{k}: {v}"));
        }
        let child = if body.is_empty() {
            cmd.stdout(Stdio::piped()).spawn().expect("spawn curl")
        } else {
            cmd.arg("--data-binary").arg("@-");
            let mut c = cmd
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .expect("spawn curl");
            c.stdin
                .take()
                .unwrap()
                .write_all(body)
                .expect("write body to curl stdin");
            c
        };
        let output = child.wait_with_output().expect("curl output");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let (body, status) = stdout.rsplit_once('\n').unwrap_or((&stdout, ""));
        (body.to_owned(), status.trim().to_owned())
    }

    /// Sends a real signed `ListBuckets` request. Ignored by default: run with
    /// `cargo test -- --ignored` while the container is up.
    #[test]
    #[ignore = "requires silo/MinIO on localhost:9000 with the dev credentials"]
    fn live_sigv4_lists_buckets() {
        let (body, status) = curl_signed("GET", "/", &[], b"");
        assert_eq!(status, "200", "body: {body}");
        assert!(body.contains("<ListAllMyBucketsResult"), "body: {body}");
    }

    /// A full create → upload → list → download → delete cycle against silo.
    #[test]
    #[ignore = "requires silo/MinIO on localhost:9000 with the dev credentials"]
    fn live_sigv4_full_crud() {
        let bucket = "openidea-s3-browser-test";

        // Create the bucket (409 means it already exists from a previous run).
        let (_, status) = curl_signed("PUT", &format!("/{bucket}"), &[], b"");
        assert!(
            status == "200" || status == "409",
            "create bucket: {status}"
        );

        // Upload an object with a non-empty body (exercises the payload hash).
        let (_, status) = curl_signed(
            "PUT",
            &format!("/{bucket}/dir/hello.txt"),
            &[],
            b"hello world",
        );
        assert_eq!(status, "200", "put object: {status}");

        // List objects with query params (list-type, delimiter, prefix).
        let (body, status) = curl_signed(
            "GET",
            &format!("/{bucket}"),
            &[
                ("list-type".into(), "2".into()),
                ("delimiter".into(), "/".into()),
                ("prefix".into(), "dir/".into()),
            ],
            b"",
        );
        assert_eq!(status, "200", "list objects: {body}");
        assert!(
            body.contains("<Key>dir/hello.txt</Key>"),
            "list objects body: {body}"
        );

        // Download the object back.
        let (body, status) = curl_signed("GET", &format!("/{bucket}/dir/hello.txt"), &[], b"");
        assert_eq!(status, "200", "get object: {body}");
        assert_eq!(body, "hello world");

        // Delete the object, then the bucket.
        let (_, status) = curl_signed("DELETE", &format!("/{bucket}/dir/hello.txt"), &[], b"");
        assert_eq!(status, "204", "delete object: {status}");
        let (_, status) = curl_signed("DELETE", &format!("/{bucket}"), &[], b"");
        assert_eq!(status, "204", "delete bucket: {status}");
    }
}
