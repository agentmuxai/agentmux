// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! RPC engine: handles incoming RPC requests, dispatches to handlers,
//! and manages request/response lifecycle with timeouts and streaming.
//! Port of Go's pkg/wshutil/wshrpc.go (WshRpc struct + handler dispatch).


use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tokio::sync::mpsc;
use uuid::Uuid;

use super::super::rpc_types::{RpcContext, RpcMessage, RpcOpts, COMMAND_EVENT_RECV};
use super::schema::RpcSchema;

// ---- Constants (match Go) ----

pub const DEFAULT_TIMEOUT_MS: i64 = 5000;
const RESP_CH_SIZE: usize = 32;

// ---- Handler types ----

/// Result type for RPC handler responses.
pub type HandlerResult = Result<Option<serde_json::Value>, String>;

/// Decides, before a command's handler runs, whether this connection may call it: `Err` is the refusal the
/// caller is sent. Set per connection by srv (`server::dispatch_guard`).
pub type DispatchGuard = Arc<dyn Fn(&str, &serde_json::Value, &RpcContext) -> Result<(), String> + Send + Sync>;

/// A boxed async handler function.
/// Takes the command data and returns either:
/// - Ok(Some(value)) for a single response
/// - Ok(None) for no response
/// - Err(msg) for an error response
pub type CommandHandler = Box<
    dyn Fn(serde_json::Value, RpcContext) -> Pin<Box<dyn Future<Output = HandlerResult> + Send>>
        + Send
        + Sync,
>;

/// A streaming handler that returns a channel of responses.
pub type StreamHandler = Box<
    dyn Fn(
            serde_json::Value,
            RpcContext,
        )
            -> Pin<Box<dyn Future<Output = Result<mpsc::Receiver<HandlerResult>, String>> + Send>>
        + Send
        + Sync,
>;

enum Handler {
    Call(CommandHandler),
    #[allow(dead_code)]
    Stream(StreamHandler),
}

// ---- RPC Response Handler ----

/// Allows an RPC handler to send responses back to the caller.
/// Matches Go's `RpcResponseHandler`.
pub struct RpcResponseHandler {
    engine: Arc<WshRpcEngine>,
    req_id: String,
    #[allow(dead_code)]
    source: String,
    canceled: AtomicBool,
    done: AtomicBool,
}

impl RpcResponseHandler {
    /// Send a single response (or streaming chunk).
    /// Set `done` to true for the final response.
    pub fn send_response(&self, data: Option<serde_json::Value>, done: bool) {
        if self.done.load(Ordering::Relaxed) {
            return;
        }
        let msg = RpcMessage {
            resid: self.req_id.clone(),
            data,
            cont: !done,
            ..Default::default()
        };
        if done {
            self.done.store(true, Ordering::Relaxed);
        }
        self.engine.send_output(msg);
    }

    /// Send an error response.
    pub fn send_error(&self, err: &str) {
        if self.done.load(Ordering::Relaxed) {
            return;
        }
        self.done.store(true, Ordering::Relaxed);
        let msg = RpcMessage {
            resid: self.req_id.clone(),
            error: err.to_string(),
            ..Default::default()
        };
        self.engine.send_output(msg);
    }

    /// Check if the request has been canceled.
    #[allow(dead_code)]
    pub fn is_canceled(&self) -> bool {
        self.canceled.load(Ordering::Relaxed)
    }

    /// Get the source route ID of the request.
    #[allow(dead_code)]
    pub fn get_source(&self) -> &str {
        &self.source
    }

    /// Mark this handler as canceled.
    fn cancel(&self) {
        self.canceled.store(true, Ordering::Relaxed);
    }

    /// Finalize: send empty done response if not already done.
    fn finalize(&self) {
        if self.done.load(Ordering::Relaxed) {
            return;
        }
        self.send_response(None, true);
    }
}

// ---- RPC Request Handler (client-side) ----

/// Tracks an outgoing request and collects responses.
/// Matches Go's `RpcRequestHandler`.
#[allow(dead_code)]
pub struct RpcRequestHandler {
    req_id: String,
    resp_rx: mpsc::Receiver<RpcMessage>,
    last_was_cont: bool,
}

impl RpcRequestHandler {
    /// Get the next response. Returns None if the stream is done.
    #[allow(dead_code)]
    pub async fn next_response(&mut self) -> Option<Result<serde_json::Value, String>> {
        if !self.last_was_cont && self.req_id.is_empty() {
            return None;
        }
        match self.resp_rx.recv().await {
            Some(msg) => {
                self.last_was_cont = msg.cont;
                if !msg.error.is_empty() {
                    Some(Err(msg.error))
                } else {
                    Some(Ok(msg.data.unwrap_or(serde_json::Value::Null)))
                }
            }
            None => None,
        }
    }

