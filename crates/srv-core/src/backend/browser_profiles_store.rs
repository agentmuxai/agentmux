// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Named browser profiles: the list of them, in `shared_dir`
//! (`~/.agentmux/shared/browser-profiles.json`), like the bookmarks
//! (docs/specs/SPEC_BROWSER_PANE_PROFILES_MENU_2026_10_09.md §3, §6). A
//! profile's cookie jar is a disk-backed CEF profile the host keeps at
//! `<cef-cache>/profile-<id>`; this file only names and colours them.
//! "Personal" (the shared jar every tab had before profiles) isn't listed:
//! it always exists and can't be deleted.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::backend::palette::farthest_free_slot;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct BrowserProfile {
    /// Stable id, `[a-z0-9-]`, used in `browser:identity` (`profile:<id>`)
    /// and the host's profile folder. Never reused.
    pub id: String,
    pub name: String,
    /// `#rrggbb`: the profile's colour on its button and tabs.
    pub color: String,
    #[serde(default)]
    #[ts(type = "number")]
    pub created_at: i64,
    /// "Agents may use it" (Settings → Browser): an agent's `OpenBrowser` may browse as
    /// it. Off until the user switches it on.
    #[serde(default)]
    pub agents_allowed: bool,
    /// The agent (its id) this profile is the own browsing profile of: made by srv the first
    /// time that agent opens a browser, never by the user. `None` for the user's profiles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub owner_agent: Option<String>,
}

const PROFILES_FILE_NAME: &str = "browser-profiles.json";
pub const MAX_PROFILES: usize = 20;
pub const MAX_NAME_CHARS: usize = 40;

pub fn profiles_file_path() -> Option<PathBuf> {
    crate::registry::shared_guard::state_dir().map(|dir| dir.join(PROFILES_FILE_NAME))
}

/// The list. A missing file is "no profiles yet"; a present but empty or
/// unparseable one is an error, not an empty list that would look like the
/// profiles vanished (this writes through a rename, so it never leaves one).
pub fn read_profiles(path: &Path) -> Result<Vec<BrowserProfile>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let content = std::fs::read_to_string(path).map_err(|e| format!("read browser profiles: {e}"))?;
    if content.trim().is_empty() {
        return Err("read browser profiles: the file is empty".to_string());
    }
    serde_json::from_str(&content).map_err(|e| format!("parse browser profiles: {e}"))
}

/// Replace the list, through a temp file and a rename, so a crash never
/// leaves a half-written file.
pub fn write_profiles(path: &Path, profiles: &[BrowserProfile]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("mkdir: {e}"))?;
    }
    // A field a newer AgentMux put on a profile is carried over from the file as it is now, not dropped by this save.
    let mut list = serde_json::to_value(profiles).map_err(|e| format!("serialize browser profiles: {e}"))?;
    if let Some(old) = super::json_keep::read_old(path) {
        super::json_keep::carry_unknown_keys_in_list(&old, &mut list, "id", &["id", "name", "color", "created_at", "agents_allowed", "owner_agent"]);
    }
    let json = serde_json::to_string_pretty(&list).map_err(|e| format!("serialize browser profiles: {e}"))?;
    let tmp = path.with_file_name(format!(".{PROFILES_FILE_NAME}.{}.tmp", uuid::Uuid::new_v4()));
    std::fs::write(&tmp, &json).map_err(|e| format!("write browser profiles: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("rename browser profiles: {e}")
    })
}

/// Is `id` a well-formed profile id?
pub fn is_profile_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

fn check_name(profiles: &[BrowserProfile], name: &str, except: Option<&str>) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("a profile needs a name".to_string());
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(format!("a profile's name is at most {MAX_NAME_CHARS} characters"));
    }
    if ["personal", "incognito"].contains(&name.to_lowercase().as_str()) {
        return Err(format!("{name:?} is taken: pick another name"));
    }
    if profiles.iter().any(|p| p.owner_agent.is_none() && Some(p.id.as_str()) != except && p.name.eq_ignore_ascii_case(name)) {
        return Err(format!("there is already a profile called {name:?}"));
    }
    Ok(name.to_string())
}

fn check_color(color: &str) -> Result<String, String> {
    let c = color.trim().to_lowercase();
    let hex = c.strip_prefix('#').unwrap_or("");
    if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(c)
    } else {
        Err(format!("{color:?} isn't a colour (#rrggbb)"))
    }
}

