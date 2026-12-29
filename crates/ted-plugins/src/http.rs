//! The HTTP requests of the plugins (#242). A plugin never opens a connection: it says which
//! request it wants in the answer of any message, ted makes it on a thread of its own, only to the
//! servers of the permission, and gives the plugin the response with another message.

use std::collections::VecDeque;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::PluginId;
use crate::manifest::is_invisible;

/// How long a request may take, with its redirects and its body.
const TIMEOUT: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The longest body of a response.
const MAX_RESPONSE: u64 = 16 * 1024 * 1024;
/// The longest body of a request.
const MAX_BODY: usize = 4 * 1024 * 1024;
const MAX_URL: usize = 8 * 1024;
const MAX_ID: usize = 200;
const MAX_HEADERS: usize = 50;
const MAX_HEADER: usize = 8 * 1024;
const MAX_REDIRECTS: usize = 5;
/// The most requests of a plugin at once. The others wait.
const MAX_RUNNING: usize = 6;
/// The most requests a plugin makes by itself, until the user does something or a file changes. It stops
/// a plugin that asks for more with each response, forever.
const MAX_MADE: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Method {
    #[default]
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
}

impl Method {
    fn name(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Head => "HEAD",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Patch => "PATCH",
            Method::Delete => "DELETE",
        }
    }

    fn has_body(self) -> bool {
        matches!(self, Method::Post | Method::Put | Method::Patch)
    }
}

/// What a plugin asks a server.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Request {
    /// The plugin's name for it, which comes with the response.
    pub id: String,
    #[serde(default)]
    pub method: Method,
    pub url: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub body: String,
}

/// What a server answered, whatever its status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    /// The names in lowercase.
    pub headers: Vec<(String, String)>,
    pub body: String,
}

/// Why there is no response. The plugin is told which one it is, and the log has the detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestError {
    /// The server was not found or did not accept the connection, or it was cut.
    Unreachable,
    Timeout,
    /// There was no safe connection, as with a certificate the system does not trust.
    Tls,
    /// It sends to a server without permission, or through too many addresses.
    Redirect,
    TooLarge,
    /// Anything else.
    Failed,
}

/// Whether `text` is the address of a server and nothing else, written as the user should see it:
/// `https://example.com` or `http://server:8080`.
pub(crate) fn is_server(text: &str) -> bool {
    Url::parse(text).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.origin().ascii_serialization() == text
            // A wildcard would be the name of a server, and look like all of them.
            && !text.contains('*')
    })
}

/// `address`, if it is in one of `servers`.
fn allowed(address: &str, servers: &[String]) -> Option<Url> {
    let mut url = Url::parse(address).ok()?;
    url.set_fragment(None);
    let server = url.origin().ascii_serialization();
    let plain = url.username().is_empty() && url.password().is_none();
    (plain && servers.contains(&server)).then_some(url)
}

impl Request {
    /// Whether ted makes it, with the `servers` of the permission.
    pub(crate) fn check(&self, servers: &[String]) -> Result<(), String> {
        if self.url.len() > MAX_URL || allowed(&self.url, servers).is_none() {
            // Only the server: the rest of an address may have something private.
            let server = Url::parse(&self.url)
                .map(|url| url.origin().ascii_serialization())
                .unwrap_or_default();
            return Err(format!("it has no permission for the server {server:?}"));
        }
        if self.id.len() > MAX_ID {
            return Err("the id of a request is too long".into());
        }
        if self.body.len() > MAX_BODY {
            return Err("the body of a request is too long".into());
        }
        if !self.method.has_body() && !self.body.is_empty() {
            return Err(format!("a {} request has no body", self.method.name()));
        }
        let valid = self.headers.len() <= MAX_HEADERS
            && (self.headers.iter()).all(|(name, value)| is_header(name, value));
        match valid {
            true => Ok(()),
            false => Err("a request has a header that is not valid".into()),
        }
    }

