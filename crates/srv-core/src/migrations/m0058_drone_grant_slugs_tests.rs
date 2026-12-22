// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::super::m0052_drone_access::M0052DroneAccess;
use super::*;

fn rows(conn: &Connection) -> Vec<(String, String, String)> {
    let mut stmt = conn.prepare("SELECT drone_id, agent, kind FROM db_drone_access ORDER BY drone_id, agent, kind").unwrap();
    let found = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
    found.map(Result::unwrap).collect()
}

#[test]
fn a_grant_stored_under_an_agents_id_moves_to_its_slug() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("shared.db");
    drop(Connection::open(&shared).unwrap());
    let ctx = MigrationContext {
        home: dir.path().to_path_buf(),
        data_dir: dir.path().to_path_buf(),
        shared_store_path: shared.clone(),
        channel_store_path: dir.path().join("objects.db"),
    };
    M0052DroneAccess.up(&ctx).unwrap();
    let conn = Connection::open(&shared).unwrap();
    for (drone, agent, kind) in [
        ("d1", "uuid-1", "granted"),
        ("d2", "uuid-1", "granted"),
        ("d2", "opaz", "granted"),
        ("d3", "korp", "granted"),
        ("d4", "uuid-gone", "granted"),
        ("d5", "uuid-1", "approved:abc"),
        ("d6", "kit", "granted"),
    ] {
        conn.execute("INSERT INTO db_drone_access (drone_id, agent, kind, set_at, set_by) VALUES (?1, ?2, ?3, 1, 'operator')", params![drone, agent, kind]).unwrap();
    }

    // `korp`'s id is its slug: nothing to move, and its grant stays.
    // An older agent's id is `Kit`, which is another agent's slug: the grant under `kit` is that other agent's.
    let pair = |id: &str, slug: &str| (id.to_string(), slug.to_string());
    let agents = [pair("UUID-1", "Opaz"), pair("korp", "korp"), pair("Kit", "kit-old"), pair("uuid-2", "kit")];
    convert(&conn, &agents).unwrap();

    let row = |d: &str, a: &str, k: &str| (d.to_string(), a.to_string(), k.to_string());
    assert_eq!(
        rows(&conn),
        [
            row("d1", "opaz", "granted"),
            row("d2", "opaz", "granted"),
            row("d3", "korp", "granted"),
            row("d4", "uuid-gone", "granted"),
            row("d5", "uuid-1", "approved:abc"),
            row("d6", "kit", "granted"),
        ]
    );
}
