use std::io::Write;
use std::time::Duration;

use crate::check::{NetError, Transport};
use crate::feed::{redirect_target, url_allowed};

const MAX_REDIRECTS: usize = 10;

pub struct UreqTransport {
    agent: ureq::Agent,
}

impl UreqTransport {
    #[must_use]
    pub fn new(user_agent: &str) -> UreqTransport {
        let config = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .timeout_recv_body(Some(Duration::from_secs(600)))
            .user_agent(user_agent)
            .http_status_as_error(true)
            .max_redirects(0)
            .build();
        UreqTransport {
            agent: ureq::Agent::new_with_config(config),
        }
    }
}

fn net_error(err: ureq::Error) -> NetError {
    match err {
        ureq::Error::StatusCode(404) => NetError::NotFound,
        ureq::Error::StatusCode(code) => NetError::Failed(format!("the server answered {code}")),
        ureq::Error::Io(_)
        | ureq::Error::Timeout(_)
        | ureq::Error::HostNotFound
        | ureq::Error::ConnectionFailed => NetError::Offline(err.to_string()),
        other => NetError::Failed(other.to_string()),
    }
}

impl UreqTransport {
    fn open(&self, url: &str) -> Result<ureq::http::Response<ureq::Body>, NetError> {
        let mut url = url.to_string();
        for _ in 0..=MAX_REDIRECTS {
            if !url_allowed(&url) {
                return Err(NetError::Failed(format!("the address {url} isn't allowed")));
            }
            let response = self.agent.get(&url).call().map_err(net_error)?;
            if !response.status().is_redirection() {
                return Ok(response);
            }
            let location = response
                .headers()
                .get(ureq::http::header::LOCATION)
                .and_then(|val| val.to_str().ok())
                .and_then(|location| redirect_target(&url, location));
            match location {
                Some(next) => url = next,
                None => {
                    return Err(NetError::Failed(format!(
                        "the server answered {} but didn't say where to go",
                        response.status().as_u16()
                    )));
                }
            }
        }
        Err(NetError::Failed(
            "the download redirected too many times".into(),
        ))
    }
}

impl Transport for UreqTransport {
    fn get(&self, url: &str, limit: u64, sink: &mut dyn Write) -> Result<u64, NetError> {
        let response = self.open(url)?;
        if response
            .body()
            .content_length()
            .is_some_and(|len| len > limit)
        {
            return Err(NetError::Failed(
                "the download is larger than expected".into(),
            ));
        }
        let mut reader = response
            .into_body()
            .into_with_config()
            .limit(limit.saturating_add(1))
            .reader();
        let copied = std::io::copy(&mut reader, sink).map_err(|err| match err.kind() {
            std::io::ErrorKind::Other => NetError::Failed(err.to_string()),
            _ => NetError::Offline(err.to_string()),
        })?;
        if copied > limit {
            return Err(NetError::Failed(
                "the download is larger than expected".into(),
            ));
        }
        Ok(copied)
    }
}
