// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The release a Windows service is updated to, as the administrator step takes it
//! (docs/specs/SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md, 6.3). The person's own `agentmux update` stages it in their updates
//! folder: the release's package and its three signed files. What is there is a hint. The administrator step copies the four
//! files where only administrators write and checks **the copy**: the signature of the release's manifest by the release key, the
//! package's size and hash against the manifest, and the programs unpacked from that copy against our publisher. Whatever is
//! wrong, the copy is deleted and nothing else is changed.
//!
//! Plain file work, so the same code and tests run on every platform; the publisher check is Windows's and is passed in.

#![cfg_attr(not(windows), allow(dead_code))]

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use agentmux_common::headless_upgrade::SERVICE_STAGING_DIR;
use agentmux_common::package_entry::{below_top, entry_path};
use agentmux_common::update_manifest::{file_names, verify_release, Manifest, UpdateKey, MAX_ENVELOPE_BYTES, MAX_MANIFEST_BYTES};
use sha2::{Digest, Sha256};

use super::winsvc_files as files;
use super::winsvc_plan as plan;

/// The most a staged package may hold: the largest a release has is a few tens of megabytes.
const MAX_PACKAGE_BYTES: u64 = 1024 * 1024 * 1024;
/// The most a package may unpack to.
const MAX_UNPACKED_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// A link of any kind (a symbolic link or a junction).
fn is_link(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

/// The folder the person's command names, if it is where a release is staged: `updates/headless-service/<version>`, each of
/// those three a folder and none a link (a junction would move what is read to somewhere the person did not stage). Returns the
/// version the folder is named for. This only keeps the step to the place releases are staged in; what is installed is decided
/// by [`copy_and_verify`], never by the path.
pub fn staged_folder(from: &Path) -> Result<String, String> {
    let names: Vec<_> = from.components().rev().take(3).map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    let [version, staging, updates] = names.as_slice() else { return Err(not_staged(from)) };
    if !from.is_absolute() || staging != SERVICE_STAGING_DIR || updates != "updates" || !plan::version_is_valid(version) {
        return Err(not_staged(from));
    }
    let mut at = from.to_path_buf();
    for _ in 0..3 {
        let meta = std::fs::symlink_metadata(&at).map_err(|e| format!("cannot read {}: {e}", at.display()))?;
        if is_link(&meta) || !meta.is_dir() {
            return Err(format!("{} is not a plain folder (a link is not followed to a release)", at.display()));
        }
        if !at.pop() {
            break;
        }
    }
    Ok(version.clone())
}

fn not_staged(from: &Path) -> String {
    format!("{} is not where a release is staged for the service (the updates folder's {SERVICE_STAGING_DIR}/<version>)", from.display())
}

/// The package's name in a staged folder: the one file that is not a signed file. The folder holds those four and nothing else, and
/// each is a plain file.
fn package_name(from: &Path, version: &str) -> Result<String, String> {
    let (envelope, signatures, manifest) = file_names(version);
    let mut package = None;
    let mut count = 0;
    for item in std::fs::read_dir(from).map_err(|e| format!("cannot read {}: {e}", from.display()))? {
        let item = item.map_err(|e| format!("cannot read {}: {e}", from.display()))?;
        let name = item.file_name().to_string_lossy().into_owned();
        let meta = std::fs::symlink_metadata(item.path()).map_err(|e| format!("cannot read {}: {e}", item.path().display()))?;
        if is_link(&meta) || !meta.is_file() {
            return Err(format!("{} is not a plain file: a staged release holds files only", item.path().display()));
        }
        count += 1;
        if ![&envelope, &signatures, &manifest].contains(&&name) {
            package = Some(name);
        }
    }
    match package {
        Some(name) if count == 4 => Ok(name),
        _ => Err(format!("{} does not hold a release's package and its three signed files", from.display())),
    }
}

/// Copy `from`'s files into `dest` (which is made, and must be somewhere only administrators write), then check the copy and
/// nothing else: the signed envelope by one of `keys`, the manifest it names, the manifest's own tag and version, and the package
/// by its size and SHA-256 as the manifest lists it. Returns the package's path in the copy. On any error nothing is left in `dest`.
pub fn copy_and_verify(from: &Path, version: &str, dest: &Path, keys: &[UpdateKey]) -> Result<PathBuf, String> {
    let done = copy_then_check(from, version, dest, keys);
    if done.is_err() {
        let _ = std::fs::remove_dir_all(dest);
    }
    done
}

fn copy_then_check(from: &Path, version: &str, dest: &Path, keys: &[UpdateKey]) -> Result<PathBuf, String> {
    let package = package_name(from, version)?;
    std::fs::create_dir_all(dest).map_err(|e| format!("cannot make {}: {e}", dest.display()))?;
    let (envelope, signatures, manifest) = file_names(version);
    for name in [&envelope, &signatures, &manifest, &package] {
        std::fs::copy(from.join(name), dest.join(name)).map_err(|e| format!("cannot copy {name}: {e}"))?;
    }
    // From here on only the copy is read.
    let read = |name: &str, cap: usize| -> Result<Vec<u8>, String> {
        let bytes = std::fs::read(dest.join(name)).map_err(|e| format!("cannot read the copy of {name}: {e}"))?;
        if bytes.len() > cap {
            return Err(format!("{name} is larger than a release's signed file may be"));
        }
        Ok(bytes)
    };
    let (envelope_bytes, signature_bytes, manifest_bytes) = (read(&envelope, MAX_ENVELOPE_BYTES)?, read(&signatures, MAX_ENVELOPE_BYTES)?, read(&manifest, MAX_MANIFEST_BYTES)?);
    let signed: Manifest = verify_release(keys, &format!("v{version}"), &envelope_bytes, &String::from_utf8_lossy(&signature_bytes), &manifest_bytes)
        .map_err(|e| format!("the release's signed manifest does not verify: {e:?}"))?;
    if signed.version != version {
        return Err(format!("the signed manifest is for {}, not {version}", signed.version));
    }
    let listed = signed.file(&package).ok_or_else(|| format!("the signed manifest does not list {package}"))?;
    let (size, sha256) = hash_of(&dest.join(&package))?;
    if size != listed.size || !sha256.eq_ignore_ascii_case(&listed.sha256) {
        return Err(format!("{package} is not the file the release signed (its size or hash differs from the signed manifest's)"));
    }
    Ok(dest.join(package))
}

/// The size and SHA-256 of a file, which may not be larger than a package.
fn hash_of(path: &Path) -> Result<(u64, String), String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let (mut hasher, mut size, mut buf) = (Sha256::new(), 0u64, vec![0u8; 64 * 1024]);
    loop {
        let n = file.read(&mut buf).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        if n == 0 {
            return Ok((size, hex::encode(hasher.finalize())));
        }
        size += n as u64;
        if size > MAX_PACKAGE_BYTES {
            return Err(format!("{} is larger than a package may be", path.display()));
        }
        hasher.update(&buf[..n]);
    }
}

