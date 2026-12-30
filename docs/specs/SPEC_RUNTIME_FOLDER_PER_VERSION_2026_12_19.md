# Spec: A setup.exe install keeps a program folder per version, so a running version's files are never replaced

**Status:** implemented by PR #10735 (spec for task #50754, approved; the build is #50755); the second-setup flat cleanup, hard-link deduplication (section 6) and the macOS and Linux real runs are what is left. Follows the stopgap in PR #10711 (setup names the
AgentMux that is in the way and stops).
**Date:** 2026-12-19. Repository: agentmux. Owner: Clamk. Release and launcher path: the platform seat checks the build.
**Related:** `packaging/windows/agentmux.iss`, `packaging/windows/prune-old-versions.iss`, `packaging/windows/running-instances.iss`,
`crates/launcher/src/{main.rs,binary_resolution.rs,old_versions.rs,install_gate.rs,upgrade_restart.rs}`,
`crates/srv-core/src/backend/update/`, `scripts/test-installer-running.ps1`.

## 0. Why

AgentMux's channels (stable, staging, the Headless and local ones) keep their **data** apart, but a Windows `setup.exe` install
has one **program** folder, `%LOCALAPPDATA%\Programs\AgentMux`, and every channel runs from it. Of what is in it, the host and the
server already carry their version in their names (`agentmux-0.60.87.exe`, `agentmux-srv-0.60.87-windows.x64.exe`), so a new
version's files sit beside the old ones. Everything else is shared under a fixed name: the root launcher `agentmux.exe`, the CEF
libraries and resources (`libcef.dll` 294 MB, `chrome_elf.dll`, `libEGL.dll`, `libGLESv2.dll`, `d3dcompiler_47.dll`, `dxcompiler.dll`,
`vulkan-1.dll`, `vk_swiftshader*`, the `.pak` files, `icudtl.dat`, `v8_context_snapshot.bin`, `locales\`), the helper `tools\`, and
the web frontend `runtime\frontend\` (replaced whole by every setup). A staging build still running an older version holds those
files open, and a stable setup cannot replace them: the install ends with "access denied". (PR #10711 makes it say which program is in
the way; this spec removes the conflict.)

A second harm of the same cause: a running old version's files change under it. It loads some of them lazily (the GPU libraries, locale
packs, the frontend a window reloads), so after an upgrade it can crash or show the new version's page against its old host. The
in-app upgrade has the same shape: it works only because the old version has exited first.

Goal: **a setup never replaces a file a running version uses.** The cost is disk (section 6), which the decisions in section 9 weigh.

## 1. Layout

```
%LOCALAPPDATA%\Programs\AgentMux\
  agentmux.exe                    the root launcher (the shortcut, the login entry and the updater's restart target)
  agentmux.ico, unins000.*
  runtime\
    0.60.87\                      one folder per version, complete and self-contained
      agentmux-0.60.87.exe        the host
      agentmux-srv-0.60.87-windows.x64.exe
      libcef.dll ... .pak ... locales\ tools\ frontend\ agentmux-portable.marker
    0.60.85\                      the previous version, kept for the way back
```

- Everything a version needs is in **its own folder**: the host, the server, the CEF files, `tools\` and `frontend\`. The host and
  the server already find their files next to themselves (the host's DLL directory is its own folder, `install_gate` looks for
  `frontend\index.html` beside the host), so they move without a change.
- A file never needs a version in its name inside a version folder, but the host and server names stay as they are (logs, process
  lists, the updater's and the launcher's checks, and security tools that match them keep working).
- **The package is unchanged.** The portable `.zip`, the release assets, the signed manifest and `package-portable` keep today's layout
  (`runtime\<files>`), because a portable folder is already per version (each update unpacks a new folder beside the old one). Only
  the setup moves `runtime\*` into `runtime\<version>\`: `Source: "{#SourceDir}\runtime\*"; DestDir: "{app}\runtime\{#AppVersion}"`.
- macOS and Linux keep their layouts (section 7).

## 2. How the launcher picks the folder

The root launcher is the same file as the version of its own program: it starts **the version folder named for its own version**
(`env!("CARGO_PKG_VERSION")`), not the newest one it finds. `crates/launcher/src/main.rs` selects `runtime\<own version>\` when it
exists, and otherwise today's flat `runtime\` (an install made before this change, section 8) or the exe's own folder (the flat dev
layout, unchanged). `find_cef_binary` looks in that folder for its own version's host first. The fallback "any other versioned host"
stays for the flat layouts only, because in a version folder another version's host is never the right answer.

Consequence: a launcher that was running before an upgrade keeps using **its own** folder, which the setup did not touch; the launcher
started after the upgrade uses the new one. Two channels on two versions run side by side, from two folders.

## 3. The root launcher: renamed aside

`agentmux.exe` at the root is the one shared file left, and a running executable cannot be overwritten (it can be **renamed**). Before
the setup copies its files (the start of the install step, where PR #10711 checks for running programs), it checks that the rename
works and puts the file straight back. It copies the version's folder first and the launcher last, so a setup cut off part way
leaves the old launcher and the old version, which start. Then it:

1. renames `agentmux.exe` to `agentmux.exe.old-<version>` (the version it is, read from the file, else a counter), in the same
   folder, just before the next step;
2. copies the new `agentmux.exe` to the name;
3. at the end of setup, tries to delete every `agentmux.exe.old-*` (a running one fails and stays);
4. the launcher deletes any `agentmux.exe.old-*` that is not running at its next start (the same step that prunes old versions).

If the rename fails (the file is not renameable, a share violation), setup falls back to the PR #10711 behaviour: it names the program
and stops. After this change that is the only program that can conflict, and only when the rename is refused. `unins000.exe`'s
uninstall list removes `agentmux.exe.old-*` (`[UninstallDelete]`).

**The same version, already installed.** Channels share the install folder, so a second channel asks for a version the first one
installed and is running; its folder is then in use, and the check above would refuse. The setup carries the list of its program
files with their SHA-256 (`packaging/windows/install-file-list.ps1`). When every listed file is on disk with that hash, it replaces
no program file, renames nothing and checks for no running program; it exits 0, and the hand-off that ran it starts that version for
its channel (`installed-whole.iss`). This needs nothing from the updater, so it holds for an updater of any version. A missing or
different file takes the ordinary path, and a refusal there names the channel that runs, with the process ids in the log only.

## 4. Pruning: the current version plus the previous one

- The setup keeps this version's folder and the newest older one (the way back, as `KEEP_PREVIOUS = 1` today) and deletes every other
  `runtime\<version>\` that no process uses; a folder in use stays and is tried again at the next setup or launcher start. The rule
  (parse as numbers, older only, the newest `keep` older versions kept) is today's, applied to **folders**, in
  `prune-old-versions.iss` and `crates/launcher/src/old_versions.rs` (`stale_files` becomes `stale_folders`).
- **A folder a running version uses is never removed**, whatever its age: before deleting, the launcher and setup look for processes
  whose executable is under that folder (the check PR #10711 adds); a folder with a running process is skipped. This replaces today's
  reliance on the operating system refusing to delete a loaded file.
- Folders that are not version names (`frontend` of an older layout, `frontend.next`, `frontend.old`, anything else) are not touched by
  the version prune; section 8 handles the old layout.

## 5. The in-app upgrade, the rollback, the uninstaller

- **In-app upgrade (`crates/launcher/src/upgrade_restart.rs`):** the hand-off still waits for the launcher, runs the setup silently and
  then starts `agentmux.exe`. Its success check reads `runtime\agentmux-<version>.exe` and `runtime\frontend\index.html`; they become
  `runtime\<version>\agentmux-<version>.exe` and `runtime\<version>\frontend\index.html`. The old version can keep running while the
  setup installs (a version no longer being replaced), so the hand-off no longer needs the old launcher to have exited, except for
  the root launcher's rename (section 3), which works while it runs. The updater's own text (the restart wait for agent turns) is unchanged.
- **Rollback:** the previous version's folder is kept (section 4), so the way back is to start the launcher against it. The rollback
  action where one exists for a setup install reads the previous folder by name; the build confirms the path and says if one is
  missing (this spec changes no rollback behaviour of Headless or the portable build).
- **Uninstaller:** `[UninstallDelete]` removes `{app}\runtime` as a whole (files and folders), since version folders from earlier
  setups and left-over `agentmux.exe.old-*` files are not in the install's file list. A running AgentMux is named by the uninstaller's
  own check (the stopgap's running-programs check also runs at uninstall start, so the uninstaller names it too).
- **Frontend:** the frontend is a per-version folder inside the version folder, so `SwapFrontend`, `RestoreFrontendIfMissing`,
  `frontend.next` and `frontend.old` in `agentmux.iss` go (they exist because one frontend folder was shared by every version); an
  aborted setup leaves the old version folder untouched, which is the property they were built for.

## 6. Disk

Measured on an install of 0.60.87: the CEF files and resources 376 MB, `tools\` 20 MB, `frontend\` 34 MB, the host 15 MB, the server
110 MB: **about 555 MB a version**. Today a flat `runtime\` holds one copy of the CEF files, `tools\` and `frontend\` plus two hosts and
two servers: about 670 MB. With two version folders kept, the steady state is about 1.1 GB: **+430 MB** over today.

Mitigation, optional and a later step: **hard links.** When a setup copies a file whose bytes equal the previous version's file (the
CEF files change on a CEF upgrade only, about every few months), it creates an NTFS hard link to it instead of a second copy
(`mklink /H` through the setup's `Exec`, falling back to a copy when linking is refused, which it is on a FAT drive and on a network
drive). A hard link is the same data under a second name: deleting a version folder removes one name only, and a new version's file
is a new directory entry, so no running version's file is ever written. The steady state falls to about today's size plus the
changing files. It is a separate decision and PR, so the first build is correct without it.

## 7. macOS and Linux

Read from the code, not run: the install-time conflict is a Windows file-locking effect. On macOS the updater replaces the whole `.app`
bundle (CEF is inside the bundle), and on Linux a `.deb` or `.rpm` is replaced by the package manager and an AppImage is a separate
file beside the old one; on both, deleting or replacing a file a process has open leaves that process its own copy. The version skew
(a running old version loading a replaced file later) can happen there too, and the shared-framework-in-bundle layout means a running
old version keeps the old bundle's inodes until it exits. **Recommendation: no layout change on macOS or Linux.** The build includes one
real run on each (the macOS tester and the Linux tester): an upgrade while a second instance runs an older version, reported as pass or fail
with what the old instance did, so this paragraph is checked and not assumed.

## 8. Migrating an install that has the flat layout

- The first setup with this layout installs `runtime\<version>\` and leaves the **flat files exactly as they are**: nothing there is
  replaced (so a running old version, flat, keeps working, which is the point), and the old flat host, server, CEF files and frontend
  stay on disk. The launcher it installs starts the version folder.
- **The flat files are removed at the second setup after the migration**: once the previous version is itself a version folder, the way
  back no longer needs the flat files, and the setup removes the flat CEF files, `tools\`, `frontend\` and `frontend.*` that no running process uses
  (the process check of section 4). The flat versioned hosts and servers are removed by the ordinary prune as today.
- So the migration release costs the old flat layout plus the new folder for one more release (about +555 MB), which section 9
  asks the operator to accept.
- The flat install made by an older launcher can still be started by it (the old launcher uses the flat folder and never reads the new
  one), so a launcher that is started from a backup copy of an older root works.

## 9. Decisions for the operator

1. **Option A** (a folder per version), as above, at about +430 MB in the steady state and +555 MB for one release while the old flat layout
   is still on disk. Recommended. The alternatives that were weighed: one CEF folder per CEF build (less disk, but the host would have to
   load its libraries from another folder, which touches CEF's loader and every path that assumes libraries next to the host: a much larger
   change on the launcher path), and a program folder per channel (about double the disk always, a second uninstaller entry).
2. **Hard links** to bring the disk back to about today's size: now (in the first build) or as a later PR. Recommended later: the first
   build is correct without it and easier to check.
3. **Keep one previous version** as today (recommended), or none (a way back needs a download).
4. **The portable `.zip` is not changed** (recommended): it is already a folder per version.

## 10. Tests

Unit: the launcher picks `runtime\<own version>\` over the flat folder and over a newer sibling; `stale_folders` keeps this version and
the newest older one, compares versions as numbers, and never returns a folder a running process uses (a fake process list);
`find_cef_binary` in a version folder returns its own host and ignores a sibling version's. The success check of `upgrade_restart.rs`
reads the version folder (the existing Windows tests with fake installers, updated).

Installer (the Windows-runner job `installer-tests.yml`, which already builds the real installer from a stub package, extended):
1. install version A, **start stand-ins for its launcher and host** under their real names from A's folder, install version B: setup
   exits 0, A's files and folder are byte-for-byte unchanged, B's folder is complete, the running launcher was renamed aside and the new
   `agentmux.exe` is B's;
2. the same with the launcher not renameable (an exclusive handle): setup names it and stops, with nothing changed (the PR #10711 behaviour);
3. a third install prunes the oldest folder only when no process uses it, and leaves a used folder;
4. a flat install is migrated: the first setup leaves every flat file in place; the second removes the unused flat files;
5. uninstall removes `runtime\` and the left-over `agentmux.exe.old-*`.
Each check is shown to fail once on the old layout (the setup of 0.60.87 fails check 1).

Real run on a Windows testbed (a real host, real versions): stable installs and upgrades through the in-app path **while a staging
instance runs an older version**, then the old instance is used (a window reload, a new browser pane) and must keep working; the check
runs for the migration release (flat to folder) and the one after it. Then macOS and Linux as in section 7. The platform seat checks
the build, as for any release or launcher change.

## 11. Order of work

1. The installer and launcher change together (one PR cannot be half: the setup writes the folder and the launcher reads it): the layout,
   the launcher's choice, the root launcher's rename-aside, folder pruning, `upgrade_restart.rs`, the uninstaller, the migration, the tests.
   The first release with it is the migration release.
2. The second release: the flat files are removed (section 8) and the migration is complete.
3. Optional: hard-link deduplication (section 6, decision 2).
4. The release skill's step 6a gains one case: upgrade while a second instance runs the previous version.
