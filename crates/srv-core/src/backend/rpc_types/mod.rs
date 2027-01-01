#![allow(dead_code)]
// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! RPC wire format types: Rust equivalents of Go structs from
//! pkg/wshutil/wshrpc.go and pkg/wshrpc/wshrpctypes.go.
//!
//! Split into domain submodules; every symbol is re-exported here so all
//! existing `use crate::backend::rpc_types::*` and named-import call sites
//! keep working unchanged.

use serde::{Deserialize, Serialize};

pub mod agent;
pub mod attachments;
pub mod blockstats;
pub mod build_slot;
pub mod browser_grants;
pub mod install_card;
pub mod pins;
pub mod contacts;
pub mod service_asks;
pub mod shells;
pub mod block;
pub mod commands;
pub mod editor;
pub mod editor_read;
pub mod fleet;
pub mod fs;
pub mod gpu;
pub mod history;
pub mod audit;
pub mod identity;
pub mod lsp;
pub mod instance;
pub mod bundle;
pub mod bundle_import;
pub mod dreams;
pub mod lan_firewall;
pub mod native_memory;
pub mod notifications;
pub mod mcp;
pub mod message_states;
pub mod layout;
pub mod misc;
pub mod muxbus_delivery;
pub mod agent_quit;
pub mod client_terms;
pub mod folder_overlap;
pub mod presence;
pub mod lan_computers;
pub mod remote_panes;
pub mod remotes;
pub mod session;
pub mod skill;
pub mod slug_migration;
pub mod tmux;
pub mod toolchain;
pub mod tower;
pub mod viewer;
pub mod away;
pub mod workspace_import;
pub mod input_history;
pub mod websocket;
pub mod widget;
#[cfg(test)]
mod optional_fields_tests;

pub use agent::*;
pub use attachments::*;
pub use blockstats::*;
pub use build_slot::*;
pub use browser_grants::*;
pub use install_card::*;
pub use pins::*;
pub use contacts::*;
pub use service_asks::*;
pub use shells::*;
pub use block::*;
pub use commands::*;
pub use editor::*;
pub use editor_read::*;
pub use fleet::*;
pub use fs::*;
pub use gpu::*;
pub use history::*;
pub use audit::*;
pub use identity::*;
pub use layout::*;
pub use lsp::*;
pub use instance::*;
pub use bundle::*;
pub use bundle_import::*;
pub use dreams::*;
pub use lan_firewall::*;
pub use native_memory::*;
pub use notifications::*;
pub use mcp::*;
pub use message_states::*;
pub use misc::*;
pub use muxbus_delivery::*;
pub use agent_quit::*;
pub use client_terms::*;
pub use folder_overlap::*;
pub use presence::*;
pub use remotes::*;
pub use session::*;
pub use skill::*;
pub use slug_migration::*;
pub use tmux::*;
pub use toolchain::*;
pub use lan_computers::*;
pub use remote_panes::*;
pub use tower::*;
pub use viewer::*;
pub use away::*;
pub use workspace_import::*;
pub use input_history::*;
pub use websocket::*;
pub use widget::*;

// ---- RpcMessage wire format ----

/// Matches Go's `wshutil.RpcMessage` from pkg/wshutil/wshrpc.go.
/// This is the on-the-wire JSON envelope for all RPC communication.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RpcMessage {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub command: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reqid: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub resid: String,
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub timeout: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub route: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub authtoken: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cont: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cancel: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub datatype: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

