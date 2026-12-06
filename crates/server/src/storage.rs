use crate::error::AppError;
use hmac::{Hmac, Mac};
use reqwest::{Method, StatusCode, Url};
use sha2::{Digest, Sha256};
use std::io::ErrorKind;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageBackendKind {
    Local,
    S3,
}

impl StorageBackendKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::S3 => "s3",
        }
    }
}

#[derive(Debug, Clone)]
pub struct S3Config {
    pub bucket: String,
    pub region: String,
    pub endpoint: Option<String>,
    pub access_key: String,
    pub secret_key: String,
    pub prefix: String,
    pub path_style: bool,
}

#[derive(Debug, Clone)]
pub struct S3Client {
    config: S3Config,
    normalized_prefix: String,
    http: reqwest::Client,
}

impl S3Client {
    pub fn new(config: S3Config, http: reqwest::Client) -> Result<Self, AppError> {
        if config.bucket.trim().is_empty() {
            return Err(AppError::BadRequest("S3 bucket must not be empty".to_string()));
        }
        if config.region.trim().is_empty() {
            return Err(AppError::BadRequest("S3 region must not be empty".to_string()));
        }
        if config.access_key.trim().is_empty() || config.secret_key.trim().is_empty() {
            return Err(AppError::BadRequest(
                "S3 access_key and secret_key must not be empty".to_string(),
            ));
        }
        let normalized_prefix = config.prefix.trim_matches('/').to_string();
        Ok(Self {
            config,
            normalized_prefix,
            http,
        })
    }

    fn full_key(&self, storage_key: &str) -> String {
        let key = storage_key.trim_start_matches('/');
        if self.normalized_prefix.is_empty() {
            key.to_string()
        } else if key.is_empty() {
            self.normalized_prefix.clone()
        } else {
            format!("{}/{}", self.normalized_prefix, key)
        }
    }

    fn build_url(&self, storage_key: &str) -> Result<Url, AppError> {
        let full_key = self.full_key(storage_key);
        let encoded_key = uri_encode_path(&full_key);
        let encoded_bucket = uri_encode_segment(&self.config.bucket);

        let url_str = match self.config.endpoint.as_deref() {
            Some(ep) => {
                let parsed = Url::parse(ep.trim())
                    .map_err(|e| AppError::BadRequest(format!("invalid S3 endpoint '{ep}': {e}")))?;
                let base_path = parsed.path().trim_end_matches('/');
                if self.config.path_style {
                    let origin = format_origin(&parsed)?;
                    if encoded_key.is_empty() {
                        format!("{origin}{base_path}/{encoded_bucket}")
                    } else {
                        format!("{origin}{base_path}/{encoded_bucket}/{encoded_key}")
                    }
                } else {
                    let host = parsed
                        .host_str()
                        .ok_or_else(|| AppError::BadRequest("S3 endpoint missing host".to_string()))?;
                    let port_suffix = parsed.port().map(|p| format!(":{p}")).unwrap_or_default();
                    let scheme = parsed.scheme();
                    if encoded_key.is_empty() {
                        format!("{scheme}://{}.{host}{port_suffix}{base_path}", self.config.bucket)
                    } else {
                        format!(
                            "{scheme}://{}.{host}{port_suffix}{base_path}/{encoded_key}",
                            self.config.bucket
                        )
                    }
                }
            }
            None => {
                if self.config.path_style {
                    if encoded_key.is_empty() {
                        format!(
                            "https://s3.{}.amazonaws.com/{encoded_bucket}",
                            self.config.region
                        )
                    } else {
                        format!(
                            "https://s3.{}.amazonaws.com/{encoded_bucket}/{encoded_key}",
                            self.config.region
                        )
                    }
                } else if encoded_key.is_empty() {
                    format!(
                        "https://{}.s3.{}.amazonaws.com/",
                        self.config.bucket, self.config.region
                    )
                } else {
                    format!(
                        "https://{}.s3.{}.amazonaws.com/{encoded_key}",
                        self.config.bucket, self.config.region
                    )
                }
            }
        };

        Url::parse(&url_str)
            .map_err(|e| AppError::Internal(format!("failed to construct S3 URL '{url_str}': {e}")))
    }

    fn sign_request(
        &self,
        method: &Method,
        url: &Url,
        payload: &[u8],
    ) -> Result<(String, String, String), AppError> {
        let (date_stamp, amz_date) = utc_timestamps_now();
        let payload_hash = sha256_hex(payload);

        let host = url
            .host_str()
            .ok_or_else(|| AppError::Internal("S3 URL missing host".to_string()))?;
        let host_header = match url.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_string(),
        };

