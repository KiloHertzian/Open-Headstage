//! A small HTTPS client, for apps without one of their own.

use crate::{CLIENT_NAME, Fetch, FetchError};
use std::io::Read;
use std::time::Duration;

/// More than any file of the AutoEq repository that is asked for.
const MAX_SIZE: u64 = 4 << 20;

/// Downloads over HTTPS only and follows no redirects. It waits for the answer: do not call it on
/// a thread that draws or plays sound.
pub struct HttpFetch(ureq::Agent);

impl HttpFetch {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .https_only(true)
            .redirects(0)
            .user_agent(CLIENT_NAME)
            .timeout_connect(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build();
        Self(agent)
    }
}

impl Default for HttpFetch {
    fn default() -> Self {
        Self::new()
    }
}

impl Fetch for HttpFetch {
    fn fetch(&self, url: &str) -> Result<Vec<u8>, FetchError> {
        let answer = self.0.get(url).call().map_err(|error| {
            FetchError(match error {
                ureq::Error::Status(404, _) => "the file is not on the server".into(),
                ureq::Error::Status(429, _) => {
                    "the server gets too many requests at the moment".into()
                }
                ureq::Error::Status(code, _) => format!("the server answered with error {code}"),
                ureq::Error::Transport(error) => match error.kind() {
                    ureq::ErrorKind::Dns | ureq::ErrorKind::ConnectionFailed => {
                        "there is no connection to the server".into()
                    }
                    _ => "the connection failed".into(),
                },
            })
        })?;
        if answer.status() != 200 {
            let code = answer.status();
            return Err(FetchError(format!("the server answered with code {code}")));
        }
        let mut bytes = Vec::new();
        // Ending before the announced length is an error here.
        let read = answer
            .into_reader()
            .take(MAX_SIZE + 1)
            .read_to_end(&mut bytes);
        if read.is_err() {
            return Err(FetchError("the connection broke off".into()));
        }
        if bytes.len() as u64 > MAX_SIZE {
            return Err(FetchError("the file is far too large".into()));
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_http_is_refused_before_anything_is_sent() {
        let error = HttpFetch::new().fetch("http://127.0.0.1:9/").unwrap_err();
        assert_eq!(error.0, "the connection failed");
    }
}