    /// Makes the request on a thread of its own, as a slow server would hold one of those shared
    /// with the rest of ted. The response comes through the channel, once.
    pub(crate) fn send(
        self,
        plugin: &PluginId,
        servers: &[String],
    ) -> async_channel::Receiver<Result<Response, RequestError>> {
        let (sender, receiver) = async_channel::bounded(1);
        let (plugin, servers) = (plugin.clone(), servers.to_vec());
        let not_started = sender.clone();
        let started = std::thread::Builder::new()
            .name("plugin http".into())
            .spawn(move || {
                let start = Instant::now();
                let result = self.send_blocking(&servers, TIMEOUT, MAX_RESPONSE);
                // Never the path, the headers nor a body: they may have something private.
                let host = Url::parse(&self.url)
                    .map(|url| url.origin().ascii_serialization())
                    .unwrap_or_default();
                let result = match result {
                    Ok(response) => {
                        log::info!(
                            "plugin {plugin}: {} {host}: {} in {:.0?}",
                            self.method.name(),
                            response.status,
                            start.elapsed()
                        );
                        Ok(response)
                    }
                    Err((error, detail)) => {
                        log::warn!("plugin {plugin}: {} {host}: {detail}", self.method.name());
                        Err(error)
                    }
                };
                // Nobody waits for it when the folder was closed meanwhile.
                let _ = sender.send_blocking(result);
            });
        if let Err(error) = started {
            log::warn!("cannot start a request: {error}");
            let _ = not_started.send_blocking(Err(RequestError::Failed));
        }
        receiver
    }

    fn send_blocking(
        &self,
        servers: &[String],
        timeout: Duration,
        most: u64,
    ) -> Result<Response, (RequestError, String)> {
        let failed = |problem: &str| (RequestError::Failed, problem.to_string());
        let deadline = Instant::now() + timeout;
        let mut url = allowed(&self.url, servers).ok_or_else(|| failed("no permission"))?;
        for _ in 0..=MAX_REDIRECTS {
            let mut answer = self.exchange(&url, deadline)?;
            let status = answer.status().as_u16();
            let location = (answer.headers().get("location"))
                .filter(|_| matches!(status, 301 | 302 | 303 | 307 | 308))
                .and_then(|location| location.to_str().ok());
            // Only what has no effect goes on by itself. The plugin gets the others as they are.
            if let Some(location) = location
                && matches!(self.method, Method::Get | Method::Head)
            {
                url = (url.join(location).ok())
                    .and_then(|next| allowed(next.as_str(), servers))
                    .ok_or((RequestError::Redirect, "to a server not allowed".into()))?;
                continue;
            }
            let headers = (answer.headers().iter())
                .map(|(name, value)| {
                    let value = String::from_utf8_lossy(value.as_bytes()).into_owned();
                    (name.as_str().to_string(), value)
                })
                .collect();
            let body = answer.body_mut().with_config().limit(most).lossy_utf8(true);
            return Ok(Response {
                status,
                headers,
                body: body.read_to_string().map_err(explain)?,
            });
        }
        Err((RequestError::Redirect, "too many redirects".into()))
    }

    /// One request, without following redirects.
    fn exchange(
        &self,
        url: &Url,
        deadline: Instant,
    ) -> Result<ureq::http::Response<ureq::Body>, (RequestError, String)> {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err((RequestError::Timeout, "timeout".into()));
        }
        let mut request = ureq::http::Request::builder()
            .method(self.method.name())
            .uri(url.as_str());
        for (name, value) in &self.headers {
            request = request.header(name, value);
        }
        let agent = agent();
        let failed = |error: ureq::http::Error| (RequestError::Failed, error.to_string());
        let answer = if self.method.has_body() {
            let request = request.body(self.body.as_str()).map_err(failed)?;
            let request = agent.configure_request(request).timeout_global(Some(left));
            agent.run(request.build())
        } else {
            let request = request.body(()).map_err(failed)?;
            let request = agent.configure_request(request).timeout_global(Some(left));
            agent.run(request.build())
        };
        answer.map_err(explain)
    }
}

/// How ted connects to any server.
pub(crate) fn config() -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    // The certificates of the system: those of a company's own authority are only there.
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .user_agent(concat!("ted/", env!("CARGO_PKG_VERSION")))
}

/// Shared, so the requests to a server use the same connections.
fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        config()
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .http_status_as_error(false)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .build()
            .new_agent()
    })
}

