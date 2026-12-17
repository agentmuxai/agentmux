// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Agent definitions and Global Memory.

use rusqlite::types::Value;
use rusqlite::Connection;

use super::rows::{atomically, insert, missing_rows, record_import, table_cols, Row};
use super::{Options, Plan, Report};

/// Columns of an agent definition that name a launch or a cloud identity, not the definition: they start empty here.
const AGENT_STATE_COLUMNS: &[&str] = &["last_block_id", "session_id", "status", "agent_bus_id", "container_name"];
const AGENT_STATE_NUMBERS: &[&str] = &["started_at", "ended_at"];

/// Definitions the destination does not have. A channel's own built-in agents are made by that channel and are not copied.
pub(super) fn copy_agents(plan: &Plan, opts: &Options, report: &mut Report) {
    let (Some(src), Some(dst)) = (plan.src.objects, plan.dst.objects) else {
        report.notes.push("agents: one side has no agent database to read or write".to_string());
        return;
    };
    let (rows, present) = missing_rows(src, dst, "db_agents", &["id"], "COALESCE(is_seeded, 0) = 0");
    report.agents_present += present;
    for mut row in rows {
        let label = row.text("name");
        for c in AGENT_STATE_COLUMNS {
            row.set(c, Value::Text(String::new()));
        }
        for c in AGENT_STATE_NUMBERS {
            row.set(c, Value::Integer(0));
        }
        let id = row.text("id");
        let done = opts.dry_run
            || atomically(dst, || {
                insert(dst, "db_agents", &row).map_err(|e| e.to_string())?;
                record_import(dst, "agent", &id, plan.from, plan.now_ms)
            })
            .is_ok();
        if done {
            report.agents_copied.push(label);
        } else {
            report.notes.push(format!("agent {label}: the destination refused the row (its name or slug may be taken)"));
        }
    }
    if !opts.dry_run {
        copy_links(plan, report);
    }
}

/// Which accounts an agent signs in with, for the agents and accounts both now present in the destination.
fn copy_links(plan: &Plan, report: &mut Report) {
    for (src, dst) in [(plan.src.store, plan.dst.store), (plan.src.identity, plan.dst.identity)] {
        let (Some(src), Some(dst)) = (src, dst) else { continue };
        let (rows, _) = missing_rows(src, dst, "db_agent_identity_links", &["agent_id", "provider"], "1 = 1");
        for row in rows {
            let usable = account_exists(dst, &row.text("account_id")) && imported_agent(plan, &row.text("agent_id"));
            if usable && insert(dst, "db_agent_identity_links", &row).is_err() {
                report.notes.push("an agent's account link was refused by the destination".to_string());
            }
        }
    }
}

fn account_exists(dst: &Connection, id: &str) -> bool {
    dst.query_row("SELECT 1 FROM db_accounts WHERE id = ?1", [id], |_| Ok(())).is_ok()
}

/// Whether this import made the agent (a link is copied only for an agent it copied).
fn imported_agent(plan: &Plan, agent_id: &str) -> bool {
    [plan.dst.objects, plan.dst.store, plan.dst.identity].into_iter().flatten().any(|c| {
        c.query_row(
            "SELECT 1 FROM db_channel_imports WHERE kind = 'agent' AND row_id = ?1 AND from_channel = ?2",
            rusqlite::params![agent_id, plan.from],
            |_| Ok(()),
        )
        .is_ok()
    })
}

/// Global Memory entries (and their versions) and agents' native memory, as the destination lacks them.
pub(super) fn copy_memory(plan: &Plan, opts: &Options, report: &mut Report) {
    for (src, dst) in [(plan.src.store, plan.dst.store), (plan.src.identity, plan.dst.identity)] {
        let (Some(src), Some(dst)) = (src, dst) else { continue };
        let has_system = table_cols(src, "db_bundles").iter().any(|c| c == "is_system");
        let filter = if has_system { "is_global = 1 AND COALESCE(is_system, 0) = 0" } else { "is_global = 1" };
        let (bundles, present) = missing_rows(src, dst, "db_bundles", &["id"], filter);
        report.memory_present += present;
        for row in bundles {
            let id = row.text("id");
            if copy_with_versions(plan, opts, (src, dst), "db_bundles", &row, ("db_bundle_versions", "bundle_id", id.as_str())) {
                report.memory_copied += 1;
            }
        }
        let (native, present) = missing_rows(src, dst, "db_agent_native_memory", &["agent_id", "filename"], "1 = 1");
        report.memory_present += present;
        for row in native {
            let (agent, file) = (row.text("agent_id"), row.text("filename"));
            if copy_native(plan, opts, (src, dst), &row, &agent, &file) {
                report.memory_copied += 1;
            }
        }
    }
}

fn copy_with_versions(plan: &Plan, opts: &Options, (src, dst): (&Connection, &Connection), table: &str, row: &Row, versions: (&str, &str, &str)) -> bool {
    if opts.dry_run {
        return true;
    }
    let (vt, vcol, id) = versions;
    atomically(dst, || {
        insert(dst, table, row).map_err(|e| e.to_string())?;
        let (vrows, _) = missing_rows(src, dst, vt, &["id"], &format!("{vcol} = '{}'", id.replace('\'', "''")));
        for v in &vrows {
            insert(dst, vt, v).map_err(|e| e.to_string())?;
        }
        record_import(dst, "memory", id, plan.from, plan.now_ms)
    })
    .is_ok()
}

fn copy_native(plan: &Plan, opts: &Options, (src, dst): (&Connection, &Connection), row: &Row, agent: &str, file: &str) -> bool {
    if opts.dry_run {
        return true;
    }
    atomically(dst, || {
        insert(dst, "db_agent_native_memory", row).map_err(|e| e.to_string())?;
        let q = |s: &str| s.replace('\'', "''");
        let filter = format!("agent_id = '{}' AND filename = '{}'", q(agent), q(file));
        let (vrows, _) = missing_rows(src, dst, "db_agent_native_memory_versions", &["id"], &filter);
        for v in &vrows {
            insert(dst, "db_agent_native_memory_versions", v).map_err(|e| e.to_string())?;
        }
        record_import(dst, "native-memory", &format!("{agent}/{file}"), plan.from, plan.now_ms)
    })
    .is_ok()
}
