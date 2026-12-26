// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The person's "never read" list: folders and files by their path, and patterns with `*` (within one name), `?`
//! (one character) and `**` (any number of folders). A pattern without a `/` is a name, wherever it is; an entry
//! that matches a folder leaves out everything in it. `\` and `/` read alike, so a path works whichever system
//! wrote it.

/// Whether the list `entry` covers `path`. `fold` compares without letter case, as Windows and macOS name files.
fn covers(path: &str, entry: &str, fold: bool) -> bool {
    let shaped = |s: &str| {
        let s = s.replace('\\', "/");
        let s = s.trim_end_matches('/');
        if fold {
            s.to_lowercase()
        } else {
            s.to_string()
        }
    };
    // `~/…` in the list is under the person's home folder, as the paths it is compared with are written in full.
    let entry = crate::backend::base::expand_home_dir_safe(entry);
    let (path, entry) = (shaped(path), shaped(&entry.to_string_lossy()));
    if entry.is_empty() {
        return false;
    }
    if !is_pattern(&entry) {
        return path == entry || path.starts_with(&format!("{entry}/"));
    }
    let names: Vec<&str> = path.split('/').collect();
    let mut parts: Vec<&str> = entry.split('/').collect();
    if parts.len() == 1 {
        return names.iter().any(|name| name_matches(parts[0], name));
    }
    // A pattern that starts at a root or a drive is matched from there; any other one, under any folder.
    if !(parts[0].is_empty() || parts[0].ends_with(':')) {
        parts.insert(0, "**");
    }
    folders_match(&parts, &names)
}

fn is_pattern(entry: &str) -> bool {
    entry.contains(['*', '?'])
}

/// Whether `parts` match `names` or a folder above them.
fn folders_match(parts: &[&str], names: &[&str]) -> bool {
    match parts.split_first() {
        None => true,
        Some((&"**", rest)) => (0..=names.len()).any(|skip| folders_match(rest, &names[skip..])),
        Some((part, rest)) => names.split_first().is_some_and(|(name, under)| name_matches(part, name) && folders_match(rest, under)),
    }
}

/// `*` and `?` within one name.
fn name_matches(pattern: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    let (mut at, mut seen, mut star, mut resume) = (0, 0, None, 0);
    while seen < n.len() {
        if at < p.len() && p[at] == '*' {
            (star, resume, at) = (Some(at), seen, at + 1);
        } else if at < p.len() && (p[at] == '?' || p[at] == n[seen]) {
            (at, seen) = (at + 1, seen + 1);
        } else if let Some(star) = star {
            resume += 1;
            (at, seen) = (star + 1, resume);
        } else {
            return false;
        }
    }
    p[at..].iter().all(|c| *c == '*')
}

/// Whether any entry of the list covers `path`.
pub fn excluded(path: &std::path::Path, entries: &[String], fold: bool) -> bool {
    let path = path.to_string_lossy();
    entries.iter().any(|entry| covers(&path, entry, fold))
}

/// The first entry written as a pattern this list does not read (`[…]` or `{…}` beside `*` or `?`): taken as
/// plain text it would leave out nothing, so the request is refused instead.
pub fn unreadable(entries: &[String]) -> Option<&str> {
    entries.iter().map(String::as_str).find(|e| is_pattern(e) && e.contains(['[', '{']))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_pattern_is_matched_wherever_the_file_is() {
        assert!(covers("/x/a.tmp", "*.tmp", false));
        assert!(covers("/x/build.tmp/notes.jsonl", "*.tmp", false), "a folder of that name too");
        assert!(!covers("/x/a.tmpl", "*.tmp", false));
        assert!(covers("/x/a1.log", "a?.log", false));
    }

    #[test]
    fn a_folder_pattern_leaves_out_what_is_in_it() {
        assert!(covers("/home/me/clientA/s1.jsonl", "**/clientA/**", false));
        assert!(covers("C:\\work\\clientA\\deep\\s1.jsonl", "clientA/*", false));
        assert!(covers("/a/b/c.jsonl", "/a/*", false));
        assert!(!covers("/z/a/b/c.jsonl", "/a/*", false), "a rooted pattern starts at the root");
        assert!(!covers("/home/me/clientB/s1.jsonl", "**/clientA/**", false));
    }

    #[test]
    fn a_plain_entry_is_a_folder_prefix_and_letter_case_follows_the_system() {
        assert!(covers("/Users/me/Secret/s.jsonl", "/users/me/secret", true));
        assert!(!covers("/Users/me/Secret/s.jsonl", "/users/me/secret", false));
        assert!(!covers("/x/secrets/s.jsonl", "/x/secret", false));
        assert!(covers("/x/[old]/s.jsonl", "/x/[old]", false), "brackets in a plain path are its name");
    }

    #[test]
    fn an_entry_under_the_home_folder_is_read_as_that_folder() {
        let secret = crate::backend::base::expand_home_dir_safe("~").join("secret").join("s.jsonl");
        for entry in ["~/secret", "~\\secret", "~/secr*"] {
            assert!(excluded(&secret, &[entry.to_string()], false), "{entry}");
        }
    }

    #[test]
    fn a_pattern_that_cannot_be_read_is_named() {
        let entries = vec!["/x/[old]".to_string(), "*.tmp".to_string(), "*.{log,tmp}".to_string()];
        assert_eq!(unreadable(&entries), Some("*.{log,tmp}"));
        assert_eq!(unreadable(&entries[..2]), None);
    }
}
