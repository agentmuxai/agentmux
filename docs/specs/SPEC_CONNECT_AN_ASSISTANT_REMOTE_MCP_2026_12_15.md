# SPEC: Connect an assistant: one remote MCP endpoint and one flow for any assistant a person uses (Claude Duet first), with Kanban tasks and dream passes

**Status:** active, approved 2026-12-15 (spec task #50305). Build #50306: steps 1 to 3 are on main (the Kanban, memory read, status line, messages to the leader, and a scan of everything sent to a vendor); step 4 is under way (limits, the pause for abuse, connection tokens, and the desktop command that makes a token connection); step 5 (dreams) remains.
**Endpoint address (2026-12-16):** the connector is served under its own name, `https://mcp.agentmux.ai/api/assistant/mcp` (staging: `https://mcp.staging.agentmux.ai/api/assistant/mcp`), with its sign-in and consent pages and its OAuth documents on the same host. `muxbus.*` stays for AgentMux's own channels (the desktop's calls, jekts); it is not renamed and has no compatibility front. The desktop shows the `mcp.*` address in Connectors, Assistants.
**Author:** Loap@narko.
**Scope:** a reusable facility: any person can connect their own assistant (a vendor-hosted agent or chat app) to their
AgentMux so it can pick up their Kanban tasks, read a narrow slice of memory, message its leader and, optionally,
propose memory dreams. **One endpoint and one "Connect an assistant" flow serve every vendor; Claude Duet is the first
assistant proven end to end, not a Duet-specific connector.** The AgentMux Cloud half (routing, verification, the
authorization server) is a private document; this one states what the build guarantees and tests.
**Builds on:** the Kanban (`Tasks`), `SPEC_DREAMS_V2_AUTONOMOUS_PASSES_AND_HISTORY_2026_12_09.md` (§3 the two checks, §4
routes and privacy classes), the Jekt specification's trust labels, and the sibling spec
`SPEC_DRONE_CONNECTOR_SIGN_IN_2026_12_15.md` (§9 here).

**Words.** An **assistant** is any vendor-hosted AI that a person connects to their AgentMux through a remote MCP
connector (Claude Duet, ChatGPT, Gemini, Grok, Meta Muse, or another). A **connection** is one person's authorization
of one assistant. A **vendor profile** is a row of data (not code) that describes a vendor: its callback hosts, privacy
class, data-policy link and display text. There is no vendor-specific code path.

## 0. Summary

1. **One remote MCP endpoint served by AgentMux Cloud, for every vendor**, reached by the assistant from the vendor's cloud over HTTPS,
   signed in through OAuth with the person's AgentMux Cloud account. Each call is relayed to that person's own
   AgentMux. Nothing on the person's machine listens on the internet.
2. **Each connected assistant is a new kind of agent of the person**: its own identity in the Swarm, a seat a leader sets, every
   action recorded as it, and its messages arrive labelled as coming from a connected cloud service, never as the
   person's voice and never as a local agent.
3. **A small tool set**: Kanban (list, get, claim, update, complete, release, ask), memory read (its own folder plus a
   curated brief), message to its leader, status line. The person chooses which board it may see; by default it sees
   none.
4. **Dreams are a second, optional slice.** A dream pass is offered to the assistant as an ordinary task; it fetches
   the pass's packed input through a narrow tool and submits a proposal that goes through the same two checks as any
   other. History dreams stay refused (the history leaves the machine). The honest finding (§6): Dreams on a private
   route already cost cents a pass, so this slice is worth doing for the model's judgement or the credit window, not for cost.
5. **Security is per connection**: scopes, rate limits, an audit of every call, revoke from either side, and a plain
   answer when the desktop is offline.

## 1. What the first vendor's connector contract requires (Claude, checked against Anthropic's documentation, 2026-12-15)

Read on the vendor's pages for custom connectors (`claude.com/docs/connectors/building/authentication`,
`.../custom/remote-mcp` and the support article on custom connectors). Where the product named in the request ("Duet")
was searched for, **no Anthropic documentation page names it**; what is documented, and what this design relies on, is
the custom-connector contract that Claude on the web, the desktop app, mobile, Cowork, Claude Code and the Managed
Agents API share. An assistant that uses the person's connectors is expected to use that same contract; the build's
first PR proves it with a real session (§8). Claims about the product's daily caps, promotional credit and exact tool
behaviour come from third-party sources and are **not** relied on for correctness, only for sizing (§6.4).

