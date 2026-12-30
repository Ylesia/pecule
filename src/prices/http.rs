//! Requests to the price sources: HTTPS only, short waits, small answers, no redirection.

use std::{sync::Arc, time::Duration};

use super::Problem;

const TIMEOUT: Duration = Duration::from_secs(10);
/// The longest real answer, ten years of daily prices, is under 1 MB.
const MAX_BYTES: u64 = 5 * 1024 * 1024;
/// Says which program asks, and nothing about who uses it.
const USER_AGENT: &str = concat!("Pecule/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

/// No answer at all.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct HttpError(pub String);

impl From<HttpError> for Problem {
    fn from(error: HttpError) -> Self {
        // The address of the source and the symbols are not secret; the key travels in a header.
        tracing::warn!(%error, "price source unreachable");
        Self::Unreachable
    }
}

/// The tests replace it with recorded answers.
pub trait Http: Send + Sync {
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Reply, HttpError>;
}

pub struct Internet(ureq::Agent);

impl Default for Internet {
    fn default() -> Self {
        Self::new(true, TIMEOUT)
    }
}

impl Internet {
    /// The tests talk to a server of their own, without encryption.
    fn new(https_only: bool, timeout: Duration) -> Self {
        // The other one compiles a large C library. What travels here, public prices, does not need
        // to stay secret for decades: that is the reason of the warning.
        #[expect(deprecated)]
        let encryption = rustls::crypto::ring::default_provider();
        let tls = ureq::tls::TlsConfig::builder()
            .unversioned_rustls_crypto_provider(Arc::new(encryption))
            .build();
        let config = ureq::Agent::config_builder()
            .https_only(https_only)
            // The key must not follow a redirection to somewhere else.
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(timeout))
            .user_agent(USER_AGENT)
            .tls_config(tls)
            .build();
        Self(config.into())
    }
}

impl Http for Internet {
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Reply, HttpError> {
        let mut request = self.0.get(url);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let failed = |error: ureq::Error| HttpError(error.to_string());
        let mut response = request.call().map_err(failed)?;
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_BYTES)
            .read_to_vec()
            .map_err(failed)?;
        Ok(Reply { status, body })
    }
}

/// Text of a part of an address.
pub(super) fn escape(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        time::Instant,
    };

    use super::*;

    /// A source that answers `start`, then `more` again and again until the client leaves.
    fn source(start: &'static str, more: &'static [u8], pause: Duration) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for client in listener.incoming() {
                let mut client = client.unwrap();
                let _ = client.read(&mut [0; 4096]);
                let _ = client.write_all(start.as_bytes());
                while !more.is_empty() && client.write_all(more).is_ok() {
                    std::thread::sleep(pause);
                }
            }
        });
        format!("http://{address}/")
    }

    fn client() -> Internet {
        Internet::new(false, Duration::from_millis(1500))
    }

    #[test]
    fn a_redirection_is_not_followed() {
        let target = source(
            "HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nstolen",
            b"",
            Duration::ZERO,
        );
        let answer: &'static str = Box::leak(
            format!("HTTP/1.1 302 Found\r\nLocation: {target}\r\nContent-Length: 0\r\n\r\n")
                .into_boxed_str(),
        );
        let reply = client().get(&source(answer, b"", Duration::ZERO), &[("key", "secret")]);
        // The answer of the first server as it is, or an error: never the one of the second.
        assert!(reply.is_err() || reply.is_ok_and(|reply| reply.status == 302));
    }

    #[test]
    fn an_answer_without_end_is_cut() {
        let big = source("HTTP/1.1 200 OK\r\n\r\n", &[b'1'; 65536], Duration::ZERO);
        let error = client().get(&big, &[]).unwrap_err();
        assert!(!error.0.is_empty());
        let slow = source("HTTP/1.1 200 OK\r\n\r\n", b"1", Duration::from_millis(50));
        let start = Instant::now();
        client().get(&slow, &[]).unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(4));
    }

    #[test]
    fn nothing_leaves_without_encryption() {
        let clear = source(
            "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n",
            b"",
            Duration::ZERO,
        );
        assert!(client().get(&clear, &[]).is_ok());
        assert!(Internet::default().get(&clear, &[]).is_err());
    }
}
