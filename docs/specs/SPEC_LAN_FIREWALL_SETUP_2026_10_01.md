# SPEC: LAN that works on a fresh install, with no manual firewall steps

**Date:** 2026-10-01
**Status:** active — shipped: the read-only detection (B1, #4151), the viewer port in the check (#8802), the elevated helper `agentmux.exe --configure-lan-firewall` and `--remove-lan-firewall` (4.1) with the installer's "Allow LAN access" task and its uninstall step (4.5) (#8804), which replaces a rule of our name narrowed to an address, adapter or service and never reads an unreadable rule as success (#8831), the verdict with a Set up button in Settings > Paired devices and the host popover, which runs the helper on the person's click and never by itself (#8872), and the fix of a crash the first real run found: the helper released its firewall objects after COM was torn down, when a change needed elevation (this change); a real run on a testbed showed two rules created, a second build at a new path needing neither a prompt nor a new rule (case 5), and both rules gone after remove (case 6); the listener gating (4.2) ships in this change: the deciding measurement, run on 2026-12-05 on a clean Windows 11 test VM with a Public adapter and only Private+Domain rules in place (NotifyOnListen on), showed that binding an uncovered Public adapter — a TCP listener and the UDP 5353 mDNS shape — raises no Windows Security Alert, so LAN listeners bind only on adapters the firewall covers, mDNS stays as it is, and needs-setup is shown before anything listens; remains: the count of prompts for a standard user (a testbed whose administrator has prompts off cannot show it) and Public-network consent (4.4).
**Author:** AgentX (narko), at the owner's request
**Affects:** [`crates/srv/src/backend/lan/listeners.rs`](../../crates/srv-core/src/backend/lan/listeners.rs), `lan_discovery.rs`, [`crates/srv/src/bootstrap/network.rs`](../../crates/srv/src/bootstrap/network.rs), the status-bar LAN indicator and HostPopover, [`packaging/windows/agentmux.iss`](../../packaging/windows/agentmux.iss).

## 1. What went wrong (2026-09-30)

The owner enabled LAN on narko (Windows) and on Area54. Area54 saw narko; narko never saw Area54, and no LAN jekt could be sent. Both ends were running v0.59.1 with LAN discovery on.

- narko's srv started its listeners and registered its mDNS service (`LAN listener started`, `LAN discovery registered mDNS service`) and logged **no warning of any kind**. It simply never resolved a peer.
- Windows Firewall held, for `agentmux-srv-0.59.1-windows.x64.exe`, two inbound Allow rules (TCP and UDP), both scoped to the **Public** profile only. Those are what Windows' "Security Alert" prompt creates, with the profile boxes that were ticked at that moment.
- narko's only LAN adapter (`Ethernet`, network `asaf_5G`) is on the **Private** profile. A Public-only rule does not apply there, so Windows dropped all inbound traffic to the srv: Area54's mDNS announcements (UDP) and any inbound connection (TCP).
- narko still announced itself (outbound is allowed), which is why Area54 saw narko. The asymmetry was the whole symptom.
- The status bar showed LAN as **idle** ("on, nobody out there"), the documented-healthy state. Nothing told the owner it was the firewall.

The machine also held **606** AgentMux firewall rules, one TCP/UDP pair per dev or portable build path.

The owner approved the OS prompt. That is the point: **the prompt cannot be relied on.** It is OS-controlled, its default profile follows the current network, a cancel or a non-admin answer silently creates a *block* rule, and it has to be answered again for every new exe path.

## 2. What the research says

| # | Finding | Source |
|---|---|---|
| R1 | If an existing rule matches the program, Windows shows **no** dialog. The robust pattern is to register the rule *before* the app first listens, not to depend on the dialog. | [comcomponent: installer registration](https://comcomponent.com/en/blog/windows-firewall-business-apps/) |
| R2 | If the dialog is cancelled, or answered by a non-administrator, Windows creates a **block** rule (typically one TCP, one UDP). Block overrides allow, so a later allow rule does not help unless the block is removed. | same |
| R3 | Profiles: Domain, Private (an administrator marks a network trusted), Public (the default for unidentified networks). *"A rule limited to Domain and Private does not apply if the traffic belongs to the Public profile."* Check with `Get-NetConnectionProfile`. | same; [Syncthing forum](https://forum.syncthing.net/t/simplewall-or-windows-firewall-rules-for-syncthing-to-connect-only-on-private-network/18515) |
| R4 | A program rule is bound to the exe **path**. When the path changes, the rule stops matching: keep the path fixed or delete and re-register. | comcomponent |
| R5 | Scope narrowly: exact program path, profile, protocol, and `remoteip=LocalSubnet`. Use a fixed rule *Name* separate from the DisplayName so re-registration is idempotent. | comcomponent; [Microsoft netsh docs](https://learn.microsoft.com/ja-jp/troubleshoot/windows-server/networking/netsh-advfirewall-firewall-control-firewall-behavior) |
| R6 | **Elevated-helper pattern** for a per-user, non-elevated app that listens on LAN (a design proposal for a project in exactly our position): the same exe gets a `--configure-firewall` mode, launched with the `runas` verb; it adds or updates **one** inbound allow rule scoped to the program, for Private and Domain, **removes any block rules** for that program, uses the `INetFwPolicy2` COM API, is idempotent, and exits with clear codes. One sentence of explanation before one UAC prompt, and the choice is remembered. Status is readable **without** admin. | [Weir issue #801](https://github.com/jampat000/Weir/issues/801) |
| R7 | A running process cannot be elevated; only a new process can. So the main app stays unelevated and relaunches itself for the one privileged step. A repeating UAC prompt (Docker Desktop's reboot prompt) is the failure to avoid: do it once, make it idempotent, remember it. | Weir #801; [docker/for-win #13806](https://github.com/docker/for-win/issues/13806) |
| R8 | **mDNS on Windows 10 1703+** is handled by the DNS Client service, and the built-in *"mDNS (UDP-In)"* rule is scoped to that service (`svchost`), not to apps. The Win32 DNS-SD APIs (`DnsServiceRegister`, `DnsServiceBrowse`, desktop apps, Windows 10+) go through it. **Inference, not stated by any source:** an app using them needs no per-app UDP 5353 rule. Chrome, Edge and Teams ship their own responder and so need their own rules. | [Microsoft: mDNS in the enterprise](https://techcommunity.microsoft.com/t5/networking-blog/mdns-in-the-enterprise/ba-p/3275777); [DnsServiceBrowse](https://learn.microsoft.com/en-us/windows/win32/api/windns/nf-windns-dnsservicebrowse) |
| R9 | Peers like Syncthing and KDE Connect document **fixed ports** (22000, 21027; 1714–1764) and Private-profile rules. We cannot: our srv ports are OS-chosen per run. | [Syncthing firewall docs](https://docs.syncthing.net/users/firewall.html) |
| R10 | **macOS 15+** needs `NSLocalNetworkUsageDescription` and `NSBonjourServices`, else it fails closed with no prompt. Caveat: raw UDP multicast sockets may not trigger the prompt; the system Bonjour API does. | [Apple forum thread](https://developer.apple.com/forums/thread/814226); [NVIDIA/Personal-AI-Router #3](https://github.com/NVIDIA/Personal-AI-Router/issues/3) |
| R11 | Managed machines (Group Policy / Intune with local rule merging off) ignore locally added rules. Do not work around it; say so. | comcomponent |

## 3. Where we stand

- srv binds **loopback, OS-chosen ports** at startup and `LanListenerSupervisor` adds LAN listeners on the *same* ports when LAN is enabled (`bootstrap/network.rs`, `lan_listeners.rs`). With ports chosen per run, no port rule can be written, and a program rule is the only option today (R9). Section 4.1 changes the ports so that it stops being the only option.
- mDNS uses the `mdns-sd` crate: raw sockets on UDP 5353, i.e. exactly the app-owned responder that needs its own UDP rule (R8).
- Windows ships three ways: **portable zip** (no installer), **Inno Setup per-user installer** ([`packaging/windows/agentmux.iss`](../../packaging/windows/agentmux.iss), no admin), and **MSIX**. A fresh install has no admin and no rules.
- LAN is **opt-in** (HostPopover toggle). `windows-firewall-fix.md` kept the prompt away by keeping mDNS off. That avoided the dialog but left LAN unusable until the owner hunted for a toggle, and gave no help when it broke.
- macOS already declares both Local Network keys ([`scripts/package-macos.sh:386`](../../scripts/package-macos.sh)). Whether raw-socket mDNS triggers the prompt is unverified (R10).
- **The sidecar's filename embeds its version** (`runtime\agentmux-srv-0.59.1-windows.x64.exe`), and portable and dev builds live at a new path each time. A program rule therefore stops matching on every update, and re-registering it needs another elevation: the repeating-prompt failure R7 warns about. This is why the first draft of 4.1 (one rule per exe path) cannot deliver "one prompt, ever".
- The indicator has `off | idle | peers | error`. A firewall block lands in `idle`, the "healthy" state.

## 4. Design

### 4.1 Fixed LAN ports, and port rules that survive updates

**Core (cross-platform).** srv chooses its web and ws listener ports from a fixed range, `29700..=29799` (first free pair). **The range must sit below 32768:** the OS hands ephemeral ports to outbound connections, and the defaults are 49152-65535 on Windows and macOS but **32768-60999 on Linux**, so a port in either range can be busy on a LAN address while free on loopback, and the startup check only tests loopback (found in review of the first draft, which used `47892..=47991`). The block is also chosen away from well-known neighbours (Syncthing, Synergy, Minecraft, Steam, MongoDB, Kubernetes NodePorts); see `lan_ports.rs`. The loopback and LAN listeners keep sharing a port, as `lan_listeners.rs` requires, and mDNS advertises the actual port. Several instances on one host (channels, portable builds, `task dev`) take successive pairs, so the range holds about fifty. If the range is exhausted srv falls back to an OS-chosen port, and the indicator reports `needs-setup` because that port is not covered by the rule. Headless mode keeps `--web-port` / `--ws-port`.

**Windows rules.** A small mode of the signed host exe (proposed: `agentmux.exe --configure-lan-firewall`, so the UAC prompt names AgentMux) does, via `INetFwPolicy2`, in **one** elevated run:

1. Ensure **two** inbound Allow rules with fixed names, **not tied to any program**: `AgentMux LAN (TCP)` on local ports `29700-29799`, and `AgentMux LAN (UDP)` on `5353,29700,47891` (mDNS, desktop UDP discovery, and the mobile broadcast responder). Profiles **Private + Domain**, `RemoteAddresses = LocalSubnet`, edge traversal off. (Two rules because a port range needs a concrete protocol.)
2. **Delete any Block rules** whose program is an AgentMux binary (left behind by a cancelled prompt, R2).
3. **Prune** the legacy per-program AgentMux rules (the 606).
4. If the user accepted a Public network (4.4), add the scoped Public copies.
5. Exit codes: `0` ok, `1223`-style cancel, `2` policy-managed (R11), `3` other. Idempotent; running it twice changes nothing.

Port rules are what make the base setup **once per machine**: they match through updates, new builds at new paths, and reinstalls (R4, R7). The count is exact, not "one ever": **one prompt per machine for Private and Domain networks, and one more each time the user chooses to trust a new Public network** (4.4), because each of those is a deliberate decision that adds a rule. The cost is that any local program that listens in the range is reachable from the subnet. The range is small, `LocalSubnet` narrows who can reach it, and the LAN routes are still gated by the scoped LAN key. Predictable *loopback* ports are no new exposure, since they are authenticated already.

Public is **not** in the base rules; see 4.4.

### 4.2 Order: rule first, then listeners (R1)

Enabling LAN becomes:

1. Read the firewall state **without admin** (`INetFwPolicy2` read, `INetworkListManager` for profiles).
2. **Per interface, not per machine.** `LanListenerSupervisor` binds every non-loopback address, and each adapter has its own connection profile. For each interface it would bind, require an *applicable* allow rule: the Private/Domain rules cover an adapter only if that adapter's profile is Private or Domain, and a Public adapter is covered only by a consented, interface-scoped Public copy (4.4). Also require that srv's ports are inside the range and that no block rule exists. Bind the LAN listeners **only on the covered interfaces**, and start mDNS only on the covered interfaces (see the caveat below). **No OS dialog can appear** for a covered interface, because a matching allow rule exists. An uncovered interface simply stays unbound; the indicator reports why (`needs-setup` or `public-network`, 4.3). This also keeps sockets off a Public adapter that nobody agreed to trust.
**Caveat, verified in the source: mDNS cannot be limited to covered interfaces *after* the daemon exists.** `mdns-sd` 0.12.0 (our version) binds a socket on **every** interface when the daemon is constructed (`Zeroconf::new`, `service_daemon.rs:899-945`, via `my_ip_interfaces()` and `new_socket_bind`). `disable_interface` / `enable_interface` only close or reopen sockets afterwards, so selecting interfaces after construction cannot prevent a first bind on an uncovered one. The bind on an uncovered interface is what could raise Windows' alert. PR B therefore has to pick one of:

- **(a)** construct the daemon only when *every* non-loopback interface it would bind is covered (safe, but a host with an uncovered virtual adapter, such as VMware or WSL, would then get no mDNS at all);
- **(b)** use a version or patch of `mdns-sd` that applies interface selection *before* the first bind;
- **(c)** discover over our own per-interface sockets (the UDP broadcast fallback already is one).

Which is needed depends on a fact not yet measured: does binding on an uncovered interface raise the alert *when an allow rule already exists for another profile*? That is measured on the clean Windows machine first (section 6, and acceptance case 8), before choosing.

3. Otherwise show one explanatory sentence ("AgentMux will ask Windows for permission to accept connections from other devices on your private network"), then launch the helper with `runas` (R6, R7). On success go to step 2. On cancel: stay loopback-only, show "LAN needs one-time setup" (4.3), do **not** retry on every start.

The srv must not bind a non-loopback socket before step 2, or Windows raises its own dialog and, on cancel, plants a block rule.

A server that listens outside the range (AgentMux Headless, on 7380 and 7381 unless told otherwise) has its web and websocket ports in the TCP rule beside the range: the setup is given them (`--lan-tcp-ports`), and a rule that does not name them is not in place, so the step asks once more. A rule that holds everything a run asks for, and at most four ports more, is kept, so a desktop run does not narrow the rule a Headless server on the same computer needs. A rule that has to be replaced hands on the extra ports it named, within the same limit, so setting up one channel's server does not close another's.

This also limits the fallback that keeps the last proven addresses behind `needs-setup`: it binds them only where an allow rule already covers this program for at least one of the LAN's TCP ports and one of its UDP ports (the port rules, which name them all, or a rule for its path). A hand-made rule for only some of the ports passes too, and Windows could still ask for the others. Each version of a headless install is a new program path, so without that limit every upgrade raised the dialog and its Block rules. A server with no window has no status bar, so App health carries the verdict and the one admin step as `lan_firewall`.

### 4.3 The indicator must tell the truth

Extend `resolveLanIndicator` with states for what a user can act on:

| State | When | Message / action |
|---|---|---|
| `needs-setup` | LAN on, rule missing or points at another path | "LAN needs one-time setup" → run the helper |
| `blocked` | a Block rule matches AgentMux, **or** the profile has "Block all incoming connections" on (no rule involved) | "Windows Firewall is blocking incoming connections to AgentMux, through a Block rule or the \"Block all incoming connections\" setting" → helper removes a Block rule; the setting is the user's to change |
| `public-network` | the only connected adapter(s) are Public | "Windows treats this network as Public, so incoming connections are blocked. Mark it Private" + `ms-settings:network` |
| `managed` | policy ignores local rules | "Your administrator manages the firewall for this device" |
| `undiscoverable` | LAN on, firewall fine, but this instance holds no usable IPv4 mDNS socket (4.7), so no other machine can find it | "Other machines can't see this one. Another program may be using the mDNS port (5353)" -> Retry |
| `idle` | rule OK, profile OK, no peers | unchanged |

A silent `idle` with a blocked firewall (section 1) is the bug this removes.

### 4.4 Public networks need the user's consent, per network

A new Windows network is typically classed **Public**, and many home users never change it, so a Private-only rule would leave LAN dead on a default install. But opening Public silently is wrong: the scoped LAN key is broadcast in the mDNS TXT record (`bootstrap/network.rs`), so anyone on the segment, a café for instance, could read it and call the LAN routes.

So, when the active LAN adapter is Public (detected without admin through `INetworkListManager`):

1. An in-app screen: *"Windows treats 'asaf_5G' as a Public network, which blocks incoming connections. Trust this network for AgentMux LAN? [Trust this network] [Not now]"*, naming the network and its subnet.
2. Accepting adds Public-profile copies of the two rules **scoped to that adapter and that network's subnet** (`Interfaces` plus `RemoteAddresses = <CIDR>`). The network (name and CIDR) is recorded so the UI can show and revoke it. This needs an elevated run of its own unless the base rules are being installed at the same moment (first enable on a Public network does both in one prompt). Trusting a *later* Public network is another prompt, by design: it is a deliberate decision, and the alternative, a persistent privileged service, is a much larger attack surface than one extra UAC click. The residual risk is stated on the screen: the same adapter on a *different* network that happens to use the same private range (192.168.1.0/24 is common) would match.
3. Declining keeps AgentMux loopback-only and the indicator reads `public-network`, with a link to Windows' network settings. Marking the network Private in Windows also works, but it changes more than AgentMux needs (it turns on file and printer sharing and network discovery), so it is offered as an alternative and is not the default.

It is never done silently.

### 4.5 Installers

- **Inno per-user installer:** an optional task, "Allow LAN access (asks for administrator permission)", that runs the helper with `runas`. Unticked or declined, the first LAN enable does it (4.2). Uninstall runs the helper's remove mode.
- **Portable / dev builds:** no installer, so 4.2 is the whole mechanism. The rules are port-based, so a new build at a new path needs **nothing**.
- **MSIX:** verify separately whether the package identity changes the prompt behaviour; not assumed here.

### 4.6 Hardening, phase 2 (separate PRs)

- **Windows mDNS through the OS** (`DnsServiceRegister` / `DnsServiceBrowse`): inbound mDNS goes through the DNS Client service's built-in rule, so discovery would not depend on our UDP rule at all (R8). Our TCP connection to a peer still needs 4.1. Must be verified on a clean machine before relying on it; today it is an inference.
- **macOS:** confirm on a clean macOS 15 machine that `mdns-sd` raw sockets raise the Local Network prompt; if not, discover through the system Bonjour API (R10).
- **Linux:** detect an active `ufw` or `firewalld` and show the exact one-line command; do not silently modify it.

### 4.7 mDNS must not fail silently (found on Area54, 2026-10-01)

`mdns-sd` 0.12 (our version) creates one socket per interface when the daemon is built. For IPv4 that is a bind to `0.0.0.0:5353` (address reuse on), a multicast-group join and one empty test packet; if any step fails, the daemon **logs at `debug!` only and skips that interface** (`service_daemon.rs`, "bind a socket to {}: {}. Skipped."). Nothing appears at the default log level, and `LAN discovery started (mDNS)` is still logged. The result is an instance that **hears** peers and is **never heard**: the worst kind of one-way failure, with a correct firewall and a healthy-looking indicator.

Requirements:

1. **Check the daemon's own announcements, with no probe at all.** Two obvious probes do not work. A socket bound to UDP 5353 competes with the daemon it is testing (Windows lets a later address-reuse socket take traffic; two same-process mDNS receivers on macOS can lose events, see [`docs/retro/retro-macos-ci-mdns-multicast-unsupported-2026-08-12.md`](../retro/retro-macos-ci-mdns-multicast-unsupported-2026-08-12.md); Codex P1 on #4133), and a legacy-unicast question from an ephemeral port is never answered, because `mdns-sd` 0.12 **always replies by multicast** (`multicast_on_intf`, `service_daemon.rs`), so the reply never reaches the asking socket. What the library does offer is its monitor channel: `DaemonEvent::Announce` fires only for interfaces that have a working socket. Take the monitor **before** registering, collect the IPv4 addresses announced on, and compare them with the IPv4 addresses a peer could reach us on (not loopback, link-local, multicast). Announced on none of them is `undiscoverable` (4.3); on some, `degraded` (a warning, often a virtual adapter); on all, healthy. The check opens no socket and sends no packet. Implemented in `backend/lan/mdns_health.rs`.
2. **Recover automatically, with a backoff that never stops.** A watchdog looks every 15 s. One undiscoverable verdict can be a slow start, so the first rebuild takes two in a row. It then rebuilds the daemon (the same path as switching LAN off and on, which fixed Area54) and keeps retrying with a growing gap: 30 s, 1 min, 2 min, 5 min, then every 10 min, **with no cap on attempts**. The first version stopped after three attempts 30 s apart and failed on Area54 (section 8.3): the holder of UDP 5353 was a long-lived program, all three attempts fell inside the same 90 s, and by the time the port was free again nothing was left to retry. A rebuild costs milliseconds, so retrying slowly for ever is the right trade. Full health restores the schedule. A `Pending` verdict (the 5 s start-up grace) is neither a strike nor a recovery. The indicator is told through `laninstances:health` and shows `undiscoverable` ahead of `peers`: hearing peers does not prove being heard.
3. **Every attempt names its cause** (`backend/lan/mdns_diag.rs`). Before each rebuild, replay the daemon's own socket set-up on every address it failed to announce on (a UDP socket with address reuse, bound to `0.0.0.0:5353`, joined to the group on that interface, then one empty packet) and log which step failed with the OS error code, plus who holds UDP 5353 (on Windows `GetExtendedUdpTable`, one entry per program with a count, because one program holds a socket per interface and family). "Set-up works" is itself a finding: it rules a bind failure out. This probe lives for milliseconds and runs only after the daemon has already failed, so it is a diagnosis, not the health check the earlier review rejected (a health check on 5353 would compete with the daemon).
4. **`mdns-sd`'s own log lines must reach our log** (`bootstrap/logging.rs`). The srv builds its subscriber by hand and never installed the `log` -> `tracing` bridge, so every record from a dependency that logs through the `log` crate was dropped at every level: `mdns-sd`'s `error!("bind a socket to ...: Skipped.")` included. The bridge is now installed, capped at info so the chatty debug records still cost nothing.
5. **A path that does not depend on mDNS.** Desktop-to-desktop discovery has no second route today: the UDP broadcast responder on 47891 only answers mobile probes (`lan_discovery.rs`). A broadcast announce between srv instances would cover hosts where mDNS is blocked or contested. This is larger than 1 and 2, so it is its own PR. Note 47891 lies in Linux's default ephemeral range (see 4.1), so it should move into the fixed block.

## 5. Acceptance (a fresh machine is the test)

On a clean Windows 11 VM with no AgentMux rules, per-user install, standard (non-admin) login that can approve UAC:

1. Enable LAN on a Private network → one explanatory sentence, **one** UAC prompt, **no** "Windows Security Alert". Within 60 s the peer list fills **in both directions**, and a LAN jekt arrives `lan-verified`.
2. Decline UAC → AgentMux keeps working loopback-only; the indicator reads `needs-setup`; no prompt on the next start.
3. Cancel the *Windows* dialog in a build that predates this (block rule present) → helper removes the block; LAN works.
4. Network classed Public → the in-app consent screen appears. Accepting adds the scoped rules and LAN works, in the same UAC prompt if this is the first enable, or in **one more prompt** if the base rules already exist. A second, different Public network costs one more prompt each. Declining leaves loopback-only with the `public-network` indicator and a Settings link.
5. **An update, or a second build at a new path → LAN keeps working with no prompt and no new rule** (the port rules still match; the rule count does not grow).
6. Uninstall → no AgentMux rule remains.
7. Two machines, one per direction, exchange a plain and a keyword jekt over LAN (done for Windows ↔ macOS on 2026-10-01, section 8).
8. **Mixed profiles:** a host with one Private and one Public adapter, base rules installed, Public not trusted → LAN listeners bind on the Private adapter only, no Windows Security Alert appears, and the indicator names the uncovered adapter.
9. Range exhausted → srv falls back to an OS-chosen port, nothing crashes, and the indicator reads `needs-setup`.
10. A Linux guest on a **bridged** adapter appears as a normal peer; on **NAT** it does not, and the docs say so (section 6).

## 6. Open questions

- Which binary does the UAC prompt show? It should be the signed host exe, not the sidecar, so the publisher reads AgentMux.
- Is `RemoteAddresses = LocalSubnet` enough on this fleet, or do some hosts (VPN, WSL, Hyper-V adapters, as on narko) need an explicit range? Narko lists four LAN listeners, three on virtual adapters.
- IPv6 link-local: `Area54.local` resolved to an `fe80::` address. Confirm the rule and the listeners cover it.
- **Does an uncovered interface raise the alert once an allow rule exists for another profile?** Windows decides when to show its Security Alert, and the documented behaviour (R1) only says an existing *matching* rule suppresses it. If it does fire, 4.2 needs option (a), (b) or (c); if not, the per-interface listener gate alone is enough and mDNS can stay as it is. Narko already runs four LAN listeners, three on virtual adapters, so this is a real configuration, not a corner case. Measure it first on the clean Windows machine.
- **Virtual machines.** A guest is a normal LAN member only on a **bridged** adapter (ideally wired). On NAT, mDNS multicast does not leave the host's private subnet and other machines cannot reach the guest; host-only is isolated. Check the hypervisor's adapter mode before diagnosing a guest. Bridging over Wi-Fi is unreliable on some hypervisors.
- **The UDP broadcast fallback port `47891` is itself inside Linux's default ephemeral range**, so on Linux it can fail to bind while an outbound connection holds it. It predates this spec and is UDP-only; whether to move it is a separate question, and the rule keeps naming it until then.
- Port-range collisions: fifty instances per host is plenty for a person, but a CI or test host running many `task dev` builds could exhaust it; the OS-chosen fallback plus `needs-setup` is the safety net, but confirm the failure is legible.
- The product currently treats a failed LAN start as an error only when the mDNS daemon itself fails; confirm what `lan_discovery_error` should add.

## 7. Immediate unblocker (not the fix)

Until 4.1 exists, add the Private profile to the existing rule (Windows Security → Firewall → Allow an app → `agentmux-srv-…` → tick Private), or run, elevated:

```powershell
netsh advfirewall firewall add rule name="AgentMux LAN" dir=in action=allow protocol=any profile=private,domain remoteip=localsubnet program="<full path to agentmux-srv.exe>"
```

It has to be repeated for every new build path, which is exactly why 4.1 exists.

## 8. Evidence from the LAN tests (2026-10-01)

narko (Windows 11, v0.59.1) and starpower (macOS 26.5.2, v0.59.1), LAN only, default OS settings on the macOS side:

| Check | Result |
|---|---|
| narko → starpower, plain | `DELIVERY=lan`, `TRUST=lan-verified`, `TIER=coord` |
| starpower → narko, plain | `DELIVERY=lan`, `TRUST=lan-verified`, `TIER=coord`, within seconds |
| keyword, starpower → narko | `TIER=sensitive`, `TRUST=lan-verified`, `ESCALATE=none`, informational banner only |
| keyword, narko → starpower | same on the receiving side |
| discovery | both directions; each host lists the other (narko `192.168.1.230:57319`, starpower `192.168.1.195`) |

**macOS asked, and the operator approved (2026-10-01).** Enabling LAN on starpower raised macOS's Local Network permission prompt, which the operator approved; nothing else was needed, and LAN then worked in both directions (the table above). So macOS needs no code change today, and PR C reduces to confirming the prompt fires at the moment LAN is enabled, and that a *denied* prompt is reported (spec 6: a denied Local Network permission must show up in the indicator, not as silence). **charlie** (a Linux VM on gamerlove, see section 6) was not on narko's LAN list at that point; once its adapter was bridged it joined, and a plain jekt in each direction was `DELIVERY=lan`, `TRUST=lan-verified` (charlie v0.58.2 with the 0.59.1 machines). **Area54** (Windows, wired) stayed one-way until the fault in 8.1 was cleared.

The same session also showed the failure this spec exists for: narko saw nothing while Area54 saw narko, until the Private profile was added by hand.

### 8.1 Area54: heard, never heard (root-cause analysis, 2026-10-01)

Symptom: Area54 listed narko, starpower and charlie; none of them listed Area54. LAN was enabled on all four. Worked out with Manoz (the Area54 agent) from facts on each side; nothing was changed on Area54 until the last step.

| Finding | Evidence |
|---|---|
| Not the firewall, not the network | Area54 -> narko jekts arrived `DELIVERY=lan`; TCP from narko to `192.168.1.26:65524` opened; Area54 has Private-profile allow rules for the running srv; wired, same router and profile as the others |
| Area54's multicast reaches the others | A beacon run on Area54 (a standard mDNS question every 3 s from its Ethernet adapter) was answered by narko, starpower and charlie, and narko captured about 35 queries from `.26` in that window |
| srv on Area54 never **answers** | About 35 queries and **zero responses** from `.26`, not even for its own registered service; narko's log has no "LAN peer discovered" for Area54 in 13 hours while starpower and charlie appear hourly; narko's own multicast question was answered by starpower and charlie but not by Area54 |
| srv held **no IPv4 socket on UDP 5353** | `Get-NetUDPEndpoint -LocalPort 5353`: srv only on `::`, Chrome on `0.0.0.0`. On narko, which works, srv is on `0.0.0.0` |
| Not a port conflict at start, as first suspected | srv started 2026-09-30 21:41Z and LAN was enabled at runtime at 03:15:20Z; Chrome's oldest process started 08:37Z, later; a plain address-reuse bind, group join and test send to `0.0.0.0:5353` succeeded on both IPv4 interfaces afterwards |
| Not an interface change or sleep | no network connect or disconnect events since 2026-09-27, no sleep since May, last boot 2026-09-13 |
| **Clearing it** | LAN switched off and on at 16:20:39Z and 16:20:46Z (a brand-new mDNS daemon, same srv, no restart): srv then held `0.0.0.0:5353`, narko discovered Area54 at once with `192.168.1.26`, all four machines listed each other, and jekts in both directions were `DELIVERY=lan`, `TRUST=lan-verified` |

What is **proven**: the IPv4 socket was missing, its absence alone explains every symptom, and rebuilding the daemon restored it. What is **not**: what made the IPv4 bind fail at 03:15:20Z (a process that held the port then and has since gone, or a Windows multicast quirk). One further observation is also unexplained: after the toggle srv held the IPv4 socket and had *lost* the IPv6 one to a Chrome process, so on this machine each address family seems to end up with srv or Chrome, not both. Neither changes the requirement: the failure is silent and the indicator cannot see it (4.7).

### 8.2 The firewall reader, checked against real rules (2026-10-01)

Reading the firewall needs no admin: `INetFwPolicy2` for the rules and `INetworkListManager` for each connection's category, joined to adapters by GUID (`backend/lan/firewall_windows.rs`, read-only). On narko it read 1,286 rules in about 60 ms and mapped the Ethernet adapter to its Private profile; the VMware and WSL adapters have no connected-network category and come out `unknown`, which is why one covered adapter is enough for `ok` (`lan_firewall::overall`).

Judged against the real rules, the decision logic gave the answer the spec predicts:

| Binary | Rules naming it | Verdict |
|---|---|---|
| the running 0.59.1 srv (LAN works, rules added by hand on 2026-09-30) | 2 (TCP, UDP) | covered, and exactly those two rules were the evidence |
| the 0.58.2 build also on narko | 0 | `needs-setup` (R7: path-bound rules do not follow a new path) |
| a freshly built test binary | 0 | `needs-setup` |

**What the real data found that the design had not anticipated.** The first version reported Ethernet as *covered* for a binary no rule named. Twenty-five rules ("Solitaire & Casual Games", "Microsoft Store", ...) have an empty `ApplicationName` and ports `*`, so they look like "any program", but they are bound to a Store app package. The same applies to rules bound to a service, to particular users or machines, or to secure (authenticated) traffic only. The reader now marks any such rule `restricted` and the decision skips it (`FwRule::restricted`). Without this a machine with ordinary Store apps would never be told it needs setup, which is the failure this spec exists to remove. It is a test (`a_rule_bound_to_a_service_or_store_app_is_not_an_any_program_rule`), but it was found by running the reader on a real machine, not by thinking about the cases.

**The profile's own switches count too** (ReAgent P1 on #4151). Judging from rules alone reports `needs-setup` on a profile whose firewall is off or whose default inbound action is Allow, where no rule is needed. The reader therefore also reads, per profile, whether the firewall is on, whether "block all incoming connections" is set (it overrides every allow, so it is `blocked`), and the default inbound action. A profile with the firewall off filters nothing, block rules included.

**Which rules are skipped as "not for us" is empirical.** Marking every rule with an owner SID as restricted was wrong: a user-created Allow rule can carry one (ReAgent P1 on #4151). Dumping the properties on narko showed the actual difference: the Store-app rules have an owner SID and **no program path**, no package id and no authorisation list; the rules for `agentmux-srv` have a program path and no owner. So an owner counts as a restriction only on a rule that names no program (a per-user rule). That is a measurement on one machine, not documented Windows behaviour, and it is the first thing to recheck on the clean machine. `reads_and_reports` and `dump_rule_properties` (`--ignored`) are the tools.

**What the rule is judged against.** The inbound traffic a peer needs is our web and ws ports (TCP), mDNS (UDP 5353) and the UDP broadcast-probe responder (47891, which the spec's own UDP rule already lists; Codex P2 on #4151). A rule counts for an adapter only if its **local addresses** include one of that adapter's addresses: a rule limited to one local IP must not make every adapter in the profile look covered, nor an address-scoped block look like a global one (Codex P2 on #4151).

**Unreadable means unknown, never covered** (Codex P2 on #4151, twice). Every COM read that decides a verdict leans the cautious way when it fails. A rule whose ports, remote or local addresses, interface scope, program or enabled flag cannot be read is *counted* as unreadable instead of being given a permissive default (an empty string reads as "unrestricted" in every parser), and a snapshot with any unreadable rule cannot report `ok`: it reports `unknown`, because the rule it could not read may be the block that overrides a visible allow. A failure part-way through enumerating the rules, or the network connections, is an error for the whole read, not the end of the list, so the watcher publishes `unknown` instead of acting on a partial snapshot. **The same rule applies to a block we cannot evaluate** (ReAgent on #4151). For an allow, skipping a rule we cannot judge is the cautious choice; for a block it leans toward `ok`, which is the direction this rule forbids. A rule therefore answers *applies*, *might apply* or *does not*: a block whose evaluable fields all match but which is scoped to an interface type, bound to a service or user, or carries a port or address spec we could not read is *might apply*, and next to a visible allow it downgrades the adapter to `unknown` instead of `covered`. A block that something we can evaluate rules out (disabled, outbound, another profile or program, ports or addresses that exclude ours, or limited to specific remote addresses) is still ignored. The problem verdicts stand even so: a rule we could not read does not make a missing allow less missing. On narko all 1,290 rules read, so none of this changes its verdict; it matters on a machine with an unusual rule.

**Indicator order.** off, then undiscoverable, then **every firewall verdict** (`blocked`, `needs-setup`, `public-network`, `managed`), then peers, then a start-up error, then idle. An earlier draft ranked peers above the inferred firewall states, on the argument that seeing a peer proves discovery works. That is wrong, and it is the failure this spec exists for: a peer count proves only that this process *received* discovery traffic, not that anyone can connect to its listeners (Codex P1 on #4151). So a problem outranks peers, and the glyph stays filled when peers exist. The cost is that a verdict inferred from a rule we cannot read can show a warning on a LAN that works; the wording therefore says what is missing, not that LAN is broken.

**How the peer count and the verdict share one label.** Both facts stay, but the count leads and the verdict follows it — "2 peers heard, but Windows Firewall setup is needed ...". The verdict must not be pasted in with its own "Not on the LAN:"/"LAN:" lead after the count: "2 on LAN. Not on the LAN: ..." argues with itself in one sentence, which a look check of the shipped UI found.

**One wording per verdict, one per surface only in the closing line.** The popover, the status-bar tooltip and Settings > Paired devices draw from the same sentence parts, so they cannot disagree about the verdict. The line that says what to do is where they differ: the popover's Set up button is a row of its own menu, so it says "Open this menu and choose Set up"; Settings > Paired devices puts the button beside the sentence and has no menu, so it leaves that line out rather than send the person looking for one.

### 8.3 Area54 on 0.59.4: detection worked, recovery did not (2026-10-02)

The first release with the detector (0.59.4, Area54, Windows, wired, Private network) was checked live with Manoz, read-only. Findings, in the order they matter:

| Finding | Evidence |
|---|---|
| The firewall check (B1) returned `ok` on a second machine | no `OS firewall may keep other machines from reaching this one` line; Private profile, rules present |
| Detection fired within about 30 s | `mDNS announced on none of this host's IPv4 addresses` for both adapters, then a rebuild |
| Three rebuilds, 30 s apart, then a permanent give-up, all inside 90 s | 06:24:25, 06:24:55, 06:25:25, give-up 06:25:55 |
| The port was contended for the whole window | at 06:26:23 Chrome held UDP 5353 in both families and srv held nothing; the Windows DNS client (svchost) joined at about 06:26:5x; Chrome had started 14 s *before* srv (opened by a sign-in page), unlike on 0.59.1 where it started five hours after the daemon, which is why the first Chrome theory failed |
| The holders kept changing, and the port freed itself | 06:27:30 srv held `0.0.0.0` (sharing with Chrome's utility process); 06:32:42 srv held both families and Chrome's browser process no longer held it, with Chrome still running |
| **srv then had sockets and still did not announce or answer** | narko captured about 20 queries from Area54 (Manoz's beacon) and **no responses at all** over four minutes, from 06:29 to 06:33; Area54's TCP listener on 29700 stayed open |
| A fresh reuse bind works while Chrome holds the port | `mdns_bindtest.py` at 06:32:43: bind, join and send all OK on both IPv4 adapters. So a *held* port does not by itself make the bind fail; what failed at 06:24-06:26 is **not proven** |
| The log could not say why | zero `mdns_sd` lines in any srv log, including a day of 0.59.1 LAN discovery: the `log` -> `tracing` bridge was never installed (4.7 item 4) |

What is **proven**: detection works on a second machine; the retry schedule was too short for a long-lived holder; and the daemon's own log was invisible. What is **not**: the OS error behind the failed binds, and why a daemon that later holds both sockets does not announce on them. `mdns-sd` 0.12's `add_new_interface` (a socket bound late, after the interface check) calls its announce path and emits only `DaemonEvent::IpAdd`, never `DaemonEvent::Announce`, so the detector, which counts only `Announce`, keeps reporting undiscoverable for such an interface. That is the right answer for Area54 (it really was silent), and it is why `IpAdd` is **not** treated as healthy: a bound socket is not an announced service. The next occurrence will carry the OS error, the holders, and the library's own messages in one place.


## 9. Delivery plan

One spec, separate PRs, in this order. Windows is the failing path and should not wait on macOS or Linux verification; each platform needs its own hardware to prove it.

| PR | Scope | Verified on |
|---|---|---|
| **A: core** | Fixed LAN port range with fallback; advertise the actual port; a firewall-status interface that reports coverage **per interface**; the new indicator states (`needs-setup`, `blocked`, `public-network`, `managed`, `undiscoverable`), and the mDNS announce check, the never-ending backoff, the per-attempt diagnosis and the log bridge of 4.7 (items 1 to 4). No OS-specific code. | unit tests; narko ↔ starpower |
| **B1: Windows, read-only detection** | The firewall reader, the pure coverage decision, the watcher that publishes `laninstances:firewall`, and the status-bar states `blocked`, `needs-setup`, `public-network`, `managed` (4.3). Changes no rule and gates nothing. Done in the PR that adds this line; checked against narko's real rules (8.2). | narko |
| **B2: Windows, setup and gating** | The elevated helper, the two port rules, Public-network consent, per-interface coverage gating of the LAN listeners and a decision on mDNS interface selection (4.2 caveat, settled by the measurement in section 6), installer step and uninstall cleanup. Needs the clean Windows machine. | a fresh Windows machine |
| **C: macOS** | Verify first; change code only if the Local Network prompt does not appear with our current discovery. | starpower |
| **E: discovery fallback** | A desktop-to-desktop announce that does not depend on mDNS (4.7 item 5); moves the UDP port into the fixed block. **Implemented in PR #4230** ([`docs/specs/SPEC_LAN_UDP_PEER_DISCOVERY_2026_10_02.md`](SPEC_LAN_UDP_PEER_DISCOVERY_2026_10_02.md)): UDP 29700 for desktops, 47891 unchanged for mobile. | a host where another program holds UDP 5353 (not yet run) |
| **D: Linux** | Detect an active `ufw` or `firewalld` and show the exact command. | charlie, once it is a bridged LAN member |

Separate from this spec: WAN delivery has no catch-up pull (a message that arrives before an agent subscribes waits for the next unrelated wake). Tracked on its own.

## 10. Test bed: a clean Windows machine that can be reset in seconds

The acceptance cases in section 5 are only worth anything on a machine that has never run AgentMux, with a firewall nobody has touched. narko and Area54 are not that (Area54 alone carries 400 AgentMux rules). Doing it by installing Windows again for every run would cost an hour each time, so the test bed is built around **snapshots and linked clones**.

### 10.1 The machine

A Windows 11 virtual machine on the VMware host, **bridged** to the LAN like charlie (NAT would hide it from the others: section 6). About 4 GB of memory, 2 vCPUs and a 60 GB disk; a virtual TPM so Windows 11 installs. Installed and fully updated, with a local account, **no AgentMux, no firewall changes, no Defender exclusions**. Leave the network profile exactly as Windows chooses it: a new network on a fresh Windows 11 is usually classed **Public**, which is what a real first-time user gets, and it is the case that matters most (4.4).

### 10.2 Snapshots

| Snapshot | State | Used for |
|---|---|---|
| `golden-clean` | Updated, shut down, nothing of ours installed | The base of every run. **Never run a test in it.** |
| `agentmux-installed` | `golden-clean` plus an AgentMux build installed and an agent registered, LAN still off | Cases that only need the first enable of LAN |

Every run is a **linked clone** of a snapshot, deleted afterwards, so each starts from a true first-run state and a bad run costs nothing. On VMware Workstation this is one command and takes seconds, because the clone shares the base disk:

    vmrun -T ws clone "<golden.vmx>" "<runs>\run-<date>-<case>.vmx" linked -snapshotName=golden-clean -cloneName=run-<date>-<case>

A new build means one new `agentmux-installed` snapshot, not a new Windows install.

### 10.3 What it is for

1. **The measurement that decides 4.2.** Does binding mDNS on an interface with no allow rule raise the Security Alert *when an allow rule already exists for another profile*? It decides whether interface selection can stay as it is or one of options (a), (b), (c) is needed.
2. First-run behaviour on a **Public** network (4.4) and after changing the profile to **Private**.
3. What a **cancelled** alert leaves behind (the Block rules of R2) and that the helper removes them.
4. A **managed** policy: a local Group Policy that stops local rules applying, to see the `managed` verdict (`localRulesIgnored`).
5. The **owner / no-program** rule for skipping Store-app rules (8.2), which was measured on one machine only: run `dump_rule_properties` and `reads_and_reports` here first.
6. A LAN jekt in each direction between this machine and narko, with `lan-verified` on arrival.

### 10.4 Driving it

Until agents can act on other hosts (`SPEC_CROSS_HOST_AGENT_ACCESS_2026_10_01.md`, section 6.13), reverting and cloning is done by whoever owns the VMware host; the guest's own AgentMux is then driven over LAN like any other peer. Once that spec ships, a `vmrun`-scoped grant on the host lets an agent run the clone, start and delete steps itself.
