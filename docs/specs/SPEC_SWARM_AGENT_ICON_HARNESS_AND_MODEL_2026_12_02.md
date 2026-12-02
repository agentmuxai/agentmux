# Spec: the Swarm's agent icon shows the harness and the model, as the pane tabs do

**Status:** implemented - built by task #49058 (spec task #49057). Owner: Agent1.
Written 2026-12-02.

## 1. The requirement

In the Swarm, the icon to the left of each agent's name should be the same mark the pane tab draws next to the agent's name: the big icon for the harness (Claude Code, Codex CLI, ...) with the small badge for the model's maker. The two must come from the same component and the same rule, so they never disagree: a route model (OpenRouter and the like), a harness on its own sign-in, and an agent with no known harness all read the same in the tab and in the Swarm.

## 2. What the tabs draw today

- The pill's icon is built in `view/agent/agent-pane-tab.ts` (`agentTabIcon`): `paneIconInput(meta, [])` from `view/agent/pane-icon-input.ts` gives `{ harness, vendor, modelText? }`, and the pill (`element/pane-tab-model.tsx`, the `provider` icon kind) draws `<DualProviderLogo harness vendor size={14} bare />`, or a plain `<ProviderLogo>` when there is no vendor.
- `paneIconInput` is the one rule. The harness is the pane's `agentProvider` (an alias resolved) or a quick launch's `agentId`. The vendor is the maker of the route model when the pane has one (`agent:route_model` in block meta: `modelMakerLogo`), else the harness's own resolution (`resolveEffectiveVendor`). The pill passes no agent definitions, so a custom endpoint's own badge belongs to the pane header only.
- `element/DualProviderLogo.tsx` draws the harness mark with a small ringed badge for the vendor. It leaves the badge out when the vendor is the harness itself, and carries its own tooltip and accessible name (`dualLogoTitle`: "Codex CLI harness running on OpenAI"). Under 20 px the badge is a thin ring at 0.6 of the size; the pill uses 14 px.
- The pane's header icon (`AgentPaneIcon`), My Agents and the agent cards use the same component.

## 3. What the Swarm draws today

`view/swarm/swarm-provider-icon.tsx` (`SwarmProviderIcon`) draws a bare `<ProviderLogo provider size={16}>` of the agent's provider string, or a neutral outline circle when none is known (never the AgentMux logo). It is used in three places, each with a different amount of data:

| Row | Where | What it knows |
|---|---|---|
| Live agent with a pane | `swarm-agent-card.tsx` (`AgentCardHead`) | `node().agentProvider`, and the pane's block meta (`blockMeta()`, already read there for the seat badge) |
| Agent with no pane (stopped or parked) | `swarm-stopped-agents.tsx` | `agent().provider`, and `blockMeta(agent().block_id)` (a local helper in that file, reading the block's meta) when it has a block |
| Another computer's agent (LAN peer) | `swarm-view.tsx` (remote row) | `row.agent.provider` only |

There is no badge anywhere in the Swarm today; the model appears separately as the model tag on its own line (`swarm-model-tag.tsx`).

## 4. The one change

`SwarmProviderIcon` stays the Swarm's one icon component, and its known-provider branch draws `DualProviderLogo` (size 16, the component's own tooltip) instead of `ProviderLogo`. Its input is the same `PaneIconInput` the tab uses.

- Add one function next to `paneIconInput`, in `pane-icon-input.ts`: `iconInputFor(meta, provider)` = `paneIconInput(meta, [])`, else, when only a provider string is known, `{ harness: resolveProviderAlias(provider), vendor: resolveEffectiveVendor(provider, undefined) }` (the tab's own rule for a pane with no route), else `null`. The rule lives in that file only; the Swarm and the tab never carry a second copy.
- `SwarmProviderIcon` takes `meta` and `provider` and calls `iconInputFor`. Live rows pass their `blockMeta()`, stopped rows `blockMeta(block_id)`, remote rows pass no meta (their provider string only).
- A memo with value equality (`samePaneIconInput`, as `agent-model.ts` does for the header icon) per row, so a block-meta write that changes neither harness nor vendor builds no new icon.
- A parity test (section 7) keeps the tab and the Swarm on the same function.

Not in this change: what the badge means. It stays what the tab's is today (the route model's maker, else the harness's own vendor). If the observed-model work (#49049, which changes the pane's footer chip to the model the last reply came from) later makes the tab's badge follow the reply, it changes `paneIconInput` once and the Swarm follows with no further work.