    /// Check if the response stream is complete.
    #[allow(dead_code)]
    pub fn is_done(&self) -> bool {
        !self.last_was_cont
    }

    /// Get the request ID.
    #[allow(dead_code)]
    pub fn req_id(&self) -> &str {
        &self.req_id
    }
}

// ---- RPC Engine ----

struct EngineInner {
    handlers: HashMap<String, Handler>,
    pending_responses: HashMap<String, mpsc::Sender<RpcMessage>>,
    active_handlers: HashMap<String, Arc<RpcResponseHandler>>,
    #[allow(dead_code)]
    auth_token: String,
    rpc_context: Option<RpcContext>,
    /// The id a registered external host gave this connection when it proxied it (verified by srv),
    /// kept beside the context because registering as an agent replaces the whole context.
    gateway_conn: Option<String>,
    /// Who may call which command; absent for an engine nothing guards (tests, in-process callers).
    guard: Option<DispatchGuard>,
    /// Request/response types of every command registered through
    /// [`WshRpcEngine::register_typed`]. Lives beside `handlers` so the
    /// mapping is a side effect of registration and cannot drift from it.
    schema: RpcSchema,
}

/// Core RPC engine: handles incoming RPC requests, dispatches to registered
/// command handlers, and manages request/response lifecycle.
///
/// Port of Go's `WshRpc` from pkg/wshutil/wshrpc.go.
pub struct WshRpcEngine {
    inner: Mutex<EngineInner>,
    output_tx: mpsc::UnboundedSender<RpcMessage>,
}

impl WshRpcEngine {
    /// Lock `inner`, recovering from mutex poison instead of propagating
    /// the panic. A poisoned mutex means a previous handler panicked while
    /// holding the lock — the data is still consistent for our purposes
    /// (inserts/removes on HashMaps), so recovery is safe here.
    fn lock_inner(&self) -> std::sync::MutexGuard<'_, EngineInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Create a new RPC engine.
    /// Returns the engine and a receiver for outgoing messages.
    pub fn new() -> (Arc<Self>, mpsc::UnboundedReceiver<RpcMessage>) {
        let (output_tx, output_rx) = mpsc::unbounded_channel();
        let engine = Arc::new(Self {
            inner: Mutex::new(EngineInner {
                handlers: HashMap::new(),
                pending_responses: HashMap::new(),
                active_handlers: HashMap::new(),
                auth_token: String::new(),
                rpc_context: None,
                gateway_conn: None,
                guard: None,
                schema: RpcSchema::new(),
            }),
            output_tx,
        });
        (engine, output_rx)
    }

    /// Install a call handler without touching the schema.
    ///
    /// The one path that must not evict: [`Self::register_typed`] records a
    /// binding and then installs its wrapper, so going through the public
    /// [`Self::register_handler`] would delete the entry it had just written.
    fn install_call_handler(&self, command: &str, handler: CommandHandler) {
        let mut inner = self.lock_inner();
        inner
            .handlers
            .insert(command.to_string(), Handler::Call(handler));
    }

    /// Register a call handler (single request → single response).
    ///
    /// Drops any typed binding previously recorded for `command`: the last
    /// registration wins for the handler map, so it must win for the schema
    /// too, or `schema_json()` would advertise a request/response pair the
    /// live handler no longer implements.
    pub fn register_handler(&self, command: &str, handler: CommandHandler) {
        self.lock_inner().schema.remove(command);
        self.install_call_handler(command, handler);
    }

