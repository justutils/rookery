//! Answers with the shape and the headers of Proxmox VE or of PDM.

use axum::body::Body;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use hyper::ext::ReasonPhrase;
use serde_json::{Map, Value, json};

/// Which of the two APIs a client speaks. The first word of its token says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Pve,
    Pdm,
}

#[derive(Debug)]
pub struct Answer {
    pub status: u16,
    /// For the status line, where Proxmox puts the text of an error.
    reason: Option<String>,
    body: Value,
    /// For PDM the body of an error is only its text.
    plain: bool,
    /// The status for the record. A broken connection has the same number in both formats.
    pub recorded: u16,
    /// The text for the record, when the one for the client can hold values of parameters.
    pub note: Option<String>,
    /// The task that the node started, with its real ID.
    pub upid: Option<String>,
}

impl Answer {
    pub fn data(data: Value) -> Answer {
        Answer::body(json!({ "data": data }))
    }

    /// The whole body of a good answer.
    pub fn body(body: Value) -> Answer {
        Answer {
            status: 200,
            recorded: 200,
            note: None,
            reason: None,
            body,
            plain: false,
            upid: None,
        }
    }

    pub fn error(status: u16, message: &str) -> Answer {
        Answer {
            status,
            recorded: status,
            note: None,
            reason: Some(message.to_owned()),
            body: json!({ "data": null, "message": message }),
            plain: false,
            upid: None,
        }
    }

    /// An error of PDM.
    pub fn plain(status: u16, message: &str) -> Answer {
        Answer {
            plain: true,
            ..Answer::error(status, message)
        }
    }

    /// An error with only the status line, as for a wrong token.
    pub fn bare(status: u16, message: &str) -> Answer {
        Answer {
            body: Value::Null,
            ..Answer::error(status, message)
        }
    }

    pub fn with_errors(mut self, errors: Map<String, Value>) -> Answer {
        self.body["errors"] = Value::Object(errors);
        self
    }

    /// The text of an error.
    pub fn message(&self) -> &str {
        self.reason.as_deref().unwrap_or_default().trim_end()
    }
}

impl Answer {
    pub fn into_response(self, format: Format) -> Response {
        let body = match &self.body {
            _ if self.plain => Body::from(self.reason.clone().unwrap_or_default()),
            Value::Null => Body::empty(),
            body => Body::from(body.to_string()),
        };
        let mut response = Response::new(body);
        *response.status_mut() =
            StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let headers = response.headers_mut();
        for (name, value) in [
            (header::CACHE_CONTROL, "max-age=0"),
            (header::PRAGMA, "no-cache"),
        ] {
            headers.insert(name, HeaderValue::from_static(value));
        }
        if !self.body.is_null() {
            let json = HeaderValue::from_static("application/json;charset=UTF-8");
            headers.insert(header::CONTENT_TYPE, json);
        }
        if format == Format::Pdm {
            return response;
        }
        let server = HeaderValue::from_static("pve-api-daemon/3.0");
        headers.insert(header::SERVER, server);
        // Only the first line fits there.
        let line = self.reason.as_deref().and_then(|text| text.lines().next());
        if let Some(Ok(reason)) = line.map(|line| ReasonPhrase::try_from(line.to_owned())) {
            response.extensions_mut().insert(reason);
        }
        response
    }
}
