# Spec: the window's channel has its own credential

**Status:** active, approved 2026-12-14; built in the order of section 4, one pull request per step. Task #48637 (spec), build #48638. Author: Fenn@narko.

## 1. Requirement

The AgentMux window talks to srv over the RPC socket (`/ws`) and over the service route (`/agentmux/service`). Those two are the window's channels, and they are opened by a credential of the window's own. The key an agent's tools carry (the MuxAPI tools, the shell helpers) is for those tools' own routes.

The window, the host and the launcher are each given a credential of their own. srv issues the window's at its start and hands it to the host, which gives it to the window; the launcher makes its own and gives it to srv. srv decides per credential what it may call, from one table.

This separates the window's channel from an agent's. It asks nothing about who the person is, and adds no "operator only" gate: every call an agent legitimately makes (through its tools, over the routes they use) is unchanged.

## 2. What the build guarantees

G1. A connection to `/ws` is opened with a credential of the window's own (G10). A connection opened with any other key is refused before any command runs, with a reason that names the agent tools to use instead. This holds on a desktop srv and on a headless one (G7).

G2. A call to `/agentmux/service` is admitted for the credentials the table lists for its method: the window's credential and the host's for the methods each is listed for, and any other key only for the methods the table lists for it, if any.

G3. One table decides both channels. A websocket command and a service method are each listed for the credentials that may call them; one that is listed nowhere is the window's alone. A test fails the build when a registered command or service method is missing from the table, so a new one cannot be added open to an agent by accident. The websocket dispatch guard and the launcher's credential (G6) read their open entries from this same table; there is no second list.

G4. The window's credential is issued per srv start. It is held by the host and the window's page; it is not written to any file, not placed in any environment, not sent on a route an agent's tools use, and never part of a URL (G10). A new srv start issues a new one, and the host hands it to the page again; the page reads it again at every reconnect, not only when it starts.

G5. The host calls the methods of the service route that it needs with its own credential (the registration secret it already holds), not with the window's.

G6. The launcher's notification client and the dev and test harnesses each connect with a credential admitted for only what they call (the open entries of the table), or, for a dev build, with the window's credential published to the harness through the dev build's discovery file. A published release does not publish it. The launcher does not hold the window's credential.

G7. On a headless srv, a browser the person signed in locally and the registered external host's connection are admitted as they are.

G8. Container agents are unchanged: they hold their own per-container credential, and the route audiences still refuse `/ws` and `/agentmux/service` to them.

G9. Every refusal under G1, G2 and G5 is recorded (the credential's kind, the route, the command or method names, never the arguments). A connection that is refused over and over is recorded once and then counted: at most one record per source and reason in a minute, with the number of refusals it stood for.

G10. The window's credential is never part of a URL. The page opens `/ws` with a single-use ticket: it asks the service route for one with the credential in a header, and the ticket is valid for one connection, for a few seconds. A ticket that has been used, has expired or was issued before the current srv start opens nothing.

G11. The host gives the credential only to the app window's own page, decided by the host's own identity of the browser and the frame, never by the page's address. Browser panes, widget frames and the streamed browser are not given it. No MuxAPI tool and no HTTP route returns it.

## 3. Clients

| Client | Channel | Credential after this build |
|---|---|---|
| Desktop window (renderer) | `/ws`, `/agentmux/service` | the window credential, given by the host; `/ws` opened with a ticket (G10) |
| CEF host | `/agentmux/service` (the methods it calls), host registration | the host registration secret on the route |
| Headless web session (locally signed in) | `/ws` | the person's session (G7) |
| AgentMux Web through the cloud gateway | its registered host's connection | unchanged by this build |
| Launcher notification client | `/ws` (event subscriptions, `notify.ack`) | the proof it already holds for `notify.ack`, plus a credential admitted for the table's open entries only |
| `task dev` and test harnesses | `/ws` | dev: the window's credential from the discovery file; tests: the open entries |
| Agent tools (MCP server, shell helpers, bashwrap) | HTTP routes | unchanged: the key and the agent's token |
| Container agents | the routes their audience allows | unchanged: the container credential |

## 4. What each release accepts or refuses

1. **Issue and accept.** srv issues the window credential and the launcher's credential and accepts them on `/ws` (by ticket) and on the service route. The host and the launcher present theirs, and the host reports its version when it registers (an added, optional argument). No client is refused anything it could do before. Test: every client in section 3 connects with its credential.
2. **Refuse.** In a later patch release, once the clients present their credentials, `/ws` and the service route are opened by the credentials of section 2 (G1, G2).
3. **Settle.** After a release in which step 2 has run, what step 2 kept only for the transition is removed. Built as three changes: the page and the socket (a window whose host has no credential to give is refused in the page, and a socket that gets no ticket asks again instead of opening with the key), the host (its service calls show the registration secret and never the key), and the headless srv (with no registered host and no sign-in of its own it admits no connection by the key: a sign-in or a paired host comes first).

The websocket dispatch guard stays under all three steps: a connection opened with the window's credential is still not treated as the window's until the host has proven it (the existing proof).

## 5. What the build audits first

- The service methods each first-party caller uses (renderer, host, launcher, harnesses), from the code: the table's entries for them are written from that list.
- `agentshutdownpreview` stays the window's credential's alone.

## 6. Tests

- `/ws` is admitted with a ticket the window's credential obtained, and refused, before any command and with the reason, with any other key; a container credential is refused as today.
- A ticket opens one connection: a ticket that was used, has expired or predates the srv start opens nothing. The credential is in no URL and in no file under the data home.
- Service route: each method of the table, for each credential, allowed or refused as listed; a method in no list is the window's alone.
- Table completeness: every registered websocket command and every service method is listed or decided; a new one fails the test until it is. The guard's open entries and the launcher credential's list are the same list.
- The window's credential is absent from an agent's environment, from the discovery file of a published release and from every file under an agent's workspace; present in a dev build's discovery file.
- Only the app window's own page is given the credential by the host; a client that is not that page cannot obtain it, by any MuxAPI tool or HTTP route.
- A client that is not the host cannot call what the host's credential is for.
- A new srv start issues a new credential; the page, after `backend-ready` and at every reconnect, reads the current one and uses it.
- Headless: a locally signed-in session is admitted with the window's rights for that session only.
- Refusals are recorded as in G9, and a client that loops does not grow the log without bound.

## 7. Decisions

- The launcher does not hold the window's credential. Its list is the table's open entries.
- The window's credential is issued per srv start and not rotated during a run.
- The window credential is made by srv and given only to the host that proves itself when it registers. The launcher makes its own client credential and gives it to srv in its start-up environment.
