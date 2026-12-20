# Spec: Headless shows a system tray icon on every platform, with "Open in browser"

**Status:** active — approved 2026-12-20 (task #50708); implementation under task #50709.
**Author:** Sevi@narko. **Date:** 2026-12-19. **Task:** Spec #50708; build #50709.

> **Operator, 2026-12-19:** "the headless should show the systray icon, on all platforms. You would have a shortcut, open in browser."

## 0. Summary

AgentMux Headless has no desktop window: its server is started by `agentmux` and used in a browser tab. Today nothing on the desktop shows that it is running, and its browser page alone is not a shortcut back to it. The `window.chrome` row of `SPEC_SERVER_KINDS_DESKTOP_HEADLESS_WEB_2026_12_04.md` records this as "a browser tab: none of them; `agentmux status` instead of a tray".

This spec gives Headless a system tray icon (Windows notification area, macOS menu bar, Linux StatusNotifier/AppIndicator with a legacy XEmbed fallback) whenever Headless runs in a desktop session for the same user. Its short menu has **Open in browser**, the version, a status line (running, agents working), an update line when a newer release is known or staged, and **Stop AgentMux Headless**. The icon is the desktop icon with a Headless badge and tooltip, so the two running side by side are distinguishable.

The tray belongs to a small helper process spawned by the Headless server, not to srv itself. The helper reuses the desktop tray backends and the macOS accessory pump, and exits with the server; after an upgrade the new server starts a new helper, so the icon comes back with the new version. No separate start-at-login entry is added: the icon comes back after a reboot with the Headless login service that already starts the server.

## 1. When the icon shows

Only **Headless** gets this icon. Desktop keeps the launcher's existing tray, AgentMux Web has no tray, and Headless shows an icon only when all of these are true:

- the running server is `ServerKind::Headless` (not Desktop or Web);
- it is not a container install (including one reached through a host X11 socket);
- a desktop session exists for the user running Headless.

| Platform | Tray backend | Desktop session it needs | No desktop session / service / container |
|---|---|---|---|
| Windows | Notification area icon and menu with `tray-icon` and `muda`, same backends as the desktop tray | The server's process is in an interactive user session with a window station and desktop (the logon task or `agentmux start` in a signed-in desktop) | No icon and no error. A **Windows service** (`AgentMuxHeadless`, session 0), a container, a scheduled start without a logged-in user, or any non-interactive session gets nothing |
| macOS | Menu bar item (`NSStatusItem`) with `tray-icon` and `muda`, driven by the AppKit accessory pump on the main thread (the pump in `crates/launcher/src/splash_mac.rs`: `prepare_headless_app` / `pump_forever`, moved to the shared tray crate) | An Aqua login session with the window server (the `AgentMux Headless.app` launchd agent, `agentmux start` in a logged-in terminal, or a child of the desktop session) | Over SSH, under a launch daemon, or in a container: no AppKit app, no icon, no error |
| Linux | StatusNotifierItem / AppIndicator over the session D-Bus with `ksni`, same backend as the desktop tray; at login it retries while the StatusNotifier host comes up (the desktop's 45 s login wait) | `DISPLAY` or `WAYLAND_DISPLAY`, a session bus (`DBUS_SESSION_BUS_ADDRESS`), and a StatusNotifier host on it | see below |

### 1.1 Linux when StatusNotifier/AppIndicator is not there

- **First:** StatusNotifierItem over the session bus (`ksni`), when a StatusNotifier host is available.
- **Fallback:** where there is no StatusNotifier host but the session is X11 and a legacy system-tray manager owns the `_NET_SYSTEM_TRAY_S<screen>` selection, use a legacy X11 `XEmbed` tray icon (pure X11 through the same shared tray crate; no GTK main loop). This covers X11 desktops without AppIndicator support.
- **Where there is neither** (for example GNOME without the AppIndicator extension, a Wayland compositor with no StatusNotifier host, or a bare `DISPLAY` with no tray manager): start no icon, log one information line, and leave Headless running normally. There is no dialog, no retry loop, and no failed start. `agentmux status` and the browser page still work.

The GNOME caveat of the desktop tray still applies: on GNOME the AppIndicator/Status Tray shell extension is what provides a StatusNotifier host. A machine without one gets the fallback or no icon, never a failure.

### 1.2 No session, no failure

The helper is spawned by the Headless server after its web listener is ready. It checks the session itself: if there is no desktop session, or the server is Web or a container, it exits quietly (exit code 0, one information line at most). The server does not wait for it, does not restart it in a tight loop, and never depends on it: if the tray binary is missing, the helper fails to start, or the OS refuses the icon, Headless runs exactly as it does today and logs one line. `agentmux doctor` does not report a tray failure as a problem.

## 2. The menu

The menu is deliberately short. It is rebuilt whenever its state changes or the platform opens it; while the server is running the helper polls its existing loopback status endpoints every 5 seconds.

| Item | What it shows or does |
|---|---|
| **AgentMux Headless v*x.y.z*** | Heading, not clickable. On a non-default channel: **AgentMux Headless (*channel*) v*x.y.z***. Also the tooltip/title text where the platform has one. |
| **Status** | Not clickable. **Running — *n* agents working** (or **Running — 1 agent working**), **Running — idle** when the server answers and no agent is working, **Starting…** while the server is not answering during startup, and **Not answering** when it stops answering. The working count is the existing `App health` `agents.working` count; degraded messaging is shown as a short suffix (for example **Running — 2 agents working (degraded)**). |
| **Update line** | Nothing when up to date or unknown. When a newer release is known but not staged: **Update available: v*y***. When a release is downloaded, verified and staged (`download.state` is `ready`): **Restart to update to v*y***, which is clickable. On an install that cannot apply its own update from here (a Windows service, a package-managed or unwritable folder): the line stays informational and says **Update available: v*y* — run `agentmux update`** instead of showing a dead button. |
| **Open in browser** | Opens the Headless page at its local URL, signed in through the existing local sign-in (section 2.1). Disabled while the server is not answering. |
| **Stop AgentMux Headless** | Stops the server the same way `agentmux stop` does: it stops the running agents and turns as that command does, leaves the login service installed, and exits the helper and its icon. The next sign-in (or `agentmux start`) starts Headless again. No extra confirmation dialog; the status line above the item already says how many agents are working. |

While a browser sign-in is pending, the menu adds two transient items directly below **Open in browser**: **Confirm browser sign-in: *phrase*** and **Cancel**. They disappear when confirmed, cancelled, timed out, or the browser completes the sign-in. While an update restart is waiting for agents, the menu shows **Updating to v*y* — waiting for agents** and disables starting a second update or stopping the server; when the server stops for the restart the helper exits and the icon goes with it, and the new server starts the new helper (section 4.2).

### 2.1 Open in browser and sign-in

**Open in browser** uses the Headless page's existing local sign-in, not a new key, URL token or bypass:

1. The helper asks the server for a one-time code through the same local-proof request `agentmux open` uses, and opens the user's default browser at `http://127.0.0.1:<port>/auth/enter#<code>` (or the server's declared public origin, as `agentmux open` does). The helper writes the code only into that address, exactly as `agentmux open` does; it is never in a log, file or the menu, and the phrase confirmation covers the same process-argument caveat the existing sign-in spec records.
2. The browser page shows its two-word check phrase. The menu's transient item shows the same phrase. The person compares the two and clicks **Confirm browser sign-in: *phrase***; the helper sends the same confirmation `agentmux open` sends when the person answers `y` there.
3. On confirm, the browser gets the usual session cookie and per-tab token and lands on `/` signed in. **Cancel**, a 60-second timeout, or closing the browser discards the pending session; nothing is signed in.

Because this is the same confirmation flow as `agentmux open`, the tray is just another person-facing confirmation surface, not a weaker way in: a copy of the helper started by an agent (rather than by the Headless server) is refused by the existing person-run check, as `agentmux open` and `agentmux update` are when run from an agent's process tree. If no browser can be launched, the menu item says so and tells the person to run `agentmux open --print` (or `agentmux open` in a terminal); it shows no dialog.

### 2.2 Restart to update

**Restart to update to v*y*** starts the same Headless upgrade the page's **Upgrade & restart** and `agentmux update` start, using the staged release the server already verified. It waits for agents to finish their turns as that path does (the status line and transient text say so), then the server stops, the helper exits, and the upgrade helper switches the install and starts the new server. The new server starts a new tray helper, so the icon returns with v*y*; if the upgrade rolls back, the old version's server starts its helper again. The button is offered only when `AppUpdateStatus.download` says `ready`; if the server refuses for any reason, the reason is shown in the menu as a short line and the icon stays.

## 3. Look

The Headless icon uses the same base mark, sizes and assets as the desktop tray, with one addition: a **Headless badge** on the icon itself, so the two are distinguishable without hovering. The badge is a small corner shape derived from the same icon resources (an opaque dot/square in the accent colour on Windows and Linux; an additional opaque shape on the macOS monochrome template glyph so it stays a template image). It is not a second icon family and does not change the desktop icon.

- **Tooltip / accessible title:** `AgentMux Headless v*x.y.z*` (with the channel on a non-default channel).
- **Menu heading:** **AgentMux Headless v*x.y.z***, so GNOME and other hosts that do not show tray tooltips still identify it.
- **State:** the icon does not change for working agents or attention in this spec; the menu's status line carries that. The desktop's notification hub menu is not copied to Headless.

Visual changes are checked on macOS and Linux before merge under the visual-changes rule, and the build PR carries screenshots from the agent's own build on each platform: desktop and Headless icons side by side where both can run, the full menu, the pending sign-in menu, and the staged-update line (section 6).

## 4. Where it lives in the code, and which process owns it

### 4.1 One tray implementation

The desktop tray already exists in `crates/launcher/src/tray/` (`windows.rs`, `macos.rs`, `linux.rs`, the menu/action model, icons, notifications). This spec extracts the platform pieces into a shared workspace crate, `crates/tray` (`agentmux-tray` library):

- platform backends (`windows.rs`, `macos.rs`, `linux.rs`), the icon resources, and the menu primitives move there; the launcher keeps only its desktop menu and actions (**New Window**, **Start at login**, **Quit AgentMux**, and its notification entries) and calls the shared crate;
- the macOS accessory pump (`prepare_headless_app` / `pump_forever` and its `mark_main_pump_available` / `pump_tick` handshake) moves from `crates/launcher/src/splash_mac.rs` into the shared crate, so the Headless helper uses the same main-thread pump as the desktop;
- the Linux XEmbed fallback of section 1.1 lives in the shared crate too, beside the `ksni` backend; it is pure X11 and adds no toolkit loop.

The launcher's behaviour does not change; the extraction is its own PR with the existing tray tests kept and the shared crate's tests added.

### 4.2 The helper process

A small **`agentmux-tray`** helper binary (built from `crates/tray`, shipped in the Headless package beside `agentmux` and `agentmux-srv`, included in the package workflow's binary lists and signatures) owns the icon, its platform event loop and the menu:

- `agentmux-srv` spawns it after the web listener is ready, only for `ServerKind::Headless`, passing the loopback port, key-file path, channel, home and version. The helper has no listening socket, no command-line or network control surface, and no way to be driven except its tray menu; it reads the server's key file only for the existing local-proof requests, never logs or prints the key, and puts a code only in the `/auth/enter#<code>` address it opens (as `agentmux open` does).
- Session detection and icon creation happen in the helper. If there is no desktop session (or the server is Web/a container) it exits 0 at once. A tray host that appears late on Linux is retried up to the existing login wait; otherwise it exits without an icon.
- The helper polls `/health` and the existing `App health` / `App update-status` answers through the server's loopback address. A missed answer for a short grace period marks the menu **Not answering**; if the server remains unreachable (server stopped or crashed) the helper exits instead of becoming an orphan.
- On a graceful stop or upgrade the server asks the helper to quit; the helper also exits when it sees the server go. During an upgrade the icon therefore disappears while srv is stopped and comes back when the new server starts its helper. If the upgrade rolls back, the old server starts its helper; no old-version helper survives into the new version.
- `agentmux` stays the program a person starts and `agentmux-srv` stays the server; neither grows a GUI event loop. The helper on Windows is a GUI-subsystem binary (no console window); on macOS it is an accessory process (no Dock tile); Linux has no extra toolkit loop.

The package and installer checks must include the helper binary, and the existing macOS signing and Windows package steps must sign/publish it with the other Headless programs.

## 5. Start with the OS

No new autostart or login item is added. The icon is part of Headless, and Headless's existing login service brings it back after a reboot:

| Platform | What starts Headless at login | What brings the icon back |
|---|---|---|
| Windows | The per-user logon task from `agentmux setup --service` (runs `agentmuxw`, which starts `agentmux run`) | At sign-in the logon task starts Headless in the user's interactive session; srv starts the helper, which shows the icon. A Windows **service** starts at boot in session 0 and cannot show a tray icon; use the per-user logon install for the icon |
| macOS | The user launchd agent from `agentmux setup --service` (runs `AgentMux Headless.app`'s launcher) | At login the agent starts Headless in the Aqua session; srv starts the helper and the menu-bar item appears |
| Linux | The systemd user unit from `agentmux setup --service` (`WantedBy=default.target`) | At login the unit starts Headless; the helper uses the session bus/display and the StatusNotifier host (retrying while the host starts), so the icon appears with the session. A headless server login with no display or session bus gets no icon and no error |

`agentmux start` in a desktop session shows the icon while that server runs; `agentmux stop` or the menu's **Stop AgentMux Headless** removes it. `agentmux uninstall` removes the helper with the install and leaves no autostart entry.

## 6. Tests and the smallest first slice

### 6.1 Tests

- **Session detection:** pure tests per platform for interactive desktop vs Windows service/session 0, Aqua vs SSH/daemon, Linux display + session bus + host vs no display/bus, and container/Web/Desktop excluded. No desktop session means no icon and no error logged as a failure.
- **Menu model:** labels and order; version and channel; status strings for 0, 1 and many working agents, starting and not answering; update line transitions (unknown, available, downloading, ready, blocked install); transient confirm/cancel rows; disabled actions while starting or not answering.
- **Platform backends:** the existing tray tests run against the shared crate; Windows spawn failure does not panic or affect srv; macOS queued-create and pump tick tests still pass; Linux chooses StatusNotifier when a host exists, falls back to XEmbed only when an X11 tray manager exists, and otherwise returns no icon; login retry respects its bounded wait.
- **Helper lifecycle:** a fake server shows the helper starts with Headless, exits on stop, and exits when the server disappears; Desktop, Web, a container and a Windows service start no helper; a missing or failing helper never stops srv; an upgrade stop/restart produces one helper for the new server and none for the old one.
- **Actions:** with a fake local-proof server, **Open in browser** mints a code, opens `/auth/enter#<code>`, shows the phrase, confirms and receives the session; Cancel and timeout discard it; an agent-started helper is refused by the existing person-run check; **Restart to update** appears only when staged/ready and starts the same upgrade request; **Stop AgentMux Headless** calls the same stop path as `agentmux stop`.
- **Packaging:** the Headless package contains the helper on all three platforms, the package workflow includes it in the binary lists/checksums/signatures, and `agentmux doctor`/install checks accept it. Windows build verifies the helper is GUI-subsystem (no console window).
- **Platform runs (build PR):** on the agent's own build, check on Windows 10/11, macOS and Linux: icon appears in a desktop session, opens the menu, signs a browser in with the phrase, stops the server, reappears after sign-out/sign-in or reboot with the login service; no icon in a Windows service session, a container, or a displayless server, with no error; Linux checked on GNOME with the AppIndicator extension, GNOME/X11 without it (XEmbed fallback or clean no-icon), and KDE/Wayland where available. Screenshots from the build go in the build PR; macOS and Linux get the visual look check required for visual changes.

### 6.2 Smallest first slice and order

1. **Extract and share the tray code.** Move the backends, icons and the macOS pump out of `crates/launcher` into `crates/tray`; the launcher still behaves exactly as before. Tests move with them and pass.
2. **Helper and Windows end to end.** Add `agentmux-tray`, spawn it from Headless, session detection, Headless badge and tooltip, and the short menu (version, status, **Open in browser**, **Stop AgentMux Headless**) on Windows; ship it in the package; prove it on Windows, including no icon for a Windows service/container/no session. This is the smallest useful slice: one platform with the full process, menu and sign-in flow.
3. **macOS and Linux backends.** Wire the macOS menu bar with the shared accessory pump and the Linux StatusNotifier backend (with bounded login retry); add the Linux XEmbed fallback; carry the same tests and screenshots/look check on both.
4. **Status and update line.** Add the 5-second status poll (running, agents working, degraded) and the update line with the staged **Restart to update to v*y*** action; prove the upgrade and rollback paths with a staged release and a running agent.
5. **Login and packaging proof, then docs.** Reboot/sign-in checks on each platform, package/signing checks, update `SPEC_SERVER_KINDS_DESKTOP_HEADLESS_WEB_2026_12_04.md`'s `window.chrome` cell and the docs page (in `agentmux-docs`) to describe the tray, and attach the platform screenshots to the build PR.

## 7. Not in this spec

- No tray for AgentMux Web, a container, or a Windows service (session 0); no start-at-login toggle in the tray menu (Headless's login service is the one setting).
- No agent list, chat, notifications hub or notification menu on the Headless tray; the browser page remains the UI. This spec does not replace the Headless page.
- No change to the browser sign-in rules, session lifetime, or the person-only confirmation: the tray uses the existing local sign-in and confirmation.
- No new auto-update of Headless; **Restart to update** applies only a release Headless already checked, verified and staged, through the existing upgrade path.
- No desktop tray changes in behavior; it keeps its existing menu and actions, even though the platform code is now shared.