| The contract says | So the endpoint |
|---|---|
| Claude connects from the vendor's cloud, not from the person's device, over the **public internet on port 443** | is served from AgentMux Cloud's public edge, standard port, no loopback, private or tailnet address. |
| Auth is **OAuth 2.0** (a client identified by a Client ID Metadata Document, by Dynamic Client Registration, or by an operator-held client), **or a fixed header** the person types in once | OAuth is the primary path; a per-connection bearer token in `Authorization` is the second (D3), for the API-driven agents. |
| An unauthenticated call must get **401 with a `WWW-Authenticate` header whose `resource_metadata` points at protected-resource metadata**; `resource` equals the endpoint URL exactly; the first `authorization_servers` entry is used | the 401 shape, and the metadata, are served and tested exactly so. |
| The authorization server serves RFC 8414 or OIDC discovery, supports **PKCE S256** and `code_challenge_methods_supported`, and advertises CIMD (`client_id_metadata_document_supported` and `none` in `token_endpoint_auth_methods_supported`) or a `registration_endpoint` | both are offered; the hosted apps' redirect is `https://claude.ai/api/mcp/auth_callback` (exact, plus the documented possible future `claude.com` host), and Claude Code's loopback redirects match with the port ignored. |
| Discovery, registration and token endpoints get **10 seconds**, refresh gets 30; refresh tokens rotate for public clients; `invalid_grant` for a dead refresh token; the token endpoint takes `application/x-www-form-urlencoded` | stated limits become tests (§7). |
| Access tokens must not travel in the URL | none does. |
| A static-header credential identifies the *connector*, not a user, on shared plans | the person's own header credential is per connection and per person; it is never accepted as a team-wide key (D3). |

The contract is the Model Context Protocol's own authorization profile; the next section checks whether the other
assistants meet the same one.

## 1A. Compatibility: does the one endpoint work unchanged for each assistant? (checked 2026-12-15)

**What the endpoint offers, once, for all:** MCP over **Streamable HTTP** at one public HTTPS URL on 443; OAuth 2.1
authorization-code with **PKCE S256**; RFC 8414 discovery and RFC 9728 protected-resource metadata; a **401 with
`resource_metadata`** for unauthenticated calls; **both** CIMD and DCR; a manual client registration (the vendor's form takes the client's id and a key the person enters) for vendors that need it; and a per-connection bearer token (D3) for
vendors that take a header. Server-sent-event transport is not offered: no vendor below requires it.

Reading the table: **first-party** means the vendor's own page was read; **third-party** means only guides were found
and the build's live test must confirm before anything is promised to a person. Where a vendor's page was silent the
cell says "not stated", never a guess.

