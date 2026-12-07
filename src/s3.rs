//! S3 operations over `host::fetch`, signed with AWS Signature V4.

use crate::config::Config;
use crate::sigv4::{self, Credentials};
use crate::xml;
use openidea_plugin::{Error, HttpRequest, HttpResponse, host};

pub struct Object {
    pub key: String,
    pub size: u64,
    pub last_modified: String,
}

pub struct Listing {
    /// Common prefixes (folders), each ending with `/`.
    pub prefixes: Vec<String>,
    pub objects: Vec<Object>,
    /// True when more than 1000 entries exist at this level (pagination is not
    /// implemented yet).
    #[allow(dead_code)]
    pub truncated: bool,
    #[allow(dead_code)]
    pub next_token: Option<String>,
}

fn credentials(cfg: &Config) -> Credentials {
    Credentials {
        access_key: cfg.access_key.clone(),
        secret_key: cfg.secret_key.clone(),
        session_token: (!cfg.session_token.is_empty()).then(|| cfg.session_token.clone()),
        region: cfg.region.clone(),
    }
}

fn send(
    cfg: &Config,
    method: &str,
    path: &str,
    query: &[(String, String)],
    body: &[u8],
) -> Result<HttpResponse, Error> {
    let (scheme, authority) = cfg.endpoint_parts();
    let creds = credentials(cfg);
    let (amz_date, date_stamp) = sigv4::amz_timestamp();
    let signed = sigv4::sign(
        method,
        &scheme,
        &authority,
        path,
        query,
        body,
        &creds,
        &amz_date,
        &date_stamp,
    );
    let request = HttpRequest {
        method: method.to_owned(),
        url: signed.url,
        headers: signed.headers,
        body: if method == "PUT" {
            Some(body.to_vec())
        } else {
            None
        },
        timeout_ms: Some(cfg.timeout_ms),
    };
    host::fetch(&request)
}

fn is_ok(resp: &HttpResponse) -> bool {
    (200..300).contains(&resp.status)
}

fn s3_error(resp: &HttpResponse, what: &str) -> Error {
    let text = resp.text();
    let code = xml::first(&text, "Code").unwrap_or_default();
    let message = xml::first(&text, "Message").unwrap_or_else(|| text.trim().to_owned());
    if code.is_empty() {
        Error::Failed(format!("{what}: HTTP {}", resp.status))
    } else {
        Error::Failed(format!("{what}: {code} — {message}"))
    }
}

/// `(name, creation_date)` for every bucket, sorted by name.
pub fn list_buckets(cfg: &Config) -> Result<Vec<(String, String)>, Error> {
    let resp = send(cfg, "GET", "/", &[], &[])?;
    if !is_ok(&resp) {
        return Err(s3_error(&resp, "List buckets"));
    }
    let xml = resp.text();
    let mut buckets = Vec::new();
    for block in xml::blocks(&xml, "Bucket") {
        let name = xml::first(&block, "Name").unwrap_or_default();
        if !name.is_empty() {
            let date = xml::first(&block, "CreationDate").unwrap_or_default();
            buckets.push((name, date));
        }
    }
    buckets.sort();
    Ok(buckets)
}

/// Lists objects under `prefix` (with a `/` delimiter; folders come back as
/// `prefixes`).
pub fn list_objects(cfg: &Config, bucket: &str, prefix: &str) -> Result<Listing, Error> {
    let path = format!("/{}", sigv4::uri_encode(bucket, true));
    let mut query: Vec<(String, String)> = vec![
        ("list-type".into(), "2".into()),
        ("delimiter".into(), "/".into()),
        ("max-keys".into(), "1000".into()),
    ];
    if !prefix.is_empty() {
        query.push(("prefix".into(), prefix.to_owned()));
    }
    let resp = send(cfg, "GET", &path, &query, &[])?;
    if !is_ok(&resp) {
        return Err(s3_error(&resp, &format!("List objects in {bucket}")));
    }
    let xml = resp.text();
    let mut prefixes = Vec::new();
    for block in xml::blocks(&xml, "CommonPrefixes") {
        if let Some(p) = xml::first(&block, "Prefix").filter(|p| !p.is_empty()) {
            prefixes.push(p);
        }
    }
    prefixes.sort();
    let mut objects = Vec::new();
    for block in xml::blocks(&xml, "Contents") {
        let key = xml::first(&block, "Key").unwrap_or_default();
        if key.is_empty() {
            continue;
        }
        let size = xml::first(&block, "Size")
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let last_modified = xml::first(&block, "LastModified").unwrap_or_default();
        objects.push(Object {
            key,
            size,
            last_modified,
        });
    }
    objects.sort_by(|a, b| a.key.cmp(&b.key));
    let truncated = xml::first(&xml, "IsTruncated").as_deref() == Some("true");
    let next_token = xml::first(&xml, "NextContinuationToken");
    Ok(Listing {
        prefixes,
        objects,
        truncated,
        next_token,
    })
}

