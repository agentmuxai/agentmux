// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether the disk holding AgentMux's data is encrypted at rest.
//!
//! AgentMux seals its own secrets with the Vault key. Provider CLIs keep their
//! sign-ins where their own tool keeps them, and what protects those is the
//! disk's own encryption. This module answers whether that is on, reading the
//! system's own status **without elevation and without asking anyone**:
//!
//! - Windows: the shell's `System.Volume.BitLockerProtection` property for the
//!   volume, which a standard user can read (the BitLocker WMI provider and
//!   `Get-BitLockerVolume` need administrator, so they are not used).
//! - macOS: `fdesetup status` (FileVault is whole-disk, so the path does not
//!   matter).
//! - Linux: the mount's filesystem type and the block-device chain under it
//!   (a dm-crypt/LUKS parent, or an ecryptfs/FUSE-encrypted mount), plus the
//!   inode's encrypted flag for an fscrypt home.
//!
//! `Unknown` is a first-class answer: a stripped-down system, a container's
//! view of its overlay, a remote mount, or a tool that could not be run. It is
//! never turned into a guess.

use std::path::{Path, PathBuf};

/// The state of the disk encryption that would protect a provider's sign-in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskEncryption {
    /// The volume is encrypted (or encrypting).
    On,
    /// The volume is not encrypted, or its protection is paused.
    Off,
    /// Not readable: reported as such, never guessed.
    Unknown,
}

impl DiskEncryption {
    /// The word `App health` and the MuxAPI read carry.
    pub fn as_str(self) -> &'static str {
        match self {
            DiskEncryption::On => "on",
            DiskEncryption::Off => "off",
            DiskEncryption::Unknown => "unknown",
        }
    }
}

/// Whether the volume holding `path` is encrypted at rest.
pub fn for_path(path: &Path) -> DiskEncryption {
    #[cfg(target_os = "windows")]
    {
        windows::probe(path)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = path;
        macos::probe()
    }
    #[cfg(target_os = "linux")]
    {
        linux::probe(path)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = path;
        DiskEncryption::Unknown
    }
}

/// One answer for several places: they are normally on one volume but need not be (an isolated home override, a
/// profile on another volume), so every one is asked and the answers are combined by [`combine`].
pub fn for_paths(paths: &[PathBuf]) -> DiskEncryption {
    // FileVault is whole-disk: one read answers for every path.
    #[cfg(target_os = "macos")]
    {
        return paths.first().map_or(DiskEncryption::Unknown, |path| for_path(path));
    }
    #[cfg(not(target_os = "macos"))]
    {
        combine(paths.iter().map(|path| for_path(path)))
    }
}

/// What several answers mean together: off when any place is off, else unknown when any is unknown (or there is
/// no place to ask about), else on. A volume that is encrypted does not make up for one that is not.
pub fn combine(answers: impl IntoIterator<Item = DiskEncryption>) -> DiskEncryption {
    let mut combined = None;
    for answer in answers {
        combined = Some(match (combined, answer) {
            (Some(DiskEncryption::Off), _) | (_, DiskEncryption::Off) => DiskEncryption::Off,
            (Some(DiskEncryption::Unknown), _) | (_, DiskEncryption::Unknown) => DiskEncryption::Unknown,
            _ => DiskEncryption::On,
        });
    }
    combined.unwrap_or(DiskEncryption::Unknown)
}

/// How long one answer is reused: `App` health is asked on a timer, by every window and by
/// stewards, and the disk's encryption does not change between two of those.
const CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(60);

/// `(places asked about, when, the answer)`.
static CACHE: std::sync::Mutex<Option<(Vec<PathBuf>, std::time::Instant, DiskEncryption)>> = std::sync::Mutex::new(None);

/// [`for_paths`], kept for [`CACHE_TTL`] so the health report does not start a probe on every call.
pub fn for_paths_cached(paths: &[PathBuf]) -> DiskEncryption {
    if let Ok(cache) = CACHE.lock() {
        if let Some((asked, at, answer)) = &*cache {
            if asked.as_slice() == paths && at.elapsed() < CACHE_TTL {
                return *answer;
            }
        }
    }
    let answer = for_paths(paths);
    if let Ok(mut cache) = CACHE.lock() {
        *cache = Some((paths.to_vec(), std::time::Instant::now(), answer));
    }
    answer
}

