//! Small HTTP helpers for lookups (thumbnails, SponsorBlock, yt-dlp downloads).

use std::io::Read;
use std::sync::OnceLock;
use std::time::Duration;

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        crate::update::init_tls();
        ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_body(Some(Duration::from_secs(120)))
            .http_status_as_error(false)
            .user_agent(concat!("tagfill/", env!("CARGO_PKG_VERSION")))
            .build()
            .into()
    })
}

/// GETs a URL. Returns the HTTP status and up to `limit` bytes of the body.
pub fn get(url: &str, limit: u64) -> Result<(u16, Vec<u8>), String> {
    get_with(url, &[], limit)
}

/// [`get`] with extra request headers.
pub fn get_with(url: &str, headers: &[(&str, &str)], limit: u64) -> Result<(u16, Vec<u8>), String> {
    let mut req = agent().get(url);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let resp = req
        .call()
        .map_err(|e| format!("could not reach {}: {e}", host(url)))?;
    let status = resp.status().as_u16();
    let mut buf = Vec::new();
    resp.into_body()
        .into_reader()
        .take(limit)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    Ok((status, buf))
}

/// GETs a URL and fails on anything but 200.
pub fn get_bytes(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    match get(url, limit)? {
        (200, b) => Ok(b),
        (s, _) => Err(format!("{} answered {s}", host(url))),
    }
}

pub fn get_text(url: &str) -> Result<String, String> {
    get_bytes(url, 4 << 20).map(|b| String::from_utf8_lossy(&b).into_owned())
}

pub fn host(url: &str) -> &str {
    url.split("://")
        .nth(1)
        .and_then(|r| r.split('/').next())
        .unwrap_or(url)
}

/// Percent-encodes a query parameter value.
pub fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}