fn explain(error: ureq::Error) -> (RequestError, String) {
    use std::io::ErrorKind;
    let kind = match &error {
        ureq::Error::Timeout(_) => RequestError::Timeout,
        ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => RequestError::Unreachable,
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) | ureq::Error::Pem(_) => RequestError::Tls,
        ureq::Error::BodyExceedsLimit(_) => RequestError::TooLarge,
        // What rustls says of the handshake comes so.
        ureq::Error::Io(error) if error.kind() == ErrorKind::InvalidData => RequestError::Tls,
        ureq::Error::Io(error) if error.kind() == ErrorKind::TimedOut => RequestError::Timeout,
        ureq::Error::Io(_) => RequestError::Unreachable,
        _ => RequestError::Failed,
    };
    (kind, error.to_string())
}

/// Whether the plugin may send the header. Those of the connection are ted's.
fn is_header(name: &str, value: &str) -> bool {
    let ours = [
        "accept-encoding",
        "connection",
        "content-length",
        "expect",
        "host",
        "keep-alive",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
    ];
    let token = |byte: u8| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte);
    let lower = name.to_ascii_lowercase();
    !name.is_empty()
        && name.len() + value.len() <= MAX_HEADER
        && name.bytes().all(token)
        && !value.contains(is_invisible)
        && !ours.contains(&lower.as_str())
        && !lower.starts_with("proxy-")
}

/// The requests of a plugin that have no response yet.
#[derive(Debug, Default)]
pub struct Requests {
    running: Vec<Request>,
    waiting: VecDeque<Request>,
    /// Since the last [`Requests::restart`].
    made: usize,
}

impl Requests {
    /// The user did something, or a file changed.
    pub fn restart(&mut self) {
        self.made = 0;
    }

    /// Adds what the plugin asks for. The same request again is left out while it has no response,
    /// so a plugin may ask for it until it has what it needs. Another one with the same id waits
    /// for it. `false` when the plugin asks for too much.
    #[must_use]
    pub fn add(&mut self, requests: Vec<Request>) -> bool {
        for request in requests {
            if self.running.contains(&request) || self.waiting.contains(&request) {
                continue;
            }
            self.made += 1;
            if self.made > MAX_MADE {
                self.waiting.clear();
                return false;
            }
            match (self.waiting.iter_mut()).find(|waiting| waiting.id == request.id) {
                Some(waiting) => *waiting = request,
                None => self.waiting.push_back(request),
            }
        }
        true
    }

    /// The next one to make now, if any.
    pub fn start_next(&mut self) -> Option<Request> {
        if self.running.len() >= MAX_RUNNING {
            return None;
        }
        let ready = (self.waiting.iter())
            .position(|waiting| self.running.iter().all(|running| running.id != waiting.id))?;
        let request = self.waiting.remove(ready)?;
        self.running.push(request.clone());
        Some(request)
    }

