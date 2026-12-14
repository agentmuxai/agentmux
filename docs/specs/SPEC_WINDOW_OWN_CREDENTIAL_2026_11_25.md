# Spec: the window's channel has its own credential

**Status:** active, approved 2026-12-14; step 1 (issue and accept) is being built. Task #48637 (spec), build #48638. Author: Fenn@narko, 2026-11-25 (revised after the security read; re-read against main `a329a5205e` on 2026-12-07 and its file names checked again on 2026-12-14, with the dispatch guard merged). Built in the order of section 4, one pull request per step.

## 1. Requirement

The AgentMux window talks to srv over the RPC socket (`/ws`) and over the service route (`/agentmux/service`). Those two are the window's channels, and they are opened by a credential of the window's own. The key an agent's environment carries is for the agent's own tools (the MuxAPI tools, the shell helpers) and is not one of the credentials that opens them.

The window, the host and the launcher are each given a credential of their own. srv issues them at its start and hands each to its holder (the window's through the host), and srv decides per credential what it may call, from one table.

This separates the window's channel from an agent's. It asks nothing about who the person is, and adds no "operator only" gate: every call an agent legitimately makes (through its tools, over the routes they use) is unchanged.

### What main has now, which this builds on

- The dispatch guard (`srv/src/server/dispatch_guard.rs`, with `backend/rpc/action_access.rs`) decides per command which connection may call it: a command is the window's alone unless `OPEN` or `OWN_PANE` lists it. The window's connection is proved per connection, by a single-use challenge the host attests (`srv/src/server/operator_proof.rs`).
- What this build adds: the credential a connection is opened with is checked when it opens, before any command; the guard decides what a connection may call once it is open.
- The launcher's notification client already carries a proof the host gives it for `notify.ack` (`crates/launcher/src/notify/mod.rs`); G6 builds on that proof and does not add a second one.
- `/agentmux/service` is already refused to container agents (`srv-core/src/backend/route_audience.rs`, G8); a host agent's credential is refused the generic object gateway.

## 2. What the build guarantees

G1. A connection to `/ws` made with the instance key (the one in an agent's environment) is refused before any command runs, with a reason that names the agent tools to use instead. A connection made with the window's credential is admitted. This holds on a desktop srv and on a headless one (G7).

G2. A call to `/agentmux/service` made with the instance key is refused, except for the methods the table lists for it (none, unless the audit in section 5 finds a first-party caller). The same call with the window's credential, or the host's, is admitted for the methods the table lists for that credential.

G3. One table decides both channels. A websocket command and a service method are each listed for the credentials that may call them; one that is listed nowhere is refused to every credential except the window's. A test fails the build when a registered command or service method is missing from the table, so a new one cannot be added open to an agent by accident. The websocket dispatch guard and the launcher's credential (G6) read their open entries from this same table; there is no second list.

G4. The window's credential is issued per srv start. It is held by the host and the window's page; it is not written to any file an agent can read, not placed in any environment an agent's process inherits, not sent on a route an agent's tools use, and never part of a URL (G10). A new srv start (or a restart of srv by the launcher) issues a new one, and the host hands it to the page again; the page reads it again at every reconnect, not only when it starts.

G5. The host calls the methods of the service route that it needs with its own credential (the registration secret it already holds), not with the window's. A call that carries neither is refused.

G6. The launcher's notification client and the dev and test harnesses each connect with a credential admitted for only what they call (the open entries of the table), or, for a dev build, with the window's credential published to the harness through the dev build's discovery file. A published release does not publish it. The launcher does not hold the window's credential.

G7. On a headless srv, a browser the person signed in locally and the registered external host's connection are admitted as they are; step 2 reaches a headless srv only where one of them is available.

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
| AgentMux Web through the cloud gateway | its registered host's connection | same | unchanged by this build |
| Launcher notification client | `/ws` (event subscriptions, `notify.ack`) | same | the proof it already holds for `notify.ack`, plus a credential admitted for the table's open entries only |
| `task dev` and test harnesses | `/ws` with the instance key | same, the switch replaced by the credential | dev: the window's credential from the discovery file; tests: the open entries |
| Agent tools (MCP server, shell helpers, bashwrap) | HTTP routes with the instance key and the agent's token | unchanged | the instance key and token |
| Container agents | routes their audience allows | unchanged | the container credential |

## 4. Migration, so nothing is locked out between versions

1. **Issue and accept.** srv issues the window credential and the launcher's credential, and accepts them on `/ws` (by ticket) and on the service route, besides the instance key. The host and the launcher present theirs, and the host reports its version when it registers (an added, optional argument, so an older host still registers). No client is refused anything it could do before. Test: every client in section 3 connects with its credential, and with the instance key still.
2. **Refuse.** In a later patch release, once the clients present their credentials, the instance key is no longer admitted on `/ws` and, per the table, on the service route (G1, G2). A host that registered with an older version keeps working until it is updated.

3. **Remove the transition.** After a release in which step 2 has run, what step 2 keeps for older hosts is removed.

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
- A host that registered with an older version keeps working until it is updated; a current host and launcher are refused the instance key.
- Headless: a locally signed-in session is admitted with the window's rights for that session only.
- Refusals are recorded as in G9: one record per source and reason per minute with a count, no arguments, and a client that loops does not grow the log without bound.

## 7. Not in this build

- Per-handler checks (an agent acting as itself over `/ws`): none is needed, since an agent has no connection there.
- The remote and LAN routes (the LAN key), which have their own credential.

## 8. Decisions (settled in review)

- The refusal follows the issue in the next patch, gated by the registration's version (section 4), with no measurement of installs.
- The launcher does not hold the window's credential. Its list is the table's open entries.
- The window's credential is issued per srv start and not rotated during a run.
- The window credential is made by srv and given only to the host that proves itself when it registers; the launcher never holds it. The launcher makes its own client credential and gives it to srv in its start-up environment.