    /// Register a call handler from typed request/response values, and
    /// record the pair in this engine's [`RpcSchema`].
    ///
    /// Behaviourally identical to [`Self::register_handler`]: the closure is
    /// wrapped in exactly the deserialize → run → serialize steps every
    /// hand-written handler already performs, so migrating one is not
    /// supposed to change what goes over the wire. What it adds is that the
    /// `Req`/`Resp` pairing becomes *data* the process can dump, which is
    /// the prerequisite for generating the frontend's bindings instead of
    /// hand-maintaining them — see `schema.rs` and
    /// `docs/specs/SPEC_RPC_BINDINGS_CODEGEN_2026_09_07.md`.
    ///
    /// Two deliberate differences from the untyped path, both matching what
    /// the existing handlers do anyway:
    ///
    /// - **Deserialization failure is reported as `Err`**, with the command
    ///   name and serde's message — the same `format!("{cmd}: {e}")` shape
    ///   the hand-written handlers use.
    /// - **A response is always sent** (`Ok(Some(..))`). Handlers that must
    ///   answer with nothing at all keep using `register_handler`; `Resp =
    ///   ()` serializes to `null`, which is a response, not silence.
    ///
    /// Serialization failure is also an `Err` rather than a panic: a
    /// response type whose `Serialize` fails is a bug, but it is not worth
    /// taking the connection down for.
    ///
    /// Both types must derive `ts_rs::TS`: the schema records each as
    /// TypeScript, which is what the generated frontend stubs
    /// (`frontend/app/store/rpc-api/generated.ts`) are built from. A typed
    /// command whose types have no TypeScript would be one the frontend has
    /// to describe by hand again.
    pub fn register_typed<Req, Resp, F, Fut>(&self, command: &'static str, handler: F)
    where
        Req: serde::de::DeserializeOwned + ts_rs::TS + Send + 'static,
        Resp: serde::Serialize + ts_rs::TS + Send + 'static,
        F: Fn(Req, RpcContext) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<Resp, String>> + Send + 'static,
    {
        {
            let mut inner = self.lock_inner();
            inner.schema.record_typed::<Req, Resp>(command);
        }

        let handler = std::sync::Arc::new(handler);
        // install_call_handler, not register_handler: the latter evicts the
        // schema entry recorded just above.
        self.install_call_handler(
            command,
            Box::new(move |data, ctx| {
                let handler = handler.clone();
                Box::pin(async move {
                    let req: Req = serde_json::from_value(data)
                        .map_err(|e| format!("{command}: {e}"))?;
                    let resp = handler(req, ctx).await?;
                    let value = serde_json::to_value(&resp)
                        .map_err(|e| format!("{command}: response is not serializable: {e}"))?;
                    Ok(Some(value))
                })
            }),
        );
    }

    /// Snapshot of every typed command's request/response pair, in command
    /// order. Handlers registered through the untyped [`Self::register_handler`]
    /// are absent — that is what lets the migration proceed one at a time.
    #[cfg(any(test, feature = "test-support"))]
    pub fn schema_json(&self) -> serde_json::Value {
        self.lock_inner().schema.to_json()
    }

    /// Every command with a handler, typed or not, sorted.
    #[cfg(any(test, feature = "test-support"))]
    pub fn command_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.lock_inner().handlers.keys().cloned().collect();
        names.sort();
        names
    }

    /// Number of commands registered through the typed path.
    #[cfg(test)]
    pub fn typed_command_count(&self) -> usize {
        self.lock_inner().schema.len()
    }

    /// Register a streaming handler (single request → stream of responses).
    #[allow(dead_code)]
    pub fn register_stream_handler(&self, command: &str, handler: StreamHandler) {
        let mut inner = self.lock_inner();
        // Same eviction as register_handler — a streaming command has no
        // single typed response to describe.
        inner.schema.remove(command);
        inner
            .handlers
            .insert(command.to_string(), Handler::Stream(handler));
    }

    /// Set the authentication token.
    #[allow(dead_code)]
    pub fn set_auth_token(&self, token: &str) {
        let mut inner = self.lock_inner();
        inner.auth_token = token.to_string();
    }

    /// Get the authentication token.
    #[allow(dead_code)]
    pub fn get_auth_token(&self) -> String {
        let inner = self.lock_inner();
        inner.auth_token.clone()
    }

    /// Set the RPC context.
    #[allow(dead_code)]
    pub fn set_rpc_context(&self, ctx: RpcContext) {
        let mut inner = self.lock_inner();
        inner.rpc_context = Some(ctx);
    }

    /// Guard every command this connection calls: `guard` runs before the handler and a refusal is the answer.
    pub fn set_dispatch_guard(&self, guard: DispatchGuard) {
        self.lock_inner().guard = Some(guard);
    }

    /// Whether this connection may call `command` (also asked for the websocket's own input commands, which
    /// do not go through [`Self::handle_message`]).
    pub fn check_dispatch(&self, command: &str, data: &serde_json::Value) -> Result<(), String> {
        let (guard, ctx) = {
            let inner = self.lock_inner();
            (inner.guard.clone(), inner.rpc_context.clone().unwrap_or_default())
        };
        guard.map_or(Ok(()), |g| g(command, data, &ctx))
    }