        let canonical_uri = url.path();
        let canonical_query = "";
        let canonical_headers = format!(
            "host:{host_header}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n"
        );
        let signed_headers = "host;x-amz-content-sha256;x-amz-date";

        let canonical_request = format!(
            "{}\n{}\n{}\n{}\n{}\n{}",
            method.as_str(),
            canonical_uri,
            canonical_query,
            canonical_headers,
            signed_headers,
            payload_hash
        );

        let credential_scope = format!("{date_stamp}/{}/s3/aws4_request", self.config.region);
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{}",
            sha256_hex(canonical_request.as_bytes())
        );

        let k_date = hmac_sha256(
            format!("AWS4{}", self.config.secret_key).as_bytes(),
            date_stamp.as_bytes(),
        )?;
        let k_region = hmac_sha256(&k_date, self.config.region.as_bytes())?;
        let k_service = hmac_sha256(&k_region, b"s3")?;
        let k_signing = hmac_sha256(&k_service, b"aws4_request")?;
        let signature = hex_encode(&hmac_sha256(&k_signing, string_to_sign.as_bytes())?);

        let authorization = format!(
            "AWS4-HMAC-SHA256 Credential={}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}",
            self.config.access_key
        );

        Ok((authorization, amz_date, payload_hash))
    }

    pub async fn put_object(
        &self,
        storage_key: &str,
        data: &[u8],
        content_type: &str,
    ) -> Result<(), AppError> {
        validate_storage_key(storage_key)?;
        let url = self.build_url(storage_key)?;
        let (authorization, amz_date, payload_hash) =
            self.sign_request(&Method::PUT, &url, data)?;

        let resp = self
            .http
            .put(url)
            .header("Authorization", authorization)
            .header("x-amz-date", amz_date)
            .header("x-amz-content-sha256", payload_hash)
            .header("Content-Type", content_type)
            .body(data.to_vec())
            .send()
            .await
            .map_err(|e| AppError::Internal(format!("S3 PUT request failed: {e}")))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(AppError::Internal(format!(
                "S3 PUT failed with status {status}: {text}"
            )));
        }
        Ok(())
    }

    pub async fn get_object(&self, storage_key: &str) -> Result<Vec<u8>, AppError> {
        validate_storage_key(storage_key)?;
        let url = self.build_url(storage_key)?;
        let (authorization, amz_date, payload_hash) =
            self.sign_request(&Method::GET, &url, &[])?;

        let resp = self
            .http
            .get(url)
            .header("Authorization", authorization)
            .header("x-amz-date", amz_date)
            .header("x-amz-content-sha256", payload_hash)
            .send()
            .await
            .map_err(|e| AppError::Internal(format!("S3 GET request failed: {e}")))?;

        if resp.status() == StatusCode::NOT_FOUND {
            return Err(AppError::NotFound(format!(
                "object not found: {storage_key}"
            )));
        }
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(AppError::Internal(format!(
                "S3 GET failed with status {status}: {text}"
            )));
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| AppError::Internal(format!("S3 GET body read failed: {e}")))?;
        Ok(bytes.to_vec())
    }

    pub async fn delete_object(&self, storage_key: &str) -> Result<(), AppError> {
        validate_storage_key(storage_key)?;
        let url = self.build_url(storage_key)?;
        let (authorization, amz_date, payload_hash) =
            self.sign_request(&Method::DELETE, &url, &[])?;

        let resp = self
            .http
            .delete(url)
            .header("Authorization", authorization)
            .header("x-amz-date", amz_date)
            .header("x-amz-content-sha256", payload_hash)
            .send()
            .await
            .map_err(|e| AppError::Internal(format!("S3 DELETE request failed: {e}")))?;

        if resp.status() == StatusCode::NOT_FOUND || resp.status().is_success() {
            return Ok(());
        }
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        Err(AppError::Internal(format!(
            "S3 DELETE failed with status {status}: {text}"
        )))
    }
}

#[derive(Debug, Clone)]
pub enum BlobStore {
    Local { root: PathBuf },
    S3(S3Client),
}

impl BlobStore {
    pub fn local(root: impl Into<PathBuf>) -> Self {
        Self::Local { root: root.into() }
    }

    pub fn s3(config: S3Config, http: reqwest::Client) -> Result<Self, AppError> {
        Ok(Self::S3(S3Client::new(config, http)?))
    }

    pub fn backend_kind(&self) -> StorageBackendKind {
        match self {
            Self::Local { .. } => StorageBackendKind::Local,
            Self::S3(_) => StorageBackendKind::S3,
        }
    }

