use super::{Request, Response, Transport, TransportError};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(30);

/// A [`Transport`] over ureq, with no redirects: the providers do not send any, and a header with
/// a key must not follow one elsewhere.
#[derive(Clone, Debug)]
pub struct UreqTransport {
    agent: ureq::Agent,
}

impl Default for UreqTransport {
    fn default() -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
        }
    }
}

impl Transport for UreqTransport {
    fn get(&self, request: &Request) -> Result<Response, TransportError> {
        let mut builder = self.agent.get(&request.url);
        for (name, value) in &request.headers {
            builder = builder.header(*name, value);
        }
        let mut response = builder
            .call()
            .map_err(|error| TransportError::Network(error.to_string()))?;
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .with_config()
            .limit(request.max_body_bytes)
            .read_to_vec()
            .map_err(|error| match error {
                ureq::Error::BodyExceedsLimit(limit) => TransportError::BodyTooLarge(limit),
                other => TransportError::Network(other.to_string()),
            })?;
        Ok(Response {
            status,
            body,
            retry_after,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// `hello`, gzip compressed.
    const GZIPPED: &[u8] = &[
        0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0xcb, 0x48, 0xcd, 0xc9, 0xc9,
        0x07, 0x00, 0x86, 0xa6, 0x10, 0x36, 0x05, 0x00, 0x00, 0x00,
    ];

    /// Answers one request with `head` and `body`, and returns what was asked.
    fn serve(head: &'static str, body: &'static [u8]) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}/", listener.local_addr().expect("address"));
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut asked = [0; 4096];
            let read = stream.read(&mut asked).expect("read");
            let head = format!(
                "HTTP/1.1 {head}Content-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).expect("write");
            stream.write_all(body).expect("write");
            String::from_utf8_lossy(&asked[..read]).into_owned()
        });
        (url, server)
    }

    fn request(url: String, max_body_bytes: u64) -> Request {
        Request {
            url,
            headers: vec![("X-Test", "yes".into())],
            max_body_bytes,
        }
    }

    #[test]
    fn a_compressed_answer_is_asked_for_and_decompressed() {
        let (url, server) = serve("200 OK\r\nContent-Encoding: gzip\r\n", GZIPPED);
        let response = UreqTransport::default()
            .get(&request(url, 100))
            .expect("response");
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"hello");
        let asked = server.join().expect("server").to_ascii_lowercase();
        assert!(asked.contains("x-test: yes"), "{asked}");
        assert!(asked.contains("gzip"), "{asked}");
    }

    #[test]
    fn a_refusal_is_a_response_with_its_retry_after() {
        let (url, server) = serve("429 Too Many Requests\r\nRetry-After: 7\r\n", b"");
        let response = UreqTransport::default()
            .get(&request(url, 100))
            .expect("response");
        assert_eq!(response.status, 429);
        assert_eq!(response.retry_after.as_deref(), Some("7"));
        server.join().expect("server");
    }

    #[test]
    fn a_body_over_the_limit_is_refused() {
        let (url, server) = serve("200 OK\r\n", b"0123456789");
        let result = UreqTransport::default().get(&request(url, 4));
        assert!(
            matches!(result, Err(TransportError::BodyTooLarge(4))),
            "{result:?}"
        );
        server.join().expect("server");
    }
}
