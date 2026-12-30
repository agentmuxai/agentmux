# Spec: AgentMux Headless upgrades itself, from its web page and from `agentmux update`, the way the desktop does (task #2793; build #2794)

**Status:** active — approved 2026-12-03 with all six decisions of section 0 as recommended; U1 is PR #8979. Written against agentmux `main` at `0b41a45061`. Security review of section 7: AgentY.

## 0. Decisions, with a recommendation each

| # | Decision | Recommendation |
|---|---|---|
| D1 | One apply path: srv stages and verifies, then a small helper process switches versions and restarts (Headless's counterpart of the desktop launcher), for both the web page and the command. | Yes (section 3). |
| D2 | A browser that was opened the confirmed way (cookie plus tab token) counts as the person for the upgrade click; an agent (instance key alone) never does and goes through the sensitive request. | Yes (section 7). This is the one new security piece. |
| D3 | `agentmux update` upgrades after one question (`y/N`), `--yes` skips it for a run that is the person's (a script they start; not a scheduled job on Linux, section 5), `--check` to only say; with no terminal and no `--yes` it refuses. | Yes (section 5). |
| D4 | Headless checks for a release and downloads it in the background like the desktop does (same `update:auto` and `update:autodownload` settings, same timer, same off switch), then applies a staged release after 30 minutes unless `update:autoapply` is false. | Yes (section 4.1). |
| D5 | A Windows service install is not upgraded from the browser: the page says the exact command; `agentmux update` hands the last step to `agentmux service update`, which asks for administrator rights. | Yes (section 6.3). |
| D6 | Keep two version folders (the running one and the one before it) and remove older ones after an upgrade has held; today the install script keeps every one. | Yes (section 6.5). |

All six are choices between something safe now and something wider later; each can be changed in the build's first PR without touching the others.

## 1. Ask

AgentMux Headless needs an upgrade path as close to the desktop's as it can be, before the beta, in two places: in the web app (the same "a new version is out" notice and **Upgrade** action, then a restart that the page waits through) and on the command line (`agentmux update` does the upgrade, instead of printing the install command). A beta requirement is not held by the feature freeze, so the build is planned as small PRs (section 10).

## 2. Today (read from `main`)

- **The updater is off for Headless.** `update/auto.rs` returns before starting the timer for a headless srv ("neither updates an app"); the status the UI reads (`app.update-status`, event `app:updatestatus`) exists but nothing fills it for Headless, and `InstallKind` (`update/install.rs`) has no Headless kind: a Headless srv is `Unknown`, which never downloads.
- **`agentmux update` only prints a command.** `agentmux_cli/uninstall.rs` says to run `curl -fsSL https://agentmux.ai/install.sh | sh -s -- --headless` again and then `agentmux restart`. The script (`scripts/install/install.sh`) verifies the release against the signed manifest, unpacks the Headless package into `~/.agentmux/headless/<version>` and moves the `current` link; it never removes an older version folder, and the running server keeps running the old one until it is restarted. Windows is the same with `install.ps1 -Headless` (folder `%LOCALAPPDATA%\AgentMux\Headless`, `current` a junction).
- **On the desktop the buttons are the host's.** Download, **Upgrade & restart** and Cancel in the version panel reach srv only as `POST /api/v1/host/app_update` with the host's token (`app_api/app_update.rs`, `ui_handlers::from_host`), which agents, who hold the instance key, cannot send. An agent's `App upgrade` files a sensitive request instead (the super agent decides; the person can veto the countdown) unless the person's own turn asked. A browser page is not the host, so today a Headless page could not press them even if the buttons were shown.
- **The restart is the launcher's.** srv waits for every agent to finish its turn (`update/restart.rs`), then prints `AGENTMUXSRV-UPGRADE ...` on its stderr and the launcher checks the file again and restarts into it (`crates/launcher/src/upgrade_restart.rs`). Headless has no launcher.
- **Pieces already there and reused:** the signed-manifest check with the pinned keys, the "never older or equal" rule and the upgrade floor (`update/signature.rs`, `update/signed_source.rs`, `update/check.rs`); the download and unpack with path refusals (`update/download.rs`, `update/unpack.rs`); the wait for agents' turns (`update/restart.rs`); the sensitive-request path for agents (`upgrade_request`); the page's own "srv is another version: reload" notice (`frontend/app/store/srv-info.ts`); browser sessions that survive a restart (`sessions.bin`, SPEC_WINDOWS_HEADLESS_AS_A_SERVICE section I); the service manager calls behind `agentmux restart` (`agentmux_cli/service.rs`); the Windows service's own update command (`agentmux service update`, same spec section J); the `/health` probe the CLI already uses (`agentmux_cli/process.rs`).

## 3. The design in one paragraph

On the desktop a release goes: srv downloads and verifies, waits for agents, asks the launcher, the launcher swaps and restarts. Headless gets the same shape with the one missing part added. **srv** checks, downloads, verifies and unpacks the release into a new version folder beside the running one (reusing the desktop's code), waits for agents to finish their turns as on the desktop, and then starts a **helper**: the same `agentmux` program, run as a hidden `upgrade-apply` command from the running version's own folder, detached so it outlives the server. The helper waits for srv to exit, moves `current` to the new folder, starts the server the way this install is started (the user service, the logon task, or a detached start), and watches the new version come up. If it does not, the helper moves `current` back and starts the old version. Only when the new version has held does the old folder become the "previous" one. The web page and `agentmux update` both end in this one routine; there is no second implementation.

The helper is the old, trusted version: it never runs code that has not been verified against the signed manifest, and the old folder is never deleted while it runs.

## 4. In the web app

### 4.1 The notice and the buttons

- srv's check, the status and the event work for Headless exactly as for the desktop. `update/auto.rs` runs for a headless srv with the same first check a minute after start, the same six-hour timer, the same back-off, and the same two settings (`update:auto`, `update:autodownload`) and `AGENTMUX_NO_AUTO_UPDATE`. A Headless staged release is applied after 30 minutes by default; `update:autoapply` disables that apply step.
- A new `InstallKind` for Headless (section 6.1) makes `can_download` true where an upgrade is possible, and carries `download_blocked` text where it is not (a container, a package manager, a folder srv cannot write, a Windows service), so the panel says why instead of showing a dead button.
- The page shows the same status-bar chip and version-panel section as the desktop. In a browser the page's `updater` capability is off today, so the chip is hidden; it is turned on for a Headless page, and the buttons call srv directly (4.2) instead of going through the host.
- The version-panel text names Headless by what it does ("will restart the server; agents finish their turns first"), not the desktop's wording about windows.

### 4.2 The click

- **Download** (when the background download is off), **Upgrade & restart**, **Restart now** (skip the wait for agents' turns) and **Cancel** call new person-session routes (section 7.1) that do what `host/app_update` does on the desktop, with the same answers.
- After **Upgrade & restart** the state runs `waiting` (for agents), `restarting` as on the desktop. The page then shows a full-page overlay, "Upgrading to <version>", with the step the helper reports (waiting for agents, switching, starting, checking), keeps reconnecting to the same address, and when the server answers with the new version it reloads itself (4.3). If the helper rolled back, the overlay says "The new version did not start; <old version> is running again" with the reason the helper wrote down.
- The sensitive-request flow for agents is unchanged: `App upgrade` files a request, the super agent decides, the person sees the countdown and can veto it. The in-app countdown panel appears on the Headless page as on the desktop; the person's answer there is a person-session route like the buttons above.

### 4.3 The page after the restart

The browser tab's JavaScript is the old version's. The page already notices a different srv version (`versionSkew()`) and offers a reload. For an upgrade this page started, it saves its state and reloads without asking; for any other tab (a second tab, another browser on the same address) it shows the existing offer. The served page is sent with `Cache-Control: no-cache` for the HTML shell and file names that carry a content hash for the rest, so the reload is the new version and not a cached one (the fix recorded from 0.59.x; the build checks it still holds and adds a test). The browser's open session survives the restart (sessions are kept as digests in `sessions.bin`), so the person is not sent through `agentmux open` again.

### 4.4 MuxAPI

`App version` and `App upgrade` work on a Headless instance with the same arguments and answers; `App health` after the restart shows the new version. Nothing about their gating changes (section 7.3).

## 5. `agentmux update`

```
agentmux update [--check] [--yes] [--version <x.y.z>] [--rollback] [--channel <name>]
```

- **`--check`** asks for the latest release (the same check) and prints what would happen: the version, the install kind found, the folder, what will be restarted, and whether anything would refuse. It changes nothing and needs no running server.
- **No flag:** prints the same plan and asks `Upgrade to <version> now? [y/N]` (default no). `--yes` skips the question for a run that is the person's, a script they start included. A scheduled run on Linux (cron, a systemd timer) is refused: nothing shows whose it is (section 7.2). It is not needed on the defaults, with which a server that the install command installed applies a staged release by itself (section 4.1). With no terminal and no `--yes` it refuses and says why. `--version <x.y.z>` installs that release only when it is newer than the running one (never an older or equal one; the same rule as everywhere). The install script stays the way to install a specific older version or to repair a folder.
- **Server running:** the command asks the running srv (the same key proof `agentmux open` makes before anything is sent, section 7.2) to do the upgrade, then follows the helper's steps on its own terminal and ends with `Upgraded to <version>` or the rollback reason and a non-zero exit. It uses the same agents-finish-their-turns wait as the page; Ctrl-C while waiting cancels the upgrade, not the server. `--now` skips the wait, as **Restart now** does.
- **Server not running:** the command does the whole thing itself with the same library code (download, verify, unpack, switch), then starts the server with the install's own start method and checks it came up. No agents are running, so there is nothing to wait for.
- **`--rollback`:** moves `current` back to the previous version folder (kept for this, 6.5) and restarts, through the same helper. It refuses when there is no previous folder, and when the previous version is below the release's upgrade floor. A rollback is a downgrade, so from inside an agent's process tree it does not run: it files the sensitive request, like every form of this command (7.2).
- **A refusal says what to do, in one line, with the exact command**, for each case that cannot be upgraded in place:
  - no write access to the install folder: the folder and who owns it;
  - a package manager: the program is under `/usr` or `/opt`, or a package owns the path (`dpkg -S`, `rpm -qf`, or Homebrew's prefix). Those belong to the desktop's packages (AgentMux Standard's `.deb`, `.rpm` and cask), which upgrade through their own manager or the desktop's in-app upgrade. The message says which, and names the command;
  - a container (`/.dockerenv`, a cgroup that names one, or `AGENTMUX_CONTAINER`): the image is the version; pull the new image and recreate the container;
  - a Windows service: section 6.3;
  - a version below the release's upgrade floor: the install script, once (the in-app upgrade starts with the first release that carries this feature, so a person on an older Headless runs the install script one time to get it).

`agentmux update --channel <name>` and the global `--channel` flag act on that instance only (8.1).

## 6. The apply: stage, switch, restart, watch, roll back

### 6.1 Install kinds

New variants in `InstallKind`, found from where the running program is (as `install_of` already does, `<base>/<version>/bin/<program>` with a `current` link in `<base>`):

| Kind | Found by | In-app and command upgrade |
|---|---|---|
| `HeadlessUser { base, manager }` | the layout above under `~/.agentmux/headless` (or `%LOCALAPPDATA%\AgentMux\Headless`); `manager` is how the install starts: `systemd --user`, `launchd`, the Windows logon task, or none (started by hand with `agentmux start`) | yes |
| `HeadlessService { base }` | the Windows service's program path under `%ProgramFiles%\AgentMux\Headless` | the command only, section 6.3 |
| `Container` | a container environment (5) | no: pull the image |
| `HeadlessOther` | a headless srv anywhere else (a package, a `cargo run`, a build tree) | no, with the reason |
| `Unknown` | unchanged | unchanged |

`asset_name` for the Headless kinds is the Headless package for this operating system and architecture as the signed manifest names it (`agentmux-headless-<v>-<os>-<arch>.tar.gz`, `.zip` on Windows). The verified manifest, not a file-name guess, says which file; a release without one for this system gives `download_blocked: "this release has no AgentMux Headless package for this system"`, the sentence the install script already says.

### 6.2 The steps

1. **Stage** (srv or the offline command). Download the package and the signed manifest, run the same decision as the desktop (`signature::judge`, the pinned keys, size and SHA-256, the tag equals the manifest's, strictly newer, not below the floor), unpack into `<base>/<new>.new` with the same path refusals as `unpack.rs` (no `..`, absolute, drive or `:` names; a Windows `.zip` needs a reader written the same way), then rename to `<base>/<new>`. A failed or interrupted stage leaves only a `.new` folder, which the next attempt removes.
2. **Smoke-test the new program before anything moves**: run `<base>/<new>/bin/agentmux version --json` and check it says `<new>`. A program that will not even start is refused here, with the old version untouched.
3. **Check for a clash** (8.2) and the one-writer rule: refuse before switching if a desktop AgentMux of another version is running on the same shared folder, because the new Headless would refuse to start beside it.
4. **Wait for agents** as `update/restart.rs` does. The wait can be cancelled; **Restart now** skips it.
5. **Hand over.** srv writes `<base>/upgrade/plan.json` (from, to, the kind and manager, the instance's address and data root, and the time), starts the helper detached from its process tree, and stops itself the normal way. The helper's own stderr goes to `<base>/upgrade/helper.log`.
6. **Switch.** After the server has exited (the helper waits for the process, then for the port to be free), the helper writes `<base>/upgrade/previous` (the old folder's name), then moves `current`: on macOS and Linux a new symlink renamed over the old one (atomic); on Windows a new junction, with the old one removed first (nothing runs from `current` at that moment).
7. **Restart** the way the install starts: `systemctl --user restart` or `launchctl kickstart` (the calls `agentmux restart` makes), the logon task started again, or a detached `agentmux start` for a server that was started by hand. The new program's first start copies the previous version's data forward as on the desktop (`AGENTMUXSRV-MIGRATING copying-previous-version`), so agents and the layout come back as they do after a desktop upgrade.
8. **Watch.** The helper polls the instance's `/health` and waits for the new version to answer with `<new>` (the server's own `srvinfo`), for up to the longest start the desktop allows (migrations included; the helper reads the server's `AGENTMUXSRV-MIGRATING` progress to extend its wait as the launcher does). When it answers, the helper writes `<base>/upgrade/result.json` (`ok`, from, to) and the new version, a minute after it came up, counts as having held.
9. **Roll back on failure.** If the new version has not answered when the wait ends, or exits before it does, or the service manager reports it failed, the helper stops it, moves `current` back to `previous`, starts the old version the same way, and writes `result.json` with `rolled_back` and the reason (the new server's last log lines are copied into it, stripped of anything that is not a plain log line). The old version then shows the reason in its status bar the next time a page opens ("Upgrade to <version> did not finish: <reason>") and `agentmux update` prints it.
10. **Stay alive through the stop.** The helper must outlive the unit it was started from. systemd stops the whole control group of a service, so under `systemd --user` the helper is started as its own transient unit (`systemd-run --user`), not as a child; launchd's job-group kill needs the same care (a separate one-shot job, or the job's `AbandonProcessGroup`); on Windows a detached process of its own process group. **Proved on each platform before the rest was built (2026-12-03, a stand-in server that starts a helper and exits on its own):** under `systemd --user` a plain child is killed with the unit and a `systemd-run --user` transient unit survives and restarts the server through the unit; under launchd a plain child is killed, and both a job with `AbandonProcessGroup` and a separate one-shot job (loaded with `RunAtLoad`) survive and kick the server's job; on Windows under the logon task a child started with `DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP` survives the task ending and restarts the server through the task, while breaking away from the task's job is refused (`Access is denied`), so the helper never asks for it. The helper therefore uses the one-shot launchd job (it works for an install whose plist predates this feature) and, on Windows, the detached start without breakaway.

### 6.3 Windows

- **Logon-task install (`HeadlessUser`)** works as above: the folder is the person's, the server is stopped through its loopback stop, the junction is moved, the task is started again.
- **Service install (`HeadlessService`).** The service's program path is in `%ProgramFiles%` on purpose: nothing a user can change runs elevated (SPEC_WINDOWS_HEADLESS_AS_A_SERVICE B.1). So an upgrade needs an administrator, and a page in a browser cannot show an administrator prompt on a machine nobody is sitting at. The page shows the notice and says "Run `agentmux update` in an administrator terminal" (D5). `agentmux update` stages and verifies into the person's own folder (the same checks), then runs `agentmux service update` from the new program, which holds, hashes and elevates as that spec describes; it does not repeat any of it. A service that fails to start after the move is rolled back by `agentmux service update` (the build adds the watch step of 6.2 to it; today it has none).

### 6.4 macOS and Linux services

`HeadlessUser` with `systemd --user` or `launchd`. The unit and the plist already run `<base>/current/bin/agentmux`, so moving `current` is all the helper changes. The unit restarts on failure only, so a clean stop followed by the helper's own `restart` is not a restart loop. A system-wide (root) unit is not something `agentmux setup` makes today, so it is not a kind; if one is added, its kind refuses in the browser like the Windows service (needs root) and `agentmux update` hands over to a `sudo`-run step the same way.

### 6.5 What stays on disk

The old folder is never removed while it may be needed: after a successful upgrade `<base>/<old>` becomes the previous version and every older folder is removed (the install script's folders today pile up: a Headless that upgrades monthly keeps every version it has had). Removal happens after the new version has held for a day and never touches the running or the previous folder or a folder whose program a process is running from; each removal is logged. `agentmux update --rollback` uses the previous folder. Disk use is not measured here; the build reports the size of a Headless folder in `agentmux doctor` so a person can see it.

## 7. Security

AgentY reviews this section; nothing here widens what an agent may do.

1. **Who may press the buttons.** Today only the host's token may (`from_host`), and the instance key, which every agent on the machine holds, is not enough. A Headless browser has no host, so the person's confirmed browser session stands in for it: a request counts as the person's only with the session cookie **and** the tab token, on the allowed Host and Origin, with `Sec-Fetch-Site: same-origin`. That session exists only after the person confirmed it at their terminal, outside every agent's process tree (SPEC_HEADLESS_SERVER_PACKAGE_AND_LOCAL_WEB_UI section 3). The new routes (`app_update` download, restart, cancel; the answer to an upgrade request) are each declared in a new class, `PersonSession`, in the route table, and the route-table test that fails on an unclassed route gets one more case: a request with the instance key alone, with a cookie alone, with a token alone, and from another Origin each get the refusal; a confirmed session gets the answer. The class does not accept the instance key.
2. **The command.** `agentmux update` proves the server's key the way `agentmux open` does (so a program that is not our server gets no request) and is classed by the check the browser's confirm step uses. This covers every form that restarts the server onto another version: an upgrade, `--rollback` (a downgrade) and `--channel`. From the person's own run (as that step defines it) it is like pressing the button. From inside an agent's tree (an agent running it in its terminal) it is not: the command does not run; it files the same sensitive upgrade request an agent's `App upgrade` files (for a rollback, the request says it is a rollback), and says "asked; the person can approve in the page or with `agentmux update` in their own terminal". When the process cannot be found, or on Linux nothing shows whose it is, it is never taken for the person's.
3. **MuxAPI.** `App upgrade` keeps its gate (the person's own turn starts it; anything else is a sensitive request with the super agent and a veto).
4. **The release is verified in the same way the desktop verifies it.** Pinned keys, the manifest's tag, size and SHA-256, never older or equal, the floor. A package that fails does not unpack. The helper does not re-download; it moves only a folder srv or the command staged and recorded in `plan.json`, whose name must be the plan's `to`, whose program reports that version, and whose parent is the install's own `<base>`.
5. **What the helper checks.** It takes no network input and no argument but the path to its plan. Before it moves anything it checks that the plan's `from` is the version of the program running it, that `to` is newer (for an upgrade; a rollback names the recorded previous folder instead), that the folders are under `<base>`, and, after the switch, that the program it starts reports `to`. These checks catch mistakes (a stale plan, a wrong folder, a bad build). They are not a boundary against a process that can already write to the install base as the same user. The boundaries are the signed-manifest verification when the release is staged (7.4) and who may start an upgrade (7.1, 7.2).
6. **Listeners do not change.** Loopback, one port, the same Host and Origin checks. The helper listens on nothing.
7. **Nothing is logged that is a secret.** The plan and result hold versions, folder names, times and a reason; the log copies plain log lines only.
8. **Windows service:** no change to what B.1 forbids. The only new elevated step is the one `agentmux service update` already has.

## 8. Edge cases

1. **Several channels (instances) on one machine.** They share one install folder and one `current`. Upgrading one moves `current` for all, and restarts only that instance. The others keep running their old version from the old folder until they next restart, so the old folder is kept for as long as any instance runs from it (the removal rule in 6.5 checks running programs). The page and `--check` say which other instances are on an older version than `current`, and `agentmux update --channel <name>` restarts one of them into it without downloading again. An instance's data is its own (carry-forward copies from its own previous version).
2. **A desktop AgentMux on the same shared folder.** A desktop of another version blocks the switch (6.2 step 3, with its version named in the message). The person upgrades or closes the desktop; nothing is changed.
3. **A browser tab on an old frontend,** another browser on the same address, or a viewer on an `ssh -L` tunnel mid-session: they see the existing version-skew offer after the restart; the one that pressed the button reloads itself (4.3). A tunnel's address does not change, so a viewer's tab reconnects to the same place.
4. **The machine goes offline** during a check: the status keeps what it had, as on the desktop. During a download: the partial file is dropped and tried again at the next check, three times at most (the desktop's rule), then left to the click. Offline at the click: the error is shown on the button's panel, nothing has moved.
5. **The disk is full.** Stage checks free space for the package and its unpacked size before it starts and stops with the number it needs; a write that fails midway removes the `.new` folder. The switch step moves a link only and needs no space; the new server's first start needs room for its data copy, which the helper checks before switching (the carry-forward's size is known from the old data) and refuses with the figure.
6. **Agents mid-turn** are waited for, as on the desktop; background processes agents left running are listed, and the restart stops them. Agents resume after the restart as they do after a desktop upgrade.
7. **The power or the helper dies mid-switch.** `plan.json` and `current` agree at every step because the link moves in one operation. At the next start, a server that finds `upgrade/plan.json` with no `result.json` runs the helper's check itself (is `current` the plan's `to`, is this the `to` version, does it answer) and either records `ok` or rolls back. On Windows, where a junction cannot be replaced in one operation, a start that finds no `current` finishes the move from the plan.
8. **Two upgrades at once** (the page and the command, two tabs): one `RUN` lock, as `update/restart.rs` has; the second gets "already upgrading to <version>".
9. **A pre-release or `local` build** upgrades by the desktop's rule (compares versions like a release); a `task dev` build never upgrades.
10. **An instance whose settings turn updates off** (`update:auto` off) still checks when the person asks and still upgrades on a click or `agentmux update`.

## 9. Proof

- **Unit:** kind detection for each layout and for the refusals; asset selection; the plan's checks (wrong from, not newer, folder outside the base, a symlink as the target); the switch and rollback on a temporary directory, including an interrupted move, a program that exits at once, one that never answers and one that answers the wrong version; the route class test of 7.1; the CLI's plan text and refusals; `--rollback` and `--channel` run from inside an agent's process tree file the sensitive request and change nothing, while the same run from outside it proceeds; the offline and full-disk cases of section 8.
- **Container harness, in CI after every release** (like `scripts/linux-upgrade-harness/` and `linux-upgrade-check.yml` for the packages): the previous release's Headless install upgrades to the one just published through `agentmux update --yes`, and through the page's routes with a test session; a corrupted package is refused; a second desktop version blocks it; a new version that exits at once is rolled back; the server is started with a direct start, since a container has no `systemd --user`.
- **Service managers, on the test hosts** (a Linux machine for `systemd --user`, a Mac for `launchd`, a Windows machine for the logon task and the Windows service, each with its host custodian told first): install the previous release, upgrade from the page and from the command, kill the new version on purpose to see the rollback, and check the helper survives the unit stop (6.2 step 10). These runs are scripted and reported once per release by the harness's wrapper, not run by hand each time.
- **Ties to the CI audit and the compatibility gate:** the release's upgrade check is the place both run; the build agrees where the Headless job sits in the release workflow with whoever owns each (the files are `release-core.yml` and the existing Linux upgrade check).
- **Docs** (agentmux-docs, a PR of its own after the build): the Headless page's upgrade section, `agentmux update`'s reference text, the browser's upgrade screen.

## 10. Build order, in small PRs

| PR | Contents | Notes |
|---|---|---|
| U1 | `InstallKind` Headless variants and detection, asset selection, status for Headless, `update/auto.rs` enabled for Headless, `download_blocked` texts, tests | no behaviour for people yet except the notice in the status |
| U2 | The apply routine and the helper (`agentmux upgrade-apply`), per-platform detach (systemd-run, launchd, Windows), switch, watch, rollback, `plan.json`/`result.json`, the recovery at start | **Prove the detach on each platform first**, in a throwaway branch with a log, before the rest of U2 is written |
| U3 | srv: the `PersonSession` route class and the new routes, the browser page (chip, panel, overlay, reload), the MuxAPI check | AgentY reviews the class and the test before merge |
| U4 | `agentmux update` (`--check`, the question, `--yes`, `--rollback`, `--channel`, refusals, the agent-tree path to the sensitive request) | |
| U5 | Windows: the logon-task path, the service hand-off and the watch step in `agentmux service update`; macOS `launchd` proof | on a Windows and a macOS test machine |
| U6 | CI harness job, pruning of old folders (6.5), `doctor` line for size and the previous version, docs | |

Rough size, to be refined in U1: U1 and U4 are each a day; U2 is the large one (three platforms, the detach proof, recovery) at four to six days; U3 about three; U5 and U6 about two each. The build can start on U1 as soon as the spec is approved, and U3 waits for AgentY's review of section 7.

## 11. Not in this spec

- Upgrading Headless through a package manager (there is no Headless `.deb`, `.rpm` or formula today; the desktop's packages are Standard, with their own spec: SPEC_LINUX_PACKAGE_UPGRADE_AND_REPOSITORY).
- Container images: the image is the version; a notice that a newer image exists is the status's job and needs no spec.
- Making the install script do what the command does. It stays as the first install, the way to install a chosen older version, and the repair; its only change is the note about pruning in 6.5 if D6 is taken.
- Upgrading AgentMux Standard (the desktop) or a remote machine's Headless from this one (`App upgrade` with `host` already files that request).
