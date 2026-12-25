// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One agent's sessions from its record, for the History pane
//! (`history.agent_sessions`).

use super::record::ZonePart;
use super::HistoryService;
use crate::backend::rpc_types::HistorySessionPart;

impl HistoryService {
    /// A read-only handle to the agents' condensed record, for a pass that reads what was said (`memory::dream_record`).
    pub fn record_handle(&self) -> crate::backend::memory::dream_record::RecordHandle<'_> {
        crate::backend::memory::dream_record::RecordHandle::new(&self.records)
    }

    /// Agent `uid`'s sessions as its record holds them (the History
    /// pane, `history.agent_sessions`), most recent first. The first read
    /// of a zone scans it; later reads only what was appended.
    pub fn agent_sessions(&self, uid: &str) -> crate::backend::rpc_types::HistoryAgentSessions {
        let (sessions, problems) = self.records.sessions_of(uid);
        let sessions = sessions
            .into_iter()
            .filter(|s| !s.ranges.is_empty())
            .map(|s| crate::backend::rpc_types::HistorySession {
                bytes: s.ranges.iter().map(|(_, from, to)| (to - from).max(0) as u64).sum(),
                archived: s.ranges.iter().all(|(zone, _, _)| zone.contains(":archive:")),
                zone: s.ranges.last().map(|(zone, _, _)| zone.clone()).unwrap_or_default(),
                end_byte: s.ranges.last().map(|(_, _, end)| (*end).max(0) as u64).unwrap_or(0),
                conversations: s.parts.into_iter().map(conversation_part).collect(),
                session_id: s.session_id,
                cwd: s.cwd.unwrap_or_default(),
                first_ms: s.first_ms.max(0) as u64,
                last_ms: s.last_ms.max(0) as u64,
            })
            .collect();
        crate::backend::rpc_types::HistoryAgentSessions { sessions, problems }
    }

    /// Where a Memory → History entry's inclusive message range ends in the
    /// record, as the Agent History view's position: the archive holding its
    /// last message (empty for the current conversation) and the byte just
    /// past it. `None` when the session or either position is not in the record.
    pub fn entry_location(
        &self,
        uid: &str,
        session_id: &str,
        first_pos: u32,
        last_pos: u32,
    ) -> Result<Option<crate::backend::rpc_types::HistoryEntryLocation>, String> {
        let found = self
            .records
            .locate_messages(uid, session_id, first_pos, last_pos)
            .map_err(|e| format!("history.entry_location: {e}"))?;
        Ok(found.map(|range| crate::backend::rpc_types::HistoryEntryLocation {
            zone: if range.zone.ends_with(":current") { String::new() } else { range.zone },
            at_byte: range.end,
        }))
    }
}

fn conversation_part(part: ZonePart) -> HistorySessionPart {
    HistorySessionPart {
        zone: part.zone,
        end_byte: part.end.max(0) as u64,
        first_ms: part.first_ms.max(0) as u64,
        last_ms: part.last_ms.max(0) as u64,
    }
}

#[cfg(test)]
mod tests {
    use super::super::record::fixtures::{append, assistant, init, stamp, store, zone, UID};
    use super::super::record::AgentRecords;
    use super::super::SessionIndex;
    use super::*;

    fn part(zone: &str, end_byte: usize, first_ms: u64, last_ms: u64) -> HistorySessionPart {
        HistorySessionPart { zone: zone.to_string(), end_byte: end_byte as u64, first_ms, last_ms }
    }

    /// A provider can keep a session's id over "New conversation": each
    /// conversation then names the session, with its own end and times.
    #[test]
    fn a_session_is_in_every_conversation_that_holds_lines_of_it() {
        let fs = store();
        let archive = format!("agent:{UID}:archive:1790000000000");
        let old = [init("kept", "/w"), assistant("other", "aside"), assistant("kept", "archived answer")];
        let ends: Vec<usize> = old
            .iter()
            .scan(0, |at, line| {
                *at += line.len() + 1;
                Some(*at)
            })
            .collect();
        append(&fs, &archive, &old);
        stamp(&fs, &archive, 0, 1_000);
        stamp(&fs, &archive, ends[0] as u64, 2_000);
        stamp(&fs, &archive, ends[1] as u64, 3_000);
        let now = [assistant("kept", "current answer")];
        append(&fs, &zone(), &now);
        stamp(&fs, &zone(), 0, 9_000);
        let index = SessionIndex::with_isolated_roots(vec![], vec![]);
        let service = HistoryService::from_index_and_records(index, AgentRecords::new(Some(fs)));

        let answer = service.agent_sessions(UID);
        assert!(answer.problems.is_empty(), "{:?}", answer.problems);
        assert_eq!(answer.sessions.len(), 2, "still one row for each session");
        let session = |id: &str| answer.sessions.iter().find(|s| s.session_id == id).unwrap();

        let kept = session("kept");
        assert_eq!(
            kept.conversations,
            vec![part(&archive, ends[2], 1_000, 3_000), part(&zone(), now[0].len() + 1, 9_000, 9_000)],
            "one for each conversation, however many runs it has there"
        );
        assert_eq!((kept.zone.clone(), kept.end_byte), (zone(), now[0].len() as u64 + 1), "its last lines");
        assert_eq!((kept.first_ms, kept.last_ms, kept.archived), (1_000, 9_000, false));
        assert_eq!(session("other").conversations, vec![part(&archive, ends[1], 2_000, 2_000)]);
    }
}
