//! The worker's one way out: https to the makers' download hosts, through its own egress proxy. The proxy enforces the
//! same list (compose.cli-fetch.yaml; deploy/tests/test_cli_fetch_overlay.py compares the two).

use crate::Refused;
use reqwest::header::LOCATION;
use std::future::Future;
use std::time::Duration;

/// The makers' download hosts. Never one that takes a sign-in or answers a turn.
pub const HOSTS: [&str; 4] = [
    "downloads.claude.ai",
    "github.com",
    "release-assets.githubusercontent.com",
    "antigravity-cli-auto-updater-974169037036.us-central1.run.app",
];

/// Version files, manifests and signatures are a few KB. Nothing bigger is read, so no program can be.
const MAX_ANSWER: usize = 256 * 1024;
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Body(Vec<u8>),
    /// A redirect. It is never followed here: the caller says where it may lead.
    Moved(String),
}

pub trait Get {
    fn get(&self, url: &str) -> impl Future<Output = Result<Answer, Refused>>;
}

pub struct Net(reqwest::Client);

impl Net {
    /// `proxy`: `http://name:token@host:port`. There is no way to make one without it.
    pub fn new(proxy: &str) -> Result<Net, Refused> {
        let bad = |_| Refused("proxy_setting");
        let proxy = reqwest::Proxy::all(proxy).map_err(bad)?;
        reqwest::Client::builder()
            .no_proxy()
            .proxy(proxy)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(TIMEOUT)
            .user_agent("cli-fetch/1")
            .build()
            .map(Net)
            .map_err(bad)
    }
}

impl Get for Net {
    async fn get(&self, url: &str) -> Result<Answer, Refused> {
        let url = reqwest::Url::parse(url).map_err(|_| Refused("address_not_allowed"))?;
        let known = url.host_str().is_some_and(|h| HOSTS.contains(&h));
        let plain = url.username().is_empty() && url.password().is_none();
        if url.scheme() != "https" || url.port().is_some() || !known || !plain {
            return Err(Refused("address_not_allowed"));
        }
        let sent = self.0.get(url).send().await;
        let mut res = sent.map_err(|_| Refused("no_answer"))?;
        if res.status().is_redirection() {
            let to = res.headers().get(LOCATION).and_then(|v| v.to_str().ok());
            return to
                .map(|t| Answer::Moved(t.to_owned()))
                .ok_or(Refused("unexpected_answer"));
        }
        if res.status() != reqwest::StatusCode::OK {
            return Err(Refused("unexpected_answer"));
        }
        let mut body = Vec::new();
        while let Some(part) = res.chunk().await.map_err(|_| Refused("no_answer"))? {
            if body.len() + part.len() > MAX_ANSWER {
                return Err(Refused("answer_too_big"));
            }
            body.extend_from_slice(&part);
        }
        Ok(Answer::Body(body))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt as _;

    /// Everything goes to the proxy, as a tunnel, with the worker's token; an address that is not a maker's goes nowhere.
    #[tokio::test]
    async fn only_the_makers_hosts_and_only_through_the_proxy() {
        let proxy = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = proxy.local_addr().unwrap();
        let net = Net::new(&format!("http://look:synthetic-token@{addr}")).unwrap();
        for bad in [
            "https://example.com/x",
            "https://api.anthropic.com/v1/messages",
            "https://chatgpt.com/",
            "https://downloads.claude.ai.example.com/latest",
            "https://sub.github.com/",
            "http://github.com/",
            "https://github.com:8443/",
            "https://a:b@github.com/",
            "file:///etc/passwd",
        ] {
            assert_eq!(
                net.get(bad).await,
                Err(Refused("address_not_allowed")),
                "{bad}"
            );
        }
        for host in HOSTS {
            let asked = async {
                let (mut s, _) = proxy.accept().await.unwrap();
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(s.read_u8().await.unwrap());
                }
                String::from_utf8(head).unwrap()
            };
            let url = format!("https://{host}/x");
            let (got, head) = tokio::join!(net.get(&url), asked);
            assert_eq!(got, Err(Refused("no_answer")));
            assert!(head.starts_with(&format!("CONNECT {host}:443 ")), "{head}");
            // look:synthetic-token
            assert!(
                head.contains("Basic bG9vazpzeW50aGV0aWMtdG9rZW4="),
                "{head}"
            );
        }
    }
}