pub fn create_bucket(cfg: &Config, bucket: &str) -> Result<(), Error> {
    let path = format!("/{}", sigv4::uri_encode(bucket, true));
    // AWS requires a CreateBucketConfiguration with the LocationConstraint for
    // any region other than us-east-1; us-east-1 (and S3-compatible servers)
    // take an empty body.
    let body = create_bucket_body(&cfg.region);
    let resp = send(cfg, "PUT", &path, &[], body.as_bytes())?;
    if is_ok(&resp) {
        Ok(())
    } else {
        Err(s3_error(&resp, &format!("Create bucket {bucket}")))
    }
}

/// The `PUT` body for CreateBucket: empty for `us-east-1`, otherwise the
/// XML `CreateBucketConfiguration` naming the region.
fn create_bucket_body(region: &str) -> String {
    if region == "us-east-1" {
        String::new()
    } else {
        format!(
            "<CreateBucketConfiguration xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\
             <LocationConstraint>{region}</LocationConstraint>\
             </CreateBucketConfiguration>"
        )
    }
}

pub fn delete_bucket(cfg: &Config, bucket: &str) -> Result<(), Error> {
    let path = format!("/{}", sigv4::uri_encode(bucket, true));
    let resp = send(cfg, "DELETE", &path, &[], &[])?;
    if is_ok(&resp) {
        Ok(())
    } else {
        Err(s3_error(&resp, &format!("Delete bucket {bucket}")))
    }
}

pub fn get_object(cfg: &Config, bucket: &str, key: &str) -> Result<Vec<u8>, Error> {
    let path = format!(
        "/{}/{}",
        sigv4::uri_encode(bucket, true),
        sigv4::uri_encode(key, true)
    );
    let resp = send(cfg, "GET", &path, &[], &[])?;
    if is_ok(&resp) {
        Ok(resp.body)
    } else {
        Err(s3_error(&resp, &format!("Get {bucket}/{key}")))
    }
}

pub fn put_object(cfg: &Config, bucket: &str, key: &str, body: &[u8]) -> Result<(), Error> {
    let path = format!(
        "/{}/{}",
        sigv4::uri_encode(bucket, true),
        sigv4::uri_encode(key, true)
    );
    let resp = send(cfg, "PUT", &path, &[], body)?;
    if is_ok(&resp) {
        Ok(())
    } else {
        Err(s3_error(&resp, &format!("Put {bucket}/{key}")))
    }
}

pub fn delete_object(cfg: &Config, bucket: &str, key: &str) -> Result<(), Error> {
    let path = format!(
        "/{}/{}",
        sigv4::uri_encode(bucket, true),
        sigv4::uri_encode(key, true)
    );
    let resp = send(cfg, "DELETE", &path, &[], &[])?;
    if is_ok(&resp) {
        Ok(())
    } else {
        Err(s3_error(&resp, &format!("Delete {bucket}/{key}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_bucket_body_keeps_us_east_1_empty() {
        assert_eq!(create_bucket_body("us-east-1"), "");
    }

    #[test]
    fn create_bucket_body_names_other_regions() {
        let body = create_bucket_body("us-west-2");
        assert!(
            body.contains("<LocationConstraint>us-west-2</LocationConstraint>"),
            "{body}"
        );
        assert!(body.starts_with("<CreateBucketConfiguration"), "{body}");
    }
}