/// Unpack the package's `.zip` into `into` (which exists), without its one top folder: `bin`, `web`. Every entry is written under
/// `into` or the package is refused (the same refusals as srv's own unpacking: a path outside, a `:`), and so is a link, and the
/// whole is bounded in size.
fn unpack_zip(package: &Path, into: &Path) -> Result<(), String> {
    let file = std::fs::File::open(package).map_err(|e| format!("cannot open {}: {e}", package.display()))?;
    let mut archive = zip::ZipArchive::new(std::io::BufReader::new(file)).map_err(|e| format!("cannot decode the package: {e}"))?;
    let mut budget = MAX_UNPACKED_BYTES;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| format!("cannot decode the package: {e}"))?;
        let name = entry.name().map_err(|e| format!("cannot read an entry's name: {e}"))?.into_owned();
        if entry.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000) {
            return Err(format!("refused a link in the package: {name}"));
        }
        let Some(rest) = below_top(&name)? else { continue };
        let path = entry_path(into, &rest)?;
        if entry.is_dir() {
            std::fs::create_dir_all(&path).map_err(|e| format!("cannot make {}: {e}", path.display()))?;
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("cannot make {}: {e}", parent.display()))?;
        }
        let mut out = std::fs::File::create(&path).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        let written = std::io::copy(&mut (&mut entry).take(budget + 1), &mut out).map_err(|e| format!("cannot unpack {}: {e}", path.display()))?;
        if written > budget {
            return Err("the package unpacks to more than it may".to_string());
        }
        budget -= written;
        out.flush().map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    Ok(())
}

