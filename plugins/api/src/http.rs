//! What a plugin asks its servers, and what they answer. ted makes the requests, only to the servers
//! of `permissions.http` in the manifest.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "UPPERCASE")]
#[non_exhaustive]
pub enum Method {
    #[default]
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
}

/// A request to a server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Request {
    /// Any name, to know what the response is of.
    pub id: String,
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    /// Only with `POST`, `PUT` and `PATCH`.
    pub body: String,
}

impl Request {
    pub fn new(method: Method, id: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            method,
            url: url.into(),
            headers: Vec::new(),
            body: String::new(),
        }
    }

    pub fn get(id: impl Into<String>, url: impl Into<String>) -> Self {
        Self::new(Method::Get, id, url)
    }

    pub fn post(id: impl Into<String>, url: impl Into<String>) -> Self {
        Self::new(Method::Post, id, url)
    }

    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// A body of JSON, with its header.
    pub fn json(mut self, body: impl Into<String>) -> Self {
        self.body = body.into();
        self.header("content-type", "application/json")
    }
}

/// What a server answered, also when it says that something is wrong.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Response {
    pub status: u16,
    /// The names in lowercase.
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Response {
    /// For the tests of a plugin.
    pub fn new(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: body.into(),
        }
    }

    /// Whether the status is of the ones from 200 to 299.
    pub fn is_ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// The first header with this name, in lowercase.
    pub fn header(&self, name: &str) -> Option<&str> {
        (self.headers.iter())
            .find(|(header, _)| header == name)
            .map(|(_, value)| value.as_str())
    }
}

/// Why there is no response.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RequestError {
    /// The server was not found or did not accept the connection, or it was cut.
    Unreachable,
    /// It took more than 30 seconds.
    Timeout,
    /// There was no safe connection, as with a certificate the system does not trust.
    Tls,
    /// It sends to a server without permission, or through too many addresses.
    Redirect,
    /// The response is over 16 MB.
    TooLarge,
    /// Anything else, also what a later ted may add.
    #[serde(other)]
    Failed,
}
