# Spec: Desktop, Headless and AgentMux Web: one table of where they differ, and one place in the code that decides it

**Status:** active — approved 2026-12-04. Step 1 of section 6 (the kind, the table, the launcher's parse, the ratchet and its baseline) shipped in PR #9045 (the build's first PR), and step 2 (the page is told the kind and the table) after it; step 3 shipped in PRs #9052, #9056, #9057, #9060, #9062, #9065 and #9067; step 5 (the ratchet at zero with no baseline file, the old checks deleted) follows it; step 4, AgentMux Cloud setting the variable, remains.
**Owner:** AgentA. **Date:** 2026-12-04. **Task:** Spec #2812, build #2813. Read from agentmux `origin/main` at `81ed1d70a7`. Readers before the operator: Lazo (Headless), Korp (AgentMux Web).

## 0. Summary

One `agentmux-srv` runs as three products. They are meant to be the same wherever they can be, and today nothing in the code says where they are not:

- **AgentMux (Desktop):** the launcher starts srv and a window host (CEF) shows it. The person's own computer.
- **AgentMux Headless:** srv started directly (`--headless`), opened in the person's browser (`agentmux open`). Usually the person's own computer or a server of theirs; no window host.
- **AgentMux Web:** a workspace AgentMux Cloud runs for the person, reached through AgentMux Cloud in a browser tab. Today it is the same Headless start (`docker/Dockerfile.srv` ends in `agentmux-srv --headless`), so **srv cannot tell Web from Headless**.

What was found on `main` (the reason for this spec):

1. **Four separate "am I headless" answers.** `headless::active()` (srv, set after setup), `startup_mode::headless()` (srv-core, set from `headless::requested()`), the launcher's own `stale_srv::started_headless` (reads another process's arguments), and a container guess (`AGENTMUX_CONTAINER`, mount files) inside `update/install.rs::detect`. They can disagree, and nothing makes a new feature use any of them.
2. **No Web at all.** Every Web-only reason is written as "headless", so a check that is really about one of the two cannot be told from the other.
3. **The page is told nothing once.** The page learns the install from the update status (`install === "headless-user"` in `app-update.ts`), session commands from "is this a browser signed in to a headless srv" in `command-registry.ts`, and the window's capabilities from the CEF host. There is no single statement of what this server offers.
4. **Headless shipped with no account sign-in, and its LAN choice was never asked.** Both are exactly the kind of difference that has to be a decision in a table, not an omission found later.

The decision this spec asks for, in two parts:

- **A table** (section 3): every capability, one cell per product, default "same", every difference with its reason.
- **One place in the code** (section 4): one `ServerKind` decided once at start from how srv was launched, one capability table every feature asks, on srv and in the page; a check that fails the build if a feature bypasses it (section 5); and an order to move the existing checks over without breaking any of the three (section 6).

## 1. What the table is, and is not