    pub async fn put_object(
        &self,
        storage_key: &str,
        data: &[u8],
        content_type: &str,
    ) -> Result<(), AppError> {
        match self {
            Self::Local { root } => {
                validate_storage_key(storage_key)?;
                let target = root.join(storage_key);
                let parent = target.parent().ok_or_else(|| {
                    AppError::Internal("invalid local storage target path".to_string())
                })?;
                tokio::fs::create_dir_all(parent).await.map_err(|e| {
                    AppError::Internal(format!("failed to create upload directory: {e}"))
                })?;

                let tmp_path = parent.join(format!(".tmp-{}", ulid::Ulid::new()));
                tokio::fs::write(&tmp_path, data).await.map_err(|e| {
                    AppError::Internal(format!("failed to write temporary upload file: {e}"))
                })?;

                if let Err(e) = tokio::fs::rename(&tmp_path, &target).await {
                    let _ = tokio::fs::remove_file(&tmp_path).await;
                    return Err(AppError::Internal(format!(
                        "failed to finalize upload file: {e}"
                    )));
                }
                Ok(())
            }
            Self::S3(client) => client.put_object(storage_key, data, content_type).await,
        }
    }

    pub async fn get_object(&self, storage_key: &str) -> Result<Vec<u8>, AppError> {
        match self {
            Self::Local { root } => {
                validate_storage_key(storage_key)?;
                let target = root.join(storage_key);
                match tokio::fs::read(&target).await {
                    Ok(bytes) => Ok(bytes),
                    Err(e) if e.kind() == ErrorKind::NotFound => Err(AppError::NotFound(format!(
                        "attachment object not found: {storage_key}"
                    ))),
                    Err(e) => Err(AppError::Internal(format!(
                        "failed to read upload file: {e}"
                    ))),
                }
            }
            Self::S3(client) => client.get_object(storage_key).await,
        }
    }

    pub async fn delete_object(&self, storage_key: &str) -> Result<(), AppError> {
        match self {
            Self::Local { root } => {
                validate_storage_key(storage_key)?;
                let target = root.join(storage_key);
                match tokio::fs::remove_file(&target).await {
                    Ok(()) => Ok(()),
                    Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
                    Err(e) => Err(AppError::Internal(format!(
                        "failed to delete upload file: {e}"
                    ))),
                }
            }
            Self::S3(client) => client.delete_object(storage_key).await,
        }
    }
}

pub fn validate_storage_key(storage_key: &str) -> Result<(), AppError> {
    if storage_key.is_empty()
        || storage_key.starts_with('/')
        || storage_key.contains('\\')
        || storage_key.contains('\0')
        || storage_key
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(AppError::BadRequest(format!(
            "invalid storage key: {storage_key}"
        )));
    }
    Ok(())
}

fn format_origin(url: &Url) -> Result<String, AppError> {
    let host = url
        .host_str()
        .ok_or_else(|| AppError::BadRequest("S3 endpoint missing host".to_string()))?;
    let port_suffix = url.port().map(|p| format!(":{p}")).unwrap_or_default();
    Ok(format!("{}://{host}{port_suffix}", url.scheme()))
}

fn uri_encode_segment(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if is_unreserved(b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn uri_encode_path(path: &str) -> String {
    path.split('/')
        .map(uri_encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

fn is_unreserved(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~')
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex_encode(&digest)
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Result<Vec<u8>, AppError> {
    let mut mac = HmacSha256::new_from_slice(key)
        .map_err(|e| AppError::Internal(format!("HMAC key initialization failed: {e}")))?;
    mac.update(data);
    Ok(mac.finalize().into_bytes().to_vec())
}

pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn utc_timestamps_now() -> (String, String) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;
    let (year, month, day) = civil_from_days(days);
    let date_stamp = format!("{year:04}{month:02}{day:02}");
    let amz_date = format!("{date_stamp}T{hour:02}{min:02}{sec:02}Z");
    (date_stamp, amz_date)
}

/// Howard Hinnant's civil-from-days algorithm: converts days since 1970-01-01 to UTC (year, month, day).
fn civil_from_days(days_since_unix_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_unix_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    (y, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_from_days_known_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_723), (2024, 1, 1));
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
    }

    #[test]
    fn reject_invalid_storage_keys() {
        assert!(validate_storage_key("").is_err());
        assert!(validate_storage_key("/avatars/a").is_err());
        assert!(validate_storage_key("../secret").is_err());
        assert!(validate_storage_key("channels/../secret").is_err());
        assert!(validate_storage_key("channels\\a").is_err());
        assert!(validate_storage_key("avatars/att_123").is_ok());
        assert!(validate_storage_key("channels/chn_123/att_123").is_ok());
    }
}
