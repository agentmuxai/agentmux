// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use serde_json::json;

const AEGIS: &str = include_str!("code_fixtures/aegis_encrypted.json");
const TWOFAS: &str = include_str!("code_fixtures/twofas_encrypted.json");
const PASSWORD: &str = "correct horse test";
const SEED: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
const OTHER: &str = "MFRGGZDFMZTWQ2LKNNWG23TPOA";

fn backup(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

#[test]
fn an_aegis_backup_opens_with_its_password_and_only_with_it() {
    let db = aegis(&backup(AEGIS), PASSWORD).unwrap();
    assert!(db.contains(SEED) && db.contains("\"entries\""));
    for wrong in ["", "wrong password", "Correct horse test", " correct horse test"] {
        assert_eq!(aegis(&backup(AEGIS), wrong).unwrap_err(), WRONG, "{wrong:?}");
    }
}

#[test]
fn a_2fas_backup_opens_with_its_password_and_only_with_it() {
    let services = twofas(&backup(TWOFAS), PASSWORD).unwrap();
    assert!(services.contains(OTHER) && services.starts_with('['));
    for wrong in ["", "wrong password", "Correct horse test"] {
        assert_eq!(twofas(&backup(TWOFAS), wrong).unwrap_err(), WRONG, "{wrong:?}");
    }
}

#[test]
fn a_damaged_backup_is_refused_whatever_is_damaged_and_never_panics() {
    let mut cases: Vec<Value> = Vec::new();
    for pointer in ["/header/params/tag", "/header/slots/0/key", "/header/slots/0/salt", "/header/slots/0/key_params/nonce"] {
        let mut v = backup(AEGIS);
        *v.pointer_mut(pointer).unwrap() = json!("00");
        cases.push(v);
    }
    let mut no_db = backup(AEGIS);
    no_db["db"] = json!("not base64 !!");
    cases.push(no_db);
    cases.push(json!({ "db": "AAAA" }));
    cases.push(json!({ "header": { "slots": [], "params": {} }, "db": "AAAA" }));
    for v in &cases {
        assert!(aegis(v, PASSWORD).is_err(), "{v}");
    }
    for sealed in ["", "onlyone", "a:b", "a:b:c:d", "!!:!!:!!", "AAAA:AAAA:AAAA"] {
        let mut v = backup(TWOFAS);
        v["servicesEncrypted"] = json!(sealed);
        assert!(twofas(&v, PASSWORD).is_err(), "{sealed:?}");
    }
    assert!(twofas(&json!({}), PASSWORD).is_err());
}

#[test]
fn a_backup_that_asks_for_more_key_stretching_than_is_spent_is_refused_before_any_is_done() {
    for (field, value) in [("n", 1u64 << 20), ("n", 1 << 30), ("r", 64), ("p", 100), ("r", 0), ("p", 0)] {
        let mut v = backup(AEGIS);
        v["header"]["slots"][0][field] = json!(value);
        assert_eq!(aegis(&v, PASSWORD).unwrap_err(), too_heavy(), "{field}={value}");
    }
    let mut odd = backup(AEGIS);
    odd["header"]["slots"][0]["n"] = json!(3000);
    assert_eq!(aegis(&odd, PASSWORD).unwrap_err(), DAMAGED, "n is a power of two");
}

#[test]
fn an_aegis_backup_with_no_password_slot_says_it_is_protected_another_way() {
    let mut v = backup(AEGIS);
    v["header"]["slots"][0]["type"] = json!(2);
    assert!(aegis(&v, PASSWORD).unwrap_err().contains("another way"));
}
