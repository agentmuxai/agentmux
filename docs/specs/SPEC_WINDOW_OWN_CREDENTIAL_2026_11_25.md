# Spec: the window's channel has its own credential

**Status:** active, approved 2026-12-14; step 1 (issue and accept) is being built. Task #48637 (spec), build #48638. Author: Fenn@narko, 2026-11-25 (revised after the security read; re-read against main `a329a5205e` on 2026-12-07 and its file names checked again on 2026-12-14, with the dispatch guard merged). Built in the order of section 4, one pull request per step.

## 1. Requirement

The AgentMux window talks to srv over the RPC socket (`/ws`) and over the service route (`/agentmux/service`). Those two are the window's channels, and they are opened by a credential of the window's own. The key an agent's environment carries is for the agent's own tools (the MuxAPI tools, the shell helpers) and is not one of the credentials that opens them.

The window, the host and the launcher are each given a credential of their own. srv issues them at its start and hands each to its holder (the window's through the host), and srv decides per credential what it may call, from one table.

This separates the window's channel from an agent's. It asks nothing about who the person is, and adds no "operator only" gate: every call an agent legitimately makes (through its tools, over the routes they use) is unchanged.

### What main has now, which this builds on

- The dispatch guard (`srv/src/server/dispatch_guard.rs`, with `backend/rpc/action_access.rs`) decides per command which connection may call it: a command is the window's alone unless `OPEN` or `OWN_PANE` lists it. The window's connection is proved per connection, by a single-use challenge the host attests (`srv/src/server/operator_proof.rs`), or, on a headless srv, by a browser the person signed in; an external host can attest a connection for a lease (`external_host.rs`).
- What the guard does not do, and this build adds: it decides what a connection may call after it is open, and the instance key still opens `/ws` and `/agentmux/service`. On a headless srv with nothing to prove a connection, it admits an unproven one (`Verdict::AllowUnproven`).
- A dev instance can be started with `AGENTMUX_DEV_OPEN_RPC=1`, which turns the guard off for the harnesses in `tools/tests`. The window's own credential replaces that switch (G6).
- The launcher's notification client already carries a proof the host gives it for `notify.ack` (`crates/launcher/src/notify/mod.rs`); G6 builds on that proof and does not add a second one.
- `/agentmux/service` is already refused to container agents (`srv-core/src/backend/route_audience.rs`, G8); a host agent's credential is refused the generic object gateway.

## 2. What the build guarantees

G1. A connection to `/ws` made with the instance key (the one in an agent's environment) is refused before any command runs, with a reason that names the agent tools to use instead. A connection made with the window's credential is admitted. This holds on a desktop srv and on a headless one (G7).

G2. A call to `/agentmux/service` made with the instance key is refused, except for the methods the table lists for it (none, unless the audit in section 5 finds a first-party caller). The same call with the window's credential, or the host's, is admitted for the methods the table lists for that credential.

G3. One table decides both channels. A websocket command and a service method are each listed for the credentials that may call them; one that is listed nowhere is refused to every credential except the window's. A test fails the build when a registered command or service method is missing from the table, so a new one cannot be added open to an agent by accident. The websocket dispatch guard and the launcher's credential (G6) read their open entries from this same table; there is no second list.

G4. The window's credential is issued per srv start. It is held by the host and the window's page; it is not written to any file an agent can read, not placed in any environment an agent's process inherits, not sent on a route an agent's tools use, and never part of a URL (G10). A new srv start (or a restart of srv by the launcher) issues a new one, and the host hands it to the page again; the page reads it again at every reconnect, not only when it starts.

G5. The host calls the methods of the service route that it needs with its own credential (the registration secret it already holds), not with the window's. A call that carries neither is refused.

G6. The launcher's notification client and the dev and test harnesses each connect with a credential admitted for only what they call (the open entries of the table), or, for a dev build, with the window's credential published to the harness through the dev build's discovery file. A published release does not publish it. The launcher does not hold the window's credential.

G7. On a headless srv (one that serves its own web UI, or is reached through the cloud gateway by AgentMux Web) the instance key is refused on `/ws` as on a desktop srv. What is admitted there: a browser the person signed in locally, with the window's rights for that session only; and a connection that carries the registered external host's signed connection header (valid, for this workspace, its connection id not used before), as an unproven connection, that is, with the table's open entries only, and with the window's rights for that connection only while the host's attestation of it is valid (a lapsed attestation drops it back to the open entries). The instance key does not admit a connection to `/ws` on a srv that has an external host registered. Nothing else on a headless srv gains the window's rights. The fallback of the dispatch guard that admits an unproven connection on a headless srv, and logs it, ends with step 2 of the migration (section 4).

G8. Container agents are unchanged: they hold their own per-container credential, and the route audiences still refuse `/ws` and `/agentmux/service` to them.

G9. Every refusal under G1, G2 and G5 is recorded (the caller as the credential's kind, the route, the command or method names, never the arguments). A connection that is refused over and over is recorded once and then counted: at most one record per source and reason in a minute, with the number of refusals it stood for.

G10. The window's credential is never part of a URL. The page opens `/ws` with a single-use ticket: it asks the service route for one with the credential in a header, and the ticket is valid for one connection, for a few seconds. The instance key is not accepted in a URL either. A ticket that has been used, has expired or was issued before the current srv start is refused.

G11. The host's answer to the page that holds the credential (`get_window_key`) goes only to the app's own top-level page, decided by the host's own identity of the browser and the frame (the app window's browser id and its main frame), never by the page's URL or origin. A Browser pane or the streamed browser can be navigated to the app's own srv address and then shows the same URL and origin; it is a different browser, so it is refused. A browser pane's page, a sandboxed widget's frame and the streamed browser's page are refused. No MuxAPI tool and no HTTP route returns the credential or runs script in the app's page. A trusted widget (a widget whose manifest declares `"kind": "trusted"` and that the person approved) runs inside the app and so can read what the app's page can; the credential is not hidden from it, and the install prompt for a trusted widget says it has full access.

## 3. Clients

| Client | Channel today | Channel after | Credential |
|---|---|---|---|
| Desktop window (renderer) | `/ws`, `/agentmux/service` | same | window credential, given by the host; `/ws` opened with a ticket (G10) |
| CEF host | `/agentmux/service` (the methods it calls), host registration | same | host registration secret on the route; the window's credential is not given to it for these |
| Headless web session (locally signed in) | `/ws` with the person's session | same | the session (G7) |
| AgentMux Web through the cloud gateway | `/ws` with the instance key and the host's signed connection header | `/ws` with the signed connection header alone | the signed header admits the connection; the host's attestation gives it the window's rights (G7) |
| Launcher notification client | `/ws` (event subscriptions, `notify.ack`) | same | the proof it already holds for `notify.ack`, plus a credential admitted for the table's open entries only |
| `task dev` and test harnesses | `/ws` with the instance key, and `AGENTMUX_DEV_OPEN_RPC=1` for the harnesses that drive an unproven connection | same, the switch replaced by the credential | dev: the window's credential from the discovery file; tests: the open entries |
| Agent tools (MCP server, shell helpers, bashwrap) | HTTP routes with the instance key and the agent's token | unchanged | the instance key and token |
| Container agents | routes their audience allows | unchanged | the container credential |

## 4. Migration, so nothing is locked out between versions

1. **Issue and accept.** srv issues the window credential and the launcher's credential, and accepts them on `/ws` (by ticket) and on the service route, besides the instance key. The host and the launcher present theirs, and the host reports its version when it registers (an added, optional argument, so an older host still registers). No client is refused anything it could do before. Test: every client in section 3 connects with its credential, and with the instance key still.
2. **Refuse.** The instance key is refused on `/ws` and, per the table, on the service route (G1, G2). It may follow step 1 in the next patch release; no release cycle needs to pass. The default is to refuse. srv keeps accepting the instance key only while a host registration proven with the host's registration secret reports a version before step 1's, or none; nothing a holder of the instance key can send opens that fallback or opens it again, and `host_ipc.Register` stays callable so that an old host can say that it is old. srv says in its log, once, that it is in the fallback.

   **On a headless srv**, step 2 applies, and the dispatch guard's unproven-admitted fallback ends, only on a srv that has an external host's key registered (the gateway's attestation is switched on there) or that has a locally signed-in session available. srv knows from its own start-up configuration, which a request cannot change. A headless srv with neither is left as it is, so a hosted workspace whose gateway does not yet attest is not cut off by a patch that ships step 2 first; the log says once that the fallback is still on. Where the attestation is on, the instance key is refused on `/ws` from step 2 on, and the gateway's attested connection and a locally signed-in session are admitted.
3. **Remove the fallback.** After a release in which step 2 has run, the fallback is removed.

The websocket dispatch guard stays under all three steps: a connection admitted with the window's credential is still not treated as the window's until the host has proven it (the existing proof), so a leak of one does not by itself grant the other.

## 5. What the build audits first

- The service methods each first-party caller uses (renderer, host, launcher, harnesses), from the code: the table's entries for them are written from that list.
- The typed `/api/v1` routes that call the same service handlers inside srv (task #48671): they keep the instance key and an agent's token as they are, so they are not in this build, but the table says which handlers they reach.
- `agentshutdownpreview`: the window's alone today (it is in neither of `action_access`'s lists); the build keeps that entry, and the table lists it for the window's credential only.

## 6. Tests

- `/ws` with the instance key, in the URL or in a header: refused before any command, with the reason; with a ticket obtained by the window's credential: admitted; with a container credential: refused as today.
- A ticket is single-use: the second use, a use after its few seconds, and a use after an srv restart are each refused. The credential is in no URL: after a session with a reconnect, its value is in no file under the data home (the host's, srv's and the browser engine's logs included).
- Service route: each method of the table, for each credential, allowed or refused as listed; a method in no list refused to all but the window's.
- Table completeness: every registered websocket command and every service method is listed or decided; a new one fails the test until it is. The guard's open entries and the launcher credential's list are the same list (one test reads both).
- The window's credential is absent from the agent's spawned environment, from the discovery file of a published release, and from every file under the agent's workspace; present in a dev build's discovery file.
- `get_window_key` is decided by browser and frame identity: a Browser pane navigated to the app's srv address and asking is refused; a same-origin child frame of the app's page asking is refused; a Browser `eval` in such a pane cannot reach the answer. Answered to the app's top-level page; refused to a browser pane's page, a sandboxed widget frame and the streamed browser. No MuxAPI tool and no HTTP route returns the credential or evaluates script in the app's page.
- A new srv start issues a new credential; the page, after `backend-ready` and at every reconnect, reads the current one and uses it; the old one is refused.
- Fallback: with a host registration proven by the secret that reports an older version (or none), srv keeps accepting the instance key and logs that once; with a current host and launcher it refuses it. A caller that holds only the instance key cannot put srv into the fallback or back into it: it registers with a wrong secret, with a version of its own choosing, and repeatedly, and the instance key stays refused.
- External host's signed header: valid header and unused connection id: admitted with the open entries only; a second upgrade with the same connection id, a signature that does not verify, a header for another workspace, and a header made by the client that is not the host's: each refused. A lapsed attestation drops the connection to the open entries; a renewed one restores the window's rights. The instance key alone, on a srv with an external host registered, is refused.
- Headless: the instance key is refused on `/ws`; a locally signed-in session and an attested gateway connection are admitted with the window's rights, for that session or connection only. The unproven-admitted fallback is gone after step 2 on a srv with an external host's key registered or a local sign-in, and stays (logged once) on a headless srv with neither; no request changes which of the two srv is in.
- Refusals are recorded as in G9: one record per source and reason per minute with a count, no arguments, and a client that loops does not grow the log without bound.

## 7. Not in this build

- A process of the same OS user that reads the host's or the page's memory. No rule here can bind it.
- The browser engine's debugging port, which a person or a test run can turn on for a release build (it is off by default). With it on, the app's page can be reached by any local process, and G4 does not hold. srv logs once at start that it is on.
- Per-handler checks (an agent acting as itself over `/ws`): none is needed, since an agent has no connection there.
- The remote and LAN routes (the LAN key), which have their own credential.

## 8. Decisions (settled in review)

- The refusal follows the issue in the next patch, gated by the registration's version (section 4), with no measurement of installs.
- The launcher does not hold the window's credential. Its list is the table's open entries.
- The window's credential is issued per srv start and not rotated during a run.
- The window credential is made by srv and given only to the host that proves itself when it registers; the launcher never holds it. The launcher makes its own client credential and gives it to srv in its start-up environment.
