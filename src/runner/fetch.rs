//! HTTP fetch behind a trait, with conditional ETag requests.

use std::time::Duration;

/// Outcome of a (possibly conditional) GET.
#[cfg_attr(not(test), expect(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fetched {
    /// The server answered 304: the stored copy is still current.
    NotModified,
    /// The server answered 200 with a body and an optional ETag.
    Body {
        bytes: Vec<u8>,
        etag: Option<String>,
    },
}

/// Abstraction over HTTP GET so callers can be tested without the network.
#[cfg_attr(not(test), expect(dead_code))]
pub trait Fetch {
    fn get(&self, url: &str, etag: Option<&str>) -> Result<Fetched, String>;
}

/// True when the stored ETag is known and the server confirmed it unchanged.
#[cfg_attr(not(test), expect(dead_code))]
pub fn up_to_date(stored: Option<&str>, result: &Fetched) -> bool {
    stored.is_some() && matches!(result, Fetched::NotModified)
}

const USER_AGENT: &str = "nx2-station";
/// Short bounds for the phases before data flows (DNS, TCP/TLS, headers).
const SETUP_TIMEOUT: Duration = Duration::from_secs(30);
/// Upper bound on a downloaded body (runtime archives are tens of MiB).
const MAX_BODY: u64 = 512 * 1024 * 1024;
const MAX_REDIRECTS: u32 = 5;

/// Agent configuration. There is deliberately NO global or body timeout:
/// a large archive on a slow link must be able to finish. Only connection
/// setup and the response headers are bounded; the body size is capped by
/// `MAX_BODY` at read time.
fn client_config() -> ureq::config::Config {
    ureq::Agent::config_builder()
        .user_agent(USER_AGENT)
        .timeout_global(None)
        .timeout_resolve(Some(SETUP_TIMEOUT))
        .timeout_connect(Some(SETUP_TIMEOUT))
        .timeout_send_request(Some(SETUP_TIMEOUT))
        .timeout_recv_response(Some(SETUP_TIMEOUT))
        .timeout_recv_body(None)
        // An https URL must not be redirected to plain http.
        .https_only(true)
        .max_redirects(MAX_REDIRECTS)
        // Handle 304 and other statuses ourselves.
        .http_status_as_error(false)
        .build()
}

/// Real client: ureq with pure-Rust rustls TLS.
#[cfg_attr(not(test), expect(dead_code))]
pub struct HttpClient {
    agent: ureq::Agent,
}

impl HttpClient {
    #[cfg_attr(not(test), expect(dead_code))]
    pub fn new() -> Self {
        HttpClient {
            agent: client_config().into(),
        }
    }
}

impl Fetch for HttpClient {
    fn get(&self, url: &str, etag: Option<&str>) -> Result<Fetched, String> {
        let mut req = self.agent.get(url);
        if let Some(e) = etag {
            req = req.header("If-None-Match", e);
        }
        let mut resp = req.call().map_err(|e| format!("GET {url}: {e}"))?;
        match resp.status().as_u16() {
            304 => Ok(Fetched::NotModified),
            200 => {
                let etag = resp
                    .headers()
                    .get("etag")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string);
                let bytes = resp
                    .body_mut()
                    .with_config()
                    .limit(MAX_BODY)
                    .read_to_vec()
                    .map_err(|e| format!("GET {url}: {e}"))?;
                Ok(Fetched::Body { bytes, etag })
            }
            s => Err(format!("GET {url}: unexpected HTTP status {s}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Scripted fetcher: pops canned results, records the etags it was given.
    struct FakeFetch {
        results: RefCell<Vec<Result<Fetched, String>>>,
        seen_etags: RefCell<Vec<Option<String>>>,
    }

    impl FakeFetch {
        fn new(mut results: Vec<Result<Fetched, String>>) -> Self {
            results.reverse();
            FakeFetch {
                results: RefCell::new(results),
                seen_etags: RefCell::new(Vec::new()),
            }
        }
    }

    impl Fetch for FakeFetch {
        fn get(&self, _url: &str, etag: Option<&str>) -> Result<Fetched, String> {
            self.seen_etags.borrow_mut().push(etag.map(str::to_string));
            self.results.borrow_mut().pop().expect("no scripted result")
        }
    }

    fn body(etag: Option<&str>) -> Fetched {
        Fetched::Body {
            bytes: b"x".to_vec(),
            etag: etag.map(str::to_string),
        }
    }

    #[test]
    fn none_stored_is_never_up_to_date() {
        assert!(!up_to_date(None, &Fetched::NotModified));
        assert!(!up_to_date(None, &body(Some("\"a\""))));
    }

    #[test]
    fn not_modified_is_up_to_date() {
        assert!(up_to_date(Some("\"a\""), &Fetched::NotModified));
    }

    #[test]
    fn new_body_is_not_up_to_date() {
        assert!(!up_to_date(Some("\"a\""), &body(Some("\"b\""))));
        assert!(!up_to_date(Some("\"a\""), &body(Some("\"a\""))));
        assert!(!up_to_date(Some("\"a\""), &body(None)));
    }

    #[test]
    fn fake_drives_conditional_flow() {
        let f = FakeFetch::new(vec![Ok(body(Some("\"e1\""))), Ok(Fetched::NotModified)]);
        let first = f.get("u", None).unwrap();
        let Fetched::Body { etag, .. } = &first else {
            panic!("expected body")
        };
        assert!(!up_to_date(None, &first));
        let second = f.get("u", etag.as_deref()).unwrap();
        assert!(up_to_date(etag.as_deref(), &second));
        assert_eq!(f.seen_etags.borrow()[1].as_deref(), Some("\"e1\""));
    }

    #[test]
    fn fake_propagates_errors() {
        let f = FakeFetch::new(vec![Err("boom".into())]);
        assert_eq!(f.get("u", None).unwrap_err(), "boom");
    }

    #[test]
    fn config_bounds_setup_but_not_the_body_transfer() {
        let t = client_config();
        let t = t.timeouts();
        assert_eq!(t.global, None);
        assert_eq!(t.recv_body, None);
        assert_eq!(t.connect, Some(SETUP_TIMEOUT));
        assert_eq!(t.resolve, Some(SETUP_TIMEOUT));
        assert!(client_config().https_only());
    }

    /// Real network: run with `cargo test --locked -- --ignored http_client`.
    #[test]
    #[ignore]
    fn http_client_conditional_get_roundtrip() {
        let c = HttpClient::new();
        let url = "https://nodejs.org/dist/index.json";
        let Fetched::Body { bytes, etag } = c.get(url, None).unwrap() else {
            panic!("expected 200 body")
        };
        assert!(!bytes.is_empty());
        let etag = etag.expect("server sent an ETag");
        assert!(matches!(
            c.get(url, Some(&etag)).unwrap(),
            Fetched::NotModified
        ));
    }
}