## 5. The cases

- **No harness known** (no provider, no `agentId` in the catalog): the neutral outline mark as today, with its reason as the tooltip; never a guess.
- **Unknown harness id** (a provider the catalog does not know): whatever `ProviderLogo` draws for an unknown id, as in the tab; a test pins that the tab and the Swarm draw the same.
- **Unknown or no model:** the vendor is the harness's own resolution, so the badge is the harness's usual maker (for Claude Code, Anthropic) or absent when the two are the same id. Nothing is invented.
- **Route model** (OpenRouter, a gateway): the badge is the model's maker (DeepSeek on a Claude Code harness), the tooltip names the model ("... running on DeepSeek V4.1 Flash via OpenRouter"). Container agents carry the same `agent:route_model`, so they match their tab.
- **Native vs container:** the icon says nothing about where it runs; the row's existing runtime tag does. Unchanged.
- **Remote or LAN agent:** only the provider is known, so the icon is the harness with that harness's usual badge, as a local pane with no route. A remote agent that is on a route shows its harness's usual badge, not the route's maker, until that instance reports its route model; that needs a field in what the LAN shares and is a follow-up, not part of this change.
- **Stopped, limited, signed out:** the icon is unchanged by state; the row's existing status chip and muting stay as they are. A stopped agent with no pane block uses its provider string (the remote rule).
- **Dark and light themes, and a pane with a backdrop:** the badge's ring and fill use `--main-bg-color` and `--border-color`, which follow the theme and a pane backdrop.
- **Size, row height and zoom:** the icon box stays 16 px so the rows keep their alignment; the badge is 10 px at 16 px (0.6 of the size) and overhangs the box by 2 px at the bottom right, into the existing gap before the name. Chrome zoom scales the row and the icon together. Open point for the build: whether the pill's 14 px is the better size; 16 keeps the Swarm's current size and is the default here.
- **Tooltip:** the component's own, per row. It adds no work beyond the tooltip every pill already has.

## 6. Cost

The Swarm lists many agents. The change adds one memo per row (value-compared, as the header icon) and, only when there is a badge, one extra element with a second logo. No extra RPC, no agent-definition fetch (the tab passes none either), nothing per frame, no animation. A block-meta write that changes neither harness nor vendor causes no re-render of the icon. The build reports the row count and DOM node delta for a 20-agent Swarm in its PR; no lab is proposed.

## 7. Tests

- `pane-icon-input.test.ts`: `iconInputFor` for a pane with a route, a pane with a provider and no route, a provider string with no meta, an alias, and nothing known (null).
- Parity: for a table of metas, the icon the pill is given (`agentTabIcon`) and the input the Swarm row is given are equal in harness and vendor, so a change to one rule moves both.
- `swarm-provider-icon.test.tsx`: known provider with and without a badge; the route model's maker and tooltip; the unknown mark and its reason; a meta write that changes neither field builds no new icon.
- The three rows (live, stopped, remote) each draw the new icon: a row-level test for each against its own data.
- Existing Swarm tests that look for the plain provider logo are updated.

## 8. Look checks

macOS (Clare) and Linux (Maricon) before merge, from current main plus the build, per the visual-change rule: the Swarm at 80%, 100% and 150% chrome zoom, dark and light themes, with a Claude Code agent, a Codex agent and a routed agent (badge of the model's maker), a stopped agent, a LAN agent, an agent with no provider (neutral mark), a long name at the narrowest Swarm width (the badge must not touch the name), and the same agents' pane tabs side by side to confirm the marks agree.

## 9. Files the build touches

`view/agent/pane-icon-input.ts` (+ test), `view/swarm/swarm-provider-icon.tsx` (+ test), `view/swarm/swarm-agent-card.tsx`, `view/swarm/swarm-stopped-agents.tsx`, `view/swarm/swarm-view.tsx` (the three call sites), a changeset. `DualProviderLogo` itself is reused as it is.
