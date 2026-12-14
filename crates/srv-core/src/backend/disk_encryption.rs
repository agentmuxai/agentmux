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

use std::path::Path;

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

/// The Linux answer from the facts the mounts give. `has_block_device` is
/// false for an in-memory or pseudo filesystem, where there is no disk to be
/// encrypted; `crypt_ancestor` is a dm-crypt device under the mount, and
/// `encrypt_flag` the inode's fscrypt flag.
#[cfg(any(target_os = "linux", test))]
fn linux_policy(fstype: &str, has_block_device: bool, crypt_ancestor: bool, encrypt_flag: bool) -> DiskEncryption {
    if fstype == "ecryptfs" || is_encrypting_fuse(fstype) {
        return DiskEncryption::On;
    }
    if crypt_ancestor || encrypt_flag {
        return DiskEncryption::On;
    }
    if !has_block_device || fstype == "overlay" || fstype == "tmpfs" || is_remote_fs(fstype) {
        return DiskEncryption::Unknown;
    }
    DiskEncryption::Off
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

#[cfg(target_os = "macos")]
mod macos {
    use std::process::Command;

    use super::{fdesetup_policy, DiskEncryption};

    const FDESETUP: &str = "/usr/bin/fdesetup";

    pub(super) fn probe() -> DiskEncryption {
        // `status` prints "FileVault is On." / "FileVault is Off." and needs no
        // administrator. A missing or failing tool leaves the answer unknown.
        let Ok(output) = Command::new(FDESETUP).arg("status").output() else {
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
    use std::collections::{HashSet, VecDeque};
    use std::path::{Path, PathBuf};

    use super::{linux_policy, DiskEncryption};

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
        let has_block_device = mount.device.major != 0;
        let crypt = has_block_device && dm_crypt_ancestor(mount.device.major, mount.device.minor);
        linux_policy(&mount.fstype, has_block_device, crypt, fscrypt_flag(&path))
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

    struct Mount {
        mount_point: PathBuf,
        fstype: String,
        device: DeviceNumber,
    }

    #[derive(Clone, Copy)]
    struct DeviceNumber {
        major: u32,
        minor: u32,
    }

    /// The mount whose mount point holds `path`, best (longest) match first.
    fn mount_for(path: &Path) -> Option<Mount> {
        let text = std::fs::read_to_string("/proc/self/mountinfo").ok()?;
        text.lines().filter_map(parse_mountinfo).fold(None, |best: Option<Mount>, entry| {
            if !path.starts_with(&entry.mount_point) {
                return best;
            }
            let longer = best
                .as_ref()
                .map(|b| entry.mount_point.components().count() > b.mount_point.components().count())
                .unwrap_or(true);
            if longer {
                Some(entry)
            } else {
                best
            }
        })
    }

    fn parse_mountinfo(line: &str) -> Option<Mount> {
        let fields: Vec<&str> = line.split(' ').collect();
        if fields.len() < 10 {
            return None;
        }
        let (major, minor) = fields[2].split_once(':')?;
        let mount_point = PathBuf::from(unescape_mount_path(fields[4]));
        // Optional fields sit between the mount options and "-"; the type follows it.
        let dash = fields.iter().position(|f| *f == "-")?;
        let fstype = *fields.get(dash + 1)?;
        Some(Mount {
            mount_point,
            fstype: fstype.to_string(),
            device: DeviceNumber { major: major.parse().ok()?, minor: minor.parse().ok()? },
        })
    }

    /// mountinfo escapes space, tab, newline and backslash in a mount point.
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

    /// Whether a dm-crypt device sits under `major:minor`: itself, or any
    /// device it is layered on (`/sys/dev/block/<dev>/slaves`, walked down).
    fn dm_crypt_ancestor(major: u32, minor: u32) -> bool {
        let mut queue = VecDeque::from([format!("{major}:{minor}")]);
        let mut seen = HashSet::new();
        while let Some(dev) = queue.pop_front() {
            if !seen.insert(dev.clone()) {
                continue;
            }
            let dir = PathBuf::from("/sys/dev/block").join(&dev);
            if let Ok(uuid) = std::fs::read_to_string(dir.join("dm/uuid")) {
                if uuid.trim().to_ascii_uppercase().starts_with("CRYPT-") {
                    return true;
                }
            }
            let Ok(slaves) = std::fs::read_dir(dir.join("slaves")) else { continue };
            for slave in slaves.flatten() {
                // A slave's name (`dm-0`, `sda1`) is found by name under /sys/class/block.
                let dev_file = Path::new("/sys/class/block").join(slave.file_name()).join("dev");
                if let Ok(number) = std::fs::read_to_string(dev_file) {
                    queue.push_back(number.trim().to_string());
                }
            }
        }
        false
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

    #[cfg(test)]
    mod tests {
        use super::*;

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
        fn a_mount_point_is_matched_by_whole_components() {
            let entries = "/proc/self/mountinfo";
            let _ = entries;
            let mount = |point: &str| Mount {
                mount_point: PathBuf::from(point),
                fstype: "ext4".into(),
                device: DeviceNumber { major: 8, minor: 1 },
            };
            // `/home` must not claim `/homeother/x`; the longest mount wins.
            let best = |path: &str, mounts: &[Mount]| {
                mounts
                    .iter()
                    .filter(|m| Path::new(path).starts_with(&m.mount_point))
                    .max_by_key(|m| m.mount_point.components().count())
                    .map(|m| m.mount_point.clone())
            };
            assert_eq!(best("/homeother/x", &[mount("/home"), mount("/")]), Some(PathBuf::from("/")));
            assert_eq!(best("/home/me/x", &[mount("/home"), mount("/")]), Some(PathBuf::from("/home")));
        }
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
    fn a_linux_disk_is_encrypted_only_when_something_says_so() {
        assert_eq!(linux_policy("ext4", true, true, false), DiskEncryption::On, "LUKS under it");
        assert_eq!(linux_policy("ext4", true, false, true), DiskEncryption::On, "fscrypt home");
        assert_eq!(linux_policy("ecryptfs", true, false, false), DiskEncryption::On, "ecryptfs home");
        assert_eq!(linux_policy("fuse.gocryptfs", true, false, false), DiskEncryption::On);
        assert_eq!(linux_policy("ext4", true, false, false), DiskEncryption::Off);
        assert_eq!(linux_policy("btrfs", true, false, false), DiskEncryption::Off);
        assert_eq!(linux_policy("overlay", true, false, false), DiskEncryption::Unknown, "a container's view");
        assert_eq!(linux_policy("tmpfs", false, false, false), DiskEncryption::Unknown);
        assert_eq!(linux_policy("nfs4", false, false, false), DiskEncryption::Unknown, "not this disk");
    }
}
