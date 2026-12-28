//! Answers with the shape, the headers and the texts of Proxmox.

use axum::body::Body;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use hyper::ext::ReasonPhrase;
use serde_json::{Map, Value, json};

#[derive(Debug)]
pub struct Answer {
    pub status: u16,
    /// For the status line, where Proxmox puts the text of an error.
    reason: Option<String>,
    body: Value,
}

impl Answer {
    pub fn data(data: Value) -> Answer {
        Answer::body(json!({ "data": data }))
    }

    /// The whole body of a good answer.
    pub fn body(body: Value) -> Answer {
        Answer {
            status: 200,
            reason: None,
            body,
        }
    }

    pub fn error(status: u16, message: &str) -> Answer {
        Answer {
            status,
            reason: Some(message.to_owned()),
            body: json!({ "data": null, "message": message }),
        }
    }

    /// An error with only the status line, as for a wrong token.
    pub fn bare(status: u16, message: &str) -> Answer {
        Answer {
            body: Value::Null,
            ..Answer::error(status, message)
        }
    }

    pub fn forbidden(path: &str, privileges: &str) -> Answer {
        let text = format!("Permission check failed ({path}, {privileges})\n");
        Answer::error(403, &text)
    }

    pub fn wrong(name: &str, text: &str) -> Answer {
        let mut errors = Map::new();
        errors.insert(name.to_owned(), json!(text));
        Answer::wrong_all(errors)
    }

    pub fn wrong_all(errors: Map<String, Value>) -> Answer {
        Answer::error(400, "Parameter verification failed.\n").with_errors(errors)
    }

    pub fn with_errors(mut self, errors: Map<String, Value>) -> Answer {
        self.body["errors"] = Value::Object(errors);
        self
    }

    /// The text of an error, and what a good answer holds if it is a text.
    pub fn outcome(&self) -> (&str, Option<&str>) {
        let message = self.reason.as_deref().unwrap_or_default();
        (message.trim_end(), self.body["data"].as_str())
    }

    /// Proxmox reads the configuration of a guest from this file.
    pub fn no_guest(node: &str, kind: &str, id: &str) -> Answer {
        let text = format!("Configuration file 'nodes/{node}/{kind}/{id}.conf' does not exist\n");
        Answer::error(500, &text)
    }

    pub fn internal(error: &anyhow::Error) -> Answer {
        tracing::error!("API: {error:#}");
        Answer::error(500, "internal error\n")
    }
}

impl IntoResponse for Answer {
    fn into_response(self) -> Response {
        let body = match &self.body {
            Value::Null => Body::empty(),
            body => Body::from(body.to_string()),
        };
        let mut response = Response::new(body);
        *response.status_mut() =
            StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let headers = response.headers_mut();
        for (name, value) in [
            (header::SERVER, "pve-api-daemon/3.0"),
            (header::CACHE_CONTROL, "max-age=0"),
            (header::PRAGMA, "no-cache"),
        ] {
            headers.insert(name, HeaderValue::from_static(value));
        }
        if !self.body.is_null() {
            let json = HeaderValue::from_static("application/json;charset=UTF-8");
            headers.insert(header::CONTENT_TYPE, json);
        }
        // Only the first line fits there.
        let line = self.reason.as_deref().and_then(|text| text.lines().next());
        if let Some(Ok(reason)) = line.map(|line| ReasonPhrase::try_from(line.to_owned())) {
            response.extensions_mut().insert(reason);
        }
        response
    }
}
