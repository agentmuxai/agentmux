// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Event bus: WebSocket event dispatching to connected clients.
//! Port of Go's pkg/eventbus/eventbus.go.


use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use super::mps::{MuxEvent, WpsClient, EVENT_SYS_INFO, EVENT_BLOCK_STATS};

// ---- Event type constants ----

pub const WS_EVENT_RPC: &str = "rpc";

/// One WS frame carrying an ARRAY of `MuxObjUpdate`s from a single atomic
/// backend transition. Mirrored in `frontend/app/store/mps-events.ts`
/// (`WpsEvent.MuxObjBatchedUpdates`) — the frontend applies the whole array
/// in one Solid `batch()` flush. See `broadcast_mux_obj_updates` below.
pub const WS_EVENT_MUX_OBJ_BATCHED_UPDATES: &str = "waveobj:batchedupdates";

/// Egress priority lane for a server→client event.
///
/// `Background` is reserved for droppable perf telemetry (sysinfo + per-block
/// stats) that must never delay interactive terminal I/O; everything else is
/// `Priority`. The WebSocket egress loop drains the priority lane before the
/// background lane (see `server/websocket.rs` and
/// `docs/specs/SPEC_TERMINAL_INPUT_PRIORITY_OVER_SYSINFO_2026_06_16.md`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    Priority,
    Background,
}

/// Egress channel capacities. Bounded (not unbounded) so a stalled/hidden-
/// renderer WS consumer can't grow sidecar commit without limit — a healthy
/// connection drains far below these depths; hitting the cap is itself the
/// signal that the consumer isn't keeping up. See
/// docs/specs/SPEC_MEMORY_COMMIT_ATTRIBUTION_CORRECTION_2026_07_02.md §B.2.
///
/// Priority carries terminal echo + interactive events, which must not be
/// silently dropped in normal operation — sized generously so legitimate
/// bursts (e.g. `cat` of a large file) never hit the cap.
const PRIORITY_LANE_CAPACITY: usize = 8192;
/// Background carries droppable perf telemetry (sysinfo ~1/s, per-block
/// stats) already coalesced-to-latest by the receive loop — a healthy
/// consumer never queues more than a couple of entries.
const BACKGROUND_LANE_CAPACITY: usize = 256;

/// The pair of receivers handed to a WebSocket connection on registration.
/// Terminal echo + interactive events arrive on `priority`; perf telemetry on
/// `background`.
pub struct WsReceivers {
    pub priority: tokio::sync::mpsc::Receiver<serde_json::Value>,
    pub background: tokio::sync::mpsc::Receiver<serde_json::Value>,
    /// What the connection's lanes dropped; the egress loop reports it (`server/ws_resync.rs`).
    pub drops: Arc<LaneDrops>,
}

/// One lane's drops, for the log: a full lane drops one event per publish, so a stalled window
/// logged 768 lines a minute (narko, 0.60.6) while saying neither which lane nor which event.
#[derive(Default)]
struct LaneCount {
    since_warn: AtomicU64,
    last_warn_ms: AtomicU64,
    /// When the lane was last seen full, or 0 once a send found room again. The warn's age, so a
    /// lane that stays full for hours says so instead of repeating a flat count.
    full_since_ms: AtomicU64,
}

/// A warn about a full lane at most this often per connection and lane.
const DROP_WARN_EVERY_MS: u64 = 5_000;

/// What one connection's lanes have dropped because its consumer wasn't keeping up.
///
/// A dropped priority event is state the window never got (an object update, a block's
/// output, an agent event), so the egress loop tells the window with `ws:eventsdropped` and the
/// window re-fetches what it shows. A dropped background event is a telemetry reading the
/// next one replaces, so it is only counted.
#[derive(Default)]
pub struct LaneDrops {
    priority: LaneCount,
    background: LaneCount,
    /// Priority events dropped since the window was last told.
    unreported: AtomicU64,
}

impl LaneDrops {
    fn lane(&self, lane: Lane) -> &LaneCount {
        match lane {
            Lane::Priority => &self.priority,
            Lane::Background => &self.background,
        }
    }