/// A new profile added to `profiles`: a fresh id, a checked name, and the
/// given colour or the shared palette's hue farthest from the ones in use
/// (`palette::farthest_free_slot`), so a deleted profile's colour is reused
/// and nothing repeats until all 12 hues are taken. Black and White are never
/// given: they are only ever someone's own choice.
pub fn add(
    profiles: &mut Vec<BrowserProfile>,
    name: &str,
    color: Option<&str>,
    now_ms: i64,
) -> Result<BrowserProfile, String> {
    if profiles.iter().filter(|p| p.owner_agent.is_none()).count() >= MAX_PROFILES {
        return Err(format!("at most {MAX_PROFILES} profiles"));
    }
    let name = check_name(profiles, name, None)?;
    let color = match color {
        Some(c) => check_color(c)?,
        None => farthest_free_slot(profiles.iter().map(|p| p.color.as_str())).hex.clone(),
    };
    let id = format!("p-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
    let profile = BrowserProfile { id, name, color, created_at: now_ms, agents_allowed: false, owner_agent: None };
    profiles.push(profile.clone());
    Ok(profile)
}

/// The id of the own profile of the agent `owner` (its uid, which a rename keeps): `agent-`, a readable part of
/// it, and a hash of all of it, so two owners never share an id however alike their names, in the characters a
/// profile id has.
pub fn agent_profile_id(owner: &str) -> String {
    let readable: String = owner.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).take(40).collect();
    // FNV-1a, 32 bits: fixed for good, unlike the standard hasher.
    let hash = owner.bytes().fold(0x811c_9dc5_u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
    format!("agent-{readable}-{hash:08x}")
}

/// Agent `owner`'s own profile in `profiles`, made if it has none, its name kept to the
/// agent's current `name` (so a rename shows and the data stays). Whether the list
/// changed is the second part.
pub fn ensure_agent_profile(profiles: &mut Vec<BrowserProfile>, owner: &str, name: &str, now_ms: i64) -> (BrowserProfile, bool) {
    let name: String = name.trim().chars().take(MAX_NAME_CHARS).collect();
    if let Some(p) = profiles.iter_mut().find(|p| p.owner_agent.as_deref() == Some(owner)) {
        let changed = p.name != name;
        p.name = name;
        return (p.clone(), changed);
    }
    let color = farthest_free_slot(profiles.iter().map(|p| p.color.as_str())).hex.clone();
    let mut id = agent_profile_id(owner);
    while profiles.iter().any(|p| p.id == id) {
        id.push('x');
    }
    let profile = BrowserProfile { id, name, color, created_at: now_ms, agents_allowed: false, owner_agent: Some(owner.to_string()) };
    profiles.push(profile.clone());
    (profile, true)
}

/// Rename or recolour profile `id`.
pub fn update(
    profiles: &mut [BrowserProfile],
    id: &str,
    name: Option<&str>,
    color: Option<&str>,
    agents_allowed: Option<bool>,
) -> Result<(), String> {
    let name = name.map(|n| check_name(profiles, n, Some(id))).transpose()?;
    let color = color.map(check_color).transpose()?;
    let p = profiles.iter_mut().find(|p| p.id == id).ok_or_else(|| format!("no profile {id:?}"))?;
    if let Some(n) = name {
        p.name = n;
    }
    if let Some(c) = color {
        p.color = c;
    }
    if let Some(a) = agents_allowed {
        p.agents_allowed = a;
    }
    Ok(())
}

/// Remove profile `id`. Its tabs and its jar are the caller's to close.
pub fn remove(profiles: &mut Vec<BrowserProfile>, id: &str) -> Result<(), String> {
    let before = profiles.len();
    profiles.retain(|p| p.id != id);
    if profiles.len() == before {
        return Err(format!("no profile {id:?}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::palette::slots;

    #[test]
    fn profiles_are_added_named_and_coloured() {
        let mut ps = Vec::new();
        let work = add(&mut ps, "  Work ", None, 1).unwrap();
        assert_eq!(work.name, "Work");
        assert_eq!(work.color, slots()[0].hex);
        assert!(is_profile_id(&work.id));
        let client = add(&mut ps, "Client X", Some("#ABCDEF"), 2).unwrap();
        assert_eq!(client.color, "#abcdef");
        assert_ne!(work.id, client.id);
    }

    #[test]
    fn a_new_profile_never_repeats_a_colour_in_use_even_after_a_delete() {
        let mut ps = Vec::new();
        for name in ["A", "B", "C", "D"] {
            add(&mut ps, name, None, 1).unwrap();
        }
        let gone = ps.remove(1);
        let fresh = add(&mut ps, "E", None, 2).unwrap();
        assert!(ps.iter().filter(|p| p.id != fresh.id).all(|p| p.color != fresh.color));
        // The freed colour is not necessarily the one taken, but it is a palette slot.
        assert!(slots().iter().any(|s| s.hex == fresh.color), "{} (freed {})", fresh.color, gone.color);
    }

    #[test]
    fn bad_names_and_colours_are_refused() {
        let mut ps = Vec::new();
        add(&mut ps, "Work", None, 1).unwrap();
        for bad in ["", "   ", "work", "Personal", "incognito", &"x".repeat(MAX_NAME_CHARS + 1)] {
            assert!(add(&mut ps, bad, None, 2).is_err(), "{bad:?}");
        }
        assert!(add(&mut ps, "Home", Some("blue"), 2).is_err());
        assert!(add(&mut ps, "Home", Some("#12345"), 2).is_err());
    }

    #[test]
    fn renaming_keeps_its_own_name_free_and_others_taken() {
        let mut ps = Vec::new();
        let a = add(&mut ps, "A", None, 1).unwrap();
        add(&mut ps, "B", None, 1).unwrap();
        update(&mut ps, &a.id, Some("a"), None, None).unwrap();
        assert!(update(&mut ps, &a.id, Some("B"), None, None).is_err());
        update(&mut ps, &a.id, None, Some("#000000"), None).unwrap();
        assert_eq!(ps[0].color, "#000000");
        assert!(update(&mut ps, "p-none", Some("C"), None, None).is_err());
    }

    #[test]
    fn removing_and_the_cap() {
        let mut ps = Vec::new();
        for i in 0..MAX_PROFILES {
            add(&mut ps, &format!("P{i}"), None, 1).unwrap();
        }
        assert!(add(&mut ps, "One more", None, 1).is_err());
        let id = ps[0].id.clone();
        remove(&mut ps, &id).unwrap();
        assert!(remove(&mut ps, &id).is_err());
        assert_eq!(ps.len(), MAX_PROFILES - 1);
    }

    #[test]
    fn the_file_round_trips_and_a_missing_one_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(PROFILES_FILE_NAME);
        assert!(read_profiles(&path).unwrap().is_empty());
        let mut ps = Vec::new();
        add(&mut ps, "Work", None, 5).unwrap();
        write_profiles(&path, &ps).unwrap();
        assert_eq!(read_profiles(&path).unwrap(), ps);
        std::fs::write(&path, "{not json").unwrap();
        assert!(read_profiles(&path).is_err());
        std::fs::write(&path, "  ").unwrap();
        assert!(read_profiles(&path).is_err(), "an emptied file is not a list with no profiles");
    }

    #[test]
    fn an_agents_own_profile_is_made_once_keyed_by_its_id_and_outside_the_users_cap() {
        let mut ps = Vec::new();
        for i in 0..MAX_PROFILES {
            add(&mut ps, &format!("P{i}"), None, 1).unwrap();
        }
        let (first, made) = ensure_agent_profile(&mut ps, "uid-1", "camper-2", 7);
        assert!(made && is_profile_id(&first.id), "{first:?}");
        assert_eq!((first.id.clone(), first.name.as_str(), first.owner_agent.as_deref()), (agent_profile_id("uid-1"), "camper-2", Some("uid-1")));
        assert!(!first.agents_allowed);
        let (again, made) = ensure_agent_profile(&mut ps, "uid-1", "camper-2", 9);
        assert!(!made && again == first, "a second open reuses it");
        // A rename keeps the data (the same row, the same id) and shows the new name.
        let (renamed, changed) = ensure_agent_profile(&mut ps, "uid-1", "camper-9", 9);
        assert!(changed && renamed.id == first.id && renamed.name == "camper-9");
        assert_eq!(ps.len(), MAX_PROFILES + 1);
        // The user's cap counts only the user's profiles, and an agent's name doesn't take theirs.
        assert!(add(&mut ps, "One more", None, 1).is_err());
        ensure_agent_profile(&mut ps, "uid-2", "Work", 1);
        remove(&mut ps, "p-none").unwrap_err();
        let id = ps[0].id.clone();
        remove(&mut ps, &id).unwrap();
        add(&mut ps, "Work", None, 1).unwrap();
    }

    #[test]
    fn an_agent_profile_id_keeps_to_the_characters_and_length_of_a_profile_id() {
        let (a, b) = (agent_profile_id("Naki_2"), agent_profile_id("naki-2"));
        assert!(a.starts_with("agent-naki-2-") && b.starts_with("agent-naki-2-") && a != b, "{a} {b}");
        let (long, longer) = (agent_profile_id(&"x".repeat(200)), agent_profile_id(&format!("{}y", "x".repeat(200))));
        assert!(is_profile_id(&long) && is_profile_id(&longer) && long != longer, "{long}");
        assert_eq!(agent_profile_id("uid-1"), agent_profile_id("uid-1"));
    }

    #[test]
    fn a_profiles_file_from_before_agent_profiles_still_loads() {
        let old = r##"[{"id":"p-1","name":"Work","color":"#3b82f6","created_at":1,"agents_allowed":true}]"##;
        let ps: Vec<BrowserProfile> = serde_json::from_str(old).unwrap();
        assert_eq!(ps[0].owner_agent, None);
        assert!(!serde_json::to_string(&ps).unwrap().contains("owner_agent"));
    }
}