    /// The one with this `id` has its response.
    pub fn finished(&mut self, id: &str) {
        self.running.retain(|request| request.id != id);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    use pretty_assertions::assert_eq;

    use super::*;

    /// A server that gives each request to `answer`, its first line and then the headers and the
    /// body, and sends what it returns. Gives its address and what it was asked.
    fn serve(
        answer: impl Fn(&str) -> Vec<u8> + Send + 'static,
    ) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut text = String::new();
                let mut length = 0;
                while reader.read_line(&mut text).unwrap() > 2 {
                    let line = text.lines().last().unwrap().to_ascii_lowercase();
                    if let Some(value) = line.strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                text.push_str(&String::from_utf8(body).unwrap());
                let answer = answer(text.lines().next().unwrap());
                log.lock().unwrap().push(text);
                let _ = stream.write_all(&answer);
            }
        });
        (address, asked)
    }

    fn reply(status: &str, headers: &str, body: &str) -> Vec<u8> {
        let length = body.len();
        format!("HTTP/1.1 {status}\r\n{headers}content-length: {length}\r\nconnection: close\r\n\r\n{body}")
            .into_bytes()
    }

    fn get(url: &str) -> Request {
        Request {
            id: "a".into(),
            method: Method::Get,
            url: url.into(),
            headers: Vec::new(),
            body: String::new(),
        }
    }

    fn send(request: &Request, servers: &[&String]) -> Result<Response, RequestError> {
        // Windows takes two seconds to say that nobody listens.
        send_within(request, servers, Duration::from_secs(10))
    }

    fn send_within(
        request: &Request,
        servers: &[&String],
        timeout: Duration,
    ) -> Result<Response, RequestError> {
        let servers: Vec<String> = servers.iter().map(|server| server.to_string()).collect();
        request.check(&servers).unwrap();
        request
            .send_blocking(&servers, timeout, 1000)
            .map_err(|(error, _)| error)
    }

    #[test]
    fn a_get_and_a_post() {
        let (server, asked) =
            serve(|_| reply("404 Not Found", "X-Total: 3\r\n", "{\"name\":\"ñ\"}"));
        let mut request = get(&format!("{server}/orders?open=a b#top"));
        request.headers = vec![("Accept".into(), "application/json".into())];
        let response = send(&request, &[&server]).unwrap();
        // An error of the server is a response as any other.
        assert_eq!(response.status, 404);
        assert_eq!(response.body, "{\"name\":\"ñ\"}");
        assert!(response.headers.contains(&("x-total".into(), "3".into())));

        request.method = Method::Post;
        request.body = "{}".into();
        let sent = request.clone().send(
            &PluginId::new("orders").unwrap(),
            std::slice::from_ref(&server),
        );
        assert_eq!(sent.recv_blocking().unwrap().unwrap().status, 404);

        let asked = asked.lock().unwrap();
        assert!(asked[0].starts_with("GET /orders?open=a%20b HTTP/1.1\r\n"));
        assert!(
            asked[0].contains("accept: application/json\r\n"),
            "{asked:?}"
        );
        assert!(asked[0].contains(concat!("ted/", env!("CARGO_PKG_VERSION"))));
        assert!(asked[1].starts_with("POST "));
        assert!(asked[1].ends_with("\r\n\r\n{}"));
    }

    #[test]
    fn the_text_in_the_charset_of_the_server() {
        let (server, _) = serve(|_| {
            let mut answer = b"HTTP/1.1 200 OK\r\ncontent-type: text/plain; charset=iso-8859-1\r\ncontent-length: 3\r\nconnection: close\r\n\r\n".to_vec();
            answer.extend(b"a\xf1o");
            answer
        });
        assert_eq!(send(&get(&server), &[&server]).unwrap().body, "año");
    }

    #[test]
    fn redirects_only_to_its_servers() {
        let (other, asked) = serve(|_| reply("200 OK", "", "other"));
        let away = format!("Location: {other}/x\r\n");
        let (server, _) = serve(move |line| match line.split(' ').nth(1).unwrap() {
            "/old" => reply("302 Found", "Location: new\r\n", ""),
            "/away" => reply("302 Found", &away, ""),
            "/loop" => reply("302 Found", "Location: /loop\r\n", ""),
            _ => reply("200 OK", "", "new"),
        });
        let url = |path: &str| format!("{server}{path}");
        let servers = [&server];
        assert_eq!(send(&get(&url("/old")), &servers).unwrap().body, "new");
        assert_eq!(
            send(&get(&url("/loop")), &servers),
            Err(RequestError::Redirect)
        );
        assert_eq!(
            send(&get(&url("/away")), &servers),
            Err(RequestError::Redirect)
        );
        assert_eq!(asked.lock().unwrap().len(), 0);
        let both = [&server, &other];
        assert_eq!(send(&get(&url("/away")), &both).unwrap().body, "other");
        // What changes something in the server is not sent again somewhere else.
        let mut post = get(&url("/old"));
        post.method = Method::Post;
        assert_eq!(send(&post, &servers).unwrap().status, 302);
    }

    #[test]
    fn what_goes_wrong() {
        let (server, _) = serve(|line| {
            if line.contains("/slow") {
                std::thread::sleep(Duration::from_secs(1));
            }
            reply("200 OK", "", &"x".repeat(1001))
        });
        let slow = get(&format!("{server}/slow"));
        assert_eq!(
            send_within(&slow, &[&server], Duration::from_millis(300)),
            Err(RequestError::Timeout)
        );
        let (server, _) = serve(|_| reply("200 OK", "", &"x".repeat(1001)));
        assert_eq!(send(&get(&server), &[&server]), Err(RequestError::TooLarge));
        let plain = TcpListener::bind("127.0.0.1:0").unwrap();
        let secure = format!("https://{}", plain.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut stream, _) = plain.accept().unwrap();
            let _ = stream.read(&mut [0; 4096]);
            let _ = stream.write_all(&reply("400 Bad Request", "", ""));
            // Until the other side leaves.
            let _ = stream.read(&mut [0; 4096]);
        });
        assert_eq!(send(&get(&secure), &[&secure]), Err(RequestError::Tls));
        // Nobody listens there any more.
        let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr();
        let closed = format!("http://{}", free.unwrap());
        assert_eq!(
            send(&get(&closed), &[&closed]),
            Err(RequestError::Unreachable)
        );
    }

    #[test]
    fn only_what_it_may_ask() {
        let servers = ["http://server:8080".to_string(), "https://a.example".into()];
        for url in [
            "http://server:8080",
            "HTTP://SERVER:8080/x?y=1",
            "https://a.example:443/x",
        ] {
            assert_eq!(get(url).check(&servers), Ok(()), "{url}");
        }
        for url in [
            "",
            "/x",
            "file:///etc/passwd",
            "http://server",
            "https://server:8080",
            "http://a.example",
            "https://b.a.example",
            "https://a.example.evil.example",
            "https://a.example@evil.example",
            "https://user:pass@a.example",
        ] {
            assert!(get(url).check(&servers).is_err(), "{url}");
        }
        // What is sent is the address as it was understood here, so nobody reads it otherwise.
        let sent = allowed("https://a.example\\@evil.example:80", &servers).unwrap();
        assert_eq!(sent.as_str(), "https://a.example/@evil.example:80");
        let with = |name: &str, value: &str| {
            let mut request = get("https://a.example");
            request.headers = vec![(name.into(), value.into())];
            request.check(&servers).is_ok()
        };
        assert!(with("Authorization", "Bearer x"));
        assert!(!with("Host", "evil.example"));
        assert!(!with("Proxy-Authorization", "x"));
        assert!(!with("X", "a\r\nHost: evil.example"));
        assert!(!with("a b", "x"));
        let mut body = get("https://a.example");
        body.body = "x".into();
        assert!(body.check(&servers).is_err());
    }

    #[test]
    fn the_address_of_a_server() {
        for text in ["https://a.example", "http://server:8080", "http://10.0.0.1"] {
            assert!(is_server(text), "{text}");
        }
        for text in [
            "",
            "server",
            "ftp://server",
            "https://a.example/",
            "https://a.example/path",
            "https://a.example:443",
            "https://A.example",
            "https://*.example",
            "https://user@a.example",
            "http://167772161",
            "https://ñ.example",
        ] {
            assert!(!is_server(text), "{text}");
        }
    }

    #[test]
    fn the_requests_of_a_panel() {
        let named = |id: &str, url: &str| Request {
            id: id.into(),
            ..get(url)
        };
        let mut requests = Requests::default();
        let list = named("list", "a");
        assert!(requests.add(vec![list.clone(), list.clone()]));
        assert_eq!(requests.start_next(), Some(list.clone()));
        // It is being made, and another with its id waits.
        let other = named("list", "b");
        assert!(requests.add(vec![list.clone(), other.clone()]));
        assert_eq!(requests.start_next(), None);
        requests.finished("list");
        assert_eq!(requests.start_next(), Some(other));
        requests.finished("list");

        let many = (0..MAX_RUNNING + 2).map(|n| named(&n.to_string(), "a"));
        assert!(requests.add(many.collect()));
        assert_eq!(
            std::iter::from_fn(|| requests.start_next()).count(),
            MAX_RUNNING
        );
        requests.finished("0");
        assert_eq!(std::iter::from_fn(|| requests.start_next()).count(), 1);
    }

    #[test]
    fn a_plugin_that_never_stops_asking() {
        let mut requests = Requests::default();
        let mut turns = 0;
        while requests.add(vec![get("a")]) {
            assert!(requests.start_next().is_some());
            requests.finished("a");
            turns += 1;
        }
        assert_eq!(turns, MAX_MADE);
        requests.restart();
        assert!(requests.add(vec![get("a")]));
    }
}