impl RpcMessage {
    /// Validates the packet structure. Matches Go's `RpcMessage.Validate()`.
    pub fn validate(&self) -> Result<(), String> {
        if !self.reqid.is_empty() && !self.resid.is_empty() {
            return Err("request packets may not have both reqid and resid set".into());
        }
        if self.cancel {
            if !self.command.is_empty() {
                return Err("cancel packets may not have command set".into());
            }
            if self.reqid.is_empty() && self.resid.is_empty() {
                return Err("cancel packets must have reqid or resid set".into());
            }
            if self.data.is_some() {
                return Err("cancel packets may not have data set".into());
            }
            return Ok(());
        }
        if !self.command.is_empty() {
            if !self.resid.is_empty() {
                return Err("command packets may not have resid set".into());
            }
            if !self.error.is_empty() {
                return Err("command packets may not have error set".into());
            }
            if !self.datatype.is_empty() {
                return Err("command packets may not have datatype set".into());
            }
            return Ok(());
        }
        if !self.reqid.is_empty() {
            if self.resid.is_empty() {
                return Err("request packets must have resid set".into());
            }
            if self.timeout != 0 {
                return Err("non-command request packets may not have timeout set".into());
            }
            return Ok(());
        }
        if !self.resid.is_empty() {
            if !self.command.is_empty() {
                return Err("response packets may not have command set".into());
            }
            if self.reqid.is_empty() {
                return Err("response packets must have reqid set".into());
            }
            if self.timeout != 0 {
                return Err("response packets may not have timeout set".into());
            }
            return Ok(());
        }
        Err("invalid packet: must have command, reqid, or resid set".into())
    }
}

// ---- Shared helper functions ----

pub(crate) fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}

pub(crate) fn is_zero_usize(v: &usize) -> bool {
    *v == 0
}