    /// Answers a call that must not run (no such command, or the guard refuses this connection it), recording a refusal; true when it did.
    fn refuse_before_running(&self, command: &str, data: &serde_json::Value, ctx: &RpcContext, reqid: &str, handler: &RpcResponseHandler, known: bool) -> bool {
        let refusal = if known { self.check_dispatch(command, data).err() } else { Some(format!("unknown command: {command}")) };
        let Some(refusal) = refusal else { return false };
        if known {
            super::action_record::after_call(command, data, ctx, reqid, &Err(refusal.clone()));
        }
        handler.send_error(&refusal);
        self.cleanup_handler(reqid);
        true
    }

    /// The context handlers get for this connection's next call.
    pub fn rpc_context(&self) -> RpcContext {
        self.lock_inner().rpc_context.clone().unwrap_or_default()
    }

    /// Record that the CEF host (or, on a headless srv, a confirmed local
    /// browser session) vouched for this connection as the person's window
    /// (`server::operator_proof`). Refused, returning false, once the
    /// connection has registered as an agent. [`Self::set_rpc_context`]
    /// replaces the whole context, so registering afterwards drops the proof.
    pub fn mark_operator_proven(&self) -> bool {
        let mut inner = self.lock_inner();
        let ctx = inner.rpc_context.get_or_insert_with(RpcContext::default);
        if !ctx.agent_id.is_empty() {
            return false;
        }
        ctx.operator_proven = true;
        true
    }

    /// Record that a registered external host vouched for this connection as `person`'s window until the
    /// unix second `until` (`server::external_host`). Refused, returning false, once the connection has
    /// registered as an agent; registering afterwards drops the proof, as for the CEF host's.
    pub fn mark_operator_proven_for(&self, person: &str, until: u64) -> bool {
        let mut inner = self.lock_inner();
        let ctx = inner.rpc_context.get_or_insert_with(RpcContext::default);
        if !ctx.agent_id.is_empty() {
            return false;
        }
        ctx.operator_proven = true;
        ctx.operator_person = Some(person.to_string());
        ctx.operator_proof_until = Some(until);
        true
    }

    /// Drop any operator proof this connection holds (an external host's lease that was ended).
    pub fn clear_operator_proof(&self) {
        let mut inner = self.lock_inner();
        if let Some(ctx) = inner.rpc_context.as_mut() {
            ctx.operator_proven = false;
            ctx.operator_person = None;
            ctx.operator_proof_until = None;
        }
    }

    /// Remember the id an external host gave this connection (set once, when it connects).
    pub fn set_gateway_conn(&self, id: String) {
        self.lock_inner().gateway_conn = Some(id);
    }

    /// The id an external host gave this connection, if it came through one and srv verified it.
    pub fn gateway_conn(&self) -> Option<String> {
        self.lock_inner().gateway_conn.clone()
    }

    /// Process an incoming message (from the transport layer).
    pub fn handle_message(self: &Arc<Self>, msg: RpcMessage) {
        // Cancel handling
        if msg.cancel {
            if !msg.reqid.is_empty() {
                self.handle_cancel_request(&msg.reqid);
            }
            return;
        }

        // Event handling (special: no response)
        if msg.command == COMMAND_EVENT_RECV {
            // Events are handled by the event listener, not via RPC handlers
            return;
        }

        // New command (request)
        if !msg.command.is_empty() {
            let engine = self.clone();
            tokio::spawn(async move {
                engine.handle_request(msg).await;
            });
            return;
        }

        // Response (has resid)
        if !msg.resid.is_empty() {
            self.handle_response(msg);
        }
    }

    /// Send an RPC command and wait for a single response.
    #[allow(dead_code)]
    pub async fn send_command(
        self: &Arc<Self>,
        command: &str,
        data: serde_json::Value,
        opts: &RpcOpts,
    ) -> Result<serde_json::Value, String> {
        let mut handler = self.send_request(command, data, opts)?;
        match handler.next_response().await {
            Some(result) => result,
            None => Err("no response received".to_string()),
        }
    }

    /// Send an RPC command and get a request handler for streaming responses.
    #[allow(dead_code)]
    pub fn send_request(
        self: &Arc<Self>,
        command: &str,
        data: serde_json::Value,
        opts: &RpcOpts,
    ) -> Result<RpcRequestHandler, String> {
        let req_id = Uuid::new_v4().to_string();
        let (resp_tx, resp_rx) = mpsc::channel(RESP_CH_SIZE);

        {
            let mut inner = self.lock_inner();
            inner
                .pending_responses
                .insert(req_id.clone(), resp_tx);
        }

        let timeout = if opts.timeout > 0 {
            opts.timeout
        } else {
            DEFAULT_TIMEOUT_MS
        };
        let route = if opts.route.is_empty() {
            String::new()
        } else {
            opts.route.clone()
        };

        let msg = RpcMessage {
            command: command.to_string(),
            reqid: req_id.clone(),
            timeout,
            route,
            data: Some(data),
            authtoken: self.get_auth_token(),
            ..Default::default()
        };
        self.send_output(msg);

        Ok(RpcRequestHandler {
            req_id,
            resp_rx,
            last_was_cont: true, // assume more data initially
        })
    }

