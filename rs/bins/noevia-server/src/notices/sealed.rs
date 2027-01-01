//! One notice as it goes to a push service. It is made of a [`Kind`] and of what is kept about the device, and of nothing else, so
//! nothing else can go out on the notices' own way (`egress::NoticePush` takes only this).

use super::store::Device;
use super::{crypto, endpoint, Kind, Settings};
use axum::http::{header, HeaderMap, HeaderValue};
use url::Url;

/// The headers and the body, encrypted for one device and of the same length for every kind.
pub struct SealedNotice {
    headers: HeaderMap,
    body: Vec<u8>,
}

impl SealedNotice {
    /// `None` when the keys of the device can't be read.
    pub(super) fn new(
        kind: Kind,
        device: &Device,
        settings: &Settings,
        url: &Url,
        now_ms: i64,
    ) -> Option<Self> {
        let to = crypto::decode_p256dh(&device.p256dh).ok()?;
        let auth = crypto::decode_auth(&device.auth).ok()?;
        let body = crypto::encrypt_aes128gcm(&to, &auth, kind.payload_json().as_bytes()).ok()?;
        let now_unix = (now_ms.max(0) / 1000) as u64;
        let from = settings.key.authorization_header(
            &endpoint::audience_of(url),
            &settings.subject,
            now_unix,
        );
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, HeaderValue::from_str(&from).ok()?);
        headers.insert(
            header::CONTENT_ENCODING,
            HeaderValue::from_static("aes128gcm"),
        );
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        );
        headers.insert("ttl", HeaderValue::from(kind.ttl_secs()));
        headers.insert("topic", HeaderValue::from_static(kind.topic()));
        // The same for every kind, so it tells the push service nothing: a phone that sleeps is woken.
        headers.insert("urgency", HeaderValue::from_static("high"));
        Some(SealedNotice { headers, body })
    }

    pub fn headers(&self) -> &HeaderMap {
        &self.headers
    }

    pub fn body(&self) -> &[u8] {
        &self.body
    }
}