    /// Count one dropped event; `Some(n)` when a warn is due, with the `n` dropped since the last.
    fn record(&self, lane: Lane, now_ms: u64) -> Option<u64> {
        if lane == Lane::Priority {
            self.unreported.fetch_add(1, Ordering::Relaxed);
        }
        let count = self.lane(lane);
        // The first drop of a full spell starts its clock; a send that later finds room clears it.
        let _ = count.full_since_ms.compare_exchange(0, now_ms, Ordering::Relaxed, Ordering::Relaxed);
        count.since_warn.fetch_add(1, Ordering::Relaxed);
        let last = count.last_warn_ms.load(Ordering::Relaxed);
        if now_ms.saturating_sub(last) < DROP_WARN_EVERY_MS
            || count.last_warn_ms.compare_exchange(last, now_ms, Ordering::Relaxed, Ordering::Relaxed).is_err()
        {
            return None;
        }
        Some(count.since_warn.swap(0, Ordering::Relaxed))
    }

    /// How long this lane has been full in the current spell, or 0 when it is not.
    fn full_for_ms(&self, lane: Lane, now_ms: u64) -> u64 {
        let since = self.lane(lane).full_since_ms.load(Ordering::Relaxed);
        if since == 0 {
            0
        } else {
            now_ms.saturating_sub(since)
        }
    }

    /// A send found room in this lane: any full spell it was in is over.
    fn drained(&self, lane: Lane) {
        self.lane(lane).full_since_ms.store(0, Ordering::Relaxed);
    }

    /// Whether the window has missed priority events it hasn't been told about.
    pub fn has_unreported(&self) -> bool {
        self.unreported.load(Ordering::Relaxed) > 0
    }

    /// The priority events dropped since the last call; the window is told about them now.
    pub fn take_unreported(&self) -> u64 {
        self.unreported.swap(0, Ordering::Relaxed)
    }
}

/// The `ws:eventsdropped` event: srv dropped events for this window (its WebSocket lane was
/// full), so what it shows may be stale. The window re-fetches what it shows.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct EventsDroppedEvent {
    pub dropped: u32,
}

