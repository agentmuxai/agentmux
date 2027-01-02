// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux-srv pack check <folder>` and `pack sign <folder> --key <file>`, for the person who makes a pack
//! (docs/specs/SPEC_PACK_FILE_2026_12_23.md §5). They read that folder (and the key file), install nothing and
//! start no server.
//!
//! Exit codes: 0 the pack passed (or was signed), 1 the pack is refused, 2 the key file can't be used.

use std::path::Path;

use base64::Engine;

use crate::backend::pack::{self, Report};
use crate::backend::widget::signature::Pins;
use crate::config::PackAction;

pub(crate) fn run(action: &PackAction) -> i32 {
    let running = env!("CARGO_PKG_VERSION");
    let done = match action {
        // No pins: this says who signed, not whether this computer has seen the key before.
        PackAction::Check { folder } => pack::check_folder(folder, &Pins::new(), running).map(|(report, _)| report),
        PackAction::Sign { folder, key } => match seed(key) {
            Ok(seed) => pack::sign_folder(folder, &seed, running),
            Err(why) => {
                eprintln!("{why}");
                return 2;
            }
        },
    };
    match done {
        Ok(report) => {
            print!("{}", describe(&report));
            0
        }
        Err(refusal) => {
            eprintln!("{}", plain(&refusal.message));
            1
        }
    }
}

/// The seed in a key file as `agentmux-widget keygen` writes it. Nothing of the file is printed.
fn seed(path: &Path) -> Result<[u8; 32], String> {
    let unusable = || format!("{} isn't an ed25519 key file (agentmux-widget keygen writes one)", path.display());
    let text = std::fs::read_to_string(path).map_err(|e| format!("can't read {}: {e}", path.display()))?;
    let key: serde_json::Value = serde_json::from_str(&text).map_err(|_| unusable())?;
    if key["algorithm"] != "ed25519" {
        return Err(unusable());
    }
    key["seed"]
        .as_str()
        .and_then(|s| base64::engine::general_purpose::STANDARD.decode(s.trim()).ok())
        .and_then(|s| s.try_into().ok())
        .ok_or_else(unusable)
}

/// A line as a terminal may print it: what a pack's author wrote can't move the cursor or start a new line.
fn plain(line: &str) -> String {
    line.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

fn describe(report: &Report) -> String {
    let mut lines = vec![
        format!("{} {}: {}", report.id, report.version, report.name),
        match &report.signature.fingerprint {
            Some(fingerprint) => format!("signed by {fingerprint}"),
            None => "not signed".to_string(),
        },
        format!("content hash {}", report.hash),
        format!("{} files, {} bytes", report.files, report.bytes),
    ];
    for widget in &report.widgets {
        let asks = if widget.permissions.is_empty() { "nothing".to_string() } else { widget.permissions.join(", ") };
        lines.push(format!("widget {} {}: asks for {asks}", widget.id, widget.version));
    }
    for skill in &report.skills {
        lines.push(format!("skill {}: {}", skill.name, skill.description));
    }
    if let Some(plan) = &report.plan {
        lines.push(format!("plan {}: seats {}", plan.name, plan.seats.join(", ")));
    }
    lines.extend(report.other_files.iter().map(|f| format!("a skill's file that isn't Markdown (an agent may run it): {f}")));
    lines.extend(report.skipped.iter().map(|f| format!("left out, never part of the pack: {f}")));
    lines.iter().map(|line| plain(line) + "\n").collect()
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;
    use crate::config::{CliArgs, SrvCommand};

    fn good() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../srv-core/testdata/pack/good")
    }

    #[test]
    fn the_commands_parse() {
        let parsed = CliArgs::try_parse_from(["agentmux-srv", "pack", "check", "x"]).unwrap();
        assert!(matches!(parsed.command, Some(SrvCommand::Pack { action: PackAction::Check { .. } })));
        let parsed = CliArgs::try_parse_from(["agentmux-srv", "pack", "sign", "x", "--key", "k"]).unwrap();
        assert!(matches!(parsed.command, Some(SrvCommand::Pack { action: PackAction::Sign { .. } })));
        assert!(CliArgs::try_parse_from(["agentmux-srv", "pack", "sign", "x"]).is_err(), "signing needs a key");
    }

    #[test]
    fn a_pack_that_passes_is_said_whole() {
        let (report, _) = pack::check_folder(&good(), &Pins::new(), env!("CARGO_PKG_VERSION")).unwrap();
        let said = describe(&report);
        for line in ["acme.desk 1.1.0: Acme Desk", "widget acme.desk 1.0.0: asks for storage", "skill triage: Sort what came in.", "skills/triage/count.sh"] {
            assert!(said.contains(line), "{line}: {said}");
        }
        assert!(said.contains("signed by "), "{said}");
    }

    #[test]
    fn the_exit_code_says_whether_the_pack_passed() {
        assert_eq!(run(&PackAction::Check { folder: good() }), 0);
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(run(&PackAction::Check { folder: empty.path().to_path_buf() }), 1);
        let key = empty.path().join("key.json");
        std::fs::write(&key, "not a key").unwrap();
        assert_eq!(run(&PackAction::Sign { folder: empty.path().to_path_buf(), key }), 2);
    }

    #[test]
    fn a_key_file_is_read_as_the_widget_tool_writes_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key.json");
        let seed_text = base64::engine::general_purpose::STANDARD.encode([7u8; 32]);
        std::fs::write(&path, format!("{{\"algorithm\":\"ed25519\",\"seed\":\"{seed_text}\",\"publicKey\":\"-\"}}")).unwrap();
        assert_eq!(seed(&path).unwrap(), [7u8; 32]);
    }
}
