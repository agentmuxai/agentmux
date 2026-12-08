// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Links and pipes: what a shared folder on Linux or macOS must not let through.

use std::os::unix::fs::symlink;

use super::*;

#[test]
fn a_symlink_inside_a_shared_folder_that_points_outside_is_refused() {
    let fx = fx();
    symlink("../other.md", fx.os("docs/out.md")).unwrap();
    symlink("../docs-private", fx.os("docs/outdir")).unwrap();
    symlink(fx.os("docs-private/s.md"), fx.os("docs/abs.md")).unwrap();
    fx.share("docs/");
    for rel in [
        "docs/out.md",
        "docs/outdir",
        "docs/outdir/s.md",
        "docs/abs.md",
    ] {
        assert_eq!(fx.read(&fx.at(rel)), REFUSED, "{rel}");
    }
    assert_eq!(
        names(fx.read(&fx.at("docs"))),
        ["sub", "a.md", "bin.dat"],
        "a listing offers no way out"
    );
    assert!(fx.rows().len() == 1, "only the listing was served");
}

#[test]
fn a_symlink_that_stays_inside_the_shared_folder_is_served() {
    let fx = fx();
    symlink("a.md", fx.os("docs/alias.md")).unwrap();
    symlink("sub", fx.os("docs/subs")).unwrap();
    fx.share("docs/");
    assert_eq!(file_text(fx.read(&fx.at("docs/alias.md"))), "hello");
    assert_eq!(file_text(fx.read(&fx.at("docs/subs/b.md"))), "bee");
    assert!(names(fx.read(&fx.at("docs"))).contains(&"alias.md".to_string()));
}

#[test]
fn a_file_replaced_by_a_link_to_another_file_is_no_longer_the_shared_file() {
    let fx = fx();
    fx.share("docs/a.md");
    assert_eq!(file_text(fx.read(&fx.at("docs/a.md"))), "hello");
    std::fs::remove_file(fx.os("docs/a.md")).unwrap();
    symlink("../other.md", fx.os("docs/a.md")).unwrap();
    assert_eq!(fx.read(&fx.at("docs/a.md")), REFUSED);
}

#[test]
fn a_link_that_leads_into_the_share_names_the_shared_thing() {
    // The grant is on the real path, so a way in from elsewhere is only another name for what is shared.
    let fx = fx();
    symlink("docs", fx.os("via")).unwrap();
    fx.share("docs/");
    assert_eq!(file_text(fx.read(&fx.at("via/a.md"))), "hello");
    symlink("docs-private", fx.os("via2")).unwrap();
    assert_eq!(fx.read(&fx.at("via2/s.md")), REFUSED);
}

#[test]
fn a_link_loop_is_refused_and_does_not_spoil_the_listing() {
    let fx = fx();
    symlink("loop", fx.os("docs/loop")).unwrap();
    fx.share("docs/");
    assert_eq!(fx.read(&fx.at("docs/loop")), REFUSED);
    assert_eq!(names(fx.read(&fx.at("docs"))), ["sub", "a.md", "bin.dat"]);
}

#[test]
fn a_pipe_is_refused_and_does_not_block() {
    let fx = fx();
    let pipe = std::ffi::CString::new(fx.os("docs/pipe").to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
    fx.share("docs/");
    assert_eq!(fx.read(&fx.at("docs/pipe")), REFUSED);
    assert_eq!(
        names(fx.read(&fx.at("docs"))),
        ["sub", "a.md", "bin.dat"],
        "a pipe is not listed"
    );
}

#[test]
fn the_root_of_the_file_system_is_not_shared_by_a_share_of_a_folder() {
    let fx = fx();
    fx.share("docs/");
    assert_eq!(fx.read("/"), REFUSED);
    assert_eq!(fx.read("/etc/passwd"), REFUSED);
    assert_eq!(fx.read("/proc/self/environ"), REFUSED);
}

#[test]
fn a_file_with_a_backslash_in_its_name_next_to_a_shared_folder_is_not_in_it() {
    // On Linux and macOS a backslash is an ordinary character: the file below is one name in the root, not a file in `docs`.
    let fx = fx();
    fx.write(r"docs\secret", b"secret");
    fx.write(r"docs/odd\name.md", b"odd");
    fx.share("docs/");
    assert_eq!(fx.read(&fx.at(r"docs\secret")), REFUSED);
    assert_eq!(file_text(fx.read(&fx.at(r"docs/odd\name.md"))), "odd", "a backslash inside the folder is just a name");
    assert!(names(fx.read(&fx.at("docs"))).contains(&r"odd\name.md".to_string()));
}