// ---- Types ----

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WSEventType {
    pub eventtype: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub oref: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

struct WindowWatchData {
    /// Interactive lane: terminal echo, RPC-routed wave events, obj updates.
    priority: tokio::sync::mpsc::Sender<serde_json::Value>,
    /// Background lane: droppable perf telemetry (sysinfo, blockstats).
    background: tokio::sync::mpsc::Sender<serde_json::Value>,
    #[allow(dead_code)]
    tab_id: String,
    drops: Arc<LaneDrops>,
}

impl WindowWatchData {
    fn sender(&self, lane: Lane) -> &tokio::sync::mpsc::Sender<serde_json::Value> {
        match lane {
            Lane::Priority => &self.priority,
            Lane::Background => &self.background,
        }
    }
}

/// Global event bus for dispatching WebSocket events to connected clients.
pub struct EventBus {
    watches: Mutex<HashMap<String, WindowWatchData>>,
}

impl EventBus {
    pub fn new() -> Self {
        Self {
            watches: Mutex::new(HashMap::new()),
        }
    }

    /// Register a WebSocket connection for receiving events.
    /// Returns the priority + background receiver pair for the connection.
    pub fn register_ws(&self, conn_id: &str, tab_id: &str) -> WsReceivers {
        let (priority_tx, priority_rx) = tokio::sync::mpsc::channel(PRIORITY_LANE_CAPACITY);
        let (background_tx, background_rx) = tokio::sync::mpsc::channel(BACKGROUND_LANE_CAPACITY);
        let drops = Arc::new(LaneDrops::default());
        let mut watches = self.watches.lock().unwrap();
        watches.insert(
            conn_id.to_string(),
            WindowWatchData {
                priority: priority_tx,
                background: background_tx,
                tab_id: tab_id.to_string(),
                drops: drops.clone(),
            },
        );
        WsReceivers {
            priority: priority_rx,
            background: background_rx,
            drops,
        }
    }

    /// Unregister a WebSocket connection.
    pub fn unregister_ws(&self, conn_id: &str) {
        let mut watches = self.watches.lock().unwrap();
        watches.remove(conn_id);
    }

    /// Check if any connections exist for a given window/tab ID.
    #[allow(dead_code)]
    pub fn has_connections_for(&self, tab_id: &str) -> bool {
        let watches = self.watches.lock().unwrap();
        watches.values().any(|w| w.tab_id == tab_id)
    }

    /// Wait for a connection to appear for the given tab_id (with timeout).
    #[allow(dead_code)]
    pub async fn wait_for_connection(
        &self,
        tab_id: &str,
        timeout: std::time::Duration,
    ) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if self.has_connections_for(tab_id) {
                return true;
            }
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    /// Send an event to a single connection by conn_id on a specific lane.
    /// No-op if not found.
    #[cfg(test)]
    pub fn send_to_conn_lane(&self, conn_id: &str, event: &WSEventType, lane: Lane) {
        let data = match serde_json::to_value(event) {
            Ok(v) => v,
            Err(e) => {
                tracing::error!("cannot marshal event: {}", e);
                return;
            }
        };
        self.send_value_to_conn_lane(conn_id, data, lane);
    }

    /// [`Self::send_to_conn_lane`] for an event already built as the wire
    /// `Value` — for callers that would otherwise serialize a payload into a
    /// `WSEventType` and have it serialized a second time here.
    pub fn send_value_to_conn_lane(&self, conn_id: &str, data: serde_json::Value, lane: Lane) {
        let watches = self.watches.lock().unwrap();
        if let Some(watch) = watches.get(conn_id) {
            Self::try_send_lane(conn_id, watch, lane, data);
        }
    }

    /// Broadcast an event to all connected WebSocket clients, on the priority lane.
    pub fn broadcast_event(&self, event: &WSEventType) {
        self.broadcast_event_lane(event, Lane::Priority);
    }

    /// A typed event as a raw event-bus frame: `eventtype` is its name and `oref` its scope, for
    /// a caller that sends through `broadcast_event` or a lane rather than the broker.
    /// `websocket.rs::forward_event` wraps it as the `eventrecv` frame the renderer reads.
    pub fn typed_ws_event<E: super::mps_events::Event>(payload: &E::Payload, oref: impl Into<String>) -> WSEventType {
        // typed-helper: builds the frame from a declared event and its payload type.
        WSEventType {
            eventtype: E::NAME.to_string(),
            oref: oref.into(),
            data: super::mps_events::payload_data(payload),
        }
    }

    /// A typed event as the frame srv writes to one WebSocket itself (`srvinfo` and `config` on
    /// connect): the same `rpc`/`eventrecv` frame a broadcast sends.
    pub fn typed_frame<E: super::mps_events::Event>(payload: &E::Payload) -> serde_json::Value {
        let _site = crate::backend::mem_census::sites::enter();
        serde_json::json!({
            "eventtype": WS_EVENT_RPC,
            // typed-helper: builds the frame from a declared event and its payload type.
            "data": { "command": "eventrecv", "data": { "event": E::NAME, "data": super::mps_events::payload_data(payload) } },
        })
    }

    /// Broadcast a typed event (`mps_events`) to every connection directly, not through the
    /// broker: no scopes, nothing persisted. The same `rpc`/`eventrecv` frame a broker event
    /// gets (a serialized `MuxEvent` omits its empty scopes, sender and persist).
    pub fn broadcast_typed<E: super::mps_events::Event>(&self, payload: &E::Payload) {
        // typed-helper: builds the event from a declared event and its payload type.
        let event = MuxEvent {
            event: E::NAME.to_string(),
            scopes: vec![],
            sender: String::new(),
            persist: 0,
            data: super::mps_events::payload_data(payload),
        };
        self.broadcast_event(&WSEventType {
            eventtype: WS_EVENT_RPC.to_string(),
            oref: String::new(),
            // typed-helper: the frame around the typed `event` above.
            data: Some(serde_json::json!({ "command": "eventrecv", "data": event })),
        });
    }

    /// Broadcast a set of related `MuxObjUpdate`s from ONE atomic backend
    /// transition as ONE `waveobj:batchedupdates` WS frame, so the frontend
    /// applies them in a single reactive flush (`updateMuxObjects`'s
    /// `batch()`), preserving the array's order.
    ///
    /// Why one frame instead of N `waveobj:update` frames: each frame is
    /// dispatched (and painted) independently by the renderer, so a
    /// `[delete tab, update workspace]` pair sent as two frames blanks the
    /// still-mounted tab a full paint before the workspace update unmounts
    /// it — the same flash class
    /// `SPEC_TAB_CLOSE_BUTTON_SELECT_FLASH_2026_08_25.md` §6 fixed at the
    /// RPC-response layer, riding in unbatched through the WS push path
    /// instead (§7). Single-update callers (blockcontroller, setmeta, the
    /// wave-obj bridge) keep emitting plain `waveobj:update` — there is
    /// nothing to batch there.
    pub fn broadcast_mux_obj_updates(&self, updates: &[super::obj::MuxObjUpdate]) {
        if updates.is_empty() {
            return;
        }
        let batch = super::obj::MuxObjBatch(updates.to_vec());
        self.broadcast_event(&Self::typed_ws_event::<super::mps_events::MuxObjBatchedUpdates>(&batch, String::new()));
    }

    /// Broadcast an event to all connected WebSocket clients on a specific lane.
    pub fn broadcast_event_lane(&self, event: &WSEventType, lane: Lane) {
        let data = match serde_json::to_value(event) {
            Ok(v) => v,
            Err(e) => {
                tracing::error!("cannot marshal event: {}", e);
                return;
            }
        };
        self.broadcast_value_lane(data, lane);
    }

    /// [`Self::broadcast_event_lane`] for an already-built wire `Value`.
    pub fn broadcast_value_lane(&self, data: serde_json::Value, lane: Lane) {
        // One clone of the whole event per connection happens here, so a big payload is copied once
        // per open connection; the site names that cost in the `srv memory` line.
        let _site = crate::backend::mem_census::sites::enter();
        let watches = self.watches.lock().unwrap();
        for (conn_id, watch) in watches.iter() {
            Self::try_send_lane(conn_id, watch, lane, data.clone());
        }
    }

    /// Non-blocking send with distinct logging for a genuinely-full lane
    /// (stalled/hidden-renderer consumer — see `PRIORITY_LANE_CAPACITY` /
    /// `BACKGROUND_LANE_CAPACITY`) vs. a closed one (connection already
    /// gone). Never blocks the caller — callers hold the `watches` lock.
    fn try_send_lane(conn_id: &str, watch: &WindowWatchData, lane: Lane, data: serde_json::Value) {
        match watch.sender(lane).try_send(data) {
            Ok(()) => watch.drops.drained(lane),
            Err(tokio::sync::mpsc::error::TrySendError::Full(dropped)) => {
                let now = agentmux_common::time::now_ms() as u64;
                if let Some(n) = watch.drops.record(lane, now) {
                    tracing::warn!(
                        "ws egress {:?} lane full for conn {} — the connection has not drained it for {}s; dropped {} events since the last warning (latest: {})",
                        lane,
                        conn_id,
                        watch.drops.full_for_ms(lane, now) / 1_000,
                        n,
                        dropped_event_name(&dropped)
                    );
                }
            }
            Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
                tracing::warn!("failed to send event to conn {}", conn_id);
            }
        }
    }

    /// Send an event to connections matching a specific tab_id.
    #[allow(dead_code)]
    pub fn send_to_tab(&self, tab_id: &str, event: &WSEventType) {
        let data = match serde_json::to_value(event) {
            Ok(v) => v,
            Err(e) => {
                tracing::error!("cannot marshal event: {}", e);
                return;
            }
        };
        let watches = self.watches.lock().unwrap();
        for (conn_id, watch) in watches.iter() {
            if watch.tab_id == tab_id {
                Self::try_send_lane(conn_id, watch, Lane::Priority, data.clone());
            }
        }
    }

    /// Get the number of active connections.
    pub fn connection_count(&self) -> usize {
        self.watches.lock().unwrap().len()
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

/// The name of a queued frame, for the log: the broker event inside an RPC `eventrecv`, else the
/// frame's own `eventtype`.
fn dropped_event_name(frame: &serde_json::Value) -> &str {
    frame["data"]["data"]["event"].as_str().or_else(|| frame["eventtype"].as_str()).unwrap_or("?")
}

/// Bridge from MPS Broker to EventBus.
/// Wraps MuxEvents as RPC eventrecv messages and broadcasts them to all WS clients.
pub struct EventBusBridge {
    event_bus: Arc<EventBus>,
}

impl EventBusBridge {
    pub fn new(event_bus: Arc<EventBus>) -> Self {
        Self { event_bus }
    }
}

impl WpsClient for EventBusBridge {
    fn send_event(&self, route_id: &str, event: MuxEvent) {
        // Perf telemetry is droppable and must never delay interactive terminal
        // I/O, so route sysinfo + per-block stats to the background lane and
        // everything else to the priority lane. This is the only place the raw
        // MuxEvent type is visible before it's wrapped as an opaque RPC
        // envelope. See SPEC_TERMINAL_INPUT_PRIORITY_OVER_SYSINFO_2026_06_16.
        let lane = match event.event.as_str() {
            EVENT_SYS_INFO | EVENT_BLOCK_STATS => Lane::Background,
            _ => Lane::Priority,
        };
        // Wrap as RPC eventrecv message (format expected by frontend).
        //
        // Serialized exactly once. This runs under the MPS broker's lock, on
        // every publish, and the payload can be a large transcript chunk;
        // building a `WSEventType` and handing it to `send_to_conn_lane`
        // serialized the payload into a `Value` and then deep-copied that
        // `Value` again. Same wire shape as `WSEventType` (empty `oref`
        // skipped) — pinned by `rpc_eventrecv_value_matches_wsevent_shape`.
        let Some(data) = rpc_eventrecv_value(&event) else {
            return;
        };
        // Route to the specific connection that subscribed. Broadcast is used
        // only for legacy callers that pass "ws-main" (none remain after the
        // per-conn-id fix), so this always takes the targeted path in practice.
        if route_id == "ws-main" {
            self.event_bus.broadcast_value_lane(data, lane);
        } else {
            self.event_bus.send_value_to_conn_lane(route_id, data, lane);
        }
    }
}

/// The `rpc`/`eventrecv` WS envelope for `event`, built with a single
/// serialization of the payload. See `EventBusBridge::send_event`.
fn rpc_eventrecv_value(event: &MuxEvent) -> Option<serde_json::Value> {
    let payload = match serde_json::to_value(event) {
        Ok(v) => v,
        Err(e) => {
            tracing::error!("cannot marshal event: {}", e);
            return None;
        }
    };
    let mut inner = serde_json::Map::new();
    inner.insert("command".to_string(), serde_json::Value::String("eventrecv".to_string()));
    inner.insert("data".to_string(), payload);
    let mut outer = serde_json::Map::new();
    outer.insert("eventtype".to_string(), serde_json::Value::String(WS_EVENT_RPC.to_string()));
    outer.insert("data".to_string(), serde_json::Value::Object(inner));
    Some(serde_json::Value::Object(outer))
}

// ====================================================================
// Tests
// ====================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::mps::EVENT_BLOCK_FILE;

    #[test]
    fn test_register_unregister() {
        let bus = EventBus::new();
        let _rx = bus.register_ws("conn-1", "tab-1");
        assert_eq!(bus.connection_count(), 1);
        assert!(bus.has_connections_for("tab-1"));
        assert!(!bus.has_connections_for("tab-2"));

        bus.unregister_ws("conn-1");
        assert_eq!(bus.connection_count(), 0);
        assert!(!bus.has_connections_for("tab-1"));
    }

    #[test]
    fn test_broadcast_event() {
        let bus = EventBus::new();
        let mut rx1 = bus.register_ws("conn-1", "tab-1");
        let mut rx2 = bus.register_ws("conn-2", "tab-2");

        let event = WSEventType {
            eventtype: WS_EVENT_RPC.to_string(),
            oref: String::new(),
            data: Some(serde_json::json!({"test": true})),
        };
        bus.broadcast_event(&event);

        // Default broadcast lands on the priority lane.
        assert!(rx1.priority.try_recv().is_ok());
        assert!(rx2.priority.try_recv().is_ok());
        assert!(rx1.background.try_recv().is_err());
    }

    #[test]
    fn test_send_to_tab() {
        let bus = EventBus::new();
        let mut rx1 = bus.register_ws("conn-1", "tab-1");
        let mut rx2 = bus.register_ws("conn-2", "tab-2");

        let event = WSEventType {
            eventtype: WS_EVENT_RPC.to_string(),
            oref: String::new(),
            data: None,
        };
        bus.send_to_tab("tab-1", &event);

        assert!(rx1.priority.try_recv().is_ok());
        assert!(rx2.priority.try_recv().is_err()); // tab-2 should not receive
    }

    /// A multi-object atomic transition must go out as ONE
    /// `waveobj:batchedupdates` frame (array payload, order preserved), not
    /// N frames — N frames repaint the renderer in N unbatched steps (the
    /// SPEC_TAB_CLOSE_BUTTON_SELECT_FLASH_2026_08_25.md §7 flash).
    #[test]
    fn test_broadcast_mux_obj_updates_single_batched_frame() {
        use crate::backend::obj::MuxObjUpdate;

        let bus = EventBus::new();
        let mut rx = bus.register_ws("conn-1", "tab-1");

        let updates = vec![
            MuxObjUpdate {
                updatetype: "update".into(),
                otype: "workspace".into(),
                oid: "ws-1".into(),
                obj: Some(serde_json::json!({"oid": "ws-1"})),
            },
            MuxObjUpdate {
                updatetype: "delete".into(),
                otype: "tab".into(),
                oid: "tab-9".into(),
                obj: None,
            },
        ];
        bus.broadcast_mux_obj_updates(&updates);

        let msg = rx.priority.try_recv().expect("one frame expected");
        assert_eq!(
            msg.get("eventtype").and_then(|v| v.as_str()),
            Some(WS_EVENT_MUX_OBJ_BATCHED_UPDATES),
        );
        let arr = msg.get("data").and_then(|d| d.as_array()).expect("array payload");
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0].get("otype").and_then(|v| v.as_str()), Some("workspace"));
        assert_eq!(arr[1].get("updatetype").and_then(|v| v.as_str()), Some("delete"));
        // Exactly one frame — nothing else queued.
        assert!(rx.priority.try_recv().is_err());

        // Empty slice → no frame at all.
        bus.broadcast_mux_obj_updates(&[]);
        assert!(rx.priority.try_recv().is_err());
    }

    #[test]
    fn test_lane_separation() {
        // A background-lane send must not land on the priority lane, and vice
        // versa — this is the core of "terminal typing has complete priority
        // over perf monitoring".
        let bus = EventBus::new();
        let mut rx = bus.register_ws("conn-1", "tab-1");

        let event = WSEventType {
            eventtype: WS_EVENT_RPC.to_string(),
            oref: String::new(),
            data: None,
        };
        bus.send_to_conn_lane("conn-1", &event, Lane::Background);
        assert!(rx.priority.try_recv().is_err()); // nothing on priority
        assert!(rx.background.try_recv().is_ok()); // telemetry on background

        bus.send_to_conn_lane("conn-1", &event, Lane::Priority);
        assert!(rx.background.try_recv().is_err()); // nothing on background
        assert!(rx.priority.try_recv().is_ok()); // interactive on priority
    }

    #[test]
    fn test_stalled_consumer_drops_instead_of_growing_unbounded() {
        // A consumer that never drains must not let the channel grow past its
        // bound — this is the memory-safety property B.2 exists for. Fill the
        // background lane (small capacity) past its cap without ever calling
        // recv(), then drain and count: the received count must be bounded
        // by the channel capacity, proving excess sends were dropped
        // (try_send Full) rather than queued without limit.
        let bus = EventBus::new();
        let mut rx = bus.register_ws("conn-1", "tab-1"); // never drained during the flood
        let event = WSEventType {
            eventtype: WS_EVENT_RPC.to_string(),
            oref: String::new(),
            data: None,
        };
        let sent = BACKGROUND_LANE_CAPACITY * 4;
        for _ in 0..sent {
            bus.send_to_conn_lane("conn-1", &event, Lane::Background);
        }
        let mut received = 0;
        while rx.background.try_recv().is_ok() {
            received += 1;
        }
        assert!(
            received <= BACKGROUND_LANE_CAPACITY,
            "received {received} events from a lane capped at {BACKGROUND_LANE_CAPACITY} — sends were not bounded"
        );
        assert!(received < sent, "no events were dropped despite flooding well past capacity");
    }

    #[test]
    fn test_bridge_routes_telemetry_to_background() {
        // EventBusBridge must demote sysinfo + blockstats to the background lane
        // and keep everything else (e.g. terminal blockfile output) on priority.
        let bus = Arc::new(EventBus::new());
        let mut rx = bus.register_ws("conn-1", "tab-1");
        let bridge = EventBusBridge::new(bus.clone());

        let telemetry = |event: &str| MuxEvent {
            event: event.to_string(),
            scopes: vec![],
            sender: String::new(),
            persist: 0,
            data: None,
        };

        bridge.send_event("conn-1", telemetry(EVENT_SYS_INFO));
        bridge.send_event("conn-1", telemetry(EVENT_BLOCK_STATS));
        assert!(rx.priority.try_recv().is_err()); // no telemetry on priority
        assert!(rx.background.try_recv().is_ok()); // sysinfo
        assert!(rx.background.try_recv().is_ok()); // blockstats

        // Terminal output (blockfile) stays on the interactive priority lane.
        bridge.send_event("conn-1", telemetry(EVENT_BLOCK_FILE));
        assert!(rx.priority.try_recv().is_ok());
        assert!(rx.background.try_recv().is_err());
    }

    #[test]
    fn test_ws_event_serialization() {
        let event = WSEventType {
            eventtype: "test".to_string(),
            oref: String::new(),
            data: Some(serde_json::json!(42)),
        };
        let json = serde_json::to_string(&event).unwrap();
        assert!(json.contains("\"eventtype\":\"test\""));
        // Empty oref should be omitted
        assert!(!json.contains("\"oref\""));
    }

    /// `send_event` now builds the wire value directly instead of going through
    /// `WSEventType`; the frontend must see byte-for-byte the same shape.
    #[test]
    fn rpc_eventrecv_value_matches_wsevent_shape() {
        let event = MuxEvent {
            event: "blockfile".to_string(),
            scopes: vec!["block:abc".to_string()],
            sender: String::new(),
            persist: 0,
            data: Some(serde_json::json!({ "data64": "aGVsbG8=", "n": 3 })),
        };
        let old = serde_json::to_value(WSEventType {
            eventtype: WS_EVENT_RPC.to_string(),
            oref: String::new(),
            data: Some(serde_json::json!({ "command": "eventrecv", "data": event })),
        })
        .unwrap();
        assert_eq!(rpc_eventrecv_value(&event).unwrap(), old);
    }

    #[test]
    fn send_event_delivers_the_eventrecv_envelope_to_the_subscribed_conn() {
        let bus = Arc::new(EventBus::new());
        let mut rx = bus.register_ws("conn-1", "tab-1");
        let bridge = EventBusBridge::new(Arc::clone(&bus));
        let event = MuxEvent {
            event: "blockfile".to_string(),
            scopes: vec![],
            sender: String::new(),
            persist: 0,
            data: Some(serde_json::json!({ "k": "v" })),
        };
        bridge.send_event("conn-1", event.clone());
        let got = rx.priority.try_recv().expect("delivered on the priority lane");
        assert_eq!(got, rpc_eventrecv_value(&event).unwrap());
        assert_eq!(got["eventtype"], "rpc");
        assert_eq!(got["data"]["command"], "eventrecv");
        assert_eq!(got["data"]["data"]["data"]["k"], "v");
    }

    fn update_frame(n: usize) -> WSEventType {
        WSEventType { eventtype: "waveobj:update".into(), oref: format!("block:{n}"), data: None }
    }

    /// A stalled window: the priority lane fills and every later event is dropped. The window
    /// must be able to learn it missed them (`take_unreported`), and the log must not carry one
    /// line per dropped event (narko logged 768 a minute).
    #[test]
    fn a_full_priority_lane_is_counted_so_the_window_can_be_told() {
        let bus = EventBus::new();
        let rx = bus.register_ws("conn-1", "tab-1"); // never drained: the consumer is stalled
        assert!(!rx.drops.has_unreported());
        let sent = PRIORITY_LANE_CAPACITY + 1_808;
        for n in 0..sent {
            bus.send_to_conn_lane("conn-1", &update_frame(n), Lane::Priority);
        }
        assert!(rx.drops.has_unreported());
        assert_eq!(rx.drops.take_unreported(), 1_808);
        assert!(!rx.drops.has_unreported(), "taking the count tells the window once");
    }

    /// Telemetry readings are replaced by the next one: dropping them must not make the window
    /// re-fetch anything.
    #[test]
    fn a_full_background_lane_is_not_a_missed_event() {
        let bus = EventBus::new();
        let rx = bus.register_ws("conn-1", "tab-1");
        for n in 0..BACKGROUND_LANE_CAPACITY + 50 {
            bus.send_to_conn_lane("conn-1", &update_frame(n), Lane::Background);
        }
        assert!(!rx.drops.has_unreported());
    }

    #[test]
    fn a_full_lane_reports_how_long_it_has_been_full() {
        let d = LaneDrops::default();
        let t0 = 1_000_000;
        assert_eq!(d.full_for_ms(Lane::Background, t0), 0);
        assert_eq!(d.record(Lane::Background, t0), Some(1));
        assert_eq!(d.full_for_ms(Lane::Background, t0 + 12_000), 12_000, "the spell's clock runs from the first drop");
        d.drained(Lane::Background);
        assert_eq!(d.full_for_ms(Lane::Background, t0 + 13_000), 0, "a send that found room ends the spell");
        // The lanes are counted apart.
        assert_eq!(d.record(Lane::Priority, t0 + 20_000), Some(1));
        assert_eq!(d.full_for_ms(Lane::Background, t0 + 21_000), 0);
        assert_eq!(d.full_for_ms(Lane::Priority, t0 + 21_000), 1_000);
    }

    #[test]
    fn drops_warn_once_per_window_and_say_how_many() {
        let d = LaneDrops::default();
        let t0 = 1_000_000;
        assert_eq!(d.record(Lane::Priority, t0), Some(1), "the first drop warns at once");
        let quiet = (1..1_808).filter_map(|i| d.record(Lane::Priority, t0 + i % 4_000)).count();
        assert_eq!(quiet, 0, "no more warns inside {DROP_WARN_EVERY_MS} ms");
        assert_eq!(d.record(Lane::Priority, t0 + DROP_WARN_EVERY_MS), Some(1_808), "then one, with the count");
        // The lanes are counted apart.
        assert_eq!(d.record(Lane::Background, t0 + 10), Some(1));
    }

    #[test]
    fn a_dropped_event_is_named_in_the_log() {
        let rpc = rpc_eventrecv_value(&MuxEvent {
            event: "agent:status".into(),
            scopes: vec![],
            sender: String::new(),
            persist: 0,
            data: None,
        })
        .unwrap();
        assert_eq!(dropped_event_name(&rpc), "agent:status");
        let raw = serde_json::to_value(update_frame(1)).unwrap();
        assert_eq!(dropped_event_name(&raw), "waveobj:update");
        assert_eq!(dropped_event_name(&serde_json::json!({})), "?");
    }
}