- **It says what a server offers and what it does by default. It never says who is allowed.** Who may call what is decided by the proof a caller brings (keys, sessions, the host's attestation), as today. The kind is a statement about how this server was started, not a credential: a server told it is Web gains no authority anywhere, and no other machine takes the kind as proof of anything.
- **Parity is the default.** A cell says "same" unless there is a reason, and the reason is in the cell. A new feature is "same" in all three unless its row says otherwise.
- **Two separate axes.** The *server kind* (who runs this srv: Desktop, Headless, Web) is not the *build kind* (stable, dev, a local build; `agentmux_common::build_kind`) and not the *channel* (the name of a data folder and an identity in the relay registry). A channel name stays an identity: nothing reads it to choose a behavior. Build-kind checks stay on build kind.
- **The window host's own abilities** (what the CEF host can do for a window: zoom, drag-out, the native menu) stay the host's capabilities. A feature that needs both asks both: it is offered when the server offers it and the page's host can do it.

## 2. The three, as launched

| Kind | How it is decided at start | Who is there |
|---|---|---|
| `Desktop` | srv started by the launcher, or directly with no kind flag (a dev build, `task dev`, the tests) | the launcher and window host; a person at the computer |
| `Headless` | `--headless` (or `AGENTMUX_HEADLESS=1`), with no `--server-kind` | no host; a browser session the person opened with `agentmux open` |
| `Web` | `AGENTMUX_SERVER_KIND=web` (or `--server-kind web`), given by AgentMux Cloud's environment for the workspace; it starts the same way Headless does | no host of the person's; AgentMux Cloud signs the person in |

It is decided **once**, in `main`, before anything else starts, from those arguments and nothing else: not from settings, the channel, a hostname, a container, a registered host, or whether a cloud variable is present. A conflict (for example `--headless` and `--server-kind desktop`) refuses to start. `--headless` keeps meaning Headless, so every existing install and script is unchanged.

## 3. The table

Ids are the names in code (`caps.<id>`). A cell is "same" (as the Desktop cell on its left, or as Desktop when it is the first) or the difference with its reason. "Confirm" marks a cell I could not settle from the code; section 8 lists who confirms what.

| Id | Capability | Desktop | Headless | AgentMux Web |
|---|---|---|---|---|
| `account.sign_in` | AgentMux account and MuxBus sign-in | The person signs in from the app. Optional: AgentMux works signed out (as today). | **Optional, off by default**: nothing nags. The person signs in from the Headless page (and from a command, if #2811 adds one) if they want the relay; the same sign-in flow and stored tokens as Desktop. Reason: the server may be a machine with no browser of its own, and the person chose not to be signed in until they say so. | **No sign-in screen, and no sign-in button.** The person is already signed in to AgentMux Cloud to reach the workspace, so the account is given by the host (`account.source`). Reason: asking again would be a second login for the same person. |
| `account.source` | Where the account comes from | The person (their own sign-in) | The person (their own sign-in) | AgentMux Cloud (given; the server holds no sign-in of its own, see Q2) |
| `account.sign_out` | Signing out | In the app | Same as Desktop | None in the workspace: leaving is signing out of AgentMux Cloud, which ends the page's session. |
| `relay.connect` | The cloud relay (messages between a person's AgentMuxes and agents) | Connects once signed in, presence by the `cloud:publishpresence` rule | Same | **Off for now (Q2).** A workspace holds no relay account: the person's own account is never placed in a workspace. Its agents reach other machines only through what the person opens in the page. |
| `lan.discovery` | LAN discovery (mDNS and the LAN listeners) | Off until the person turns it on (`network:lan_discovery`, default off; the Windows firewall prompt is why) | Same default, **and asked once at setup** (`agentmux setup`, the install's first start). The answer is the same setting. A non-interactive install asks nothing and stays off. Reason: the choice was never put to the person, and a server is the place people most want it (or most want it off). | **Never offered.** The workspace is not on the person's network; the toggle is hidden and the setting is ignored. |
| `listen.shape` | Where srv listens | Loopback, ports from the LAN range so one firewall rule covers every build | Loopback on fixed ports (`--web-port`, `--ws-port`); a browser on another machine goes through a reverse proxy the person runs (`--frontend-dir`, `--allowed-origin`); with `lan.discovery` on it also listens on the machine's LAN address (the web and ws ports plus a viewer port) | Loopback only; the workspace is reached only through AgentMux Cloud. |
| `page.access` | How a page is let in | The window host proves the window (its attestation) | `agentmux open` prints a code the person confirms in their own terminal, from a run that is theirs and not an agent's; only then does the page get a kept browser session (the instance key alone never counts: it is the rule the Headless upgrade's person-only routes rest on). `agentmux logout` ends sessions | AgentMux Cloud signs the person in and vouches for the page. No `agentmux open`, no local session commands. |
| `update.who` | Who updates it, and how | The app: download, then **Upgrade & restart** in the version panel; the launcher swaps and restarts | The person, from the page's version panel and `agentmux update` (`SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03`; the command also works with no server running: it downloads, verifies and switches itself), where the install allows (`headless-user`; a service, a package, a container say why not) | **AgentMux Cloud.** A new workspace start runs the new version (a running workspace keeps its version until it restarts, so the person gets the new one on their next start); there is no update chip and no button. Reason: the person does not run this server and cannot restart it. |
| `update.self_apply` | Does srv replace itself | Yes (the launcher) | Yes where the install kind allows (the helper) | No |
| `secrets.store` | Secret store (API keys, OAuth accounts, relay tokens) | The OS keychain | Owner-only files in srv's data folder by default (a server or container usually has no keychain); `--secret-store keychain` to use the keychain | Owner-only files in the workspace's own storage, never in the browser and never on the person's computer. Reason: there is no keychain in a workspace. |
| `vault` | The Vault (login entries, sharing an entry to a browser profile) | In the app | Same, in the server's own store | Same (it is in the workspace's own store); filling in a page still asks the person's approval, as everywhere. |
| `vault.requests` | What an agent's Vault request can ask the person for | Anything: the form is in the app | Unchanged: the request waits as on Desktop | Only the DeepSeek API key, which the page can take. A request for anything else is answered at once: use the desktop app. |
| `browser.panes` | Browser panes, profiles | Real browser panes (CEF) with their own profiles | **No real panes** (no host). The *streamed browser* is a Chrome on a virtual screen shown in the page, Unix only, on when asked (`AGENTMUX_STREAMED_BROWSER=1`) | Two browsers, neither a real pane: a *streamed browser* inside the workspace (profiles belong to the workspace), and an optional hosted browser the person turns on, billed separately. Vault fill is the workspace's own Vault and still asks the person in the page. |
| `host.open_in_os` | Open a file or folder in the OS file manager, "reveal", drag a file out | Yes, on the person's computer | **Hidden** when the page's browser is not on the server's computer (it can only open something where the browser is); shows a path to copy | Hidden: the files are in the workspace, not on the person's computer; the page offers download where Desktop offers reveal. |
| `host.commands` | Running commands on "this computer" (Terminal, Shell, WSL, SSH) | On the person's computer | Same, on the server's computer, as the server's user (the person said so by starting it) | In the workspace's own environment only; never "this computer". |
| `container.agents` | Container agents | Yes where a container runtime is installed | Same | **Off.** The workspace itself is a container with no runtime inside it. |
| `host.build_cache` | Cleaning old agent build folders on its own | Yes, on the real install (never a development build or a test instance), once an hour and when disk space runs low | **No.** A server is started directly and may share its folders with another install, so it does not prune them by itself; `AGENTMUX_BUILD_CACHE_CLEAN=1` turns it on | **No.** The workspace's storage is the workspace's own; Cloud decides its size. |
| `window.chrome` | Window, tray, native menu, global shortcuts, window zoom | The window host | No app window, native menu, shortcuts or zoom: a browser tab. It has a tray icon (the same mark with a Headless badge; status, update/**Restart to update**, **Open in browser**, **Stop AgentMux Headless**) when the user has a desktop session; no icon on a server with no display, in a container or as a Windows service | A browser tab: none of them, and no tray (the workspace has no desktop session) |
| `notify.os` | Notifications | The OS's, from the host | The page's own browser notifications, if the person allows them; nothing when no tab is open | Same as Headless |
| `agents.provider_login` | A provider's own login (Claude, Codex, ...) | Opens in the person's browser from the host | Shown as a URL and code in the page for the person to open on any computer | Same as Headless |
| `billing.limits` | Billing and limits | Nothing AgentMux charges for the app; providers bill their own | Same | **Nothing in the workspace page**: the balance and runway are the Cloud console's, and the stopped screen's price line is the only price a workspace page shows. srv has no billing code. |
| `telemetry` | Usage telemetry | None (the `TelemetryUpdate` call is accepted and ignored) | Same | Same: no usage telemetry is sent by srv. What AgentMux Cloud records to run the workspace is Cloud's (private). |
| `crash.reports` | Crash reports | On Windows, a dump written on the person's disk by srv's crash monitor (and the host's hang dump); elsewhere what the OS keeps; never uploaded by itself | Same **on Windows only**: srv's out-of-process crash monitor is Windows-only, so Headless on macOS and Linux writes no dump of its own, only what the OS keeps | No dump of srv's own (a Linux workspace, like Headless on Linux); what the workspace's task logs hold is Cloud's to read. |
| `lifecycle.stop` | Who starts and stops it | The person: it runs until they quit it | Same: it runs until the person stops it (or the service manager does) | **AgentMux Cloud**: it stops itself when idle (the page shows a countdown and a Keep running button), and Cloud starts, stops and restarts it; a stopped workspace shows a stopped screen, and the person's files are kept between runs. Reason: a workspace costs money while it runs. |
| `time.zone` | Whose time zone "local time" is: quiet hours, the day a daily limit counts, a schedule that names no zone (UTC on Desktop and Headless, as before), and times written in words | The computer's | Same: the server's computer | **The page's.** The page says its zone when it connects and it is saved, so it holds while no page is open. A page in another zone takes over only when no page in the saved zone is open. Reason: the server's own clock is not in the person's zone. |
| `version.install_kind` | The version panel's install kind | The install's label: portable, setup, store, app, AppImage, deb or rpm | `headless-user`, `headless-service`, `headless-other` or `container` (as `InstallKind` has) | `workspace` (new): the panel shows the version and "updated by AgentMux Cloud", with no button. |
| `disk.warn` | What a low space warning goes by | The space left: under 8% or 10 GB free, then under 4% or 3 GB | Same | **The share used**: at 80% used, then at 90%. The volume has the size the person chose, small enough that a line in gigabytes would warn when it is half full. |

Rows I looked for and found "same" in all three, so they are not in the table: agents and their lifecycle, drones, the Kanban and tasks, MuxAPI tools, presence, memory, the editor, terminals as panes, the file store, settings, the audit log.

## 4. The scaffolding

### 4.1 One kind

New module `crates/common/src/server_kind.rs` (in `agentmux-common`, so the launcher parses a started srv's command line with the same function srv does):

- `enum ServerKind { Desktop, Headless, Web }`, `from_launch(args, env_headless, env_kind)` (pure, tested), and `server_kind() -> ServerKind`, set **once** by `main` right after the command line is read, before any other thread starts (a `OnceLock`; a second set panics in tests, never silently changes). Unset in tests means `Desktop`, as `startup_mode` does today.
- `startup_mode` and `headless::active()` become wrappers over it in the first PR (`headless() == kind != Desktop`), then are removed when their last caller moves.
- The launcher's `stale_srv::started_headless` (it reads *another* process's arguments) calls the same pure function over those arguments, so there is one parse of "what kind was this launched as".

### 4.2 One capability table

In the same module:

```rust
pub struct ServerCaps {            // Copy; one field per row of section 3, named by its id (`account.sign_in` is `account_sign_in`)
    pub account_sign_in: SignIn,   // Offered | OptionalOffByDefault | GivenByHost
    pub relay_connect: bool,
    pub lan_discovery: Lan,        // OptIn | AskedAtSetup | Never
    pub update_who: UpdateWho,     // App | Person | Cloud
    // ... the rest of the 24 rows
}
pub const fn caps_for(kind: ServerKind) -> ServerCaps;   // one exhaustive match, no `_ =>`; "same" cells are the Desktop value
pub fn caps() -> ServerCaps;                             // caps_for(server_kind())
```

Rules for the table:

- **One `match` on the kind, with no wildcard arm.** Adding a fourth kind is a compile error until every row says what it does.
- **A field that needs a decision at run time** (for example the person's LAN answer) is still in the table as the *default or the offer*; the person's value stays in settings. A cell of the table is never a setting.
- **A feature asks by capability name** (`caps().account.sign_in.offered()`), never by kind. Asking `server_kind() == Web` is allowed only inside `server_kind.rs`; a feature that wants it is missing a row.

### 4.3 The page is told once

`SrvInfo` (the `srvinfo` event srv sends on every WebSocket connect, `crates/srv-core/src/srv_info.rs`) gains `kind` and `caps` (a generated type through `gen-rpc-stubs`, like the rest of `SrvInfo`). The page keeps them in one store, `frontend/app/store/server-caps.ts` (`serverCaps()`, `serverKind()`), next to `srv-info.ts`; a reconnect to a different srv replaces them with that connection's. Until the first `srvinfo` arrives the store says "not known" and a feature stays in its quiet state, never in a guess. The page stops deriving anything from `install`, from "a browser signed in to a headless srv", or from the host (`updater`) *about the server*; those become lookups (section 6, step 3).

### 4.4 The two caps in the page

For the window host: unchanged (`cef-api`). A feature that needs both writes `offered = serverCaps().x && host.can("y")` in one place per feature, and a test covers the cell for each kind.

## 5. The check that fails

- **A ratchet**, the `server-kind` check of `scripts/check-import-ratchets.mjs` (its rules are `scripts/lib/server-kind-checks.mjs`, with a test), which already runs in CI and in the merge queue, so no workflow changes. It fails when code outside the allowlist (`server_kind.rs`, `headless.rs`, `startup_mode.rs`, `build_kind.rs`, tests) mentions: `headless::active`, `startup_mode`, the literal `AGENTMUX_HEADLESS`, `"--headless"` comparisons; `local_channel_id()` or `AGENTMUX_CHANNEL` compared with a literal or `starts_with`; in the frontend, `install ===`/`startsWith("headless` and the string `headless-` used to choose a behavior, and `isBrowser`-style checks used to hide a *server* feature.
- **Ratchet first.** It starts with a baseline of today's call sites (`scripts/import-ratchets/server-kind.baseline`, the way the other ratchets work), so it can only go down; the migration (section 6) moves each site and shrinks the baseline, and the last PR deletes the baseline file so any new site fails outright.
- **Rust tests in `server_kind.rs`:** `caps_for` returns a value for every kind and every row (an exhaustive match, checked by the compiler); a test that every id in section 3's table of this spec has a field in `ServerCaps`, and every field has a row (the spec is read with `include_str!`; it is `living` once approved so the path is stable); `from_launch` table-tests (the conflicts, `--headless` alone, `--server-kind web`, the env forms, none, a subcommand such as `migrate` is never a server kind of its own).
- **A frontend test** per feature that takes a capability: each kind's cell, so "Web has no sign-in button" is a failing test the day it regresses.

## 6. What moves, in order

Each step is one small PR, and every step leaves all three working. `Desktop` is the kind when nothing is said, so nothing changes for a desktop install at any step.

1. **The kind and the table exist, nothing reads them yet.** `server_kind.rs`, `from_launch`, `--server-kind` and `AGENTMUX_SERVER_KIND` accepted by srv; `startup_mode` and `headless::active()` become wrappers; the launcher parses with the same function. The ratchet runs with its baseline of today's sites (found: the headless flag in four places, `startup_mode` in two, the channel compared with a name in seven, the install label in one frontend file; step 3 moves each, or says why a channel check is a release channel and not a server kind and moves it to an allowlist). A Web image that still says only `--headless` still reads as Headless.
2. **The page is told.** `SrvInfo.kind` and `.caps`, the store, the generated types. No feature reads them yet.
3. **Existing checks become lookups, one PR each** (the call sites read from `main` today):
   - `bootstrap/network.rs::bind_startup_listeners` (`headless::active()`) -> `caps.listen`.
   - `streamed_browser::enabled` (headless, Unix, `AGENTMUX_STREAMED_BROWSER`) -> `caps.browser.streamed`: Desktop never; Headless when asked (the variable stays, for Headless only); Web on.
   - `update/install.rs::detect` (the headless branch and the container guess) -> `caps.update` (`update/auto.rs` already checks for Headless like the desktop and needs no change); `InstallKind` gains `Workspace`; the container guess stays only as the description of a Headless install (`InstallKind::Container`), never to choose a behavior.
   - `build_cache_service` (`startup_mode::headless()`) -> a field of the table.
   - `dispatch_guard` (`mode.headless`) and `composer_origin` (`headless`) -> `caps.page.access`. The PR that moves these two changes nothing: Headless and Web behave as they do today.
   - Frontend: `app-update.ts` (`install === "headless-user"`) -> `caps.update`; `command-registry.ts` (the session commands) -> `caps.page.access`; the version panel and status chip -> `caps.update.who`; the Headless upgrade overlay stays Headless's own.
   - The account sign-in surfaces: Desktop's sign-in button and `muxbus.login` stay; the Headless sign-in (#2811) and the Web "no sign-in" are rows `account.sign_in`/`account.source`, built on the table from the start (section 7).
   - The LAN toggle (HostPopover) -> `caps.lan`; the setup question for Headless (`agentmux setup`).
   Each PR removes its sites from the baseline.
4. **Web becomes Web.** AgentMux Cloud sets `AGENTMUX_SERVER_KIND=web` in its workspace's environment. An older srv ignores a variable it does not know (it would refuse an unknown *flag*, which is why the variable is the form Cloud uses), so the Cloud change and the srv release need no order: a workspace on an older srv reads as Headless until the srv it runs has step 1. Until then the page offers Headless's optional sign-in to someone who is already signed in, which is why steps 1 and 4 are done before step 3's account rows ship. The cloud side is in the private note.
5. **Ratchet to zero.** When the baseline is empty the file is deleted and a direct check anywhere else fails CI. `startup_mode.rs` and `headless::active` are deleted.

## 7. For the two builds already under way

- **Headless's account sign-in (#2811, Lazo):** build it now, and keep "is a sign-in offered here" in **one function** (`account_sign_in_offered()`), true today. In step 3 its body becomes `caps().account.sign_in.offered()` and nothing else moves. Its default (optional, off by default, no nag) is what the Headless cell says.
- **Web (Korp):** the Web workspace has no sign-in surface to hide today; what it needs from this work is `account.source` and `update.who` in the page, and the variable AgentMux Cloud sets (step 4).

## 8. Decisions and questions

| # | Decision | Recommendation |
|---|---|---|
| D1 | Web is told to srv by an explicit flag (`--server-kind web`), never inferred from a container, a registered host or a variable. | Yes (section 2). Any inference would make a Headless server in a container read as Web, and a mis-set variable would silently remove a sign-in. |
| D2 | Headless asks about LAN discovery once at setup; a non-interactive install stays off. | Yes. |
| D3 | Headless sign-in is optional, off by default, no nag; reachable from the page (and a command, if #2811 adds one). | Yes. |

| # | Question | For |
|---|---|---|
| Q1 | Rows missing from the table that are Web-only. | **Settled (Korp):** the idle stop and the Cloud's start, stop and restart, added as `lifecycle.stop`. |
| Q2 | Does a Web workspace join the relay with the person's account? | **Settled:** no, for the first build. A workspace-scoped, revocable credential issued by Cloud would be a separate design. `relay.connect` is off for Web. |
| Q3 | Which of #2527's Vault-fill checks are Web-only? | **Settled:** none is a row here: Vault fill is the workspace's own Vault and asks the person in the page, as everywhere. |
| Q4 | What the page shows of billing. | **Settled (Korp):** nothing, and it keeps showing nothing. |
| Q5 | The `billing` and `crash` cells. | **Settled (Lazo, Korp):** corrected above (the crash monitor is Windows-only; srv has no billing code). |

## 9. What is not in this spec

No code. How AgentMux Cloud admits a workspace, vouches for the person and starts a workspace is not here, and is kept privately: the table states only what a person sees and what srv offers. The build is a series of small PRs in the order of section 6, each with a changeset.
