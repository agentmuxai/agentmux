// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Unpacking the Windows portable release's `.7z` in srv itself
//! (`docs/specs/SPEC_UPDATE_UNPACK_7Z_IN_RUST_2026_10_19.md`).
//!
//! The release is packed LZMA2 with the BCJ2 filter (`scripts/package-portable.sh`
//! runs `7z a -t7z -m0=lzma2 -mx=9`, and 7-Zip adds BCJ2 for executables).
//! Windows 10's own `tar.exe` is libarchive built without liblzma, so it can't
//! read one ("LZMA codec is unsupported"); `sevenz-rust2` decodes it here, on
//! any Windows. Every entry is written under the destination or refused: an
//! absolute path, a drive or root, or a `..` never reaches the disk.

use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// An entry's data, read until `stop` is set: a timed-out unpack must stop
/// writing, because its blocking thread can't be cancelled (QTest on #5124).
struct UntilStopped<'a> {
    inner: &'a mut dyn Read,
    stop: &'a AtomicBool,
}

impl Read for UntilStopped<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.stop.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("unpacking was stopped"));
        }
        self.inner.read(buf)
    }
}

/// `dest` joined with an archive entry's `name`, or why it may not be
/// written. Both `/` and `\` separate, so a Windows-authored name is checked
/// the same on every platform. A `:` is refused too: on Windows `x:y` writes
/// an NTFS alternate data stream, and no release file has one.
fn entry_path(dest: &Path, name: &str) -> Result<PathBuf, String> {
    let normalized = name.replace('\\', "/");
    let mut path = dest.to_path_buf();
    let mut named = false;
    for part in Path::new(&normalized).components() {
        match part {
            Component::Normal(p) if p.to_string_lossy().contains(':') => {
                return Err(format!("refused an entry with a ':' in its name: {name}"));
            }
            Component::Normal(p) => {
                path.push(p);
                named = true;
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("refused an entry outside the folder: {name}"));
            }
        }
    }
    if !named {
        return Err(format!("refused an entry with no name: {name:?}"));
    }
    Ok(path)
}