    /// Send a fire-and-forget command (no response expected).
    #[allow(dead_code)]
    pub fn send_command_no_response(
        &self,
        command: &str,
        data: serde_json::Value,
        route: &str,
    ) {
        let msg = RpcMessage {
            command: command.to_string(),
            data: Some(data),
            route: route.to_string(),
            authtoken: self.get_auth_token(),
            ..Default::default()
        };
        self.send_output(msg);
    }

    // ---- Internal ----

    fn send_output(&self, msg: RpcMessage) {
        if self.output_tx.send(msg).is_err() {
            tracing::warn!("[rpc-engine] output channel closed — message dropped");
        }
    }

    async fn handle_request(self: Arc<Self>, msg: RpcMessage) {
        let request_start = std::time::Instant::now();
        let timeout_ms = if msg.timeout > 0 {
            msg.timeout
        } else {
            DEFAULT_TIMEOUT_MS
        };

        let handler = Arc::new(RpcResponseHandler {
            engine: self.clone(),
            req_id: msg.reqid.clone(),
            source: msg.source.clone(),
            canceled: AtomicBool::new(false),
            done: AtomicBool::new(false),
        });

        // Register the active handler
        if !msg.reqid.is_empty() {
            let mut inner = self.lock_inner();
            inner
                .active_handlers
                .insert(msg.reqid.clone(), handler.clone());
        }

        let rpc_context = {
            let inner = self.lock_inner();
            inner.rpc_context.clone().unwrap_or_default()
        };

        let data = msg.data.unwrap_or(serde_json::Value::Null);
        let command = msg.command.clone();

        // Look up handler
        let has_call;
        let has_stream;
        {
            let inner = self.lock_inner();
            match inner.handlers.get(&command) {
                Some(Handler::Call(_)) => {
                    has_call = true;
                    has_stream = false;
                }
                Some(Handler::Stream(_)) => {
                    has_call = false;
                    has_stream = true;
                }
                None => {
                    has_call = false;
                    has_stream = false;
                }
            }
        }

        let dispatch_elapsed = request_start.elapsed();

        if self.refuse_before_running(&command, &data, &rpc_context, &msg.reqid, &handler, has_call || has_stream) {
            return;
        }

        let timeout_dur = std::time::Duration::from_millis(timeout_ms as u64);

        if has_call {
            // Call handler: single response with timeout.
            // Create the future while holding the lock, then drop the lock before awaiting.
            let handler_start = std::time::Instant::now();
            let fut = {
                let inner = self.lock_inner();
                match inner.handlers.get(&command) {
                    Some(Handler::Call(h)) => h(data.clone(), rpc_context.clone()),
                    _ => Box::pin(async { Err("handler disappeared".to_string()) }),
                }
            };
            let result = super::call_wait::await_handler(fut, (msg.timeout > 0).then_some(timeout_dur), &command, &rpc_context).await;
            let handler_elapsed = handler_start.elapsed();
            let total_elapsed = request_start.elapsed();

            // debug, not info: fires on every websocket RPC call, of any kind
            // — ~27% of an unrotated 406 MB launcher-log mirror on a real
            // machine (SPEC_WIN10_PAGEFILE_OOM_CRASH_2026_06_29 P1). Default
            // production filter is info, so this is now suppressed unless
            // RUST_LOG=debug is set; still there for perf debugging on demand.
            tracing::debug!(
                "[rpc-perf] command={} dispatch={:.2}ms handler={:.2}ms total={:.2}ms",
                command,
                dispatch_elapsed.as_secs_f64() * 1000.0,
                handler_elapsed.as_secs_f64() * 1000.0,
                total_elapsed.as_secs_f64() * 1000.0,
            );

            // Who did what, recorded here so no handler can leave it out (`action_record`).
            let outcome = match &result {
                Ok(Ok(resp)) => super::action_record::outcome_of_response(&command, resp.as_ref()),
                Ok(Err(err)) => Err(err.clone()),
                Err(late) => Err(late.text(&command, timeout_ms)),
            };
            super::action_record::after_call(&command, &data, &rpc_context, &msg.reqid, &outcome);

            match result {
                Ok(Ok(resp_data)) => handler.send_response(resp_data, true),
                Ok(Err(err)) => handler.send_error(&err),
                Err(late) => handler.send_error(&late.text(&command, timeout_ms)),
            }
        } else {
            // Stream handler: same pattern — build future under lock, await outside.
            let fut = {
                let inner = self.lock_inner();
                match inner.handlers.get(&command) {
                    Some(Handler::Stream(h)) => h(data.clone(), rpc_context.clone()),
                    _ => Box::pin(async { Err("handler disappeared".to_string()) }),
                }
            };
            let stream_result = tokio::time::timeout(timeout_dur, fut).await;
            let outcome = match &stream_result {
                Ok(Ok(_)) => Ok(()),
                Ok(Err(err)) => Err(err.clone()),
                Err(_) => Err(format!("EC-TIME: timeout ({}ms)", timeout_ms)),
            };
            super::action_record::after_call(&command, &data, &rpc_context, &msg.reqid, &outcome);

            match stream_result {
                Ok(Ok(mut rx)) => {
                    // Read streaming responses
                    loop {
                        match tokio::time::timeout(timeout_dur, rx.recv()).await {
                            Ok(Some(Ok(resp_data))) => {
                                handler.send_response(resp_data, false);
                            }
                            Ok(Some(Err(err))) => {
                                handler.send_error(&err);
                                break;
                            }
                            Ok(None) => {
                                // Channel closed — stream done
                                handler.finalize();
                                break;
                            }
                            Err(_) => {
                                handler.send_error(&format!(
                                    "EC-TIME: stream timeout ({}ms)",
                                    timeout_ms
                                ));
                                break;
                            }
                        }
                    }
                }
                Ok(Err(err)) => handler.send_error(&err),
                Err(_) => {
                    handler.send_error(&format!("EC-TIME: timeout ({}ms)", timeout_ms))
                }
            }
        }

        self.cleanup_handler(&msg.reqid);
    }

