// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The holder predicates and updates of the task queue: a live claim, or the last holder a lease
//! expiry left behind until anyone claims the task again.

use super::work_queue::HolderMatch;
use super::StoreError;

/// The holder predicates, tried in order. When the row's `claimed_by_uid`
/// and the caller's UID (`?6`) are both known, only the UID decides — a name
/// two agents share no longer lets either drive the other's item. Otherwise
/// the name (`?2`) decides, as it always has: a tokenless holder keeps
/// working. Each is its own conditional UPDATE, so each is a complete
/// authorization on its own; the second runs only when the first matched
/// nothing.
pub(super) const HOLDER_BY_UID: &str = "(claimed_by_uid <> '' AND claimed_by_uid = ?6)";
pub(super) const HOLDER_BY_NAME: &str = "((claimed_by_uid = '' OR ?6 = '') AND claimed_by = ?2)";
/// The holder a lease expiry left behind: only that agent may finish or re-claim until someone else claims.
pub(super) const EXPIRED_BY_UID: &str = "(expired_holder_uid <> '' AND expired_holder_uid = ?6)";
pub(super) const EXPIRED_BY_NAME: &str = "((expired_holder_uid = '' OR ?6 = '') AND expired_holder <> '' AND expired_holder = ?2)";

/// Run a holder-only UPDATE (`sql` renders it around a holder predicate)
/// with the UID predicate, then the name one. Every holder statement binds
/// `?1` id, `?2` the request's name, `?3` the fence and `?6` the caller's UID
/// (`''` when Unattributed).
pub(super) fn holder_update(
    conn: &rusqlite::Connection,
    sql: impl Fn(&str) -> String,
    params: &[&dyn rusqlite::ToSql],
) -> Result<Option<HolderMatch>, StoreError> {
    for (holder, how) in [
        (HOLDER_BY_UID, HolderMatch::Uid),
        (HOLDER_BY_NAME, HolderMatch::Name),
    ] {
        if conn.execute(&sql(holder), params)? > 0 {
            return Ok(Some(how));
        }
    }
    Ok(None)
}

/// Run a holder-or-last-expired-holder UPDATE: the SQL receives `(holder, expired)` predicates.
/// The expired predicate matches only when its own state list allows a lease-expired task.
pub(super) fn holder_or_expired_update(
    conn: &rusqlite::Connection,
    sql: impl Fn(&str, &str) -> String,
    params: &[&dyn rusqlite::ToSql],
) -> Result<Option<HolderMatch>, StoreError> {
    for (holder, expired, how) in [
        (HOLDER_BY_UID, EXPIRED_BY_UID, HolderMatch::Uid),
        (HOLDER_BY_NAME, EXPIRED_BY_NAME, HolderMatch::Name),
    ] {
        if conn.execute(&sql(holder, expired), params)? > 0 {
            return Ok(Some(how));
        }
    }
    Ok(None)
}
