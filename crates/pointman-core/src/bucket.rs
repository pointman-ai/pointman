//! The bucket's own signed GET link for a big file (storage.py `S3Storage.presigned_url`), signed here as boto3's
//! `generate_presigned_url("get_object")` signs it: AWS SigV4 in the query string, the host header only, an unsigned
//! payload, and `response-content-type` the file's mime.

use hmac::Mac;
use sha2::{Digest, Sha256};

use crate::me::env;

/// app.py STREAM_TTL: a stream link lasts 12 hours (an asset left open for hours).
pub const STREAM_TTL: u64 = 12 * 3600;

/// The bucket MB_STORAGE=s3 names, as storage.py `from_env` reads it.
#[derive(Clone)]
pub struct Bucket {
    scheme: String,
    /// The host the link names and signs (with its port when the endpoint has one).
    host: String,
    /// "/<bucket>" with path-style addressing, else empty (the bucket is in the host).
    path: String,
    region: String,
    access_key: String,
    secret_key: String,
}

/// Never the secret key, nor the access key, in a log line.
impl std::fmt::Debug for Bucket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Bucket({}://{}{}, {})", self.scheme, self.host, self.path, self.region)
    }
}

impl Bucket {
    /// The bucket from MB_S3_BUCKET, MB_S3_ENDPOINT, MB_S3_REGION, MB_S3_ACCESS_KEY, MB_S3_SECRET_KEY and
    /// MB_S3_PATH_STYLE, when MB_STORAGE is s3 and the bucket and both keys are set (else Python signs).
    pub fn from_env() -> Option<Bucket> {
        let set = |v: Option<String>| v.filter(|v| !v.is_empty());
        if set(env("STORAGE")).as_deref() != Some("s3") {
            return None;
        }
        let path_style =
            set(env("S3_PATH_STYLE")).is_some_and(|v| ["1", "true", "yes", "on"].contains(&v.to_lowercase().as_str()));
        Bucket::new(
            &set(env("S3_BUCKET"))?,
            set(env("S3_ENDPOINT")).as_deref(),
            set(env("S3_REGION")).as_deref(),
            &set(env("S3_ACCESS_KEY"))?,
            &set(env("S3_SECRET_KEY"))?,
            path_style,
        )
    }

    /// botocore's addressing: the bucket in the host (virtual), unless path style is asked for or the bucket's name
    /// can't be a host's label; with no endpoint, AWS's own for the region.
    pub fn new(
        bucket: &str,
        endpoint: Option<&str>,
        region: Option<&str>,
        access_key: &str,
        secret_key: &str,
        path_style: bool,
    ) -> Option<Bucket> {
        let region = region.unwrap_or("us-east-1").to_string();
        let (scheme, host) = match endpoint {
            Some(e) => {
                let (scheme, rest) = e.split_once("://")?;
                (scheme.to_string(), rest.trim_end_matches('/').to_string())
            }
            None if region == "us-east-1" => ("https".to_string(), "s3.amazonaws.com".to_string()),
            None => ("https".to_string(), format!("s3.{region}.amazonaws.com")),
        };
        if host.contains('/') {
            return None; // an endpoint with a path of its own: Python's to sign
        }
        let label = bucket.len() >= 3
            && bucket.len() <= 63
            && bucket.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !bucket.starts_with('-')
            && !bucket.ends_with('-');
        let (host, path) = if path_style || !label {
            (host, format!("/{bucket}"))
        } else {
            (format!("{bucket}.{host}"), String::new())
        };
        Some(Bucket {
            scheme,
            host,
            path,
            region,
            access_key: access_key.to_string(),
            secret_key: secret_key.to_string(),
        })
    }

    /// A blob's link (storage.py `_key`: blobs/<first two of its sha>/<sha>), good for `expires` seconds from `now`.
    pub fn presigned_get(&self, sha: &str, mime: Option<&str>, expires: u64, now: jiff::Timestamp) -> String {
        let key = format!("blobs/{}/{sha}", &sha[..sha.len().min(2)]);
        self.presign(&key, mime, expires, now)
    }

