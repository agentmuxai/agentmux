// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Every route srv's main router serves, declared once, each with what is decided about it.
//!
//! A group of routes is one `declared_routes!` block, in the file of the domain it serves. The
//! block makes the function that builds the group's router and a table of the same routes, so the
//! router and the table cannot disagree. What is decided about a route is written on its line:
//! today how a call that can change state is recorded ([`Policy`], read by `super::http_action`).
//! A write with no policy does not compile, so a route cannot be added without deciding it, and
//! `tests/http_action_policy.snapshot.txt` pins every decision.
//!
//! Who a route is for follows from its being here: a declared route is for every agent, native or
//! container, unless `backend::route_audience` names it among its exceptions (a route that needs
//! the host, or is the app's own). `tests/route_audience.snapshot.txt` pins who each route is for,
//! so a new route shows there as `everyone` unless an exception is added with it.

/// How a call to a route that can change state is recorded (`super::http_action`). A call the
/// record meets with no decision is recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Policy {
    /// Recorded whoever calls: an agent by its token, anything else as `unproven`. For a route
    /// that changes state, runs or stops a process, writes files, sends to an agent or changes
    /// who may do what.
    Always,
    /// The window's and the host's own calls, which cannot be told from a process that holds the
    /// key: recorded when an agent's token is on the request.
    Plumbing,
    /// The route records its successes itself, with more than the layer knows; the layer records
    /// its refusals.
    Handler,
    /// Reads data or carries a stream, and changes nothing that is kept.
    Never,
}

/// One declared route: its method, its path as the router takes it (`:param` and `*rest` kept),
/// and how it is recorded when it can change state (`None` for a read, and for `ANY`).
pub(super) struct Declared {
    pub method: &'static str,
    pub path: &'static str,
    pub policy: Option<Policy>,
}

/// Every group declared with `declared_routes!`.
pub(super) const GROUPS: &[&[Declared]] = &[
    super::vault_routes::VAULT_ROUTES,
    super::move_in_routes::MOVE_IN_ROUTES,
    super::routes::REACTIVE_ROUTES,
    super::routes::BUS_ROUTES,
    super::routes::AGENT_API_ROUTES,
    super::routes::MEMORY_AND_IDENTITY_ROUTES,
    super::routes::EXTERNAL_HOST_ROUTES,
    super::routes::BROWSER_CONTROL_ROUTES,
    super::routes::AGENT_DEFINITION_ROUTES,
    super::routes::GOOGLE_AGENT_ROUTES,
    super::routes::OS_LINK_ROUTES,
    super::routes::WIDGET_FILES_ROUTES,
    super::routes::WIDGET_CALL_ROUTES,
    super::routes::MUXSPECT_ROUTES,
    super::routes::FORWARDABLE_MUXSPECT_ROUTES,
    super::routes::UI_AND_HOST_ROUTES,
    super::routes::FORWARD_MESSAGING_AND_WORK_ROUTES,
    super::routes::AGENT_SELF_AND_FLEET_ROUTES,
    super::routes::SERVICE_SHELL_AND_VAULT_ROUTES,
    super::routes::AGENT_ROUTES,
    super::routes::LAN_FORWARD_ROUTES,
    super::routes::WHATSAPP_WEBHOOKS,
    super::routes::STREAMED_BROWSER_ROUTES,
    super::routes::ROOT_HEALTH_ROUTE,
    super::routes::HEALTH_ROUTE,
    super::routes::FAVICON_ROUTES,
    super::routes::MODEL_GATEWAY_ROUTE,
    super::routes::LOCAL_HOOK_ROUTE,
];

/// Every route of the main router, group after group.
pub(super) fn declared() -> impl Iterator<Item = &'static Declared> {
    GROUPS.iter().flat_map(|group| group.iter())
}

/// Whether the main router serves a route at `path`, a request's raw path: what makes a path
/// everyone's unless `backend::route_audience` says otherwise.
pub(super) fn serves(path: &str) -> bool {
    use crate::backend::route_audience::Match;
    declared().any(|route| Match::Route(route.path).matches(path))
}

/// How `route` (`"METHOD /template"`) is recorded; `None` for a route that is not declared, or is
/// a read. A call the record meets with no decision is recorded.
pub(super) fn policy(route: &str) -> Option<Policy> {
    let (method, path) = route.split_once(' ')?;
    declared().find(|d| d.method == method && d.path == path).and_then(|d| d.policy)
}

/// Declares a group of routes: the function that builds their router, and their table.
///
/// ```ignore
/// declared_routes! {
///     /// What the group is.
///     pub(super) fn vault_routes, VAULT_ROUTES;
///     GET "/api/v1/vault" => handlers::list;
///     POST "/api/v1/vault/show", Never => handlers::show;
/// }
/// ```
///
/// A read (`GET`) takes no policy; a write (`POST`, `PUT`, `PATCH`, `DELETE`) takes one of
/// `Always`, `Plumbing`, `Handler` and `Never`, and does not compile without it. `ANY` is for a
/// route that passes every method on to something else (the model gateway); it takes no policy,
/// because the record asks by the method of the call and so never finds an `ANY` line. Two lines may
/// name the same path with different methods. The path is a literal or a constant. A line may end
/// with `, layer(..)` or `, route_layer(..)` for a layer on that one route's handler. What a group
/// shares (a layer over all of it, another group merged in) is written in a function that calls
/// the declared one.
macro_rules! declared_routes {
    ($(#[$attr:meta])* $vis:vis fn $name:ident, $table:ident; $($method:ident $path:expr $(, $policy:ident)? => $handler:expr $(, layer($layer:expr))? $(, route_layer($route_layer:expr))?;)+) => {
        $(#[$attr])*
        $vis fn $name() -> axum::Router<$crate::server::AppState> {
            axum::Router::new()
                $(.route($path, $crate::server::route_table::declared_routes!(@on $method)($handler)$(.layer($layer))?$(.route_layer($route_layer))?))+
        }

        /// The routes of the function above, as declared.
        pub(in $crate::server) const $table: &[$crate::server::route_table::Declared] = &[
            $($crate::server::route_table::Declared {
                method: stringify!($method),
                path: $path,
                policy: $crate::server::route_table::declared_routes!(@policy $method $($policy)?),
            },)+
        ];
    };
    (@on GET) => { axum::routing::get };
    (@on POST) => { axum::routing::post };
    (@on PUT) => { axum::routing::put };
    (@on PATCH) => { axum::routing::patch };
    (@on DELETE) => { axum::routing::delete };
    (@on ANY) => { axum::routing::any };
    (@policy GET) => { None };
    (@policy ANY) => { None };
    (@policy POST $policy:ident) => { Some($crate::server::route_table::Policy::$policy) };
    (@policy PUT $policy:ident) => { Some($crate::server::route_table::Policy::$policy) };
    (@policy PATCH $policy:ident) => { Some($crate::server::route_table::Policy::$policy) };
    (@policy DELETE $policy:ident) => { Some($crate::server::route_table::Policy::$policy) };
}
pub(crate) use declared_routes;
