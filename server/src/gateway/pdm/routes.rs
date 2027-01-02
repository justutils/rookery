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
    Permissions,
    /// The remotes with their address.
    Remotes,
    Remote,
    RemoteNames,
    /// The groups of the nodes.
    Folders,
    /// The resources of every remote.
    AllResources,
    Resources,
    Nodes,
    /// What Rookery knows of the updates, of one remote or of all.
    Updates,
    /// The busiest of every remote.
    Top,
    /// The tasks of every remote.
    AllTasks,
    /// The answer of the node, with the fields and the types of the description.
    Same,
    /// The answer of the node as it is, because the description says nothing of it.
    Untouched,
    History,
    TaskStatus,
    /// The ID of the task that starts.
    Started,
    Done,
}

const fn get(
    path: &'static str,
    call: &'static str,
    params: &'static [&'static str],
    shape: Shape,
) -> Route {
    route(Method::GET, path, Some(call), params, shape)
}

const fn post(path: &'static str, call: &'static str, params: &'static [&'static str]) -> Route {
    route(Method::POST, path, Some(call), params, Shape::Started)
}

const fn route(
    method: Method,
    path: &'static str,
    call: Option<&'static str>,
    params: &'static [&'static str],
    shape: Shape,
) -> Route {
    Route {
        method,
        path,
        call,
        params,
        shape,
    }
}

const NODE: &[&str] = &["node"];
const PERIOD: &[&str] = &["timeframe", "cf"];