    fn presign(&self, key: &str, mime: Option<&str>, expires: u64, now: jiff::Timestamp) -> String {
        let stamp = now.strftime("%Y%m%dT%H%M%SZ").to_string();
        let day = &stamp[..8];
        let scope = format!("{day}/{}/s3/aws4_request", self.region);
        let uri = format!("{}/{}", self.path, encode(key, false));
        // in boto3's order in the link; sorted by name for the signature
        let mut query: Vec<(&str, String)> = vec![];
        if let Some(m) = mime.filter(|m| !m.is_empty()) {
            query.push(("response-content-type", encode(m, true)));
        }
        query.extend([
            ("X-Amz-Algorithm", "AWS4-HMAC-SHA256".to_string()),
            ("X-Amz-Credential", encode(&format!("{}/{scope}", self.access_key), true)),
            ("X-Amz-Date", stamp.clone()),
            ("X-Amz-Expires", expires.to_string()),
            ("X-Amz-SignedHeaders", "host".to_string()),
        ]);
        let mut sorted = query.clone();
        sorted.sort();
        let joined = |q: &[(&str, String)]| q.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&");
        let request = format!("GET\n{uri}\n{}\nhost:{}\n\nhost\nUNSIGNED-PAYLOAD", joined(&sorted), self.host);
        let to_sign =
            format!("AWS4-HMAC-SHA256\n{stamp}\n{scope}\n{}", hex::encode(Sha256::digest(request.as_bytes())));
        let mut key = hmac_sha256(format!("AWS4{}", self.secret_key).as_bytes(), day);
        for part in [self.region.as_str(), "s3", "aws4_request"] {
            key = hmac_sha256(&key, part);
        }
        let signature = hex::encode(hmac_sha256(&key, &to_sign));
        format!("{}://{}{uri}?{}&X-Amz-Signature={signature}", self.scheme, self.host, joined(&query))
    }
}

fn hmac_sha256(key: &[u8], message: &str) -> Vec<u8> {
    let mut mac = hmac::Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes any key");
    mac.update(message.as_bytes());
    mac.finalize().into_bytes().to_vec()
}

/// SigV4's URI encoding: everything but letters, digits and `-._~` as %XX of its UTF-8, and `/` too unless it's a
/// path's.
fn encode(text: &str, slash: bool) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            b'/' if !slash => "/".to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY";

    fn at(stamp: &str) -> jiff::Timestamp {
        stamp.parse().unwrap()
    }

    #[test]
    fn signs_as_awss_own_example() {
        // AWS's "Authenticating Requests: Using Query Parameters" example
        let b = Bucket::new(
            "examplebucket",
            None,
            None,
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            false,
        )
        .unwrap();
        let url = b.presign("test.txt", None, 86400, at("2013-05-24T00:00:00Z"));
        assert!(url.starts_with("https://examplebucket.s3.amazonaws.com/test.txt?X-Amz-Algorithm=AWS4-HMAC-SHA256&"));
        assert!(
            url.ends_with("X-Amz-Signature=aeeed9bbccd4d02ee5c0109b86d86835f995330da4c265957d157751f604d404"),
            "{url}"
        );
    }

    #[test]
    fn signs_as_boto3_does() {
        // boto3 1.43 generate_presigned_url("get_object", ResponseContentType="video/mp4", ExpiresIn=43200) at
        // 2026-12-03T04:05:06Z, for each way storage.py's S3Storage can be set up
        let now = at("2026-12-03T04:05:06Z");
        let q = |region: &str, sig: &str| {
            format!(
                "?response-content-type=video%2Fmp4&X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=AKIDEXAMPLE%2F\
                 20261203%2F{region}%2Fs3%2Faws4_request&X-Amz-Date=20261203T040506Z&X-Amz-Expires=43200&\
                 X-Amz-SignedHeaders=host&X-Amz-Signature={sig}"
            )
        };
        for (endpoint, region, path_style, base, sig) in [
            (
                Some("https://fsn1.your-objectstorage.com"),
                "fsn1",
                false,
                "https://board-media.fsn1.your-objectstorage.com/blobs/ab/ab12",
                "1289c7e2c64781e3ba82606f465982ed8de96e6b84a9efb1a94b57515355b60b",
            ),
            (
                Some("http://127.0.0.1:9000"),
                "us-east-1",
                true,
                "http://127.0.0.1:9000/board-media/blobs/ab/ab12",
                "1a154652fa253236736732bcfb0a6faba568ab085759967c13c881de41d22736",
            ),
            (
                None,
                "us-east-1",
                false,
                "https://board-media.s3.amazonaws.com/blobs/ab/ab12",
                "b19e5e5671caca9bd3128946b0ea6fbd3f56809493b6e1c6ebba8b55cad4c11f",
            ),
            (
                None,
                "eu-central-1",
                false,
                "https://board-media.s3.eu-central-1.amazonaws.com/blobs/ab/ab12",
                "af4c4be222995075ca2483c61044c770fb6b0316bf1adcc99259ab8aab43d6b7",
            ),
        ] {
            let b = Bucket::new("board-media", endpoint, Some(region), "AKIDEXAMPLE", SECRET, path_style).unwrap();
            assert_eq!(
                b.presign("blobs/ab/ab12", Some("video/mp4"), STREAM_TTL, now),
                format!("{base}{}", q(region, sig))
            );
        }
    }
}