/// Every `.exe` under `dir`, a link refused.
pub(crate) fn programs_under(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let (mut out, mut todo) = (Vec::new(), vec![dir.to_path_buf()]);
    while let Some(folder) = todo.pop() {
        for item in std::fs::read_dir(&folder).map_err(|e| format!("cannot read {}: {e}", folder.display()))? {
            let item = item.map_err(|e| format!("cannot read {}: {e}", folder.display()))?;
            let meta = std::fs::symlink_metadata(item.path()).map_err(|e| format!("cannot read {}: {e}", item.path().display()))?;
            if is_link(&meta) {
                return Err(format!("{} is a link: a package holds files, not links to them", item.path().display()));
            }
            if meta.is_dir() {
                todo.push(item.path());
            } else if item.path().extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
                out.push(item.path());
            }
        }
    }
    Ok(out)
}

/// Unpack the verified package (the copy) into `into`, which is made, and check what came out: the package's layout and the
/// version it says it is, and each program signed by us (`signed_by_us`: Windows's check of the program's signature and its
/// publisher). On any error `into` is deleted.
pub fn unpack_and_check(package: &Path, into: &Path, version: &str, signed_by_us: &dyn Fn(&Path) -> Result<(), String>) -> Result<(), String> {
    let done = unpack_then_check(package, into, version, signed_by_us);
    if done.is_err() {
        let _ = std::fs::remove_dir_all(into);
    }
    done
}

fn unpack_then_check(package: &Path, into: &Path, version: &str, signed_by_us: &dyn Fn(&Path) -> Result<(), String>) -> Result<(), String> {
    std::fs::create_dir_all(into).map_err(|e| format!("cannot make {}: {e}", into.display()))?;
    unpack_zip(package, into)?;
    let held = files::read_package(into, false).map_err(|e| format!("what was unpacked is not an AgentMux Headless {version} package: {e}"))?;
    if std::fs::read_to_string(into.join("VERSION")).map(|v| v.trim() != version).unwrap_or(true) {
        return Err(format!("what was unpacked is not an AgentMux Headless {version} package (its VERSION says another)"));
    }
    drop(held);
    every_program_signed(into, signed_by_us)
}

