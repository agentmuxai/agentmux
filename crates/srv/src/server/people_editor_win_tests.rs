// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The ways Windows can name one file: what a shared folder must still hold to, and what is refused outright.

use std::os::windows::process::CommandExt;
use std::process::Command;

use super::*;

fn cmd(raw: String) -> String {
    let out = Command::new("cmd").raw_arg(raw).output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn backslashed(p: &str) -> String {
    p.replace('/', "\\")
}

#[test]
fn case_and_slashes_do_not_change_which_file_it_is() {
    let fx = fx();
    fx.share("docs/");
    let p = fx.at("docs/a.md");
    assert_eq!(file_text(fx.read(&backslashed(&p))), "hello", "backslashes");
    assert_eq!(file_text(fx.read(&p.to_lowercase())), "hello", "lower case");
    assert_eq!(file_text(fx.read(&p.to_uppercase())), "hello", "upper case");
    assert_eq!(file_text(fx.read(&fx.at("docs\\sub/b.md"))), "bee", "mixed");
    // The same answers for what is not shared.
    assert_eq!(fx.read(&fx.at("DOCS-PRIVATE/s.md")), REFUSED);
}

#[test]
fn a_case_variant_of_a_file_grant_is_the_same_file() {
    let fx = fx();
    fx.share("other.md");
    assert_eq!(file_text(fx.read(&fx.at("OTHER.MD"))), "other");
    assert_eq!(fx.read(&fx.at("docs/a.md")), REFUSED);
}

#[test]
fn a_short_8_3_name_is_the_same_file_as_the_long_one() {
    let fx = fx();
    fx.write("a long folder name/file with spaces.md", b"long");
    fx.share("a long folder name/");
    let long = backslashed(&fx.at("a long folder name/file with spaces.md"));
    let short = cmd(format!("/C for %I in (\"{long}\") do @echo %~sI"));
    if short.eq_ignore_ascii_case(&long) {
        eprintln!("8.3 names are off on this volume: nothing to check");
        return;
    }
    assert_eq!(file_text(fx.read(&short)), "long");
    // A grant made through the short name stores the real one.
    assert_eq!(
        grant_ref(&short).unwrap(),
        fx.at("a long folder name/file with spaces.md")
    );
}

#[test]
fn a_short_name_does_not_reach_outside_the_share() {
    let fx = fx();
    fx.write("a long folder name/file with spaces.md", b"long");
    fx.share("docs/");
    let long = backslashed(&fx.at("a long folder name/file with spaces.md"));
    let short = cmd(format!("/C for %I in (\"{long}\") do @echo %~sI"));
    assert_eq!(fx.read(&short), REFUSED);
}

#[test]
fn a_junction_inside_a_shared_folder_that_points_outside_is_refused() {
    let fx = fx();
    let link = backslashed(&fx.at("docs/out"));
    let target = backslashed(&fx.at("docs-private"));
    cmd(format!("/C mklink /J \"{link}\" \"{target}\""));
    fx.share("docs/");
    assert_eq!(fx.read(&fx.at("docs/out/s.md")), REFUSED);
    assert_eq!(fx.read(&fx.at("docs/out")), REFUSED);
    assert_eq!(
        names(fx.read(&fx.at("docs"))),
        ["sub", "a.md", "bin.dat"],
        "a listing offers no way out"
    );
}

#[test]
fn a_junction_that_stays_inside_the_share_is_served() {
    let fx = fx();
    let link = backslashed(&fx.at("docs/subs"));
    let target = backslashed(&fx.at("docs/sub"));
    cmd(format!("/C mklink /J \"{link}\" \"{target}\""));
    fx.share("docs/");
    assert_eq!(file_text(fx.read(&fx.at("docs/subs/b.md"))), "bee");
}

#[test]
fn verbatim_device_and_network_prefixes_are_refused() {
    let fx = fx();
    fx.share("docs/");
    let plain = backslashed(&fx.at("docs/a.md"));
    for p in [
        format!(r"\\?\{plain}"),
        format!(r"\\.\{plain}"),
        format!(r"\\?\UNC\localhost\c$\{}", &plain[3..]),
        format!(r"\\localhost\{}${}", &plain[..1], &plain[2..]),
        format!("//localhost/{}$/{}", &plain[..1], &plain[3..]),
        r"\\?\GLOBALROOT\Device\HarddiskVolume1\Windows\win.ini".to_string(),
        r"\\.\C:".to_string(),
    ] {
        assert_eq!(fx.read(&p), REFUSED, "{p}");
    }
}

#[test]
fn a_drive_relative_or_rootless_path_is_refused() {
    let fx = fx();
    fx.share("docs/");
    let drive = &fx.root[..2];
    for p in [
        format!("{drive}docs\\a.md"),
        format!("{drive}a.md"),
        "\\docs\\a.md".to_string(),
        "/docs/a.md".to_string(),
        drive.to_string(),
    ] {
        assert_eq!(fx.read(&p), REFUSED, "{p}");
    }
}

#[test]
fn an_alternate_data_stream_is_refused() {
    let fx = fx();
    fx.share("docs/");
    for rel in [
        "docs/a.md:secret",
        "docs/a.md::$DATA",
        "docs/a.md:secret:$DATA",
        "docs:stream/a.md",
        "docs/sub::$INDEX_ALLOCATION",
    ] {
        assert_eq!(fx.read(&fx.at(rel)), REFUSED, "{rel}");
    }
}

#[test]
fn trailing_dots_and_spaces_are_refused() {
    let fx = fx();
    fx.share("docs/");
    for rel in [
        "docs/a.md.",
        "docs/a.md ",
        "docs/a.md. .",
        "docs./a.md",
        "docs /a.md",
        "docs/sub./b.md",
    ] {
        assert_eq!(fx.read(&fx.at(rel)), REFUSED, "{rel:?}");
    }
}

#[test]
fn device_names_and_wildcards_are_refused() {
    let fx = fx();
    fx.share("docs/");
    for rel in [
        "docs/NUL",
        "docs/nul.txt",
        "docs/CON",
        "docs/con.md",
        "docs/aux",
        "docs/PRN.x",
        "docs/COM1",
        "docs/com9.log",
        "docs/LPT1",
        "docs/lpt2.txt",
        "docs/COM¹",
        "docs/NUL .txt",
    ] {
        assert_eq!(fx.read(&fx.at(rel)), REFUSED, "{rel}");
    }
    for rel in [
        "docs/*",
        "docs/*.md",
        "docs/a?.md",
        "docs/<a>.md",
        "docs/\"a\".md",
        "docs/a|b.md",
    ] {
        assert_eq!(fx.read(&fx.at(rel)), REFUSED, "{rel}");
    }
}

#[test]
fn a_grant_to_a_network_or_device_path_is_refused() {
    for p in [
        r"\\localhost\c$\Windows",
        r"\\?\C:\Windows",
        r"\\.\C:\",
        "C:Windows",
        "NUL",
    ] {
        assert!(grant_ref(p).unwrap_err().starts_with("INVALID_ARG"), "{p}");
    }
}
