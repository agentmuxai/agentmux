# Linux — operator guide

## AppImage structure

The AppImage entry point is the **launcher** (since v0.42.x, A0 / PR #1286). When you run the AppImage:

1. `AppRun` → `usr/bin/linux-apprun.sh`
2. On first launch, the script extracts itself to `~/.local/share/agentmux/extracted/<version>/` (~2–3 s one-time). Subsequent launches re-exec from the cache (~1 s).
3. `linux-apprun.sh` execs `usr/bin/agentmux-launcher`
4. The launcher spawns `agentmux-srv` (backend) and `agentmux-cef` (CEF host) as a supervised process group via `PR_SET_PDEATHSIG`
5. The launcher binds a Unix-socket IPC server; the host connects and reports window lifecycle events
6. The host opens the main window and loads the frontend from the embedded `usr/bin/frontend/`

**AppImage contents:**

```
usr/bin/
├── agentmux-launcher              # AppRun entry point — supervises srv + host
├── agentmux-cef                   # CEF host binary
├── agentmux-srv-{version}-linux.x64  # Rust async backend
├── libcef.so                      # Chromium runtime (~613 MB stripped)
├── libEGL.so / libGLESv2.so       # GPU abstraction
├── *.pak / icudtl.dat / …         # Chromium resources
└── frontend/                      # Bundled web UI
```

## Display server

On a Wayland session (`WAYLAND_DISPLAY` set), AgentMux uses **native Wayland** (`--ozone-platform=wayland`, `xdg_toplevel`) under any compositor (Mutter, KWin, etc.), with window transparency included (#1611, #4011). On an X11 session it uses X11.

Set `AGENTMUX_OZONE_PLATFORM=x11` to run under XWayland instead, or `AGENTMUX_OZONE_PLATFORM=wayland` to force native Wayland.

## Window drag

Title-bar drag and floating-pane header drag use `CefWindow::BeginWindowDrag()` — a native AgentMux patch that dispatches `xdg_toplevel.move` (Wayland) or `_NET_WM_MOVERESIZE` (X11/XWayland). The patched `libcef.so` must be present (all release AppImages include it).

Dev builds compile with `--features patched-libcef` automatically via `task build:host:linux`.

See [`docs/cef-build/build-patched-libcef.md`](cef-build/build-patched-libcef.md) for building libcef from source.

## Sandbox blocked by system policy

AgentMux uses Chromium/CEF's kernel **user-namespace sandbox** on Linux (`--disable-setuid-sandbox` — see [`crates/cef/src/app/mod.rs`](../crates/cef/src/app/mod.rs)), not the classic root-owned SUID `chrome-sandbox` binary. This is the right choice for an AppImage, which has no privileged install step to set up a SUID binary — but it depends on the kernel allowing unprivileged processes to create user namespaces at all.

**Ubuntu backported an AppArmor restriction on exactly that** (originally landed in 23.10, later security-patched into 22.04/20.04 LTS too, ~early 2024) that blocks this for any Chromium/Electron/CEF-based application system-wide — this is not an AgentMux bug, and it hit Chrome itself, VS Code, Discord, Slack, and others the same way around the same time. A system that picks up this policy via `unattended-upgrades` will see AgentMux (and everything else using this sandboxing approach) stop working with no code change on either side.

**What AgentMux does about it:** on launch, before ever attempting to start the browser engine, AgentMux checks whether unprivileged user-namespace creation actually works. If it's blocked, a dialog offers three choices:

- **Fix it now** — installs a narrowly-scoped AppArmor exception (`/etc/apparmor.d/agentmux-userns`, granting only the `userns` capability to AgentMux's own binary path — not a system-wide policy change) via `pkexec` (the standard graphical `sudo` prompt on GNOME/KDE). One-time; the exception is written to match every current and future AgentMux version, so it doesn't need reinstalling after an update.
- **Continue without sandbox this time** — proceeds for this session only, with the sandbox disabled (equivalent to `AGENTMUX_UNSAFE_NOSANDBOX=1`).
- **Cancel** — exits.

When the running binary is somewhere the fix cannot name (a development build, the portable `.tar.xz`), the dialog says so, shows the path, and offers only **Continue without sandbox this time** and **Cancel**: installing the profile would not help, and offering it would just ask again.

**An agent's start has nobody to click the dialog, so it does not show it** (task #610). When the host is started from an agent's environment (`AGENTMUX_AGENT_ID` is set: every agent's shell has it, a person's terminal does not), it prints why to stderr, the launcher writes the same reason to its log, and both stop within seconds with exit code `78` (`EX_CONFIG`), without relaunching. Before this, a `task dev` build started by an agent waited behind the dialog for hours with its debug port never opening. The message names the way on:

- `AGENTMUX_UNSAFE_NOSANDBOX=1 task dev ...` runs that one build without the sandbox. It is always an explicit choice; nothing turns the sandbox off for you. What it costs: the browser engine runs web pages with no operating-system sandbox, so a flaw in a page could act with your rights. A look check of your own pane layout, or of pages you wrote, loses nothing you can see; do not browse sites you do not trust in that build.
- To keep the sandbox, run an AppImage or a `.deb`/`.rpm` install after the one-time fix, started from a terminal of your own.

A person's start (a launcher icon, their own terminal) keeps the dialog above.

If neither `zenity` nor `kdialog` is available (headless / minimal window manager, no PolicyKit), AgentMux prints the same explanation to stderr and exits rather than silently proceeding either sandboxed-and-broken or silently unsandboxed.

**Manual alternatives**, if you'd rather not use the dialog:

```bash
# One-time, narrowly-scoped fix (what "Fix it now" does):
sudo bash install-userns-apparmor-fix.sh <path-to-a-file-containing-the-profile>
# (the AppImage's Rust code generates the exact profile text — see
# crates/cef/src/linux_sandbox.rs's build_apparmor_profile())

# Or, run unsandboxed for one launch:
AGENTMUX_UNSAFE_NOSANDBOX=1 ./AgentMux_*.AppImage
```

**`.deb`/`.rpm` installs are covered too** (as of
[`SPEC_LINUX_DISTRO_TARGETS_AND_DOWNLOADS_PAGE_2026_09_15.md`](specs/SPEC_LINUX_DISTRO_TARGETS_AND_DOWNLOADS_PAGE_2026_09_15.md)
Phase 1) — the generated profile includes a stanza for their fixed
`/opt/agentmux/bin/agentmux-cef` install path, and the helper script ships
alongside the binary there.

**The portable `.tar.xz` is NOT covered.** It has no fixed install path by
design (extract anywhere) — a static AppArmor profile fundamentally can't
name a location that doesn't exist yet. If you hit this restriction using
the tarball, the dialog offers no "Fix it now" (see above). Use the AppImage
or `.deb`/`.rpm` instead, or fall back to `AGENTMUX_UNSAFE_NOSANDBOX=1`.

Full design: [`docs/specs/SPEC_LINUX_SANDBOX_APPARMOR_USERNS_2026_08_23.md`](specs/SPEC_LINUX_SANDBOX_APPARMOR_USERNS_2026_08_23.md).

## Log access

```bash
muxlog host                    # tail the CEF host log ([fe] lines = frontend)
muxlog srv                     # tail the backend sidecar log
muxlog host '\[fe\]'           # frontend-only lines
muxlog host cat                # full host log (not tailed)
```

The launcher writes an append-only JSONL event log to `~/.agentmux/channels/<ch>/versions/<v>/data/launcher-events.log` (crash forensics — one JSON object per line). The saga journal is a separate SQLite database at `~/.agentmux/channels/<ch>/versions/<v>/data/db/launcher-sagas.db` — that is what `--diag sagas` reads.

`$AGENTMUX_LOG_DIR` inside AgentMux terminals is the running instance's own log folder, `~/.agentmux/channels/<ch>/versions/<v>/logs/` (under the home override if one is set): the host and srv logs are in it, with the pointer files (`current-host-v<v>.path`) that let `muxlog host` resolve the current file automatically.

## Launcher diagnostics

The launcher runs the full reducer + saga coordinator on Linux (since v0.42.x A1 / PR #1288 — same as Windows). Offline diagnostic commands (no running instance required):

```bash
./AgentMux_*.AppImage --diag sagas   # dump the saga journal (SQLite log of lifecycle events)
```

:::note[Windows-only diagnostics]
`--diag wrr` (window/pool/reducer state) and `--diag srv` (live sidecar query) are Windows-only today — the Unix-domain-socket IPC client for these tools is not yet implemented. See [Platform support](/internals/platform-support/).
:::

## Remote debugging

The CEF host's remote debugger (an unauthenticated CDP server on loopback) is **off in release builds** unless you opt in with `AGENTMUX_CDP_PORT` — any other local user could otherwise connect to it (#3681). Dev builds run it by default. `AGENTMUX_CDP_PORT=<port>` turns it on preferring that port, `=1`/`on` on the default port, `=0`/`off` turns it off (dev builds too); nothing inside AgentMux needs it — the browser API drives CDP in-process.

When it is on, it PREFERS port 9222 (release) or 9223 (dev), but takes an OS-assigned port when that one is busy — which is normal, since multiple instances run in parallel by design. **Do not assume the constant**: it names whichever instance won the race, not the one you want. Read the actual port from that instance's `authkey.dev` (`debug_port`), or from its log:

```
grep 'remote-debugging port' ~/.agentmux/channels/<channel>/versions/<ver>/logs/cef-debug.log
# or, across every live instance:
node -e 'import("./tools/tests/lib/instance-discovery.mjs").then(m=>console.log(m.describe(m.listLiveInstances())))'
```


1. Start AgentMux (a release build with `AGENTMUX_CDP_PORT=9222`, or any dev build)
2. Open `chrome://inspect` in another Chromium browser
3. Under "Remote Target", click "Configure…" and add `localhost:<debug_port>` — the value from step 0, not a guess
4. The AgentMux renderer process appears under "Remote Target"

## Single-instance enforcement

The launcher enforces single-instance per `(data_dir, version)` pair via a Unix domain socket. Socket location:

- Primary: `$XDG_RUNTIME_DIR/agentmux/{hash16}.sock`
- Fallback (no `$XDG_RUNTIME_DIR`): `/tmp/agentmux-{uid}/{hash16}.sock`

Opening a second instance sends an `open_new_window` command to the running launcher and exits immediately.

## Known limitations (as of v0.43.x)

| Feature | Status |
|---|---|
| Splash screen | Not yet implemented (Windows + macOS have native splash screens) |
| Window transparency | Works on native Wayland (per-pixel, applies live) and X11 (`_NET_WM_WINDOW_OPACITY`). See SPEC_TRANSPARENCY_MACOS_LINUX_2026_07_01 §3.2 |
| Owned-window floaters (`transient-for` + destroy-with-parent) | Phase B, not yet implemented — floaters open as independent top-level windows |

**Correction (2026-09-15):** this table previously listed `.deb` as
"Produced by CI builder (`agentmuxai/agentmux-builder`) only" —
`agentmuxai/agentmux-builder` does not exist in the org and never did as far
as this repo's history shows; that line was stale since at least
2026-06-06. `.deb` (and a portable `.tar.xz`, a `.tar.gz` through v0.59.24) are now built by this repo's
own `build-linux.yml` / `task package:linux:deb` / `task package:linux:tarball`
— see the Package formats section below.

## Package formats

| Format | Local build | Install | Notes |
|---|---|---|---|
| AppImage | `task package:linux` | Extract-and-run, no install step | Primary format; self-registers a desktop entry on first launch via `install-linux-desktop.sh` |
| `.deb` | `task package:linux:deb` | `sudo apt install ./AgentMux_<version>_amd64.deb` (or `sudo dpkg -i`) | Installs to `/opt/agentmux`, wrapper at `/usr/bin/agentmux`. Built via [`fpm`](https://github.com/jordansissel/fpm); requires `gem install fpm` for local builds |
| `.rpm` | `task package:linux:rpm` | `sudo dnf install ./AgentMux-<version>-1.x86_64.rpm`. The release asset is unsigned, so plain `rpm -i` refuses it on Fedora 45 | Same `/opt/agentmux` install layout as the `.deb`. Built via `fpm`; also requires `rpmbuild` (`apt-get install rpm` on Debian/Ubuntu, or `dnf install rpm-build` on Fedora) |
| Arch package (`.pkg.tar.zst`) | built by the release (`build-arch-package.yml`, from `packaging/arch/PKGBUILD`) | `sudo pacman -U agentmux-<version>-1-x86_64.pkg.tar.zst`, or from AgentMux's repository (below) | Same `/opt/agentmux` layout as the `.deb`; for Arch, Omarchy, Manjaro and EndeavourOS. The release asset is unsigned; the repository serves it with a signature |
| `.tar.xz` | `task package:linux:tarball` | Extract, run `./AgentMux/agentmux.sh` | No install step, no packaging tool dependency — closest Linux equivalent to the Windows portable .7z. `install.sh` and the first start of each version write the app-launcher entry and icons (`~/.local/share/applications/agentmux-<channel>-<version>.desktop`, `Exec` = `~/.local/bin/agentmux` when that links to this `agentmux.sh`), and remove the older versions' entries of the same file |

### Arch, Omarchy, Manjaro and EndeavourOS: the pacman repository

AgentMux's repository on `packages.agentmux.ai` is signed with the same key as the apt and dnf ones. Add the key and the section once, as pacman asks of any third-party repository (the package never edits `pacman.conf` itself):

```
curl -fsSL https://packages.agentmux.ai/agentmux.asc | sudo pacman-key --add -
sudo pacman-key --lsign-key <fingerprint>
curl -fsSL https://packages.agentmux.ai/agentmux.pacman.conf | sudo tee -a /etc/pacman.conf
sudo pacman -Syu agentmux
```

The fingerprint is the one the downloads page shows for apt and dnf. From then on `pacman -Syu` updates AgentMux with the rest of the system, and the app's own updater stands aside. The app's **Upgrade & restart** still works: it installs the repository's signed package with `pacman -U` (the signature is required, whatever `LocalFileSigLevel` says on the system), and tells you to add the key as above when pacman does not trust it. A partial upgrade (`pacman -Sy agentmux` alone) is not supported on Arch, so the app never runs one. The repository keeps the newest five versions' package files; the database lists the newest, and an older one is installed with `pacman -U` on its file.

### Uninstalling the portable install

A portable install has no package to remove, so the launcher has an uninstaller: `agentmux --uninstall` (or `./AgentMux/agentmux.sh --uninstall` from an unpacked folder). It removes only what installing put in your folders:

- the app-launcher entries (`agentmux-<channel>-<version>.desktop`, `agentmux-links.desktop`) that start this install, and the `agentmux://` default handler in `mimeapps.list` when it names the removed links entry. An entry that starts another file (a dev build, another install, an AppImage) stays;
- the icons in `~/.local/share/icons/hicolor` (`agentmux.png` in each size, `scalable/apps/agentmux.svg`), unless another AgentMux entry is still there and needs them;
- `~/.local/bin/agentmux`, when it links to this folder;
- the program folder, when it is where the installer unpacks it (`~/.local/share/agentmux/AgentMux`). A folder you unpacked yourself is left, and the command to delete it is printed.

It **keeps** `~/.agentmux` (your agents, workspaces and settings) and the entries AgentMux keeps in the system keyring, and says so. `--purge` deletes those two as well, after asking you to type `yes` in a terminal (`--yes` skips the question); it clears the keyring entries with `secret-tool` when that is installed and otherwise tells you to remove the entries named `agentmux` in your keyring app. `--dry-run` lists what would be removed and changes nothing. It refuses to run while AgentMux is running from that folder. The lines `install.sh` added to your shell's startup file to put `~/.local/bin` on the `PATH` (between `# >>> agentmux PATH >>>` and `# <<< agentmux PATH <<<`) are left: delete them if you do not want them.

`--purge` is refused, and nothing is removed, while any AgentMux of yours is running (this install, another install, an installed package or a dev build): they all share `~/.agentmux`, and the uninstaller lists what it found. Quit them all and run it again. `--dry-run` is never refused.

All the formats are built from the identical staged runtime
([`scripts/stage-linux-runtime.sh`](../scripts/stage-linux-runtime.sh)) — same binaries, same CEF runtime, same
BeginWindowDrag release gate — only the final packaging step differs. See
[`docs/specs/SPEC_LINUX_DISTRO_TARGETS_AND_DOWNLOADS_PAGE_2026_09_15.md`](specs/SPEC_LINUX_DISTRO_TARGETS_AND_DOWNLOADS_PAGE_2026_09_15.md) for
the full design and the format still planned (arm64); the Arch package and repository are in
[`docs/specs/SPEC_PACMAN_REPOSITORY_FOR_ARCH_AND_OMARCHY_2026_12_08.md`](specs/SPEC_PACMAN_REPOSITORY_FOR_ARCH_AND_OMARCHY_2026_12_08.md).