/// Every program (`.exe`) under `dir` must pass `signed_by_us` (Windows's check of the program's signature and its publisher), and
/// there must be one. The error names the first that does not.
pub fn every_program_signed(dir: &Path, signed_by_us: &dyn Fn(&Path) -> Result<(), String>) -> Result<(), String> {
    let programs = programs_under(dir)?;
    if programs.is_empty() {
        return Err("the package has no programs".to_string());
    }
    for program in programs {
        signed_by_us(&program).map_err(|e| format!("{}: {e}", program.strip_prefix(dir).unwrap_or(&program).display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentmux_common::update_manifest::hex as hex_of;
    use ed25519_dalek::{Signer, SigningKey};
    use std::io::Write;

    const VERSION: &str = "0.60.57";
    const PACKAGE: &str = "agentmux-headless-0.60.57-windows-x64.zip";

    fn key() -> (SigningKey, [UpdateKey; 1]) {
        let signing = SigningKey::from_bytes(&[7u8; 32]);
        let public = signing.verifying_key().to_bytes();
        (signing, [UpdateKey { id: "k1", public }])
    }

    /// A zip of a Headless package of `VERSION`, as the release makes it (under one top folder).
    fn package_zip(exe: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut out));
            let options = zip::write::SimpleFileOptions::default();
            for (name, body) in [("agentmux-headless/bin/agentmux.exe", exe), ("agentmux-headless/bin/agentmux-srv.exe", b"srv"), ("agentmux-headless/web/index.html", b"<html>"), ("agentmux-headless/VERSION", VERSION.as_bytes())] {
                zip.start_file(name, options).unwrap();
                zip.write_all(body).unwrap();
            }
            zip.finish().unwrap();
        }
        out
    }

    /// A staged folder: the package and the three signed files, signed by `signing`, listing the package as `listed` says.
    fn stage(dir: &Path, signing: &SigningKey, package: &[u8], listed: &[u8]) {
        let manifest = format!(
            "{{\"format\":1,\"version\":\"{VERSION}\",\"tag\":\"v{VERSION}\",\"files\":[{{\"name\":\"{PACKAGE}\",\"size\":{},\"sha256\":\"{}\"}}]}}",
            listed.len(),
            hex_of(&Sha256::digest(listed))
        );
        let envelope = format!("{{\"format\":1,\"tag\":\"v{VERSION}\",\"manifest_sha256\":\"{}\",\"created_at\":\"2026-12-04T00:00:00Z\"}}", hex_of(&Sha256::digest(manifest.as_bytes())));
        let signature = {
            use base64::Engine;
            format!("k1 {}\n", base64::engine::general_purpose::STANDARD.encode(signing.sign(envelope.as_bytes()).to_bytes()))
        };
        let (e, s, m) = file_names(VERSION);
        std::fs::create_dir_all(dir).unwrap();
        for (name, bytes) in [(e, envelope.as_bytes()), (s, signature.as_bytes()), (m, manifest.as_bytes()), (PACKAGE.to_string(), package)] {
            std::fs::write(dir.join(name), bytes).unwrap();
        }
    }

    fn staged(tmp: &Path) -> PathBuf {
        tmp.join("updates").join(SERVICE_STAGING_DIR).join(VERSION)
    }

    #[test]
    fn a_staged_release_is_copied_and_the_copy_is_what_is_checked_and_unpacked() {
        let (signing, keys) = key();
        let (tmp, zip) = (tempfile::tempdir().unwrap(), package_zip(b"exe"));
        stage(&staged(tmp.path()), &signing, &zip, &zip);
        assert_eq!(staged_folder(&staged(tmp.path())).unwrap(), VERSION);
        let copy = tmp.path().join("program").join("release");
        let package = copy_and_verify(&staged(tmp.path()), VERSION, &copy, &keys).unwrap();
        assert_eq!(package, copy.join(PACKAGE));
        // The source changing now changes nothing: the copy is what is read from here on.
        std::fs::write(staged(tmp.path()).join(PACKAGE), b"swapped").unwrap();
        let into = tmp.path().join("program").join("package");
        let programs = std::cell::RefCell::new(Vec::new());
        unpack_and_check(&package, &into, VERSION, &|p| {
            programs.borrow_mut().push(p.file_name().unwrap().to_string_lossy().into_owned());
            Ok(())
        })
        .unwrap();
        let mut seen = programs.into_inner();
        seen.sort();
        assert_eq!(seen, ["agentmux-srv.exe", "agentmux.exe"], "every program is checked");
        assert_eq!(std::fs::read(into.join("bin").join("agentmux.exe")).unwrap(), b"exe");
    }

    #[test]
    fn a_package_changed_after_it_was_staged_is_refused_and_the_copy_is_deleted() {
        let (signing, keys) = key();
        let (tmp, zip) = (tempfile::tempdir().unwrap(), package_zip(b"exe"));
        stage(&staged(tmp.path()), &signing, &zip, &zip);
        // A program of the package swapped for another after it was staged: same name, other bytes.
        std::fs::write(staged(tmp.path()).join(PACKAGE), package_zip(b"evil")).unwrap();
        let copy = tmp.path().join("program").join("release");
        let said = copy_and_verify(&staged(tmp.path()), VERSION, &copy, &keys).unwrap_err();
        assert!(said.contains("is not the file the release signed"), "{said}");
        assert!(!copy.exists(), "nothing is left");
    }

    #[test]
    fn a_manifest_not_signed_by_the_release_key_or_for_another_release_is_refused() {
        let (signing, keys) = key();
        let (tmp, zip) = (tempfile::tempdir().unwrap(), package_zip(b"exe"));
        // Signed by another key.
        stage(&staged(tmp.path()), &SigningKey::from_bytes(&[9u8; 32]), &zip, &zip);
        let copy = tmp.path().join("copy");
        assert!(copy_and_verify(&staged(tmp.path()), VERSION, &copy, &keys).unwrap_err().contains("does not verify"));
        assert!(!copy.exists());
        // Signed for the release, but the staged signed manifest was changed afterwards.
        stage(&staged(tmp.path()), &signing, &zip, &zip);
        let (_, _, manifest) = file_names(VERSION);
        let text = std::fs::read_to_string(staged(tmp.path()).join(&manifest)).unwrap().replace("\"size\"", "\"size \"");
        std::fs::write(staged(tmp.path()).join(&manifest), text).unwrap();
        assert!(copy_and_verify(&staged(tmp.path()), VERSION, &copy, &keys).unwrap_err().contains("does not verify"));
        // A file added to the staged folder is not a release.
        stage(&staged(tmp.path()), &signing, &zip, &zip);
        std::fs::write(staged(tmp.path()).join("extra.dll"), b"x").unwrap();
        assert!(copy_and_verify(&staged(tmp.path()), VERSION, &copy, &keys).unwrap_err().contains("does not hold a release's package"));
        assert!(!copy.exists());
    }

    #[test]
    fn a_program_not_signed_by_us_refuses_the_package_and_deletes_what_was_unpacked() {
        let (signing, keys) = key();
        let (tmp, zip) = (tempfile::tempdir().unwrap(), package_zip(b"exe"));
        stage(&staged(tmp.path()), &signing, &zip, &zip);
        let package = copy_and_verify(&staged(tmp.path()), VERSION, &tmp.path().join("release"), &keys).unwrap();
        let into = tmp.path().join("package");
        let said = unpack_and_check(&package, &into, VERSION, &|p| if p.ends_with("agentmux-srv.exe") { Err("signed by someone else".to_string()) } else { Ok(()) }).unwrap_err();
        assert!(said.contains("agentmux-srv.exe") && said.contains("signed by someone else"), "{said}");
        assert!(!into.exists(), "nothing is left");
    }

    #[test]
    fn every_program_of_a_folder_is_checked_and_a_folder_with_none_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        for name in ["bin/agentmux.exe", "bin/agentmux-srv.exe", "web/index.html"] {
            std::fs::create_dir_all(tmp.path().join(name).parent().unwrap()).unwrap();
            std::fs::write(tmp.path().join(name), "x").unwrap();
        }
        every_program_signed(tmp.path(), &|_| Ok(())).unwrap();
        let said = every_program_signed(tmp.path(), &|p| if p.ends_with("agentmux.exe") { Err("it carries no signature".to_string()) } else { Ok(()) }).unwrap_err();
        assert!(said.contains("agentmux.exe") && said.contains("no signature"), "{said}");
        let empty = tempfile::tempdir().unwrap();
        assert!(every_program_signed(empty.path(), &|_| Ok(())).unwrap_err().contains("no programs"));
    }

    #[test]
    fn only_a_folder_under_the_updates_staging_folder_is_taken() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tmp.path().join("Downloads").join("agentmux").join(VERSION);
        std::fs::create_dir_all(&outside).unwrap();
        assert!(staged_folder(&outside).unwrap_err().contains("is not where a release is staged"));
        let elsewhere = tmp.path().join("updates").join("other").join(VERSION);
        std::fs::create_dir_all(&elsewhere).unwrap();
        assert!(staged_folder(&elsewhere).is_err());
        assert!(staged_folder(Path::new("updates/headless-service/0.60.57")).is_err(), "not an absolute path");
        let named_badly = tmp.path().join("updates").join(SERVICE_STAGING_DIR).join("..x");
        std::fs::create_dir_all(&named_badly).unwrap();
        assert!(staged_folder(&named_badly).is_err(), "not a version");
        std::fs::create_dir_all(staged(tmp.path())).unwrap();
        assert_eq!(staged_folder(&staged(tmp.path())).unwrap(), VERSION);
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_on_the_way_to_the_staged_folder_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("elsewhere");
        std::fs::create_dir_all(real.join(VERSION)).unwrap();
        std::fs::create_dir_all(tmp.path().join("updates")).unwrap();
        agentmux_common::data_paths::ensure_history_link(&tmp.path().join("updates").join(SERVICE_STAGING_DIR), &real).unwrap();
        let said = staged_folder(&staged(tmp.path())).unwrap_err();
        assert!(said.contains("is not a plain folder"), "{said}");
    }
}