pub const ROUTES: &[Route] = &[
    route(Method::GET, "/ping", None, &[], Shape::Ping),
    route(Method::GET, "/version", None, &[], Shape::Version),
    get(
        "/access/permissions",
        "/access/permissions",
        &[],
        Shape::Permissions,
    ),
    get("/remotes/remote", "/nodes", &["folder"], Shape::Remotes),
    get("/config/folders", "/nodes", &[], Shape::Folders),
    // Who may see the status of a node may see its address.
    get(
        "/remotes/remote/{id}/config",
        "/nodes/{node}/status",
        &[],
        Shape::Remote,
    ),
    get("/remotes/remote/{id}/version", "/version", &[], Shape::Same),
    get(
        "/resources/list",
        "/cluster/resources",
        &["folder", "max-age", "resource-type", "search"],
        Shape::AllResources,
    ),
    get(
        "/resources/top-entities",
        "/cluster/resources",
        &["leaderboard-type", "timeframe"],
        Shape::Top,
    ),
    get(
        "/remotes/tasks/list",
        "/cluster/tasks",
        &[
            "errors",
            "folder",
            "limit",
            "node",
            "remote",
            "running",
            "since",
            "start",
            "statusfilter",
            "typefilter",
            "until",
            "userfilter",
            "vmid",
        ],
        Shape::AllTasks,
    ),
    get("/pve/remotes", "/nodes", &[], Shape::RemoteNames),
    get(
        "/pve/remotes/{remote}/resources",
        "/cluster/resources",
        &["kind"],
        Shape::Resources,
    ),
    get(
        "/pve/remotes/{remote}/cluster-nextid",
        "/cluster/nextid",
        &[],
        Shape::Same,
    ),
    get(
        "/pve/remotes/{remote}/cluster-status",
        "/cluster/status",
        &[],
        Shape::Same,
    ),
    get("/pve/remotes/{remote}/nodes", "/nodes", &[], Shape::Nodes),
    get(
        "/pve/remotes/{remote}/nodes/{node}/status",
        "/nodes/{node}/status",
        &[],
        Shape::Same,
    ),
    get(
        "/pve/remotes/{remote}/nodes/{node}/config",
        "/nodes/{node}/config",
        &[],
        Shape::Same,
    ),
    get(
        "/pve/remotes/{remote}/nodes/{node}/rrddata",
        "/nodes/{node}/rrddata",
        PERIOD,
        Shape::History,
    ),
    get(
        "/pve/remotes/{remote}/nodes/{node}/storage",
        "/nodes/{node}/storage",
        &["content", "enabled", "format", "storage"],
        Shape::Same,
    ),
    get(
        "/pve/remotes/{remote}/nodes/{node}/apt/update",
        "/nodes/{node}/apt/update",
        &[],
        Shape::Same,
    ),
    get(
        "/pve/remotes/{remote}/nodes/{node}/apt/history",
        "/nodes/{node}/apt/history",
        &["limit", "package", "since", "until"],
        Shape::Same,
    ),
    get(
        "/pve/remotes/{remote}/nodes/{node}/apt/transaction-changelogs",
        "/nodes/{node}/apt/transaction-changelogs",
        &["start-index", "start-time"],
        Shape::Same,
    ),
    get(
        "/pve/remotes/{remote}/nodes/{node}/apt/installed-changelog",
        "/nodes/{node}/apt/installed-changelog",
        &["name", "since-version", "to-version"],
        Shape::Same,
    ),
    get(
        "/pve/remotes/{remote}/nodes/{node}/apt/termlog",
        "/nodes/{node}/apt/termlog",
        &["format", "start-index", "start-time"],
        Shape::Same,
    ),
    get(
        "/pve/remotes/{remote}/nodes/{node}/apt/repositories",
        "/nodes/{node}/apt/repositories",
        &[],
        Shape::Same,
    ),
    // Who may see the updates may see how many they are.
    get(
        "/pve/remotes/{remote}/updates",
        "/nodes/{node}/apt/update",
        &[],
        Shape::Updates,
    ),
    get("/remotes/updates/summary", "/nodes", &[], Shape::Updates),
    route(
        Method::POST,
        "/pve/remotes/{remote}/nodes/{node}/status",
        Some("/nodes/{node}/status"),
        &["command"],
        Shape::Done,
    ),
    get(
        "/pve/remotes/{remote}/tasks",
        "/nodes/{node}/tasks",
        NODE,
        Shape::Same,
    ),
    get(
        "/pve/remotes/{remote}/tasks/{upid}/status",
        "/nodes/{node}/tasks/{upid}/status",
        &["wait"],
        Shape::TaskStatus,
    ),
    get(
        "/pve/remotes/{remote}/tasks/{upid}/log",
        "/nodes/{node}/tasks/{upid}/log",
        &["limit", "start"],
        Shape::Same,
    ),
    get(
        "/pve/remotes/{remote}/lxc",
        "/nodes/{node}/lxc",
        NODE,
        Shape::Same,
    ),
    get(
        "/pve/remotes/{remote}/lxc/{vmid}/config",
        "/nodes/{node}/lxc/{vmid}/config",
        &["node", "snapshot", "state"],
        Shape::Same,
    ),
    get(
        "/pve/remotes/{remote}/lxc/{vmid}/pending",
        "/nodes/{node}/lxc/{vmid}/pending",
        NODE,
        Shape::Untouched,
    ),
    get(
        "/pve/remotes/{remote}/lxc/{vmid}/rrddata",
        "/nodes/{node}/lxc/{vmid}/rrddata",
        PERIOD,
        Shape::History,
    ),
    get(
        "/pve/remotes/{remote}/lxc/{vmid}/snapshot",
        "/nodes/{node}/lxc/{vmid}/snapshot",
        NODE,
        Shape::Same,
    ),
    get(
        "/pve/remotes/{remote}/lxc/{vmid}/status",
        "/nodes/{node}/lxc/{vmid}/status/current",
        NODE,
        Shape::Same,
    ),
    post(
        "/pve/remotes/{remote}/lxc/{vmid}/start",
        "/nodes/{node}/lxc/{vmid}/status/start",
        NODE,
    ),
    post(
        "/pve/remotes/{remote}/lxc/{vmid}/shutdown",
        "/nodes/{node}/lxc/{vmid}/status/shutdown",
        NODE,
    ),
    post(
        "/pve/remotes/{remote}/lxc/{vmid}/stop",
        "/nodes/{node}/lxc/{vmid}/status/stop",
        &["node", "overrule-shutdown"],
    ),
    post(
        "/pve/remotes/{remote}/lxc/{vmid}/reboot",
        "/nodes/{node}/lxc/{vmid}/status/reboot",
        NODE,
    ),
    post(
        "/pve/remotes/{remote}/lxc/{vmid}/snapshot",
        "/nodes/{node}/lxc/{vmid}/snapshot",
        &["description", "node", "snapname"],
    ),
    route(
        Method::DELETE,
        "/pve/remotes/{remote}/lxc/{vmid}/snapshot/{snapname}",
        Some("/nodes/{node}/lxc/{vmid}/snapshot/{snapname}"),
        NODE,
        Shape::Started,
    ),
    post(
        "/pve/remotes/{remote}/lxc/{vmid}/snapshot/{snapname}/rollback",
        "/nodes/{node}/lxc/{vmid}/snapshot/{snapname}/rollback",
        &["node", "start"],
    ),
    route(
        Method::PUT,
        "/pve/remotes/{remote}/lxc/{vmid}/config",
        Some("/nodes/{node}/lxc/{vmid}/config"),
        &[
            "cores",
            "delete",
            "description",
            "digest",
            "hostname",
            "memory",
            "node",
            "onboot",
            "revert",
            "swap",
            "tags",
        ],
        Shape::Done,
    ),
    get(
        "/pve/remotes/{remote}/qemu",
        "/nodes/{node}/qemu",
        NODE,
        Shape::Same,
    ),
    get(
        "/pve/remotes/{remote}/qemu/{vmid}/config",
        "/nodes/{node}/qemu/{vmid}/config",
        &["node", "snapshot", "state"],
        Shape::Same,
    ),
    get(
        "/pve/remotes/{remote}/qemu/{vmid}/pending",
        "/nodes/{node}/qemu/{vmid}/pending",
        NODE,
        Shape::Untouched,
    ),
    get(
        "/pve/remotes/{remote}/qemu/{vmid}/rrddata",
        "/nodes/{node}/qemu/{vmid}/rrddata",
        PERIOD,
        Shape::History,
    ),
    get(
        "/pve/remotes/{remote}/qemu/{vmid}/snapshot",
        "/nodes/{node}/qemu/{vmid}/snapshot",
        NODE,
        Shape::Same,
    ),
    get(
        "/pve/remotes/{remote}/qemu/{vmid}/status",
        "/nodes/{node}/qemu/{vmid}/status/current",
        NODE,
        Shape::Same,
    ),
    post(
        "/pve/remotes/{remote}/qemu/{vmid}/start",
        "/nodes/{node}/qemu/{vmid}/status/start",
        NODE,
    ),
    post(
        "/pve/remotes/{remote}/qemu/{vmid}/shutdown",
        "/nodes/{node}/qemu/{vmid}/status/shutdown",
        NODE,
    ),
    post(
        "/pve/remotes/{remote}/qemu/{vmid}/stop",
        "/nodes/{node}/qemu/{vmid}/status/stop",
        &["node", "overrule-shutdown"],
    ),
    post(
        "/pve/remotes/{remote}/qemu/{vmid}/reboot",
        "/nodes/{node}/qemu/{vmid}/status/reboot",
        NODE,
    ),
    post(
        "/pve/remotes/{remote}/qemu/{vmid}/reset",
        "/nodes/{node}/qemu/{vmid}/status/reset",
        NODE,
    ),
    post(
        "/pve/remotes/{remote}/qemu/{vmid}/suspend",
        "/nodes/{node}/qemu/{vmid}/status/suspend",
        &["node", "todisk"],
    ),
    post(
        "/pve/remotes/{remote}/qemu/{vmid}/resume",
        "/nodes/{node}/qemu/{vmid}/status/resume",
        NODE,
    ),
    post(
        "/pve/remotes/{remote}/qemu/{vmid}/snapshot",
        "/nodes/{node}/qemu/{vmid}/snapshot",
        &["description", "node", "snapname", "vmstate"],
    ),
    route(
        Method::DELETE,
        "/pve/remotes/{remote}/qemu/{vmid}/snapshot/{snapname}",
        Some("/nodes/{node}/qemu/{vmid}/snapshot/{snapname}"),
        NODE,
        Shape::Started,
    ),
    post(
        "/pve/remotes/{remote}/qemu/{vmid}/snapshot/{snapname}/rollback",
        "/nodes/{node}/qemu/{vmid}/snapshot/{snapname}/rollback",
        &["node", "start"],
    ),
    route(
        Method::PUT,
        "/pve/remotes/{remote}/qemu/{vmid}/config",
        Some("/nodes/{node}/qemu/{vmid}/config"),
        &[
            "cores",
            "delete",
            "description",
            "digest",
            "memory",
            "name",
            "node",
            "onboot",
            "revert",
            "sockets",
            "tags",
        ],
        Shape::Done,
    ),
    post(
        "/pve/remotes/{remote}/bulk-action/guest/start",
        "/cluster/bulk-action/guest/start",
        &["max-workers", "vms"],
    ),
    post(
        "/pve/remotes/{remote}/bulk-action/guest/shutdown",
        "/cluster/bulk-action/guest/shutdown",
        &["force-stop", "max-workers", "timeout", "vms"],
    ),
    post(
        "/pve/remotes/{remote}/bulk-action/guest/hibernate",
        "/cluster/bulk-action/guest/suspend",
        &["max-workers", "vms"],
    ),
];