/// What the BitLocker shell property means. 1 = on and unlocked, 2 = off,
/// 3 = encrypting (on), 4 = decrypting, 5 = suspended (protection paused, so
/// not protecting now), 6 = on and locked. Any other value is unknown.
#[cfg(any(target_os = "windows", test))]
fn bitlocker_policy(value: u32) -> DiskEncryption {
    match value {
        1 | 3 | 6 => DiskEncryption::On,
        2 | 4 | 5 => DiskEncryption::Off,
        _ => DiskEncryption::Unknown,
    }
}

/// What `fdesetup status` says. Anything else is unknown.
#[cfg(any(target_os = "macos", test))]
fn fdesetup_policy(text: &str) -> DiskEncryption {
    let lower = text.to_ascii_lowercase();
    if lower.contains("filevault is on") {
        DiskEncryption::On
    } else if lower.contains("filevault is off") {
        DiskEncryption::Off
    } else {
        DiskEncryption::Unknown
    }
}

/// What walking the block-device chain under a mount found.
#[cfg(any(target_os = "linux", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Chain {
    /// A dm-crypt device is the mount's device or sits under it.
    Crypt,
    /// Every device in the chain was read and none is dm-crypt.
    Plain,
    /// A device in the chain could not be inspected (a container that bind-mounts a directory without the host's
    /// `/sys/dev/block` entries, for one), so "not encrypted" cannot be said.
    Unreadable,
}

/// The Linux answer from the facts the mounts give. `has_block_device` is
/// false when no block device is behind the mount (an in-memory or pseudo
/// filesystem, or a btrfs/ZFS source that names no device path); `chain` is what
/// the device walk found under the mount, and `encrypt_flag` the inode's fscrypt
/// flag. A chain that could not be inspected is `Unknown`, as a network mount
/// or an overlay is, never `Off`.
#[cfg(any(target_os = "linux", test))]
fn linux_policy(fstype: &str, has_block_device: bool, chain: Chain, encrypt_flag: bool) -> DiskEncryption {
    if fstype == "ecryptfs" || is_encrypting_fuse(fstype) {
        return DiskEncryption::On;
    }
    if chain == Chain::Crypt || encrypt_flag {
        return DiskEncryption::On;
    }
    if !has_block_device || fstype == "overlay" || fstype == "tmpfs" || is_remote_fs(fstype) || chain == Chain::Unreadable {
        return DiskEncryption::Unknown;
    }
    DiskEncryption::Off
}

/// Walk the devices under `major:minor` (itself and everything it is layered on) in the sysfs at `sys`
/// (`/sys`, or a stand-in in a test): [`Chain::Crypt`] at the first dm-crypt device, [`Chain::Plain`] when
/// every device was read and none is, [`Chain::Unreadable`] when a device in the chain could not be read.
// A test builds a stand-in sysfs with `major:minor` directory names, which a Windows file system refuses.
#[cfg(any(target_os = "linux", all(test, unix)))]
fn walk_block_chain(major: u32, minor: u32, sys: &std::path::Path) -> Chain {
    use std::collections::{HashSet, VecDeque};
    use std::io::ErrorKind;

    let mut queue = VecDeque::from([format!("{major}:{minor}")]);
    let mut seen = HashSet::new();
    let mut complete = true;
    while let Some(dev) = queue.pop_front() {
        if !seen.insert(dev.clone()) {
            continue;
        }
        let dir = sys.join("dev/block").join(&dev);
        if !dir.is_dir() {
            // No entry for a device the mount table names: nothing here says what it is.
            complete = false;
            continue;
        }
        match std::fs::read_to_string(dir.join("dm/uuid")) {
            Ok(uuid) if uuid.trim().to_ascii_uppercase().starts_with("CRYPT-") => return Chain::Crypt,
            Ok(_) => {}
            // Not a device-mapper device.
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(_) => complete = false,
        }
        let slaves = match std::fs::read_dir(dir.join("slaves")) {
            Ok(slaves) => slaves,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(_) => {
                complete = false;
                continue;
            }
        };
        for slave in slaves.flatten() {
            // A slave's name (`dm-0`, `sda1`) is found by name under /sys/class/block.
            let dev_file = sys.join("class/block").join(slave.file_name()).join("dev");
            match std::fs::read_to_string(dev_file) {
                Ok(number) => queue.push_back(number.trim().to_string()),
                Err(_) => complete = false,
            }
        }
    }
    if complete {
        Chain::Plain
    } else {
        Chain::Unreadable
    }
}

