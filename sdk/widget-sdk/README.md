# @agentmuxai/widget-sdk

The client for **sandboxed AgentMux widgets**. A widget's page runs in a sandboxed iframe inside an AgentMux pane; this SDK connects it to AgentMux and wraps the widget API (protocol 1).

The full reference is [`docs/specs/SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md`](../../docs/specs/SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md) (§5 the package, §6 the bridge, §7 this SDK). Starter widgets are in [`docs/examples/widgets/`](../../docs/examples/widgets).

## Use it without a build step

AgentMux serves the SDK itself, so a plain HTML widget imports it directly:

```html
<link rel="stylesheet" href="/agentmux/widget-sdk/am-widget.css">
<script type="module">
  import { connect } from "/agentmux/widget-sdk/v1.js";
  const am = await connect();
  await am.ui.setTitle("Hello");
</script>
```

## Use it with a bundler

```bash
npm install @agentmuxai/widget-sdk
```

```js
import { connect } from "@agentmuxai/widget-sdk";
```

That bundles a copy into your widget, which works with any AgentMux that speaks protocol 1, and gives you its types. Or keep importing it from `/agentmux/widget-sdk/v1.js`, the copy AgentMux serves, and tell the bundler to leave that import alone (Vite: `build.rollupOptions.external`; see [`docs/examples/widgets/react-vite/`](../../docs/examples/widgets/react-vite)).

## The API

