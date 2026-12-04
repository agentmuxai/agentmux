# SPEC: First run on a fresh machine: AgentMux is installed first and guides the person through everything else it needs

**Status:** active. Approved. Step 1 of section 9 is built (`agentmux setup --check --json` and `scripts/first-run-check/`, Kanban #49131); steps 2 to 9 are not built and wait for the end of the beta feature freeze. Kanban #49130 (spec), #49131 (build).
**Date:** 2026-12-03. **Author:** Fenn@narko. **Base:** current `origin/main`, read at `cd8be76647`.
**Related:** `SPEC_SYSTEM_TOOLCHAIN_INSTALLER_2026_08_24.md` (the one-click installer for git, Node, npm and Python, built), `SPEC_PROVIDER_SYSTEM_PREREQS_2026_05_18.md` (what a harness needs; partly replaced, see section 2.1), `SPEC_UNIVERSAL_INSTALL_DIALOG_2026_09_23.md` (proposed, not built), `SPEC_ONE_COMMAND_INSTALL_ALL_PLATFORMS_2026_11_01.md`, `SPEC_LAN_FIREWALL_SETUP_2026_10_01.md`, `SPEC_ISOLATED_INSTALL_FOR_NON_NPM_CLIS_2026_11_05.md`, `SPEC_CONTAINER_AGENTS_WORK_FOR_EVERYONE_2026_10_07.md`, and `SPEC_MUXAPI_RECORDING_2026_11_24.md` (draft; the recorded run in section 7 uses it when it exists).

## 1. Summary

A person installs AgentMux on a machine that has nothing else on it: no git, no Node, no Docker, no agent CLI, no sign-ins. Today the app opens to an empty window and the person finds out what is missing one failure at a time: a harness that will not start, a container option that is greyed out with "Docker not detected", a login that has to be found. Each piece has some help already (a Tools step, a Toolchain view, a Docker-missing sentence), but nothing connects them, nothing remembers where the person got to, and nothing has ever been run on a truly fresh machine.

This spec makes the first run one guided path:

1. **A Setup guide** the person can open at any time (and that opens by itself on the first launch of a new install), which asks what they want to do first, shows exactly which tools that needs and why, installs what AgentMux can install itself, hands the person only what is theirs (an administrator prompt, a licence choice, a reboot, a sign-in), and ends on a working first agent.
2. **A saved state** so a cancelled step, a closed window or a reboot resumes where it stopped.
3. **A named answer for every failure** in section 5, each saying what happened, what the person can do, and what to send if they ask for help.
4. **One scripted run per platform on a fresh machine**, which is both the release test (pass or fail per step) and, recorded, the tutorial.

The guide changes nothing for a machine that already has everything: its checks pass and it never shows.

## 2. What exists today (read from main)

Facts below were read from the code at `cd8be76647`. Where a spec and the code disagree, the code is stated.

### 2.1 Tools: detection and install

- **A one-click installer for four tools**: git, Node (with npm) and Python (`crates/srv/src/server/system_install_handlers.rs`). Windows uses `winget install --id ... --silent`; macOS uses `brew install <formula>` and never installs Homebrew itself; Linux uses the first of apt-get, dnf, yum, pacman, zypper or apk, run through `pkexec`. The person is asked in the pane before anything runs; no answer means nothing runs. On Linux Node is the distribution's package, not a current one.
- **Docker and uv are not one-click.** The frontend lists only git, Node, npm and Python as installable (`frontend/app/view/toolchain/toolchain-view.tsx`); Docker and uv show a link and a copyable command. The catalog's `brewFormula: "docker"` is never read and would install only the command-line client, not an engine.
- **The reactive prerequisite check** that fires when a harness is launched is the create panel's Tools step (`create-panel-tools-view.tsx`), which replaced the `AgentPrereqModal` that two older specs still name. The catalog declares each harness's `systemPrereqs` (git for most; Node and npm for the npm-installed ones; `minVersion` for Pi and DeepSeek). When the probe itself fails, every tool is treated as found (`agent-picker-prereqs.ts`), so a broken probe hides a missing tool.
- **PATH:** on macOS and Linux a login-shell and well-known-directory PATH is added (`crates/common/src/toolchain_path.rs`). On Windows nothing refreshes the process PATH, so after an install the person is told to restart AgentMux.
- **Version checks:** after an install the code checks that the binary exists, not that it meets the harness's minimum (winget installs the current Node LTS; Pi needs 22.19, DeepSeek 24.9).

### 2.2 Harness CLIs and sign-in

- npm harnesses install to a shared, versioned folder (`<shared>/cli/<provider>/<pin>/`) with a completion marker; an unmarked folder is cleared (`crates/srv-core/src/backend/cli_install.rs`). Grok and Muse are downloaded as vendor binaries with a pinned SHA-256, a 15 s connect and 60 s stall timeout and no retry (`cli_download.rs`).
- The backend runs `npm` without checking that Node or npm exists; the requirement is enforced only by the UI.
- Sign-in runs in three tiers: piped, a PTY, then a terminal pane (`frontend/app/view/agent/flows/run-provider-login.ts`). AgentMux Cloud sign-in is a hosted-page PKCE flow; in a build without its client id the person sees "isn't configured in this build" and no way forward. The Microsoft and GitHub connectors have no client id yet (`oauth_client.rs`).

### 2.3 Docker and container agents

- Runtime detection (`crates/srv-core/src/backend/container/runtime.rs`): `DOCKER_HOST` first; on Windows only the Docker Desktop named pipe; on Linux rootless Docker, Podman, Docker Desktop, system Docker and system Podman; on macOS Docker Desktop, OrbStack, Colima and Rancher Desktop.
- When none answers, the person reads "Container agents need Docker or Podman, and none answered ... Start Docker Desktop (or your runtime) and send your message again". The picker shows "Container (runs in Docker) — Docker not detected" and disables the option.
- Images are pulled from a public registry, never built locally, with a fallback to the floating tag on a network failure (`container/pull.rs`).
- Nothing installs Docker or WSL, nothing checks the Windows edition or whether virtualization is on, and nothing shows Docker Desktop's licence terms.

### 2.4 Windows, macOS, Linux specifics

- **Windows:** the installer is per-user and needs no administrator rights. An optional task opens the LAN firewall range (`--configure-lan-firewall`, `crates/launcher/src/lan_firewall/`), reading without admin and elevating only to change; managed machines get a distinct exit. The firewall read exists only on Windows. No SmartScreen, Mark-of-the-Web or antivirus handling exists. WSL is used to open shell panes only.
- **macOS:** Apple silicon only (the installer refuses Intel). No detection of the Xcode command-line tools. The app is notarized.
- **Linux:** deb, rpm, AppImage and tarball builds. The one-command installer needs root for the repository path. Desktop arm64 is refused, headless arm64 exists. A sandbox fix for AppArmor user namespaces runs through `pkexec`. Nothing handles SELinux, ufw or firewalld.

### 2.5 First run and tests

- There is no welcome screen, wizard, first-run flow or persisted setup state in the app. `agentmux setup` and `agentmux doctor` exist for the headless server and check the machine, but warn rather than install, and are not in the desktop app.
- The one-command installers (`scripts/install/install.sh`, `install.ps1`) install AgentMux and nothing else.
- CI tests the install scripts (Ubuntu and `windows-latest`). Nothing has ever run AgentMux on a fresh Windows, macOS or Linux machine from install to a working agent: no Windows Sandbox script, no VM script, no fresh-install smoke test.

### 2.6 Offline, proxy, disk, repair

- Proxy support is the environment variables only. There is no proxy setting, mirror option or custom certificate setting. The installers make one attempt with no retry.
- There is no free-space check before an npm install, a download or an image pull.
- Repair exists only for the shared CLI folders. Nothing repairs or removes a partly installed system tool.

### 2.7 What is missing, in one list

Package-manager bootstrap (Homebrew, winget); any Docker, WSL or Podman help beyond links; the Windows edition and virtualization checks; Windows PATH refresh; a version check against the harness minimum; disk preflight; proxy and custom-CA settings and retries; SmartScreen, Gatekeeper and antivirus guidance; Xcode command-line tools; firewall help on macOS and Linux; any onboarding state; and the fresh-machine test itself.

## 3. Requirements

R1. A person who has installed only AgentMux can reach a working first agent without leaving the app to read documentation, for each of the three goals in section 4.1.
R2. Nothing is installed without the person seeing what, why, how big, and from where, and agreeing to it (the existing consent step, extended).
R3. The person can skip anything a goal they did not choose does not need, and can add a goal later.
R4. Every step can be cancelled, and cancelled, failed or interrupted steps resume from the guide without repeating finished ones.
R5. The guide uses no more privilege than a step needs, asks for it at that step only, and says plainly when it cannot get it (section 5.1).
R6. Every failure in section 5 has a message that names the cause, the person's options, and a "copy details" for support, with no paths or names that identify the person unless they choose to copy them.
R7. The guide runs the same checks the agents run (one probe, one list of tools), so what the guide says is ready is what a harness launch accepts (no second copy of the catalog).
R8. The whole path is testable on a fresh machine by a script, and the script's pass or fail per step is a release check.
R9. A machine that already has everything never sees the guide on its own.

## 4. The guided path

### 4.1 Start from a goal, not a tool list

First launch (a new install with no agents and no saved setup state) opens the Setup guide in the main pane with one question: **what do you want to do first?**

| Goal | Needs |
|---|---|
| **Run an agent on this computer** (Claude Code, Codex, Gemini, Copilot, OpenCode, Pi, DeepSeek) | git; Node and npm for the npm-installed harnesses; the harness itself; that harness's sign-in |
| **Run an agent that needs no Node** (Grok, Muse) | git if the harness asks for it; the vendor download; sign-in |
| **Run agents in containers** (sandboxed, the direction for most work) | a container engine, the agent image, plus one harness's sign-in; Node is not needed on the host for a container agent whose CLI lives in the image |
| **Connect other computers or my phone** | the LAN firewall range (Windows), AgentMux Cloud sign-in |

The person picks one or more. The guide computes the union of needs, subtracts what the machine already has (the same probe the Tools step uses), and shows the remaining steps as a checklist in this order, which is also the install order because each step needs the one above it:

1. **A package manager** where the platform has none (section 4.3).
2. **git**.
3. **Node and npm**, at a version that satisfies the highest `minVersion` among the harnesses the person will use (the guide installs the version the harness needs, not just any).
4. **A container engine**, only for the container goal (section 4.4).
5. **The harness CLI** (the existing shared install).
6. **Sign-ins**: the harness's account, AgentMux Cloud if chosen.
7. **A first agent**, started with a one-line prompt, so the person sees it answer. This is the success state.

Each row shows: the tool, why this goal needs it (one sentence), what AgentMux will do (install it, or hand it to you), the size, and a Skip with what stops working if skipped. "Install all that I can" does the rows AgentMux can do and stops at the first one it must hand over.

### 4.2 What AgentMux installs itself, and what it hands over

| Step | Windows 10/11 | macOS (Apple silicon) | Linux |
|---|---|---|---|
| Package manager | winget ships with current Windows 10/11; if missing, hand over (the App Installer from the Store) | Homebrew: hand over its installer in a terminal pane, after showing the exact command and that it asks for the person's password and installs the command-line tools | the distribution's own manager is present |
| git | winget, no admin needed for the per-user install where the package allows it, otherwise the system prompt | Xcode command-line tools prompt (the macOS system dialog), or `brew install git` when Homebrew exists | distribution package through `pkexec` |
| Node, npm | winget Node LTS, then a PATH refresh (section 4.5) | `brew install node` | distribution package; when it is older than the harness minimum, offer a per-user Node from the official archive into the AgentMux folder (no root), shown as a decision (section 8, D3) |
| Container engine | section 4.4 | section 4.4 | section 4.4 |
| Harness CLI | AgentMux (existing) | AgentMux | AgentMux |
| Sign-in | the person (consent and, where asked, a code) | the person | the person |

Always handed to the person, never done silently: an administrator or password prompt, a licence choice, a reboot, a sign-in, a download from a site other than the one named on screen.

### 4.3 Missing package manager (the bootstrap gap)

- **macOS without Homebrew:** the guide shows the official one-line installer and why Homebrew is needed, then runs it in a terminal pane the person can see and type their password into. AgentMux never sees the password. When the command finishes, the guide re-probes and goes on.
- **Windows without winget** (a Windows 10 build before App Installer, or a managed image): the guide offers the Store page for App Installer and, as the alternative, the direct download link for each tool, with the same size and source line. It does not try to install winget itself.
- **Linux** always has a manager; the case is "no `pkexec`", handled in 5.1.

### 4.4 Container engine

The container goal checks for an engine with the existing detection and then:

- **An engine answers:** continue to the image pull (with the size shown first and a disk check, section 5.8).
- **Docker Desktop is installed but not running** (Windows pipe absent, macOS socket absent): the guide offers to start it, waits with a visible progress line and a time limit, and says what it is waiting for.
- **No engine:** the guide says what each choice means, in one screen:
  - **Windows 10/11 Pro, Enterprise, Education:** Docker Desktop (needs WSL2 or Hyper-V; a reboot is likely). The guide shows Docker's licence terms in one sentence and a link, says that larger companies need a paid subscription, and states that AgentMux does not accept the licence for the person: the Docker installer shows its own. The person chooses to continue.
  - **Windows Home:** Docker Desktop with the WSL2 backend (supported on Home), and the guide first checks WSL2 and virtualization (section 5.3).
  - **macOS:** Docker Desktop, or OrbStack or Colima (lighter, licence differs); the guide recommends one and shows the others.
  - **Linux:** Docker Engine or Podman from the distribution's repository (rootless where the distribution supports it); the guide shows the commands for the detected distribution and runs them only through `pkexec` after consent.
- After install, the guide re-probes the engine, then pulls the agent image and starts a one-line test container to prove the whole path works.

AgentMux does not install an engine silently, because the engine's licence and a reboot are the person's call. It does everything around the choice.

### 4.5 PATH after an install (Windows)

A running AgentMux does not see a tool that a Windows installer just added to the machine PATH. The guide, after any Windows install, re-reads the machine and user PATH from the registry, applies it to AgentMux's own process environment and to new agent shells, and re-probes. Only if the tool still is not found does it say "restart AgentMux", with a button that restarts the app and returns to the guide at the same step (section 4.6). This replaces today's note.

### 4.6 Remembering where the person got to

A small record in the AgentMux data folder (the goals chosen; each step's state: not started, running, done, skipped, failed with a code; a started-at time for a step that could be interrupted) is written before each step starts and after it ends. On launch, if a step is "running" and nothing is running it, the guide treats it as interrupted, re-probes (the tool may have installed), and offers Resume or Redo. A reboot between steps (Docker Desktop, WSL) is resumed by the same record: AgentMux relaunches into the guide at that step if the person chose "restart for me" (a per-user login item, removed when setup finishes). The record holds no secrets and no personal paths beyond the data folder.

### 4.7 Where it lives, and a way back

The guide is a pane type opened by the first launch, from the Toolchain view, and from a "Set up" item in the command palette and the Help menu. The Toolchain view stays as the read-only list and links to the guide for fixes. Closing the guide never discards state.

## 5. Edge cases and errors

Each row is what the person sees and can do. The text is written once in the locale file; the cause code goes in "copy details".

### 5.1 No administrator rights, or a managed machine

- **Windows:** user-level installs are used where the package allows it. When a step needs elevation and the person is not an administrator, or a policy blocks it, the step shows "this needs an administrator" with: ask your IT team (copy a one-paragraph request naming the tool, the version and why), use the portable alternative where one exists (Node and git have per-user archives), or skip. The firewall helper's existing "managed" exit is shown the same way.
- **macOS:** a standard (non-admin) user cannot install Homebrew; the guide says so and offers the per-user alternatives (Node from the official archive into the AgentMux folder; git from the command-line tools if present).
- **Linux:** no `pkexec`, no `sudo` for the person: the guide shows the exact command for an administrator to run, and re-probes when the person says it is done.

### 5.2 Offline, proxy, TLS inspection

- Before any download the guide runs one reachability check against the exact hosts it will use (the package source, the vendor download, the registry) and shows which are unreachable.
- **Offline:** "AgentMux can't reach X. Check your connection, then Retry." The finished steps stay finished.
- **Proxy:** a Network field in the guide (and in Settings) for an HTTP(S) proxy, applied to AgentMux's own downloads, to the npm installs it runs (`npm_config_proxy`, `npm_config_https_proxy`) and to the image pull; the system proxy and the standard environment variables are read as the default.
- **TLS inspection** (a certificate error from a corporate firewall): the message names it ("the connection's certificate was issued by something your computer doesn't trust") and offers a custom CA file setting, passed to npm (`cafile`), to AgentMux's own HTTP client and to the engine's trust store instructions; it never offers to turn certificate checks off.
- Downloads retry up to three times with backoff on a network error (not on a hash mismatch, which stops and says the file is not what was expected).

### 5.3 Virtualization, WSL2, Windows edition

- On Windows the container goal first reads the edition, whether virtualization is enabled (firmware flag), and WSL2 status. Results and what each means:
  - **Virtualization off in firmware:** "Containers need virtualization, which is switched off in your BIOS or UEFI settings." Steps to enable (a short, vendor-neutral screen), a reboot is needed, then Resume. The guide cannot change it.
  - **WSL2 missing:** offer `wsl --install` (needs admin and a reboot), with the person's consent and the resume record from 4.6.
  - **Windows Home:** continue with the WSL2 backend; Hyper-V-based options are not offered.
  - **A virtual machine without nested virtualization** (a test VM): say that containers need nested virtualization enabled on the host, or use the no-container goal.
- On Linux and macOS this section does not apply, except macOS on an Apple-silicon VM, where the engine's own error is shown plainly.

### 5.4 Docker and other engines

- **Licence terms** are in 4.4; the guide never installs Docker Desktop on the person's behalf without that screen.
- **Installed but not running:** 4.4. If it does not become ready in the time limit, show its own error if it left one, and "open Docker Desktop".
- **Another engine** (Podman, Rancher Desktop, OrbStack, Colima): the existing detection finds them; the guide shows which one it found and uses it, with a note when a Windows Podman machine is not detected by the current check (a known gap, to be closed in the build).
- **A permission error on the socket** (Linux): the existing docker-group sentence, with the exact command, and "log out and back in" noted.
- **Rootless Docker and SELinux:** the guide detects rootless and sets `DOCKER_HOST` for itself; when SELinux blocks a bind mount, the error is named ("the security policy on this system blocks the mounted folder") with the `:z` label as the fix AgentMux applies on request.

### 5.5 Old Node, version managers, PATH

- **Node older than the harness needs:** the guide says which harness needs which version and offers the upgrade (winget upgrade, brew upgrade, or the per-user archive).
- **nvm, volta, fnm, asdf:** detected by their shims on PATH; the guide does not replace them. It checks the version the *agent shell* sees (a GUI-launched app often sees a different PATH than a terminal), and if the version manager only works in an interactive shell, says so and offers the per-user Node as the alternative.
- **PATH not refreshed until a new session:** handled for Windows in 4.5. On macOS and Linux the login-shell PATH is re-read after each install.

### 5.6 Antivirus, SmartScreen, Gatekeeper

- **SmartScreen** on the AgentMux installer is outside the app; the install page and the one-command installer say what the dialog means. For files AgentMux downloads itself, the guide reports a blocked or deleted file by name ("this file was removed after download, which is what antivirus software does to files it doesn't recognise") with the vendor's hash and a "retry" and an "add an exclusion for the AgentMux folder" instruction (shown, not applied).
- **Gatekeeper:** a vendor binary (Grok, Muse) that macOS blocks is reported with the system's "Open Anyway" path in Settings and a Retry. AgentMux's own app is notarized and does not hit this.
- A quarantined or truncated download is detected by the existing SHA-256 check and is never run.

### 5.7 Partial or failed install; repair and uninstall

- A failed step shows its cause code, the last lines of the installer's output, **Retry**, **Skip** and **Copy details**. A step that failed after changing the system (a tool half installed) is re-probed before Retry, so a retry does not double-install.
- A "Repair" action on the Toolchain view re-runs the guide for the goals the person chose, from the saved record.
- **Uninstall** of AgentMux stays as today (the program folder and the LAN rules). The guide's own finished state can be cleared. AgentMux does not remove git, Node or Docker, because the person may use them elsewhere, and says so in the uninstaller and in the guide ("these tools stay on your computer; here is how to remove them").

### 5.8 Low disk

Before an npm install, a vendor download or an image pull, the guide reads free space on the target drive and compares it with the step's size plus a margin (the images are large). Under the need: "This needs about N GB and the drive has M GB free", with a link to the Toolchain view's folder sizes and the existing cleanup actions; the step does not start. A disk that fills during a step is reported with the same message and the cleanup of the partial folder.

### 5.9 Platform-specific

- **macOS, Xcode command-line tools:** `git` on a bare Mac triggers the system's install dialog; the guide detects the shim without a real git, explains that a system dialog will appear, waits for it, and re-probes. A cancelled dialog is a skipped step.
- **macOS Intel:** the installer already refuses; the guide never starts there.
- **Linux sudo:** covered in 5.1; the guide never runs `sudo` in a way that needs a typed password it could capture.
- **Linux arm64:** the desktop app is refused by the installer; the guide on headless arm64 offers the headless goals only.
- **Linux firewall:** where `ufw` or `firewalld` is active, the LAN goal shows the exact command to open the port range, run only through `pkexec` on consent (a build item; today only Windows has it).
- **AppImage without FUSE, AppArmor user-namespace restriction:** the existing sandbox fix is named in the guide when it triggers, with its `pkexec` consent.

### 5.10 Sign-in dead ends

- A build without a cloud client id says "Signing in to AgentMux Cloud isn't available in this build" and the guide skips it instead of ending on a dead screen.
- A browser that cannot open (a headless machine), a sign-in the person closes, or a code that expires each show a "try again" and a "use a code on another device" where the provider supports it.
- A connector with no client id is not offered in the guide.

## 6. How it is built, so the guide is not a second copy of anything

- **One catalog.** The guide reads the harness `systemPrereqs`, the toolchain catalog and the system-install table already in the repo. Adding a tool or a harness changes the guide with no new code. The Toolchain view's probe becomes the guide's probe.
- **One installer path.** System tools continue through `system_install_handlers.rs` (consent, fixed commands, no shell interpolation). The additions: Docker and WSL steps (catalog rows with `installable: handover`), per-user Node archive, PATH refresh, version-aware verify, disk preflight, proxy and CA settings, and download retries.
- **One record.** A `setup_state` file read and written by srv, exposed over one RPC pair (`setup.get`, `setup.update`) and shown through the pane. Types are generated, so the frontend and the test script read the same shape.
- **One test entry point.** `agentmux setup --check --json` (the existing headless command, extended) reports the same step list and states as the guide, so the fresh-machine script reads the guide's own answers instead of screen-scraping.
- **Accessibility and language:** the guide's text lives in the locale files, every step is keyboard-reachable, and the panel uses the confirm-panel pattern (a panel inside the element, never a window dialog).

## 7. The test that is also the tutorial

### 7.1 One run per platform, from a truly fresh machine

| Platform | Fresh machine | State at start |
|---|---|---|
| Windows 11 Pro | Windows Sandbox (fresh at every launch) | AgentMux installer only; no git, Node, Docker, WSL |
| Windows 11 (second path, reboot and WSL) | a VM with a "clean" snapshot, restored before each run | same, plus virtualization on; exercises the reboot and resume |
| Windows 10 Home | a VM with a clean snapshot | same; exercises Home and the WSL2 path |
| Linux (a current Debian/Ubuntu desktop) | a new VM | AgentMux package only; exercises `pkexec` and the distribution Node |
| macOS (Apple silicon) | a fresh user account or a restored VM image | AgentMux only; exercises the command-line tools dialog and Homebrew |

The Windows Sandbox cannot run Docker Desktop (no nested virtualization), so the container goal is tested on the VM runs; the sandbox covers the no-container goals plus the offline, no-admin and proxy cases below.

### 7.2 The script

A script per platform (a PowerShell file for Windows and a shell file for macOS and Linux, in `scripts/first-run-check/`) does, in order: install AgentMux with the one-command installer; start it with a clean data folder; drive the guide **through its own API** (`setup.update`, `agentmux setup --check --json`), not by clicking, for the pass or fail record; run each goal; at each step assert the expected state and capture a timestamp; finish by starting a first agent and checking it answers. Failure steps are exercised on purpose in separate runs: no network (the sandbox's network disabled), a proxy that refuses, a non-administrator user, a full disk (a small volume), a killed installer mid-step (resume), a reboot mid-setup (resume).

Output: a JSON result per step (`pass`, `fail`, `skipped`, duration, cause code), a short summary, and the log. It is a **release check**: the release process runs the Windows 11 and Linux runs and records the result; the others run when the area changes. A step that passed before and fails now blocks the release until looked at.

### 7.3 The tutorial

The same run is repeated once, deliberately, with the screen recorded (`SPEC_MUXAPI_RECORDING_2026_11_24.md` when it ships, the existing screenshot recorder in `scripts/ui-screenshots/` until then), driven by the person-level path (the real clicks on the guide, so the video shows what the person sees), with cue marks at each guide step. The recording is cut into one clip per goal and published by the content process (the landing and docs); the script's per-step JSON supplies the captions and the chapter times. The run is re-recorded when the guide's look changes, not on every release.

### 7.4 Who drives it, how long, who owns it

- The pass/fail run is automatic and unattended; the Windows Sandbox run takes about 15 to 25 minutes, a VM run with Docker about 40 to 60 minutes (the image pull dominates).
- The recorded run needs the real screen, so it runs on a test machine that nobody else uses at that time, with its owner's agreement.
- Ownership: the harness-install and first-run seat owns the guide and the script; the platform testers (macOS, Linux) own the platform runs on their hosts; the content owner takes the recordings.

## 8. Decisions, each with a recommendation

| # | Decision | Recommendation |
|---|---|---|
| D1 | Does the guide open on its own at first launch, or only on request? | Opens on its own at first launch of a new install with no agents; never again unless asked. |
| D2 | Install Docker Desktop for the person? | No. Show the licence terms, and hand the installer's own licence screen to the person; do everything around it. Offer OrbStack and Colima on macOS as the lighter choices. |
| D3 | On Linux, install a current Node per user from the official archive when the distribution's is too old? | Yes, into the AgentMux folder, no root, shown with its source and size. |
| D4 | Offer to install Homebrew on macOS? | Yes, through a visible terminal pane the person types their password into. |
| D5 | Does the build proceed during the beta freeze? | The guide is a feature; the operator decides. The smallest freeze-safe slice is in section 9 as phase 1 (tests and checks, no new UI). |
| D6 | A proxy and custom-CA setting in Settings? | Yes, and one place the guide, the installers and the image pull all read. |
| D7 | Resume after reboot with a login item? | Yes, only when the person chooses "restart for me", removed on finish. |
| D8 | Release gate: which platforms block a release? | Windows 11 and Linux block; macOS and Windows Home run when their area changes, until a macOS testbed is steady. |

## 9. Build order, in small PRs

1. **The fresh-machine script and `agentmux setup --check --json`**, with the Windows Sandbox and a Linux VM run, reporting today's gaps as failing steps. No UI. This gives the baseline and is the part most likely to fit the freeze.
2. **The catalog and probe unification**, a version-aware verify against the harness minimum, a probe failure that no longer reports every tool as found, the Windows PATH refresh, and disk preflight.
3. **The saved setup state** (`setup_state`, the RPC pair, generated types) and resume.
4. **The Setup guide pane** (goal question, checklist, install, skip, retry, copy details) for the no-container goals, with the section 5 text for the cases they can hit.
5. **Network settings**: proxy, custom CA, retries, and the reachability check.
6. **The container goal**: Docker, WSL and virtualization checks, the engine choice screen, the licence line, start-and-wait, the test container.
7. **Homebrew and winget handover, the per-user Node archive, the Xcode command-line tools step.**
8. **The firewall steps for macOS and Linux**, and the sign-in dead-end fixes.
9. **The recorded run and the published tutorial.**

Each PR changes one layer and ships with its own tests; the script from step 1 is extended in each PR so a step that becomes real turns from failing to passing.

## 10. Out of scope

Installing a person's editor, language toolchains or project dependencies; managing Docker after setup; a graphical installer for AgentMux itself (the existing installers stay); supporting Intel Macs or desktop arm64 Linux; remote or SSH machines (the guide sets up this computer).

## 11. Open questions

- Whether a macOS fresh-machine host will be available for steps 1 and 9 (the macOS testbed is the one that is not steady today).
- Whether the Windows Sandbox's network can be shaped to test the proxy and TLS-inspection cases, or those need a VM.
- Who closes the Podman-machine detection gap on Windows (section 5.4): this build, or a separate fix.