// ====================================================================
// Tests
// ====================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::oref::ORef;
    use crate::backend::obj::MetaMapType;

    #[test]
    fn test_rpc_message_command_roundtrip() {
        let msg = RpcMessage {
            command: "getmeta".to_string(),
            reqid: "req-123".to_string(),
            timeout: 5000,
            data: Some(serde_json::json!({"oref": "block:abc-123"})),
            ..Default::default()
        };
        let json = serde_json::to_string(&msg).unwrap();
        let parsed: RpcMessage = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.command, "getmeta");
        assert_eq!(parsed.reqid, "req-123");
        assert_eq!(parsed.timeout, 5000);
        assert!(parsed.data.is_some());
    }

    #[test]
    fn test_rpc_message_response_roundtrip() {
        let msg = RpcMessage {
            reqid: "req-123".to_string(),
            resid: "res-456".to_string(),
            data: Some(serde_json::json!({"view": "term"})),
            ..Default::default()
        };
        let json = serde_json::to_string(&msg).unwrap();
        let parsed: RpcMessage = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.reqid, "req-123");
        assert_eq!(parsed.resid, "res-456");
    }

    #[test]
    fn test_rpc_message_empty_fields_omitted() {
        let msg = RpcMessage {
            command: "test".to_string(),
            ..Default::default()
        };
        let json = serde_json::to_string(&msg).unwrap();
        assert!(!json.contains("reqid"));
        assert!(!json.contains("resid"));
        assert!(!json.contains("timeout"));
        assert!(!json.contains("cont"));
        assert!(!json.contains("cancel"));
    }

    #[test]
    fn test_rpc_message_validate_command() {
        let msg = RpcMessage {
            command: "getmeta".to_string(),
            ..Default::default()
        };
        assert!(msg.validate().is_ok());
    }

    #[test]
    fn test_rpc_message_validate_cancel() {
        let msg = RpcMessage {
            cancel: true,
            reqid: "req-1".to_string(),
            ..Default::default()
        };
        assert!(msg.validate().is_ok());

        // cancel without reqid or resid
        let bad = RpcMessage {
            cancel: true,
            ..Default::default()
        };
        assert!(bad.validate().is_err());
    }

    #[test]
    fn test_rpc_message_validate_empty() {
        let msg = RpcMessage::default();
        assert!(msg.validate().is_err());
    }

    #[test]
    fn test_rpc_message_validate_both_ids() {
        let msg = RpcMessage {
            reqid: "a".to_string(),
            resid: "b".to_string(),
            ..Default::default()
        };
        assert!(msg.validate().is_err());
    }

    #[test]
    fn test_command_get_meta_data() {
        let data = CommandGetMetaData {
            oref: ORef::new("block", "550e8400-e29b-41d4-a716-446655440000"),
        };
        let json = serde_json::to_string(&data).unwrap();
        let parsed: CommandGetMetaData = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.oref.otype, "block");
    }

    #[test]
    fn test_command_set_meta_data() {
        let mut meta = MetaMapType::new();
        meta.insert("view".into(), serde_json::json!("term"));

        let data = CommandSetMetaData {
            oref: ORef::new("block", "550e8400-e29b-41d4-a716-446655440000"),
            meta,
        };
        let json = serde_json::to_string(&data).unwrap();
        let parsed: CommandSetMetaData = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.meta["view"], "term");
    }

    #[test]
    fn test_wire_compat_go_rpc_message() {
        // Simulated Go-produced JSON
        let go_json = r#"{"command":"getmeta","reqid":"abc","timeout":5000,"data":{"oref":"block:123"}}"#;
        let msg: RpcMessage = serde_json::from_str(go_json).unwrap();
        assert_eq!(msg.command, "getmeta");
        assert_eq!(msg.reqid, "abc");
        assert_eq!(msg.timeout, 5000);
    }

    #[test]
    fn test_rpc_context_roundtrip() {
        let ctx = RpcContext {
            client_type: "connserver".to_string(),
            blockid: "blk-1".to_string(),
            tabid: "tab-1".to_string(),
            conn: "local".to_string(),
            agent_id: String::new(),
            operator_proven: true,
            ..Default::default()
        };
        let json = serde_json::to_string(&ctx).unwrap();
        assert!(json.contains(r#""ctype":"connserver""#));
        let parsed: RpcContext = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.client_type, "connserver");
        // The operator's proof never travels on the wire, in either direction.
        assert!(!json.contains("operator_proven"), "{json}");
        assert!(!parsed.operator_proven);
        let claimed: RpcContext = serde_json::from_str(r#"{"operator_proven":true}"#).unwrap();
        assert!(!claimed.operator_proven);
        assert!(claimed.operator_only("x").is_err());
    }

    #[test]
    fn test_all_command_constants_non_empty() {
        // Verify all command constants are non-empty strings
        let commands = [
            COMMAND_ROUTE_ANNOUNCE,
            COMMAND_ROUTE_UNANNOUNCE,
            COMMAND_GET_META,
            COMMAND_SET_META,
            COMMAND_CONTROLLER_INPUT,
            COMMAND_CONTROLLER_RESYNC,
            COMMAND_EVENT_SUB,
            COMMAND_EVENT_UNSUB,
        ];
        for cmd in &commands {
            assert!(!cmd.is_empty(), "command constant should not be empty");
        }
    }

    #[test]
    fn test_file_info_roundtrip() {
        let info = FileInfo {
            path: "/home/user/test.txt".to_string(),
            name: "test.txt".to_string(),
            size: 1024,
            isdir: false,
            mimetype: "text/plain".to_string(),
            ..Default::default()
        };
        let json = serde_json::to_string(&info).unwrap();
        let parsed: FileInfo = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.path, "/home/user/test.txt");
        assert_eq!(parsed.size, 1024);
    }

    #[test]
    fn test_conn_status_roundtrip() {
        let status = ConnStatus {
            status: "connected".to_string(),
            connection: "ssh:myhost".to_string(),
            connected: true,
            ..Default::default()
        };
        let json = serde_json::to_string(&status).unwrap();
        let parsed: ConnStatus = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.status, "connected");
        assert!(parsed.connected);
    }

    #[test]
    fn test_mux_info_data_roundtrip() {
        let info = MuxInfoData {
            version: "0.12.15".to_string(),
            clientid: "client-123".to_string(),
            ..Default::default()
        };
        let json = serde_json::to_string(&info).unwrap();
        let parsed: MuxInfoData = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.version, "0.12.15");
    }

    #[test]
    fn test_create_block_data_wire_compat() {
        let go_json = r#"{"tabid":"tab-1","blockdef":{"view":"term"},"magnified":true}"#;
        let parsed: CommandCreateBlockData = serde_json::from_str(go_json).unwrap();
        assert_eq!(parsed.tabid, "tab-1");
        assert!(parsed.magnified);
        assert!(parsed.blockdef.is_some());
    }
}
