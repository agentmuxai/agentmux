// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Routes declared once, each with what is decided about it.
//!
//! A group of routes is one `declared_routes!` block, in the file of the domain it serves. The
//! block makes the function that builds the group's router and a table of the same routes, so the
//! router and the table cannot disagree. What is decided about a route is written on its line:
//! today how a call that can change state is recorded (`http_action_routes::Policy`). A write
//! with no policy does not compile.
//!
//! The groups not yet moved here are still `.route(` lines in `routes.rs` with their policy in
//! the lists of `http_action_routes.rs`; `GROUPS` names the ones that are.

use super::http_action_routes::Policy;

/// One declared route: its method, its path as the router takes it (`:param` and `*rest` kept),
/// and how it is recorded when it can change state (`None` for a read).
pub(super) struct Declared {
    pub method: &'static str,
    pub path: &'static str,
    pub policy: Option<Policy>,
}

/// Every group declared with `declared_routes!`.
pub(super) const GROUPS: &[&[Declared]] = &[
    super::vault_routes::VAULT_ROUTES,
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
];

/// Every declared route, group after group.
pub(super) fn declared() -> impl Iterator<Item = &'static Declared> {
    GROUPS.iter().flat_map(|group| group.iter())
}

/// How the declared route `route` (`"METHOD /template"`) is recorded; `None` for a route that is
/// not declared here, or is a read.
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
/// `Always`, `Plumbing`, `Handler` and `Never`, and does not compile without it. Two lines may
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
    (@policy GET) => { None };
    (@policy POST $policy:ident) => { Some($crate::server::http_action_routes::Policy::$policy) };
    (@policy PUT $policy:ident) => { Some($crate::server::http_action_routes::Policy::$policy) };
    (@policy PATCH $policy:ident) => { Some($crate::server::http_action_routes::Policy::$policy) };
    (@policy DELETE $policy:ident) => { Some($crate::server::http_action_routes::Policy::$policy) };
}
pub(crate) use declared_routes;