/// FUSE filesystems that are themselves the encryption layer.
#[cfg(any(target_os = "linux", test))]
fn is_encrypting_fuse(fstype: &str) -> bool {
    matches!(fstype, "fuse.gocryptfs" | "fuse.cryfs" | "fuse.encfs")
}

/// Storage that is not this machine's disk: its own encryption is someone
/// else's question, and reporting "off" here would be wrong.
#[cfg(any(target_os = "linux", test))]
fn is_remote_fs(fstype: &str) -> bool {
    matches!(
        fstype,
        "nfs" | "nfs4" | "cifs" | "smb3" | "afs" | "9p" | "ceph" | "glusterfs" | "fuse.sshfs" | "davfs"
    )
}

/// One mount entry from `/proc/self/mountinfo`. Only Linux reads these, but the
/// parsing and the selection live here, outside the Linux-only module, so their
/// tests run on every platform.
#[cfg(any(target_os = "linux", test))]
#[derive(Clone)]
struct Mount {
    mount_point: std::path::PathBuf,
    fstype: String,
    /// The source mountinfo names: a device path for most filesystems, a pool
    /// or dataset name for ZFS.
    source: String,
    device: DeviceNumber,
}

#[cfg(any(target_os = "linux", test))]
#[derive(Clone, Copy)]
struct DeviceNumber {
    major: u32,
    minor: u32,
}

/// `Path::starts_with` is component-wise, so `/home` does not answer for
/// `/homeother`; among the mounts that do hold the path, the longest wins.
#[cfg(any(target_os = "linux", test))]
fn best_mount_for(path: &std::path::Path, entries: impl Iterator<Item = Mount>) -> Option<Mount> {
    entries.filter(|m| path.starts_with(&m.mount_point)).max_by_key(|m| m.mount_point.components().count())
}

#[cfg(any(target_os = "linux", test))]
fn parse_mountinfo(line: &str) -> Option<Mount> {
    let fields: Vec<&str> = line.split(' ').collect();
    if fields.len() < 10 {
        return None;
    }
    let (major, minor) = fields[2].split_once(':')?;
    let mount_point = std::path::PathBuf::from(unescape_mount_path(fields[4]));
    // Optional fields sit between the mount options and "-"; the type and the
    // source follow it.
    let dash = fields.iter().position(|f| *f == "-")?;
    let fstype = *fields.get(dash + 1)?;
    let source = *fields.get(dash + 2)?;
    Some(Mount {
        mount_point,
        fstype: fstype.to_string(),
        source: unescape_mount_path(source),
        device: DeviceNumber { major: major.parse().ok()?, minor: minor.parse().ok()? },
    })
}

/// mountinfo escapes space, tab, newline and backslash in a mount point.
#[cfg(any(target_os = "linux", test))]
fn unescape_mount_path(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match (chars.next(), chars.next(), chars.next()) {
            (Some('0'), Some('4'), Some('0')) => out.push(' '),
            (Some('0'), Some('1'), Some('1')) => out.push('\t'),
            (Some('0'), Some('1'), Some('2')) => out.push('\n'),
            (Some('1'), Some('3'), Some('4')) => out.push('\\'),
            (Some(a), Some(b), Some(c)) => {
                out.push('\\');
                out.push(a);
                out.push(b);
                out.push(c);
            },
            _ => out.push('\\'),
        }
    }
    out
}

#[cfg(target_os = "macos")]
mod macos {
    use std::process::Command;

    use agentmux_common::win32::NoWindow;

    use super::{fdesetup_policy, DiskEncryption};

    const FDESETUP: &str = "/usr/bin/fdesetup";