/// Unpacks the `.7z` at `archive` into `dest`, which exists. Blocking: run it
/// off the async runtime. Stops at the first entry it refuses or can't write,
/// or as soon as `stop` is set, leaving what it wrote for the caller's
/// staging folder to discard.
pub(crate) fn unpack_7z(archive: &Path, dest: &Path, stop: &AtomicBool) -> Result<(), String> {
    let file = std::fs::File::open(archive).map_err(|e| format!("can't open {}: {e}", archive.display()))?;
    let mut reader = sevenz_rust2::ArchiveReader::new(std::io::BufReader::new(file), sevenz_rust2::Password::empty())
        .map_err(|e| format!("can't decode the archive: {e}"))?;
    // The callback can only return the crate's error; keep ours to report.
    let mut refused: Option<String> = None;
    let walked = reader.for_each_entries(|entry, data| {
        if stop.load(Ordering::Relaxed) {
            refused = Some("unpacking was stopped".to_string());
            return Err(sevenz_rust2::Error::Other("unpacking was stopped".into()));
        }
        let path = match entry_path(dest, entry.name()) {
            Ok(path) => path,
            Err(why) => {
                refused = Some(why.clone());
                return Err(sevenz_rust2::Error::Other(why.into()));
            }
        };
        if entry.is_directory() {
            std::fs::create_dir_all(&path)?;
            return Ok(true);
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // Always read the entry through: in a solid archive the next one
        // decodes from where this one ends.
        let mut out = std::io::BufWriter::new(std::fs::File::create(&path)?);
        std::io::copy(&mut UntilStopped { inner: data, stop }, &mut out)?;
        out.flush()?;
        Ok(true)
    });
    match (walked, refused) {
        (_, Some(why)) => Err(why),
        (Err(e), None) => Err(format!("can't decode the archive: {e}")),
        (Ok(()), None) => Ok(()),
    }
}

/// The most one Headless package may unpack to: a bound against an archive made to fill the disk, far above the
/// package's real size (tens of megabytes).
const MAX_HEADLESS_UNPACKED: u64 = 2 * 1024 * 1024 * 1024;

/// `name` without its first path part, the package's one top folder (`agentmux-headless-<v>-<os>-<arch>/`); `None` for
/// the folder entry itself (or a file at the archive's root, which a package does not have). A name whose first part is
/// empty (an absolute path), `..` or has a `:` is refused here, before the rest is looked at.
fn below_top(name: &str) -> Result<Option<String>, String> {
    let normalized = name.replace('\\', "/");
    let trimmed = normalized.trim_start_matches("./");
    let Some((top, rest)) = trimmed.split_once('/') else { return Ok(None) };
    if top.is_empty() || top == ".." || top.contains(':') {
        return Err(format!("refused an entry outside the folder: {name}"));
    }
    Ok((!rest.trim_matches('/').is_empty()).then(|| rest.to_string()))
}

/// Unpacks a Headless package, `agentmux-headless-<v>-<os>-<arch>.tar.gz` or `.zip`, into `dest` (which exists),
/// without its top folder: `dest/bin`, `dest/web`. The same refusals as the portable's (`entry_path`), plus: a link of any
/// kind is refused (the package has none), a file's mode is kept on macOS and Linux so the programs run, and the whole
/// is bounded in size. Blocking: run it off the async runtime.
pub(crate) fn unpack_headless(archive: &Path, dest: &Path, stop: &AtomicBool) -> Result<(), String> {
    let file = std::fs::File::open(archive).map_err(|e| format!("can't open {}: {e}", archive.display()))?;
    let mut budget = MAX_HEADLESS_UNPACKED;
    let is_zip = archive.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    if is_zip { unpack_zip(file, dest, stop, &mut budget) } else { unpack_tar_gz(file, dest, stop, &mut budget) }
}

/// Write `data` to `path`, creating its folders, and take its size from `budget`.
fn write_entry(path: &Path, data: &mut dyn Read, stop: &AtomicBool, budget: &mut u64, mode: Option<u32>) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("can't create {}: {e}", parent.display()))?;
    }
    let mut out = std::io::BufWriter::new(std::fs::File::create(path).map_err(|e| format!("can't write {}: {e}", path.display()))?);
    // One byte more than is left: reaching it means the entry would pass the bound.
    let mut limited = UntilStopped { inner: data, stop }.take(*budget + 1);
    let written = std::io::copy(&mut limited, &mut out).map_err(|e| format!("can't unpack {}: {e}", path.display()))?;
    if written > *budget {
        return Err("the package unpacks to more than it may".to_string());
    }
    *budget -= written;
    out.flush().map_err(|e| format!("can't write {}: {e}", path.display()))?;
    drop(out);
    #[cfg(unix)]
    if let Some(mode) = mode {
        use std::os::unix::fs::PermissionsExt;
        // Only the permission bits: never a setuid or sticky bit from an archive.
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode & 0o777)).map_err(|e| format!("can't set the mode of {}: {e}", path.display()))?;
    }
    #[cfg(not(unix))]
    let _ = mode;
    Ok(())
}

fn unpack_tar_gz(file: std::fs::File, dest: &Path, stop: &AtomicBool, budget: &mut u64) -> Result<(), String> {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(std::io::BufReader::new(file)));
    let entries = archive.entries().map_err(|e| format!("can't decode the archive: {e}"))?;
    for entry in entries {
        if stop.load(Ordering::Relaxed) {
            return Err("unpacking was stopped".to_string());
        }
        let mut entry = entry.map_err(|e| format!("can't decode the archive: {e}"))?;
        let name = entry.path().map_err(|e| format!("can't read an entry's name: {e}"))?.to_string_lossy().into_owned();
        let kind = entry.header().entry_type();
        if kind.is_symlink() || kind.is_hard_link() {
            return Err(format!("refused a link in the package: {name}"));
        }
        let Some(rest) = below_top(&name)? else { continue };
        let path = entry_path(dest, &rest)?;
        if kind.is_dir() {
            std::fs::create_dir_all(&path).map_err(|e| format!("can't create {}: {e}", path.display()))?;
        } else if kind.is_file() {
            let mode = entry.header().mode().ok();
            write_entry(&path, &mut entry, stop, budget, mode)?;
        }
        // Anything else (a device, a pax header the reader consumed itself) is not part of a package: skipped.
    }
    Ok(())
}

