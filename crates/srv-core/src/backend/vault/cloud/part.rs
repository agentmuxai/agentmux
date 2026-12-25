// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A sealed part: each of its records as a 4-byte big-endian length and the sealed bytes, in record order. A part is
//! read only when its frames agree with the record headers, one for one.

use super::wire::RecordHeader;

/// The most a part may hold.
pub const MAX_PART_BYTES: usize = 61_440;
/// The most parts a Vault may have, numbered from 0.
pub const MAX_PARTS: usize = 64;
/// The most record headers a Vault may have.
pub const MAX_RECORDS: usize = 2_000;

pub(super) const LENGTH_BYTES: usize = 4;

/// Why a Vault does not fit the cloud.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TooLarge {
    /// More records than a Vault may have.
    Records,
    /// One record does not fit in a part.
    Part,
    /// The records fill more parts than a Vault may have.
    Parts,
}

/// Which records go in which part: in record order, a part filled before the next is begun.
pub fn split<'a>(records: &[(&'a str, &'a [u8])]) -> Result<Vec<Vec<(&'a str, &'a [u8])>>, TooLarge> {
    if records.len() > MAX_RECORDS {
        return Err(TooLarge::Records);
    }
    let mut sorted = records.to_vec();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    let mut parts: Vec<Vec<(&str, &[u8])>> = Vec::new();
    let mut room = 0;
    for record in sorted {
        let framed = LENGTH_BYTES + record.1.len();
        if framed > MAX_PART_BYTES {
            return Err(TooLarge::Part);
        }
        if framed > room {
            if parts.len() == MAX_PARTS {
                return Err(TooLarge::Parts);
            }
            parts.push(Vec::new());
            room = MAX_PART_BYTES;
        }
        room -= framed;
        if let Some(part) = parts.last_mut() {
            part.push(record);
        }
    }
    Ok(parts)
}

/// One part from sealed records, given by id.
pub fn pack(records: &[(&str, &[u8])]) -> Result<Vec<u8>, TooLarge> {
    if records.len() > MAX_RECORDS {
        return Err(TooLarge::Records);
    }
    let mut sorted: Vec<&(&str, &[u8])> = records.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    let mut part = Vec::new();
    for (_, sealed) in sorted {
        if sealed.len() > MAX_PART_BYTES || part.len() + LENGTH_BYTES + sealed.len() > MAX_PART_BYTES {
            return Err(TooLarge::Part);
        }
        part.extend_from_slice(&(sealed.len() as u32).to_be_bytes());
        part.extend_from_slice(sealed);
    }
    Ok(part)
}

/// The sealed records of part `n`, each with its header. Nothing when the frames and the headers that name this part
/// differ in number or length, or bytes are left over.
pub fn unpack<'h, 'p>(part: &'p [u8], headers: &'h [RecordHeader], n: u32) -> Option<Vec<(&'h RecordHeader, &'p [u8])>> {
    if part.len() > MAX_PART_BYTES {
        return None;
    }
    let mut mine: Vec<&RecordHeader> = headers.iter().filter(|h| h.part == n).collect();
    mine.sort_by(|a, b| a.record_id.cmp(&b.record_id));
    let mut rest = part;
    let mut out = Vec::with_capacity(mine.len());
    for header in mine {
        let (length, after) = rest.split_at_checked(LENGTH_BYTES)?;
        let length = u32::from_be_bytes(length.try_into().ok()?) as usize;
        if length as u64 != header.size {
            return None;
        }
        let (sealed, after) = after.split_at_checked(length)?;
        out.push((header, sealed));
        rest = after;
    }
    rest.is_empty().then_some(out)
}