    pub(super) fn probe() -> DiskEncryption {
        // `status` prints "FileVault is On." / "FileVault is Off." and needs no
        // administrator. A missing or failing tool leaves the answer unknown.
        let Ok(output) = Command::new(FDESETUP).no_window().arg("status").output() else {
            return DiskEncryption::Unknown;
        };
        if !output.status.success() {
            return DiskEncryption::Unknown;
        }
        fdesetup_policy(&String::from_utf8_lossy(&output.stdout))
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use std::path::Path;

    use windows::core::{w, HSTRING};
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, IBindCtx, COINIT_MULTITHREADED};
    use windows::Win32::UI::Shell::PropertiesSystem::PSGetPropertyKeyFromName;
    use windows::Win32::UI::Shell::{IShellItem2, SHCreateItemFromParsingName};

    use super::{bitlocker_policy, DiskEncryption};

    pub(super) fn probe(path: &Path) -> DiskEncryption {
        let Some(volume) = volume_root(path) else {
            return DiskEncryption::Unknown;
        };
        // COM on its own thread, like the firewall reader: shell APIs want an
        // apartment, and this one is created and dropped per call.
        let Ok(handle) = std::thread::Builder::new()
            .name("disk-encryption-read".into())
            .spawn(move || read_on_this_thread(&volume))
        else {
            return DiskEncryption::Unknown;
        };
        handle.join().unwrap_or(DiskEncryption::Unknown)
    }

    /// `C:` from `C:\Users\...`, made into the root the shell item wants.
    fn volume_root(path: &Path) -> Option<String> {
        let first = path.components().next()?;
        let drive = first.as_os_str().to_str()?;
        (!drive.is_empty()).then(|| format!("{drive}\\"))
    }