| | |
|---|---|
| `connect({ applyTheme?, timeoutMs? })` | The handshake. Resolves to the client; applies the app's theme as CSS variables and keeps it current. |
| `am.info` | The widget's id, version and pane; AgentMux's version; granted permissions; theme; this pane's meta. |
| `am.on(event, cb)` | `visibility`, `focus`, `theme`, `meta`, `action`, `command` (one of its palette commands or status items, below), `storage` (the widget's storage changed, in any of its panes), `dispose` (the pane is closing: calls still work for about a second, so a last save fits here; save as you go too). Returns an unsubscribe. |
| `am.meta.get()`, `am.meta.set(patch)` | This pane's own state, kept with the pane. |
| `am.ui.setTitle`, `setHeaderActions`, `setContextMenu`, `toast`, `openUrl` | The pane's chrome, drawn by AgentMux. `openUrl` needs `links:open`. |
| `am.ui.setStatusItem(id, { text, icon, tooltip, tone, hidden })` | Update one of the widget's status bar items while this pane is open. |
| `am.theme.get()` | The current theme. |
| `am.panes.open(view, meta?, split?)` | Open one of the widget's own panes, with `meta` as that pane's meta. Other views need `panes` and take only a section (`swarm:section`, `warden:section`, `vault:section`, `connectors:section`, `memory:section`, `settings:section`; the `vault` and `audit` panes are Warden's former sections, and `warden:section: "vault"`, `"history"` or `"audit"` still opens them; `audit:section` is `events`, `conversations`, `typed` or `storage`, and the view `history` opens Audit on Conversations) or a browser's http(s) `url`; other keys are dropped. |
| `am.storage.*` | Per-widget data on this computer (`storage`). |
| `am.net.fetch(url, init?)` | HTTP to origins the widget declared (`net:<origin>`); the body of a request and of an answer is at most 10 MB. |
| `am.files.pick()`, `am.files.save()` | Files the user picks (`files`). |
| `am.clipboard.writeText()` | `clipboard:write`. |
| `am.agents.list()`, `am.agents.send()` | `agents:read`, `agents:send`. |
| `am.agents.details()` | Each agent's seat and leads, state, status line, tasks, today's spend and plan use (`agents:details`), for every agent on this computer, running or not, and, for agents on the user's own other computers, only their names, states and seats, and which computer they are on. An account's name also needs `agents:accounts`. A fact nobody has is `null`: show it as unknown, not as zero. |
| `am.tasks.list()` | The Kanban's tasks: number, title, state, agent, repository, PR, checklist progress (`tasks:read`). |
| `am.waiting.list()`, `am.waiting.open(id)` | What waits on the user: kind, agent and since when, never what is asked (`waiting:read`). `open` takes them to where it is answered, only on a click. The `waiting` event says the list changed. |
| `am.drones.list()` | The user's drones: their names, agents, trigger, state, next run, last run, cost and caps, never what a drone tells its agent (`drones:read`). |
| `useVisibility(am, { onActive, onDormant })` | Pause work while the pane is hidden. |
| `AgentMuxError` | `code`, `name` (`permission_denied`, …), `message`, `data`. |

`agents:details`, `agents:accounts`, `waiting:read` and `drones:read` are new: an AgentMux older than this change refuses a manifest that lists any of them.

`links:open` is new: an AgentMux older than this change refuses a manifest that lists it, and one that has it refuses `am.ui.openUrl` to a widget that doesn't list it. A method a widget wasn't granted rejects with `AgentMuxError` named `permission_denied`; `err.data.permission` names what it needs.

## When a call doesn't go through

Every call returns a promise. When AgentMux refuses a call or can't do it, the promise rejects with an `AgentMuxError`; tell the cases apart by `err.name`.

**The user cancels a dialog.** The two file calls differ: `am.files.pick()` rejects with an error named `cancelled`, and `am.files.save()` resolves to `false`. Cancel is a choice, so don't show it as an error:

```js
try {
  const [file] = await am.files.pick({ accept: [".json"] });
  load(file.bytes());
} catch (err) {
  if (err.name !== "cancelled") throw err;
}

const saved = await am.files.save("notes.json", text); // false: the user cancelled
```

**A permission is missing.** The user approves everything `widget.json` lists when they install the widget, or the widget doesn't run. No call asks them for more, so `permission_denied` means the manifest doesn't list the permission in `err.data.permission`. `am.net.fetch` also answers it to a host that turns out to be a private or local address the manifest doesn't name.

**A limit is hit.** `limit_exceeded` names the limit in `err.data.limit`. Some limits answer `invalid_params` instead:

| Call | Limit | The error |
|---|---|---|
| any | 64 calls of one pane waiting for their answer | `limit_exceeded`, `inFlight` |
| any | a call that is too large to hand to AgentMux at all | `limit_exceeded`, `request` |
| `am.files.pick` | 25 MB for all picked files together, checked after the user picks | `limit_exceeded`, `files` |
| `am.files.save` | 25 MB | `limit_exceeded`, `files` |
| `am.meta.set`, `am.panes.open` | 64 KB of meta in a pane | `limit_exceeded`, `meta` |
| `am.storage.set` | 1 MB for a value, 5 MB for the widget, as JSON | `limit_exceeded`, `storageValue` or `storage` |
| `am.storage.get`, `set`, `delete` | a key of 1 to 256 bytes | `invalid_params` |
| `am.net.fetch` | 10 MB for the request's body, and 10 MB for the response's | `limit_exceeded`, `requestBody` or `responseBody` |
| `am.agents.send` | 8 KB for a message; 10 messages a minute from the widget, all its panes together | `limit_exceeded`, `message` or `rate` |
| `am.clipboard.writeText` | 1,048,576 characters | `limit_exceeded`, `clipboard` |
| `am.ui.*` | 4 header actions, 20 menu items, 200 characters in a title, 500 in a toast, 40 in a status item | `invalid_params` |
| `am.tasks.list` | the 500 tasks changed last | none: older ones are left out |

**Other answers worth handling:**

- `unavailable`: `am.files.pick` and `am.files.save` open a dialog only from a user's click, so call them straight from the click's handler. The storage, network, agent and task calls answer it once the widget was changed, turned off or uninstalled while its pane is open.
- `invalid_params`: a value of the wrong kind, such as an address for `am.net.fetch` that isn't absolute.
- `network_error`: `am.net.fetch` got no response: no such host, a refused connection, the timeout, or a redirect to an origin the manifest doesn't list. A response with an error status (404, 500) is not an error: it resolves with `ok: false`, as `fetch` does.
- `not_found`: `am.agents.send` to an agent that isn't running on this computer, or `am.ui.setStatusItem` for an item the manifest doesn't declare. A storage key that isn't there is no error: `am.storage.get` resolves to `null`.
- `not_ready`: the pane has closed.
- `internal`: AgentMux failed; `err.message` says how.

`connect()` itself rejects with a plain `Error` when the page isn't inside AgentMux, or when AgentMux doesn't connect within `timeoutMs` (10 seconds unless you say otherwise).

## Commands and status bar items

A widget can add entries to the command palette and items to the status bar, declared in its `widget.json` (an AgentMux older than 0.59.19 ignores them):

```json
"contributes": {
  "panes": [{ "name": "main", "label": "Pull requests" }],
  "commands": [{ "id": "refresh", "title": "Refresh pull requests", "icon": "rotate-right" }],
  "statusItems": [{ "id": "count", "text": "PRs", "icon": "code-pull-request", "command": "refresh" }]
}
```

Running a command, from the palette or by clicking a status item that names it, focuses an open pane of the widget in the current tab, or opens one, and sends it the `command` event:

```js
am.on("command", ({ id }) => id === "refresh" && refresh());
await am.ui.setStatusItem("count", { text: `${prs.length} PRs`, tone: prs.length ? "info" : undefined });
```

A status item shows its `widget.json` look until a pane of the widget sets another, and again once that pane closes. Its tooltip always starts with the widget's name. Up to 20 commands and 4 status items per widget.

## Signing a widget

Signing lets AgentMux's install prompt say who published a widget, and warn when a later widget of the same publisher (the part of the id before the dot) is signed by another key. The package's `agentmux-widget` command does it with Node's own Ed25519:

```bash
npx -p @agentmuxai/widget-sdk agentmux-widget keygen ~/.agentmux-widget-key.json   # once; keep it private
npx -p @agentmuxai/widget-sdk agentmux-widget sign ./acme.notes --key ~/.agentmux-widget-key.json
npx -p @agentmuxai/widget-sdk agentmux-widget verify ./acme.notes
```

`sign` writes `widget.sig` next to `widget.json`; it covers every other file, so sign last: an edit afterwards makes AgentMux refuse the package until it is signed again. Publish your key's fingerprint (`K7Q2-MZ4D-PX3A-9TWE`) where users can check it. A signature names a key, not what the widget does: the permissions in the prompt are still all a sandboxed widget can do.

The same commands sign a job template: a folder with a `template.json` (and its `brief.md`) gets a `template.sig` instead, signed under the templates' own prefix, so a widget's signature never passes as a template's or the other way round. AgentMux pins a template publisher's key on the operator's first approval, as it does for widgets.