fn unpack_zip(file: std::fs::File, dest: &Path, stop: &AtomicBool, budget: &mut u64) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(std::io::BufReader::new(file)).map_err(|e| format!("can't decode the archive: {e}"))?;
    for i in 0..archive.len() {
        if stop.load(Ordering::Relaxed) {
            return Err("unpacking was stopped".to_string());
        }
        let mut entry = archive.by_index(i).map_err(|e| format!("can't decode the archive: {e}"))?;
        let name = entry.name().map_err(|e| format!("can't read an entry's name: {e}"))?.into_owned();
        if entry.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000) {
            return Err(format!("refused a link in the package: {name}"));
        }
        let Some(rest) = below_top(&name)? else { continue };
        let path = entry_path(dest, &rest)?;
        if entry.is_dir() {
            std::fs::create_dir_all(&path).map_err(|e| format!("can't create {}: {e}", path.display()))?;
        } else {
            let mode = entry.unix_mode();
            write_entry(&path, &mut entry, stop, budget, mode)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Headless-shaped package under one top folder, as `.tar.gz` bytes.
    fn headless_tar_gz(extra: impl FnOnce(&mut tar::Builder<flate2::write::GzEncoder<Vec<u8>>>)) -> Vec<u8> {
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
        let mut add = |b: &mut tar::Builder<_>, name: &str, data: &[u8], mode: u32| {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(mode);
            header.set_cksum();
            b.append_data(&mut header, name, data).unwrap();
        };
        add(&mut builder, "agentmux-headless-0.60.55-linux-x64/bin/agentmux", b"#!/bin/sh\n", 0o755);
        add(&mut builder, "agentmux-headless-0.60.55-linux-x64/bin/agentmux-srv", b"srv", 0o4755);
        add(&mut builder, "agentmux-headless-0.60.55-linux-x64/web/index.html", b"<html>", 0o644);
        add(&mut builder, "agentmux-headless-0.60.55-linux-x64/VERSION", b"0.60.55\n", 0o644);
        extra(&mut builder);
        builder.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn a_headless_tar_gz_unpacks_without_its_top_folder_and_keeps_the_program_bits() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("agentmux-headless-0.60.55-linux-x64.tar.gz");
        std::fs::write(&archive, headless_tar_gz(|_| {})).unwrap();
        let dest = dir.path().join("out");
        std::fs::create_dir_all(&dest).unwrap();
        unpack_headless(&archive, &dest, &go()).unwrap();
        assert_eq!(std::fs::read_to_string(dest.join("VERSION")).unwrap(), "0.60.55\n");
        assert!(dest.join("bin").join("agentmux").is_file() && dest.join("web").join("index.html").is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &str| std::fs::metadata(dest.join(p)).unwrap().permissions().mode() & 0o7777;
            assert_eq!(mode("bin/agentmux"), 0o755);
            assert_eq!(mode("bin/agentmux-srv"), 0o755, "a setuid bit in the archive is dropped");
            assert_eq!(mode("web/index.html"), 0o644);
        }
    }

    #[test]
    fn a_headless_package_with_an_escaping_name_or_a_link_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("out");
        std::fs::create_dir_all(&dest).unwrap();
        let archive = dir.path().join("p.tar.gz");
        // A name that climbs out of the folder (written raw: the builder refuses to make one).
        let evil = headless_tar_gz(|b| {
            let mut header = tar::Header::new_gnu();
            header.set_size(1);
            header.set_mode(0o644);
            let name = b"top/../../escape.txt";
            header.as_old_mut().name[..name.len()].copy_from_slice(name);
            header.set_cksum();
            b.append(&header, &b"x"[..]).unwrap();
        });
        std::fs::write(&archive, evil).unwrap();
        let err = unpack_headless(&archive, &dest, &go()).unwrap_err();
        assert!(err.contains("outside the folder"), "{err}");
        assert!(!dir.path().join("escape.txt").exists());
        // A symlink, even one that points inside.
        let linked = headless_tar_gz(|b| {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_size(0);
            header.set_cksum();
            b.append_link(&mut header, "top/bin/link", "agentmux").unwrap();
        });
        std::fs::write(&archive, linked).unwrap();
        assert!(unpack_headless(&archive, &dest, &go()).unwrap_err().contains("refused a link"));
        // Not an archive at all, and a stop.
        std::fs::write(&archive, b"not a gzip file").unwrap();
        assert!(unpack_headless(&archive, &dest, &go()).unwrap_err().contains("can't decode"));
        std::fs::write(&archive, headless_tar_gz(|_| {})).unwrap();
        assert_eq!(unpack_headless(&archive, &dest, &AtomicBool::new(true)).unwrap_err(), "unpacking was stopped");
    }

    #[test]
    fn a_headless_zip_unpacks_the_same_way_and_refuses_the_same_things() {
        use std::io::Write as _;
        let dir = tempfile::tempdir().unwrap();
        let make = |names: &[&str]| {
            let path = dir.path().join("agentmux-headless-0.60.55-windows-x64.zip");
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
            let options = zip::write::SimpleFileOptions::default();
            for name in names {
                zip.start_file(*name, options).unwrap();
                zip.write_all(b"data").unwrap();
            }
            zip.finish().unwrap();
            path
        };
        let dest = dir.path().join("out");
        std::fs::create_dir_all(&dest).unwrap();
        let good = make(&["agentmux-headless-0.60.55-windows-x64/bin/agentmux.exe", "agentmux-headless-0.60.55-windows-x64/web/index.html"]);
        unpack_headless(&good, &dest, &go()).unwrap();
        assert!(dest.join("bin").join("agentmux.exe").is_file() && dest.join("web").join("index.html").is_file());
        for bad in ["top/../../x.txt", "top\\..\\..\\x.txt", "/abs.txt", "top/bin/agentmux.exe:stream"] {
            let evil = make(&[bad]);
            assert!(unpack_headless(&evil, &dest, &go()).is_err(), "{bad:?} must be refused");
        }
        assert!(!dir.path().join("x.txt").exists());
    }

    #[test]
    fn the_top_folder_is_dropped_a_bare_folder_entry_is_skipped_and_a_bad_first_part_is_refused() {
        assert_eq!(below_top("top/bin/agentmux").unwrap().as_deref(), Some("bin/agentmux"));
        assert_eq!(below_top("./top/bin/agentmux").unwrap().as_deref(), Some("bin/agentmux"));
        assert_eq!(below_top("top\\web\\index.html").unwrap().as_deref(), Some("web/index.html"));
        assert_eq!(below_top("top/").unwrap(), None);
        assert_eq!(below_top("top").unwrap(), None);
        for bad in ["/abs.txt", "\\abs.txt", "../top/bin", "C:/x", "C:\\x"] {
            assert!(below_top(bad).is_err(), "{bad:?} must be refused");
        }
    }

    /// A portable-shaped folder packed with the release's own flags
    /// (`7z a -t7z -m0=lzma2 -mx=9 -ms=on`) plus `-mf=BCJ2`: 7-Zip only picks
    /// BCJ2 itself for a real PE, and these `.exe` files are small fakes. So the
    /// coder chain is the release's (`7z l -slt`: `LZMA2:14 LZMA:14 BCJ2`). The
    /// zip that used to stand in for the release hid that Windows' tar.exe
    /// can't read LZMA.
    const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/backend/testdata/update-portable-0.59.27.7z");

    #[test]
    fn the_release_codecs_unpack_into_a_staged_portable() {
        let dest = tempfile::tempdir().unwrap();
        unpack_7z(Path::new(FIXTURE), dest.path(), &go()).unwrap();
        assert!(dest.path().join("agentmux.exe").is_file());
        assert!(dest.path().join("runtime/agentmux-portable.marker").is_file());
        assert!(dest.path().join("runtime/agentmux-0.59.27.exe").is_file());
        // The contents survive BCJ2 + LZMA2, not just the names.
        let exe = std::fs::read(dest.path().join("agentmux.exe")).unwrap();
        assert_eq!(&exe[..2], b"MZ");
        assert_eq!(std::fs::read_to_string(dest.path().join("runtime/README.txt")).unwrap().trim(), "AgentMux portable");
    }

    /// Not stopped.
    fn go() -> AtomicBool {
        AtomicBool::new(false)
    }

    // A timed-out unpack is told to stop, and writes nothing more (QTest on #5124).
    #[test]
    fn a_stopped_unpack_writes_nothing_more_and_says_so() {
        let dest = tempfile::tempdir().unwrap();
        let err = unpack_7z(Path::new(FIXTURE), dest.path(), &AtomicBool::new(true)).unwrap_err();
        assert_eq!(err, "unpacking was stopped");
        assert_eq!(std::fs::read_dir(dest.path()).unwrap().count(), 0);
    }

    #[test]
    fn entries_outside_the_folder_are_refused() {
        let dest = Path::new("/tmp/stage");
        for name in ["../escape.txt", "a/../../escape.txt", "..\\escape.txt", "/etc/passwd", "\\abs.txt", ""] {
            assert!(entry_path(dest, name).is_err(), "{name:?} must be refused");
        }
        #[cfg(windows)]
        assert!(entry_path(dest, "C:\\Windows\\x.dll").is_err());
        // An NTFS alternate data stream on Windows; refused everywhere.
        assert!(entry_path(dest, "runtime/agentmux.exe:hidden").is_err());
        assert_eq!(entry_path(dest, "runtime/./agentmux.exe").unwrap(), dest.join("runtime").join("agentmux.exe"));
        assert_eq!(entry_path(dest, "runtime\\agentmux.exe").unwrap(), dest.join("runtime").join("agentmux.exe"));
    }

    #[test]
    fn a_truncated_archive_fails_with_a_reason_not_a_panic() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = std::fs::read(FIXTURE).unwrap();
        let cut = dir.path().join("cut.7z");
        std::fs::write(&cut, &bytes[..bytes.len() / 2]).unwrap();
        let err = unpack_7z(&cut, &dir.path().join("out"), &go()).unwrap_err();
        assert!(err.starts_with("can't decode the archive"), "{err}");
        let err = unpack_7z(&dir.path().join("missing.7z"), dir.path(), &go()).unwrap_err();
        assert!(err.starts_with("can't open"), "{err}");
    }

    /// The real release, by hand: `AGENTMUX_TEST_PORTABLE_7Z=<agentmux-X-x64-portable.7z>
    /// AGENTMUX_TEST_PORTABLE_VERSION=X cargo test -p agentmux-srv-core real_release -- --ignored`.
    #[test]
    #[ignore]
    fn a_real_release_unpacks_into_a_staged_portable() {
        let archive = std::env::var("AGENTMUX_TEST_PORTABLE_7Z").expect("AGENTMUX_TEST_PORTABLE_7Z");
        let version = std::env::var("AGENTMUX_TEST_PORTABLE_VERSION").expect("AGENTMUX_TEST_PORTABLE_VERSION");
        let dest = tempfile::tempdir().unwrap();
        let started = std::time::Instant::now();
        unpack_7z(Path::new(&archive), dest.path(), &go()).unwrap();
        eprintln!("unpacked in {:?}", started.elapsed());
        assert!(dest.path().join("agentmux.exe").is_file());
        assert!(dest.path().join("runtime/agentmux-portable.marker").is_file());
        assert!(dest.path().join("runtime").join(format!("agentmux-{version}.exe")).is_file());
        // `AGENTMUX_TEST_PORTABLE_COMPARE=<the same archive unpacked by 7-Zip>`:
        // every file byte for byte, so BCJ2 + LZMA2 decode exactly.
        if let Ok(reference) = std::env::var("AGENTMUX_TEST_PORTABLE_COMPARE") {
            let mut compared = 0;
            let mut stack = vec![PathBuf::from(&reference)];
            while let Some(dir) = stack.pop() {
                for e in std::fs::read_dir(&dir).unwrap() {
                    let p = e.unwrap().path();
                    if p.is_dir() {
                        stack.push(p);
                        continue;
                    }
                    let rel = p.strip_prefix(&reference).unwrap();
                    assert!(std::fs::read(&p).unwrap() == std::fs::read(dest.path().join(rel)).unwrap(), "{} differs", rel.display());
                    compared += 1;
                }
            }
            eprintln!("{compared} files identical to 7-Zip's");
        }
    }
}