    fn read_on_this_thread(volume: &str) -> DiskEncryption {
        // SAFETY: balanced with `CoUninitialize` below, on the same thread.
        if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
            return DiskEncryption::Unknown;
        }
        let answer = read_inner(volume);
        // SAFETY: matches the successful `CoInitializeEx` above.
        unsafe { CoUninitialize() };
        answer
    }

    fn read_inner(volume: &str) -> DiskEncryption {
        let mut key = PROPERTYKEY::default();
        // SAFETY: a valid wide name and a writable key.
        if unsafe { PSGetPropertyKeyFromName(w!("System.Volume.BitLockerProtection"), &mut key) }.is_err() {
            return DiskEncryption::Unknown;
        }
        let name = HSTRING::from(volume);
        // SAFETY: a parsing name the shell accepts; the returned item owns it.
        let Ok(item) = (unsafe { SHCreateItemFromParsingName::<_, Option<&IBindCtx>, IShellItem2>(&name, None) })
        else {
            return DiskEncryption::Unknown;
        };
        // SAFETY: `key` was filled above; `GetUInt32` reads one DWORD.
        match unsafe { item.GetUInt32(&key) } {
            Ok(value) => bitlocker_policy(value),
            Err(_) => DiskEncryption::Unknown,
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::path::{Path, PathBuf};

    use super::{best_mount_for, linux_policy, parse_mountinfo, walk_block_chain, Chain, DeviceNumber, DiskEncryption, Mount};

    /// `_IOR('f', 1, long)`: the inode's file flags.
    const FS_IOC_GETFLAGS: libc::c_ulong = 0x8008_6601;
    /// `FS_ENCRYPT_FL`: set on an fscrypt-encrypted inode, directories included.
    const FS_ENCRYPT_FL: libc::c_long = 0x0000_0800;

    pub(super) fn probe(path: &Path) -> DiskEncryption {
        let Some(path) = nearest_existing(path) else {
            return DiskEncryption::Unknown;
        };
        let Some(mount) = mount_for(&path) else {
            return DiskEncryption::Unknown;
        };
        let device = mount_device(&mount);
        let has_block_device = device.is_some();
        let chain = device.map(|d| walk_block_chain(d.major, d.minor, Path::new("/sys"))).unwrap_or(Chain::Plain);
        linux_policy(&mount.fstype, has_block_device, chain, fscrypt_flag(&path))
    }

    /// The path itself, or its nearest existing parent (the data folder may not
    /// be made yet on a first start).
    fn nearest_existing(path: &Path) -> Option<PathBuf> {
        let mut here = path;
        loop {
            if let Ok(canonical) = here.canonicalize() {
                return Some(canonical);
            }
            here = here.parent()?;
        }
    }

    /// The block device a mount sits on. Most filesystems report their device
    /// number in mountinfo; btrfs (and ZFS) report an anonymous `0:xx`, so the
    /// source path is resolved instead. `None` when there is nothing to resolve
    /// (a pool name, an in-memory filesystem).
    fn mount_device(mount: &Mount) -> Option<DeviceNumber> {
        if mount.device.major != 0 {
            return Some(mount.device);
        }
        device_number_for_path(&mount.source)
    }

    /// `/dev/mapper/home` → the `dm-0` it points at → its `major:minor`, from
    /// `/sys/class/block`.
    fn device_number_for_path(source: &str) -> Option<DeviceNumber> {
        let relative = source.strip_prefix("/dev/")?;
        let resolved = std::fs::canonicalize(Path::new("/dev").join(relative)).ok()?;
        let name = resolved.file_name()?.to_str()?;
        let number = std::fs::read_to_string(Path::new("/sys/class/block").join(name).join("dev")).ok()?;
        let (major, minor) = number.trim().split_once(':')?;
        Some(DeviceNumber { major: major.parse().ok()?, minor: minor.parse().ok()? })
    }

    /// The mount whose mount point holds `path`, longest (closest) match first.
    fn mount_for(path: &Path) -> Option<Mount> {
        let text = std::fs::read_to_string("/proc/self/mountinfo").ok()?;
        best_mount_for(path, text.lines().filter_map(parse_mountinfo))
    }

    /// Whether the inode itself carries fscrypt's encrypted flag.
    fn fscrypt_flag(path: &Path) -> bool {
        use std::os::unix::io::AsRawFd;
        let Ok(file) = std::fs::File::open(path) else { return false };
        let mut flags: libc::c_long = 0;
        // SAFETY: an open directory's fd and a writable long.
        let rc = unsafe { libc::ioctl(file.as_raw_fd(), FS_IOC_GETFLAGS, &mut flags) };
        rc == 0 && flags & FS_ENCRYPT_FL != 0
    }
}

/// The Linux mount table's parsing and selection, on every platform.
#[cfg(test)]
mod mount_tests {
    use std::path::{Path, PathBuf};

    use super::{best_mount_for, parse_mountinfo, unescape_mount_path};

    #[test]
    fn a_mount_line_is_read_with_its_device_and_type() {
            let mount = parse_mountinfo("36 35 253:0 / /home rw,relatime shared:1 - ext4 /dev/mapper/vg-home rw")
                .expect("a mount line");
            assert_eq!(mount.mount_point, Path::new("/home"));
            assert_eq!(mount.fstype, "ext4");
            assert_eq!((mount.device.major, mount.device.minor), (253, 0));
        }

        #[test]
        fn an_escaped_mount_point_is_unescaped() {
            assert_eq!(unescape_mount_path("/mnt/My\\040Disk"), "/mnt/My Disk");
            assert_eq!(unescape_mount_path("/a\\134b"), "/a\\b");
        }

        #[test]
        fn a_mount_line_carries_its_source_too() {
            let mount = parse_mountinfo("36 35 0:32 / /home rw,relatime shared:1 - btrfs /dev/sda2 rw")
                .expect("a mount line");
            assert_eq!((mount.fstype.as_str(), mount.source.as_str()), ("btrfs", "/dev/sda2"));
        }

        #[test]
        fn a_mount_point_is_matched_by_whole_components_and_the_longest_wins() {
            let entries = || {
                [
                    "1 0 8:1 / / rw - ext4 /dev/sda1 rw",
                    "2 1 8:2 / /home rw - ext4 /dev/sda2 rw",
                    "3 1 253:0 / /home/me rw - ext4 /dev/mapper/home rw",
                ]
                .into_iter()
                .filter_map(parse_mountinfo)
            };
            let best = |path: &str| best_mount_for(Path::new(path), entries()).map(|m| m.mount_point);
            // `/home` must not claim `/homeother/x`; the longest mount wins.
            assert_eq!(best("/homeother/x"), Some(PathBuf::from("/")));
            assert_eq!(best("/home/you/x"), Some(PathBuf::from("/home")));
            assert_eq!(best("/home/me/x"), Some(PathBuf::from("/home/me")));
            assert_eq!(best("/var/log/x"), Some(PathBuf::from("/")), "the root mount holds everything else");
            assert_eq!(best("relative/x"), None, "a relative path is held by nothing");
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_match_the_health_field() {
        assert_eq!(DiskEncryption::On.as_str(), "on");
        assert_eq!(DiskEncryption::Off.as_str(), "off");
        assert_eq!(DiskEncryption::Unknown.as_str(), "unknown");
    }

    #[test]
    fn bitlocker_values_mean_what_the_shell_says() {
        assert_eq!(bitlocker_policy(1), DiskEncryption::On, "on and unlocked");
        assert_eq!(bitlocker_policy(3), DiskEncryption::On, "encrypting");
        assert_eq!(bitlocker_policy(6), DiskEncryption::On, "on and locked");
        assert_eq!(bitlocker_policy(2), DiskEncryption::Off, "off");
        assert_eq!(bitlocker_policy(4), DiskEncryption::Off, "decrypting");
        assert_eq!(bitlocker_policy(5), DiskEncryption::Off, "suspended is not protecting now");
        assert_eq!(bitlocker_policy(0), DiskEncryption::Unknown);
        assert_eq!(bitlocker_policy(7), DiskEncryption::Unknown);
    }

    #[test]
    fn fdesetup_text_is_read_not_guessed() {
        assert_eq!(fdesetup_policy("FileVault is On.\n"), DiskEncryption::On);
        assert_eq!(fdesetup_policy("FileVault is Off.\n"), DiskEncryption::Off);
        assert_eq!(fdesetup_policy("Deferred enablement appears to be active.\n"), DiskEncryption::Unknown);
        assert_eq!(fdesetup_policy(""), DiskEncryption::Unknown);
    }

    #[test]
    fn the_probe_answers_about_this_machine_and_never_panics() {
        let answer = for_path(&std::env::temp_dir());
        assert!(matches!(answer, DiskEncryption::On | DiskEncryption::Off | DiskEncryption::Unknown));
    }

    #[test]
    fn a_cached_answer_is_the_probe_answer_and_is_reused() {
        let paths = [std::env::temp_dir()];
        assert_eq!(for_paths_cached(&paths), for_paths(&paths));
        // A second call does not probe again; whatever it answers is the same word.
        assert_eq!(for_paths_cached(&paths), for_paths_cached(&paths));
    }

    #[test]
    fn several_places_are_combined_by_the_worst_answer() {
        use DiskEncryption::{Off, On, Unknown};
        assert_eq!(combine([On, On]), On, "all on");
        assert_eq!(combine([On, Off]), Off, "one off");
        assert_eq!(combine([Off, On]), Off, "order does not matter");
        assert_eq!(combine([On, Unknown]), Unknown, "one unknown, none off");
        assert_eq!(combine([Unknown, On, Off]), Off, "an off outranks an unknown");
        assert_eq!(combine([Off, Unknown]), Off);
        assert_eq!(combine([On]), On);
        assert_eq!(combine([]), Unknown, "nothing to ask about is not on");
    }

    #[test]
    fn a_linux_disk_is_encrypted_only_when_something_says_so() {
        use Chain::{Crypt, Plain, Unreadable};
        assert_eq!(linux_policy("ext4", true, Crypt, false), DiskEncryption::On, "LUKS under it");
        assert_eq!(linux_policy("ext4", true, Plain, true), DiskEncryption::On, "fscrypt home");
        assert_eq!(linux_policy("ecryptfs", true, Plain, false), DiskEncryption::On, "ecryptfs home");
        assert_eq!(linux_policy("fuse.gocryptfs", true, Plain, false), DiskEncryption::On);
        assert_eq!(linux_policy("ext4", true, Plain, false), DiskEncryption::Off);
        assert_eq!(linux_policy("btrfs", true, Plain, false), DiskEncryption::Off, "device resolved from its source");
        assert_eq!(linux_policy("btrfs", false, Plain, false), DiskEncryption::Unknown, "a pool name names no device");
        assert_eq!(linux_policy("overlay", true, Plain, false), DiskEncryption::Unknown, "a container's view");
        assert_eq!(linux_policy("tmpfs", false, Plain, false), DiskEncryption::Unknown);
        assert_eq!(linux_policy("nfs4", false, Plain, false), DiskEncryption::Unknown, "not this disk");
        assert_eq!(linux_policy("ext4", true, Unreadable, false), DiskEncryption::Unknown, "a chain that could not be inspected");
        assert_eq!(linux_policy("ext4", true, Unreadable, true), DiskEncryption::On, "fscrypt still says so");
    }

    /// A stand-in for `/sys`: the block devices in `devices` as `(major:minor, name, dm uuid, slave names)`.
    #[cfg(unix)]
    fn fake_sys(devices: &[(&str, &str, Option<&str>, &[&str])]) -> tempfile::TempDir {
        let sys = tempfile::tempdir().unwrap();
        for (number, name, uuid, slaves) in devices {
            let dev_dir = sys.path().join("dev/block").join(number);
            std::fs::create_dir_all(&dev_dir).unwrap();
            let class_dir = sys.path().join("class/block").join(name);
            std::fs::create_dir_all(&class_dir).unwrap();
            std::fs::write(class_dir.join("dev"), format!("{number}\n")).unwrap();
            if let Some(uuid) = uuid {
                std::fs::create_dir_all(dev_dir.join("dm")).unwrap();
                std::fs::write(dev_dir.join("dm/uuid"), format!("{uuid}\n")).unwrap();
            }
            if !slaves.is_empty() {
                std::fs::create_dir_all(dev_dir.join("slaves")).unwrap();
                for slave in *slaves {
                    std::fs::write(dev_dir.join("slaves").join(slave), "").unwrap();
                }
            }
        }
        sys
    }

    #[cfg(unix)]
    #[test]
    fn a_chain_is_walked_down_to_a_crypt_device_or_to_plain_disks() {
        let sys = fake_sys(&[
            ("253:1", "dm-1", Some("LVM-abc"), &["dm-0"]),
            ("253:0", "dm-0", Some("CRYPT-LUKS2-xyz"), &["sda2"]),
            ("8:2", "sda2", None, &[]),
        ]);
        assert_eq!(walk_block_chain(253, 1, sys.path()), Chain::Crypt, "LVM on LUKS");
        let plain = fake_sys(&[("8:1", "sda1", None, &[])]);
        assert_eq!(walk_block_chain(8, 1, plain.path()), Chain::Plain, "a plain partition, read in full");
    }

    /// A container that bind-mounts an ext4 data directory sees a device number with no `/sys/dev/block` entry.
    #[cfg(unix)]
    #[test]
    fn a_device_with_no_sysfs_entry_is_not_called_plain() {
        let sys = fake_sys(&[]);
        assert_eq!(walk_block_chain(259, 2, sys.path()), Chain::Unreadable);
        assert_eq!(linux_policy("ext4", true, walk_block_chain(259, 2, sys.path()), false), DiskEncryption::Unknown);
    }

    #[cfg(unix)]
    #[test]
    fn a_layer_that_cannot_be_followed_makes_the_chain_unreadable() {
        // dm-1 sits on dm-0, but dm-0 has no entry of its own under /sys/dev/block.
        let sys = fake_sys(&[("253:1", "dm-1", Some("LVM-abc"), &["dm-0"])]);
        let class_dir = sys.path().join("class/block/dm-0");
        std::fs::create_dir_all(&class_dir).unwrap();
        std::fs::write(class_dir.join("dev"), "253:0\n").unwrap();
        assert_eq!(walk_block_chain(253, 1, sys.path()), Chain::Unreadable);
        // A slave with no `dev` file cannot be followed either.
        let no_dev = fake_sys(&[("253:1", "dm-1", Some("LVM-abc"), &["dm-9"])]);
        assert_eq!(walk_block_chain(253, 1, no_dev.path()), Chain::Unreadable);
    }
}
