//! The calls of PDM that Rookery serves. What each one does is a call of the core.

use axum::http::Method;

pub struct Route {
    pub method: Method,
    /// As the documentation of PDM writes it.
    pub path: &'static str,
    /// The address of the call of the core, with the same method. It gives the permission too.
    pub call: Option<&'static str>,
    pub params: &'static [&'static str],
    pub(super) shape: Shape,
}

/// How the answer is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shape {
    Ping,
    Version,
    /// The answer of the node, with the fields and the types of the description.
    Same,
}

const fn get(
    path: &'static str,
    call: Option<&'static str>,
    params: &'static [&'static str],
    shape: Shape,
) -> Route {
    Route {
        method: Method::GET,
        path,
        call,
        params,
        shape,
    }
}

pub const ROUTES: &[Route] = &[
    get("/ping", None, &[], Shape::Ping),
    get("/version", None, &[], Shape::Version),
    get(
        "/remotes/remote/{id}/version",
        Some("/version"),
        &[],
        Shape::Same,
    ),
];