    fn handle_response(&self, msg: RpcMessage) {
        let inner = self.lock_inner();
        if let Some(tx) = inner.pending_responses.get(&msg.resid) {
            let is_done = !msg.cont;
            if tx.try_send(msg.clone()).is_err() {
                tracing::warn!(resid = %msg.resid, "[rpc-engine] response channel full/closed — reply dropped");
            }
            if is_done {
                drop(inner);
                let mut inner = self.lock_inner();
                inner.pending_responses.remove(&msg.resid);
            }
        }
    }

    fn handle_cancel_request(&self, req_id: &str) {
        let inner = self.lock_inner();
        if let Some(handler) = inner.active_handlers.get(req_id) {
            handler.cancel();
        }
    }

    fn cleanup_handler(&self, req_id: &str) {
        if req_id.is_empty() {
            return;
        }
        let mut inner = self.lock_inner();
        inner.active_handlers.remove(req_id);
    }
}

// ====================================================================
// Tests
// ====================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// Replacing a typed command through an untyped path clears its schema
    /// entry (codex P2 on #3074).
    ///
    /// The handler map's last-registration-wins rule has to hold for the
    /// schema too. If it did not, `schema_json()` would keep advertising the
    /// old request/response pair for a command whose live handler no longer
    /// accepts it — and a generator reading that would emit a client stub
    /// that fails at runtime. A stale binding is worse than a missing one.
    #[tokio::test]
    async fn replacing_a_typed_command_through_an_untyped_path_clears_its_schema_entry() {
        #[derive(serde::Deserialize, ts_rs::TS)]
        struct Req {
            #[allow(dead_code)]
            v: i32,
        }
        #[derive(serde::Serialize, ts_rs::TS)]
        struct Resp {
            ok: bool,
        }

        let (engine, _rx) = WshRpcEngine::new();
        engine.register_typed("typed-then-untyped", |_r: Req, _ctx| async move {
            Ok(Resp { ok: true })
        });
        assert_eq!(engine.typed_command_count(), 1, "typed registration should be recorded");

        // Same command, now an untyped handler.
        engine.register_handler(
            "typed-then-untyped",
            Box::new(|_data, _ctx| Box::pin(async move { Ok(Some(serde_json::json!("plain"))) })),
        );
        assert_eq!(
            engine.typed_command_count(),
            0,
            "an untyped re-registration must drop the stale typed pair",
        );

        // And the same via the streaming path, which has no single response
        // type to describe at all.
        engine.register_typed("typed-then-stream", |_r: Req, _ctx| async move {
            Ok(Resp { ok: true })
        });
        assert_eq!(engine.typed_command_count(), 1);
        engine.register_stream_handler(
            "typed-then-stream",
            Box::new(|_data, _ctx| {
                Box::pin(async move {
                    let (_tx, rx) = mpsc::channel(1);
                    Ok(rx)
                })
            }),
        );
        assert_eq!(
            engine.typed_command_count(),
            0,
            "a streaming re-registration must drop the stale typed pair too",
        );
    }

    #[tokio::test]
    async fn register_typed_still_records_after_the_wrapper_is_installed() {
        // Guards the ordering inside register_typed: it records the binding
        // and then installs the wrapper. Routing that install through the
        // public evicting path would delete the entry it had just written,
        // and this assertion is what catches that.
        //
        // NB: keep either registration function's name away from an
        // immediately-following parenthesised word in prose here.
        // test/contract/rpc-contract.test.ts scans this file with a regex
        // that does not skip comments, so such a phrase reads to it as a
        // real registration whose command it cannot resolve, and fails the
        // contract extractor. (This comment is deliberately phrased to
        // describe the trap without containing it.)
        #[derive(serde::Deserialize, ts_rs::TS)]
        struct Req {
            #[allow(dead_code)]
            v: i32,
        }
        #[derive(serde::Serialize, ts_rs::TS)]
        struct Resp {
            ok: bool,
        }

        let (engine, _rx) = WshRpcEngine::new();
        engine.register_typed("stays-recorded", |_r: Req, _ctx| async move {
            Ok(Resp { ok: true })
        });
        let schema = engine.schema_json();
        let rows = schema.as_array().unwrap();
        assert_eq!(rows.len(), 1, "register_typed must not evict its own entry");
        assert_eq!(rows[0]["command"], "stays-recorded");
    }

    #[tokio::test]
    async fn test_register_and_call_handler() {
        let (engine, mut output_rx) = WshRpcEngine::new();

        engine.register_handler(
            "echo",
            Box::new(|data, _ctx| {
                Box::pin(async move { Ok(Some(data)) })
            }),
        );

        let msg = RpcMessage {
            command: "echo".to_string(),
            reqid: "req-1".to_string(),
            data: Some(serde_json::json!({"hello": "world"})),
            ..Default::default()
        };
        engine.handle_message(msg);

        // Collect the response
        let resp = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            output_rx.recv(),
        )
        .await
        .unwrap()
        .unwrap();

        assert_eq!(resp.resid, "req-1");
        assert!(!resp.cont);
        assert_eq!(resp.data, Some(serde_json::json!({"hello": "world"})));
    }

    #[tokio::test]
    async fn test_unknown_command_returns_error() {
        let (engine, mut output_rx) = WshRpcEngine::new();

        let msg = RpcMessage {
            command: "nonexistent".to_string(),
            reqid: "req-2".to_string(),
            ..Default::default()
        };
        engine.handle_message(msg);

        let resp = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            output_rx.recv(),
        )
        .await
        .unwrap()
        .unwrap();

        assert_eq!(resp.resid, "req-2");
        assert!(resp.error.contains("unknown command"));
    }

    #[tokio::test]
    async fn test_handler_error_returns_error_response() {
        let (engine, mut output_rx) = WshRpcEngine::new();

        engine.register_handler(
            "failme",
            Box::new(|_data, _ctx| {
                Box::pin(async move { Err("something went wrong".to_string()) })
            }),
        );

        let msg = RpcMessage {
            command: "failme".to_string(),
            reqid: "req-3".to_string(),
            ..Default::default()
        };
        engine.handle_message(msg);

        let resp = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            output_rx.recv(),
        )
        .await
        .unwrap()
        .unwrap();

        assert_eq!(resp.error, "something went wrong");
    }

    #[tokio::test]
    async fn test_send_command_roundtrip() {
        let (engine, mut output_rx) = WshRpcEngine::new();

        // Spawn a "server" that echoes responses
        let engine_clone = engine.clone();
        tokio::spawn(async move {
            if let Some(msg) = output_rx.recv().await {
                // This is the outgoing request — echo it back as a response
                let resp = RpcMessage {
                    resid: msg.reqid.clone(),
                    data: msg.data.clone(),
                    ..Default::default()
                };
                engine_clone.handle_message(resp);
            }
        });

        let opts = RpcOpts {
            timeout: 1000,
            ..Default::default()
        };
        let result = engine
            .send_command("test", serde_json::json!(42), &opts)
            .await;

        assert!(result.is_ok());
        assert_eq!(result.unwrap(), serde_json::json!(42));
    }

    #[tokio::test]
    async fn test_stream_handler() {
        let (engine, mut output_rx) = WshRpcEngine::new();

        engine.register_stream_handler(
            "counter",
            Box::new(|_data, _ctx| {
                Box::pin(async move {
                    let (tx, rx) = mpsc::channel(8);
                    tokio::spawn(async move {
                        for i in 0..3 {
                            let _ = tx.send(Ok(Some(serde_json::json!(i)))).await;
                        }
                        // Channel drops → stream done
                    });
                    Ok(rx)
                })
            }),
        );

        let msg = RpcMessage {
            command: "counter".to_string(),
            reqid: "req-stream".to_string(),
            ..Default::default()
        };
        engine.handle_message(msg);

        // Collect streaming responses
        let mut responses = Vec::new();
        for _ in 0..4 {
            // 3 data + 1 final empty
            match tokio::time::timeout(
                std::time::Duration::from_secs(2),
                output_rx.recv(),
            )
            .await
            {
                Ok(Some(resp)) => responses.push(resp),
                _ => break,
            }
        }

        // Should have 3 streaming chunks + 1 final
        assert!(responses.len() >= 3);
        // First 3 have cont=true
        for resp in &responses[..3] {
            assert!(resp.cont);
        }
        // Last one has cont=false (finalize)
        if responses.len() == 4 {
            assert!(!responses[3].cont);
        }
    }

    // Paused clock: the handler's 10 s sleep and the 12 s wait below pass at
    // once instead of in real time.
    #[tokio::test(start_paused = true)]
    async fn test_cancel_request() {
        let (engine, mut output_rx) = WshRpcEngine::new();

        let (started_tx, started_rx) = tokio::sync::oneshot::channel::<()>();
        engine.register_handler(
            "slow",
            Box::new(move |_data, _ctx| {
                Box::pin(async move {
                    // Signal that we started
                    // (can't move started_tx into closure that's called multiple times)
                    tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                    Ok(Some(serde_json::json!("done")))
                })
            }),
        );

        // Send command
        let msg = RpcMessage {
            command: "slow".to_string(),
            reqid: "req-cancel".to_string(),
            timeout: 10000,
            ..Default::default()
        };
        engine.handle_message(msg);

        // Small delay then send cancel
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let cancel_msg = RpcMessage {
            cancel: true,
            reqid: "req-cancel".to_string(),
            ..Default::default()
        };
        engine.handle_message(cancel_msg);

        // The handler will still time out or complete, but the cancel flag should be set
        // Just verify we get a response eventually (timeout response)
        let resp = tokio::time::timeout(
            std::time::Duration::from_secs(12),
            output_rx.recv(),
        )
        .await;
        assert!(resp.is_ok());
        // Clean up to avoid unused variable warning
        drop(started_tx);
        drop(started_rx);
    }

    #[tokio::test]
    async fn test_send_command_no_response() {
        let (engine, mut output_rx) = WshRpcEngine::new();

        engine.send_command_no_response("notify", serde_json::json!({"msg": "hi"}), "");

        let msg = tokio::time::timeout(
            std::time::Duration::from_millis(100),
            output_rx.recv(),
        )
        .await
        .unwrap()
        .unwrap();

        assert_eq!(msg.command, "notify");
        assert!(msg.reqid.is_empty());
    }

    #[tokio::test]
    async fn test_auth_token() {
        let (engine, _output_rx) = WshRpcEngine::new();
        assert!(engine.get_auth_token().is_empty());

        engine.set_auth_token("my-secret-token");
        assert_eq!(engine.get_auth_token(), "my-secret-token");
    }

    #[tokio::test]
    async fn test_rpc_context() {
        let (engine, _output_rx) = WshRpcEngine::new();

        let ctx = RpcContext {
            client_type: "connserver".to_string(),
            blockid: "blk-1".to_string(),
            ..Default::default()
        };
        engine.set_rpc_context(ctx);

        // The context is passed to handlers
        engine.register_handler(
            "checkctx",
            Box::new(|_data, ctx| {
                Box::pin(async move {
                    Ok(Some(serde_json::json!({
                        "ctype": ctx.client_type,
                        "blockid": ctx.blockid,
                    })))
                })
            }),
        );

        let msg = RpcMessage {
            command: "checkctx".to_string(),
            reqid: "req-ctx".to_string(),
            ..Default::default()
        };
        engine.handle_message(msg);

        // Output will contain the context
        // (tested indirectly through handler dispatch)
    }
}