| Assistant | How the person adds it | Transport and sign-in (source) | Plans and limits (source) | Our endpoint unchanged? |
|---|---|---|---|---|
| **Claude** (the web and desktop apps, mobile, Cowork, Claude Code; Duet is the first assistant proven) | claude.ai/customize/connectors (older versions: Settings, Connectors), Add, Add custom connector, enter the URL; a Team or Enterprise Owner uses Organization settings, Connectors, Add, Custom, Web (first-party) | Remote MCP from the vendor's cloud, 443, public; OAuth with CIMD, DCR or a client the person enters; a fixed header as an alternative; redirect `https://claude.ai/api/mcp/auth_callback`; Claude Code uses a loopback redirect (first-party) | Custom connectors on all plans listed; on team plans an owner adds them (first-party). No Anthropic page names "Duet"; its caps and credit are third-party claims | **Yes** (section 1) |
| **ChatGPT** | Plugins, add a custom MCP server, enter the URL and the auth, accept a risk warning, create it as a plugin (first-party, OpenAI's MCP guide) | OAuth recommended; CIMD recommended where the server supports it; DCR supported; its token exchange can be public (`none`) or a signed assertion; the guide shows SSE and Streamable HTTP examples and **does not say which ChatGPT requires**; the 401 behaviour and redirect URI are not stated (first-party); third-party guides say a 401 with `WWW-Authenticate` is required | **Who may add a server, and the plan limits, are not stated first-party**; third-party guides disagree (paid plans; read-only on some individual plans). ChatGPT **asks the person to confirm each write** (first-party): our claim, update and complete are writes, so an assistant there works under supervision, not unattended | **Yes, expected.** Streamable HTTP is documented in several languages; the live test settles the redirect URI (a DCR client declares its own) |
| **Gemini** (the web app's custom apps) | Settings, Connected Apps (under Personal Intelligence when it is not shown), Custom apps, "Add a custom app link to get started" or "Add a custom app", enter the MCP server URL, Next; "Show more" under "Advanced features" takes a client id and secret for a server without DCR (the web, not the phone app; Gemini Apps Help, first-party). An earlier draft of this table named a "Developer Mode" route: Google's help page does not describe one, so it is not offered | Public HTTPS URL; **DCR** negotiated automatically, or **manual client registration** with a client id and secret under additional settings (first-party). PKCE, discovery paths, redirect URI and transport are **not stated** first-party; third-party write-ups say OAuth 2.1 with S256, authorization-server metadata tried first at the well-known path, and Streamable HTTP | First-party: a personal Google Account (not work or school), 18 or over, in the US, English only, History on; plan limits and rate limits **not stated**; third-party: enterprise through an admin route | **Yes, expected**, with DCR or the manual client; discovery is served at both well-known locations |
| **Grok** (grok.com, Grok Bot) | grok.com connectors, New Connector, Custom, enter the URL; on Business plans a team admin adds it first and members then connect their accounts (third-party) | **First-party** (the xAI API page): Streamable HTTP and SSE only, an `authorization` token and extra headers; OAuth **not mentioned** there. **Third-party:** grok.com custom connectors use OAuth; Grok Bot also takes headers and a client id | Business plans need an admin to provision it (third-party); the first-party page gives no plan or numeric limits | **Yes on the header path (the per-connection bearer token); the OAuth path is unconfirmed** until the live test |
| **Meta Muse** | Third-party: ask Muse in chat to create a custom connector with the URL (no settings screen); Meta also runs a **reviewed connector platform** (platform.muse.ai) where a vendor submits a connector for listing | Third-party: Muse connects from Meta's cloud over streamable HTTP, public HTTPS; **whether a custom connector may point at an MCP server is not stated on Meta's pages**, and some guides say its connectors are built from a service's API, not MCP | Custom connectors are **not reviewed** by Meta (third-party), so the trust is entirely the server's; the reviewed platform needs company details, a privacy policy and terms | **Unconfirmed.** Treat as "not yet supported" until Meta's own documentation or a live session shows MCP; a listing on the reviewed platform is a separate, later decision |

**Result.** One endpoint and one profile of the protocol cover Claude and, from the documentation read, ChatGPT and
Gemini; Grok works on the header path and probably on OAuth; Muse is unconfirmed. **What differs per vendor is data,
not code:** the callback hosts a DCR or CIMD client may use, the display text, the privacy class and whether the
vendor is public-only (below). Two things differ in behaviour and are stated to the person, never hidden: ChatGPT
asks to confirm each write (so that assistant is supervised), and a vendor that only takes a header gets the
per-connection token instead of the consent flow.

### The per-vendor privacy rule

Everything an assistant reads through the tools (task text, a note, the brief, a dream pass's files) **goes to that
vendor**, under that vendor's terms, not ours. So the vendor profile carries the vendor's **privacy class**, from the
per-provider privacy levels of task #50216 when they land; until they do, **every vendor is treated as `third_party`**,
and the connect card says so in words. Two vendors are additionally **public-only** until their data terms have been
read: **Meta Muse and Grok**. "Public-only" is enforced, not advised: a connection with that flag sees a task only if
its board is marked public (the board's `repo` is a public repository and the task is not marked private), receives
no memory slice but the brief, and is offered no dream pass. Lifting the flag is a change to the vendor profile after
someone has read the vendor's terms and recorded the result in the profile's data-policy field. The other vendors'
terms are the person's to accept on the connect card, with the vendor's data-policy link shown. **This spec has not
read any vendor's data terms**; the first-party pages checked above say little about them (OpenAI states that a custom
server may receive any data shared in a query, and that retention and training use are not stated on that page).

## 2A. The person's path, end to end

**Where it lives:** the Connectors view, in a section named **Assistants**. (Placement decided 2026-12-15.) Everything below is reached as Connectors, Assistants, Connect an assistant.

Every step is in AgentMux's own window; nothing needs a terminal.

1. **Connectors, Assistants** (a new section of the Connectors view, below the connector accounts; the operator's
   placement). An empty list says what this is in two sentences and shows **Connect an assistant**. A connected assistant is a row: name, vendor, the board it may
   see, last seen, a status ("connected", "waiting for the assistant", "desktop offline", "revoked") and a menu
   (Activity, Scopes, Pause, Revoke).
2. **Connect an assistant** opens a card in that section (a panel, not a window modal), asking one thing: **which
   assistant?** The choices are the vendor profiles (Claude, ChatGPT, Gemini, Grok, Meta Muse) and **Other**. Muse and
   Grok show a "public work only" mark with one line on why. A vendor not yet verified is shown "may not work yet" and
   is still allowed.
3. **The next card shows what to do in that vendor's app, in that vendor's words:** the MCP URL with a Copy button, the
   two or three clicks in the vendor's settings (its profile holds the text and a link to its own instructions) and,
   for a vendor that takes a header, **Create a connection token** (shown once, copied by the button, never typed into
   a chat). **A vendor whose setup is web-only says so on the card (a recommendation, not yet decided)** (Gemini's custom apps are added on the web, not
   in its phone app; third-party, section 1A): the card names the website, and offers **Send these steps to my
   computer** (the URL and the clicks as a message to the person's own AgentMux on a computer, or a link in the
   person's AgentMux Cloud account page) so a person who started on the phone can finish at a desk. The card keeps listening: when the vendor's sign-in reaches AgentMux Cloud it moves on by itself; there is
   no "I've done it" button.
4. **The consent step** (the vendor's sign-in sends the person to AgentMux Cloud; the same screen appears in the
   desktop card when the person starts there). It states, in words and in this order: **who** is connecting (the
   vendor's name and the callback's host, large); **which AgentMux** it will reach (the home install); **what it can
   do** (the scope list, each a plain sentence with a switch, defaults per D4); **what leaves your computer** and goes
   to that vendor (task text, notes and the brief), with the vendor's data-policy link and the privacy note above; and
   a board choice (a new "Assistant: <name>" board, or one the person picks). Two buttons: **Connect** and **Cancel**.
5. **After consent** the row shows "connected"; a first task on its board explains itself ("This board is the one
   <name> may work from. Move a task here to give it to <name>."). The assistant appears in the Swarm with its mark;
   its seat is "worker", its leader the one named on the card.
6. **Living with it:** Activity (the last 200 calls, content-free, with "open the task"), Scopes (change a switch: it
   takes effect at the next call), Pause (stops calls without ending the connection) and Revoke (ends it everywhere;
   held tasks go back to the pool at once). The same list is in the person's AgentMux Cloud account, so either side
   shows and ends a connection.
7. **Findable (a recommendation, not yet decided).** The feature is offered twice more, both as a
   one-line card that links to Connectors, Assistants and carries no setup of its own: in **first-run onboarding**, and
   in **Move-in** ("Have a Claude, Gemini or ChatGPT plan? Put it to work."). Each card is dismissed once and stays
   dismissed; neither starts a connection by itself. If it is not approved, the section above stands alone.
8. **If it breaks the person is told in the row, not in a log:** "waiting for the assistant" (the vendor never
   finished sign-in; the card offers the steps again), "desktop offline" (the machine was off; nothing was queued),
   "revoked at the vendor" (the vendor's tokens stopped; the card offers to reconnect), "paused by AgentMux" (ten
   refused calls in a minute; Activity shows which).

## 2. The shape

```
 assistant (vendor's cloud)
    │  HTTPS, MCP over streamable HTTP, bearer = a connection token
    ▼
 AgentMux Cloud: remote MCP endpoint  ── checks the token, the connection's scopes and rate limit,
    │                                     finds the person's AgentMux ("home" install), relays the call
    ▼  the existing relay, signed as the person's cloud account, request/response, bounded wait
 the person's AgentMux (srv): the external-agent gate  ── applies the connection's allow-list again,
    │                                                      runs the tool as the assistant's identity
    ▼
 Kanban / Memory / Message / (Dreams)
```

- **Two enforcement points on purpose.** The Cloud endpoint rejects what the connection may never do (a tool outside
  its scope, over its rate); the local gate re-checks the allow-list (boards, kinds, memory slice) because the
  machine's data is the machine's to protect, whatever the relay says. A bug or a compromise on either side alone
  does not widen access.
- **The person's computer opens no port.** The relay is the one the install already keeps to AgentMux Cloud.
- **One endpoint, many vendors.** The URL is the same for every assistant; the vendor is known from the client that
  registered (CIMD or DCR) or from the connection token's own record, never from the request's claims.
- **A home install.** A person may run several AgentMux installs. A connection is bound to one, chosen on the consent
  screen from the installs signed in to that account; the choice is changeable in Connectors, Assistants. No call names a host.

## 3. Decisions

### D1. The assistant is an agent: identity, seat, record

- **An external-agent record** is created when the person finishes connecting: id `<assistant>-<n>` (for example
  `duet`, `chatgpt`, `gemini`), kind `assistant`, vendor and privacy class recorded from the vendor profile that
  matched the registered client (never self-reported), shown in the Swarm
  and `Agents list` with a "assistant" mark and its last-seen time. It has no pane, no process, no workspace.
- **Its seat** (role, lead, area) is set by a leader exactly as for any agent (`Agents set_seat`). A new assistant
  has the seat "worker, lead: the leader named at connect", so it always has someone to message.
- **Every action is recorded as it**: the Kanban history, Memory writes, Messages and the audit line name the
  external agent's id and the connection id. Never the person, never "agent".
- One connection is one identity. The same person adding the connector in two vendor accounts gets two agents.

### D2. What its messages are labelled

Jekt's labels say how far a sender is proven and never what to do about it. An assistant's message to a local agent
is signed by the person's srv (the gate knows which connection it came from) and arrives as **`TRUST=service-verified`
with `SERVICE=<connection name>`**: proven to come from that connection, never the person's voice and never a local
agent. Its tier is `coord` at most. **Today the service mechanism carries notices only** (`info`, `status`,
`result`); an assistant also needs to say "I'm blocked: which account?". **Decided 2026-12-15:** an assistant may send `question` to its leader only,
at `coord` tier at most, labelled `service-verified`, never the person's voice; the build adds `question` to the kinds a connection
may send, for this connection class only, with `REPLY` honoured. `Tasks ask` stays the fallback for a question the leader
cannot answer.

### D3. How the connection is made and what it holds

0. **Vendor profiles, as data.** A table, kept with the Cloud service and mirrored for display in the desktop, lists each vendor's
   name, the redirect URIs and hosts it may register (the hosted-app callback above, loopback for local clients),
   its privacy class, public-only flag, data-policy link and the display text of 2A step 3. **A DCR or CIMD client
   whose redirect URI is not on a profile is refused**, so an unknown site cannot register a client that looks like a
   vendor; adding a vendor is a data change with a test, not a code change. A client with a manual client id is
   created only through the person's own connection flow, never by an unauthenticated registration.
1. **OAuth (primary).** The person adds the connector in the vendor's app with the endpoint URL. The vendor starts the
   authorization flow; AgentMux Cloud signs the person in with their existing account (invite-only like everything on
   Cloud: an uninvited account is refused before any consent) and shows a consent page naming, in words, the
   connection's **scopes** (D4) and the **home install**. The result is a connection with a rotating refresh token
   and a short-lived access token.
2. **A connection token (second).** For an agent driven through an API, Connectors, Assistants can mint a connection token (shown
   once, stored hashed, per connection, expiring in 90 days by default), sent as `Authorization: Bearer`. It has the
   same scopes and limits as an OAuth connection and is revoked the same way.
3. **Connections live in the person's AgentMux Cloud account** (list, scopes, last use, revoke) and are mirrored in
   the desktop's Connectors, Assistants section, so either side shows and ends them.
4. **Nothing of the person's data is kept in Cloud** beyond what routing needs: the connection record, counters and
   an audit line without content (private half).

### D4. Scopes (per connection, enforced twice)

| Scope | Allows | Default |
|---|---|---|
| `tasks:board:<board>` | list, get, claim, update, complete, release, ask on tasks of that board only | none: the person ticks boards |
| `tasks:kind:<kind>` | narrows the board to listed task kinds | all kinds of the ticked board |
| `memory:own` | read the assistant's own memory folder | on |
| `memory:brief` | read the **brief for outside agents**: one curated Global Memory entry the person (or a leader) maintains, listing the rules an assistant must follow (PR titles, no AI attribution, what is public, how to report) | on |
| `message:leader` | send to its leader; read replies | on |
| `status` | set its status line | on |
| `dreams:propose` | take dream-pass tasks and submit proposals (§6) | **off** |

**Never offered, at any scope:** the Vault, Terminal and Shell, host files, `App` and `Stop`, Browser and Desktop,
Identity and accounts, connector tokens (Google, GitHub: an assistant uses the vendor-side connections the person
already gave it, never ours), Global Memory beyond the brief, another agent's personal memory, `Tasks enqueue` and
`edit` (an assistant that notices more work records it as a note on its task or a message to its leader), Presence
claims on paths (it has no clone here), and any Message to anyone but its leader.

**A new default board.** Connecting creates a board named for the connection ("Assistant: duet") and ticks it. The
person moves tasks into it; they decide what an assistant may touch by where they put it. A task keeps its `repo`;
if it names a private repository the person is choosing to give that work to a vendor-hosted agent, and the consent
page says so once.

### D5. The tools, and exactly what each does

| Tool | Actions | Notes |
|---|---|---|
| `Tasks` | `list`, `get`, `claim`, `update`, `complete`, `release`, `ask` | `list` returns only tasks in scope, 25 per page with a cursor; `claim` takes a task from a scoped board, never one aimed at another agent; the lease is long (2 hours, renewed by any `update` or `heartbeat`) because a cloud session cannot send a heartbeat on a timer; a task with a lease that lapses returns to the pool; at most 2 tasks held at once; `complete` takes the result text and a PR link and does what `Tasks complete` does today. |
| `Memory` | `read` | `scope: personal` is the external agent's own folder; `scope: brief` is the curated entry; any other path is refused with the scope it would need. Results are capped at 40 KB. |
| `Message` | `send` to `leader`, `inbox` | one recipient only; kinds per D2; no `broadcast`, no `post`. |
| `Presence` | `status` | its status line only. |
| `Dreams` | `next`, `submit` | only with `dreams:propose` (§6). |

Outputs are text the assistant reads: every field that another person or agent wrote (a task's payload, a note, a
message) is marked as untrusted content in the result, and the brief says to treat it as data. A tool result never
contains a credential, a host name outside the task's own text, or another connection's data.

### D6. Rate limits and sizes (defaults, all settings)

Per connection: 60 calls a minute, 20 writes a minute, 2 held tasks, 40 KB per result, 64 KB per request; a burst
above the limit gets `429` with `Retry-After`. A connection that is refused ten times in a minute is paused for ten
minutes and the person sees a note in the Activity list. An assistant cannot raise its own limits.

### D7. Revoke, expiry, and a connection that misbehaves

- **Revoke** in AgentMux Cloud or in the desktop's Connectors, Assistants section ends the connection: its tokens stop working at the next
  call (Cloud) and its gate entry is removed (desktop); the agent record stays, marked revoked, so history keeps its
  author.
- **Tasks it held are released** at once on revoke or when its leases lapse, with a history line, so work is never
  stranded behind a connection nobody can use.
- **A leader can pause** an assistant as any agent (the Swarm's pause, and `Tasks take_back` on its tasks).
- **Token lifetimes:** access tokens an hour; refresh tokens rotate on use and expire after 30 days without use;
  connection tokens 90 days.

### D8. Audit

Every call that reaches the gate writes one line to the existing audit trail on the person's computer: time, the
external agent, the connection, the tool and action, the object (a task number, a memory file name), the outcome and
the size. **No content.** The Cloud side keeps counters and the same fields (private half). The Activity list in
Connectors, Assistants shows the last 200 lines per connection, filterable, with an "open the task" link.

### D9. When the desktop is offline

The relay waits up to 25 seconds for the home install and then answers the tool call with `desktop_offline` (a
normal tool error the agent can read: "the person's AgentMux isn't reachable; try again later") and the time it was
last seen. **Nothing is queued** in Cloud: a claim or a completion applied hours later against a changed board would
be worse than none, and queued content is data kept. The assistant's session simply cannot work on AgentMux tasks
while the machine is off or asleep; it can keep working on a task it holds (its leases last 2 hours) and complete
when the machine returns. The Swarm shows the assistant "last seen" and the leader sees it stalled.

## 4. Code work

Code work happens in the vendor's cloud computer through the person's GitHub connection there, not through ours.
Pull requests follow the fleet's normal rules, delivered as the brief (D4): title prefix, no AI attribution, the
agent identity tag in the body, a changeset where the repository needs one, and **public-repository work only unless
the person's task says otherwise** (the public/private rule applies to what an assistant writes as to any other).
Because the PR is opened by the assistant's own GitHub identity, muxreview and the merge rules apply unchanged; the
task is completed with the PR link and the leader's report follows the existing "report once" rule.

## 5. Security review

| Risk | What the design does |
|---|---|
| Prompt injection through a task, a note or a message (the agent browses the web and reads mail) | The tool set cannot reach anything that does damage outside the Kanban, its own memory and its leader: no Vault, shell, host files, other agents. The worst a hijacked assistant can do is claim, annotate, complete or release tasks on the one board it was given, and message its leader. |
| A stolen connection token | Per connection, hashed at rest, 90 days, scoped, rate-limited, revocable from either side; the home install never accepts a call whose connection is revoked or whose scopes differ from the local gate's entry. |
| A task payload on the board is written by someone else | Marked untrusted in every result; the board is the person's choice; a task from outside the person's own agents (a cloud trigger) is not eligible unless the board says so. |
| The person's data leaves for a vendor | Only what a tool returns: task text, the agent's own memory, the brief. Nothing else is reachable; a person who wants less ticks less. The consent page lists these. |
| Confusing the assistant with a local one in a message | `service-verified` with the connection's name, never `host-verified`; a local agent sees it as outside information. |
| An assistant claims forever | 2-hour leases, at most 2 held, release on revoke. |
| The endpoint as an unauthenticated probe | A 401 gives only the metadata pointer; calls are rate-limited. |
| An assistant writes the operator's words | No tool accepts or records a "from the operator" field; every record names the assistant. |

## 6. Dreams

### 6.1 Can it dream for us? Yes for memory passes, as an optional proposer; not for history.

Dreams v2 splits a pass into a **proposer** and a **checker from a different provider** (§3.2), with hard rules in
srv before both (§3.1). An assistant can fill the proposer's seat without changing either check.

- **The pass is a task.** When the schedule decides an agent's memory is due, and that agent's dream route is the
  cloud connection, srv puts a task "Dream: <agent> memory pass" on the connection's board (kind `dream`, a payload of
  two lines) instead of calling a model. The assistant claims it like any task.
- **`Dreams next`** returns the pass's **packed input** exactly as srv would have sent a model on a private route
  (the packer, the caps, `redact_secrets` on everything sent, the evidence rules) plus the proposal schema. Nothing
  beyond the pass's own files is reachable through it, and it returns once per task.
- **`Dreams submit`** takes the proposal (file operations with evidence quotes) and returns `accepted`,
  `partly applied` or `refused` with the checker's reasons, so the assistant can see why. The proposal is
  validated by srv's hard rules first; then the checker, a model of a different provider family from the cloud
  agent's (declared by the connection type); then applied per the agent's `dreams:mode`. A pass is recorded as any
  other, with the route named "assistant: <connection>" and its privacy class.
- **The seam is the model call, not a second driver.** Both drivers take the call as a parameter: the memory pass's
  runner and `history_pass::run_pass` (`call: FnMut(String) -> Future<Result<ModelAnswer, CallFailed>>`, one call
  per chunk, awaited in turn). An assistant route is one more implementation of that call: it parks the prompt where
  `Dreams next` returns it and awaits `Dreams submit`. The scheduler, the chunk planner, the budget, the record of
  each read and the marks stay exactly as they are. The call's own future owns its timeout (the driver has none), and
  a pass holds a blocking thread while it waits, so two rules follow:
  - **The pass starts when the assistant claims the task, not when the schedule offers it.** An unclaimed dream task
    holds no thread; once claimed, srv starts the pass and each chunk waits for its `submit` at most 10 minutes.
  - **Away is a hold, not a failure.** When the connection is revoked, over its cap or silent past the 10 minutes, the
    call answers `CallFailed { skip: true }`: the pass stops, the chunk is read again another night, and it does not
    count toward the driver's three-failures-in-a-row stop. A proposal the checker refuses is an ordinary refusal,
    not a call failure. A malformed submit is `skip: false` (it counts).
  One pass is then one task with several `next`/`submit` rounds (one per chunk), not one task per chunk.
- **Fallback.** If no assistant claims the task within 10 minutes (the pass runs inside the Dreams loop's round, which waits for it), if the desktop is offline when it would be
  offered, if the connection is revoked or over its cap, or if the task fails, the pass runs on the default route
  (Bedrock) as today. A person's memory is never left undreamt because a connection was away.

### 6.2 Privacy (the rule that decides what is allowed)

The route's **privacy class** is `third_party`: what a memory pass contains goes to the vendor. The Dreams v2 rules
therefore apply as written, and are enforced in code on this route like any other:

- **A history dream never runs on it** (§4.3 of that spec). The history layer reads conversations; the person's
  conversations do not leave for a vendor-hosted agent by this feature, whatever the setting says. A narrow history
  tool is not offered. The driver's call seam would take a history chunk as easily as a memory pass, so this is a
  **route-class rule in code, not a missing capability**: if the person later decides that a named agent's
  conversations may go to a vendor-hosted agent, the change is one rule in the route's class (an explicit per-agent
  opt-in with the data policy shown), with no new driver. That is a decision for the person, not this spec's default.
- **A memory dream runs on it only when the person chose it for that agent**, with the vendor's data policy shown on
  the choice (Dreams v2 §4.3, and the per-provider privacy levels in task #50216 when they land: the route's class
  comes from them, not from this spec).
- **Global Memory passes are excluded by default** (it carries infrastructure details); a person may opt a memory in
  by name.
- `dreams:propose` is off until the person turns it on for the connection and each agent; the consent text lists
  "the files of that agent's memory".

### 6.3 What it would be worth

At the measured prices a pass on a private route costs about a cent on a typical memory and about fifteen cents on
a large one, capped per pass and per night (Dreams v2 §7), and runs without a person. **The assistant does not
make dreaming cheaper or faster**: a cloud session is slower to start and heavier than one model call, and it does
not exist when the desktop is off. What it adds is the vendor's model quality on judgement-heavy merges, and use of
credit the person already has. Recommendation: **ship the Kanban tools first (§8 step 1 to 4); build dreams
as a later, optional slice, and decide it from a measured comparison** of the same ten passes on the private route
and on the assistant (cost to the person, quality by the checker's verdicts), run on a testbed host.

### 6.4 Volume against a daily cap

The vendor's product caps are not documented where this could be checked, so the design does not assume any: per
connection per night `dreams.cloud.max_passes` defaults to **10**, ordered most-stale memory first; the rest fall back
to the private route in the same night. Dream tasks are the **lowest priority** on the board (real work is claimed
first) and are not offered while the connection holds two other tasks. A cap or a refusal from the vendor's side shows
as a failed claim or a lapsed lease, and the fallback covers it.

## 7. Tests

- **Contract tests** (no network): the 401 shape and metadata (`resource` exact, issuer first); S256 advertised;
  DCR and CIMD both accepted; the hosted apps' redirect and the loopback redirect with any port; `x-www-form-urlencoded`
  token requests; refresh rotation and `invalid_grant`; none of the three discovery endpoints over 10 seconds on the test double.
- **Scope tests:** a table of (scope set, tool, action, object) that must be allowed or refused at **both** the Cloud
  endpoint and the local gate; a refused call leaves no change.
- **Task flow:** a held test task on the connection's board is listed, claimed (lease 2 hours), annotated, and
  completed; a task on another board is not listed and a claim by id is refused; a task aimed at another agent is
  refused; a third claim is refused (two held).
- **Identity:** the Kanban history, the audit line and the Swarm name the assistant; no record names the person; a
  message to a local agent carries `service-verified` with the connection's name and tier no higher than `coord`.
- **Limits:** 61st call in a minute gets 429; an oversized request and result are refused; ten refusals pause the
  connection.
- **Revoke:** tokens stop working, held tasks are released with a history line, the record stays marked revoked.
- **Offline:** the home install down gives `desktop_offline` after 25 s and nothing is queued; a lease outlives the outage.
- **Memory:** `own` and `brief` read; any other path is refused; a result over 40 KB is cut with a marker.
- **Dreams (the optional slice):** one dream task is offered, claimed, its packed input fetched once, a proposal
  submitted and **passed through the checker** (a fake checker of another provider); a proposal that deletes a file
  without merging is refused by the hard rules before the checker; a history dream on this route is refused in code;
  no claim in 10 minutes falls back to the default route.
- **Vendor profiles:** a registration from an unlisted redirect host is refused; the hosted-app callback and loopback
  match as the table says; a public-only vendor's connection sees only public boards, no memory but the brief and no
  dream offer; a profile with no data-policy link cannot be shown as enabled.
- **Per-vendor contract doubles** (no network): one recorded exchange per vendor in 1A (its registration style, its
  token call, its refresh) replayed against the endpoint, so a change that breaks one vendor fails a test. A vendor
  documented "not stated" is tested with the strictest shape (public client, S256, form-encoded token call).
- **The first live test (build step 1):** one real assistant session on the staging connector claims a held test
  task, posts a note and completes it; the audit shows exactly those three calls.

## 8. A build in steps (after the person's word on timing)

1. **Contract and endpoint stub, vendor-neutral from here:** the vendor-profile table, discovery, 401, OAuth (CIMD and DCR), connection records, the relay request/response
   with the 25-second wait; `Tasks list` on a test board end to end. (Private half in step with the public tests.)
2. **The external-agent gate and record** (with a `public` flag on a board, which the public-only rule of 1A reads), identity and seat, audit, scopes enforced locally; `Tasks` claim, update,
   complete, release, ask; the "Assistant: <name>" board; Connectors, Assistants: connections, Activity, revoke; the consent page.
3. **Memory read (own and brief), `Message` to the leader, `Presence status`**, `service-verified` labelling (and the
   `question` decision, §3 D2).
4. **Rate limits, connection tokens, pause on abuse, desktop-offline behaviour**, and the first live test of §7 with
   Claude Duet. Each further vendor is then **verified by one live session** (ChatGPT, Gemini, Grok in that order;
   Muse only if its documentation or a session shows MCP) and its profile marked "verified" with the date; a vendor not
   yet verified is shown "may not work yet".
5. **Dreams (optional):** the `dream` task kind, `Dreams next` and `submit`, the route, the fallback, the nightly
   cap, and the ten-pass comparison of §6.3 before it is turned on for anyone.

A look check is needed for steps 2 and 4 (the Assistants section, the connect cards and the consent page): 2A is the user-facing
specification of what is looked at.

## 9. Fit with the other connector work

- **Drones using the person's connectors** (`SPEC_DRONE_CONNECTOR_SIGN_IN_2026_12_15.md`) goes the other way: AgentMux
  calls a service as the person. This one lets a vendor's agent call AgentMux. They share a rule: **a credential is
  attached or checked at the boundary, never held by the thing it serves**, and both use the person's grant card, a
  per-connection scope list, an audit without content and revoke from the person's side.
- **Gmail, Drive and Calendar connector work:** none of AgentMux's connector tokens are ever exposed to a cloud
  agent. If a task needs the person's mail, the assistant uses the vendor-side connection the person gave it, or a
  person's drone fetches the mail and puts the result into a task note on the connection's board. The two features
  compose: a drone watches Gmail and creates a task; an assistant works it.
- **The Connectors view** gains one section, "Assistants", below the connector accounts; the new-person connection
  flow (the second connector task) is unaffected.

## 10. Open questions (each with a recommendation)

1. **Timing (the person's):** freeze exception or after beta? Recommended: the Kanban slice (steps 1 to 4) as a freeze
   exception only if the credit window is judged worth it; dreams after beta in any case. The window itself is
   third-party information; the feature's value does not depend on it.
2. **Decided:** an assistant may send `question` to its leader only, `coord` tier at most, `service-verified`; `Tasks ask` stays the fallback.
3. **Does the connection's home install need to be one, or may an assistant work on any of the person's installs?**
   Recommended: one, changeable; several is a separate decision with its own claim-conflict questions.
4. **Decided 2026-12-15:** the leader writes and keeps the brief for outside agents, a short shared-memory entry that is public-safe (no hosts, emails, account ids).
5. **Dreams via the assistant at all?** Recommended: decide after the measured comparison (§6.3), not before.
6. **Decided 2026-12-15:** vendor-neutral from step 1; one endpoint
   and one "Connect an assistant" flow; Claude Duet is the first assistant proven.
7. **Muse and Grok are public-only** until someone reads their data terms and records the result in the vendor profile (1A).
   Recommended: who reads them and when is a task for the security lead; the build ships them flagged.
8. **Does an assistant that must confirm every write (ChatGPT) belong in the default list?** Recommended: yes, shown
   as "you confirm each change" on the connect card; reads are unaffected.
9. **Two recommendations, not yet decided:** (a) offer the feature in first-run onboarding and in Move-in (2A step 7); (b) a web-only vendor's card says so and offers to send the steps to the person's computer (2A step 3). Both are small and separable: dropping either changes no other part.
10. **Meta's reviewed connector platform** (a listing in Muse's connector list): out of scope here; revisit if Muse is
   confirmed to speak MCP and the person wants a listing.

## 11. Not in this spec

- The Cloud side of the endpoint: it is a separate, private document.
- Exposing AgentMux's connector accounts to an assistant: never (§3 D4).
- An assistant that starts work on its own schedule from AgentMux's side: it pulls from the board; AgentMux does
  not call it.
- Anything that edits `CLAUDE.md`, a repository, a secret or a host from an assistant: none of the tools reach them.
