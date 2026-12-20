# SPEC: Dreams on any harness, model and credential, as drones: an Agents node, a Dream template and a Pollination template, recorded per pass

**Status:** active. Approved 2026-12-20 (every recommendation in §10 taken); build task #50794, under way: PR 1 is the selector and groups of §3 (A1). Task #50793. Builds on Dreams v1
(`SPEC_DREAMS_BACKGROUND_MEMORY_ORGANIZING_2026_11_27.md`) and v2's second-model check (the code in
`crates/srv-core/src/backend/memory/dream_*.rs`), on the privacy levels (`SPEC_PRIVACY_LEVEL_PER_PROVIDER_2026_12_15.md`)
and on the model gateway's catalog.

## 0. Requirement

A Dreams pass reads an agent's notes, asks a model to propose changes, has a second model check them, and applies what
passes. Today exactly two ways to make that call exist, and both are fixed:

- **`cli`**: the Claude command-line tool, on the dreamed agent's own Claude sign-in, whatever the agent actually runs
  on. An agent on another harness (Muse, Codex, OpenCode, Hermes, ...) cannot dream on its own model or login: the pass
  still calls the Claude CLI and fails with that model's name.
- **`bedrock`**: one private route, one key, one model for the proposer and one for the checker.

And **`dreams:enabled` is all or nothing**: turning it on queues the nightly sweep of every agent on the machine.

The requirement: **a dream can use any login or API key that is on the machine, on any harness and model pair, as
configured, and every pass records exactly what it used.** In detail:

1. A dream **runner** is a (harness or route, model, credential) triple. A runner is either a harness run once with
   no tools on a login, or a model reached through the model gateway on a key from the Vault.
2. A dream is a **drone made from the Dream template**: a trigger, an **Agents** node that selects who dreams, a
   **For each** and a locked **Dream** step. The person edits the trigger, the selector, the runners and the mode; the
   safety steps are not editable. Several dream drones for different groups of agents is how a person fine-tunes, with
   one rule for overlap (§3.4).
3. Every pass records its proposer and checker runners, tokens, cost or quota used, duration and verdict, visible in
   the Memory pane and readable through MuxAPI.
4. An agent's notes go only to a runner whose privacy level is at least the agent's, and some runners never get some
   memories (§5).
5. A model new to dreaming starts in review and earns autonomy (§6).
6. The choice is quota-aware: credits that will expire or go unused are used first, and no dream moves onto an
   account that must never be failed over to (§7).
7. A runner that fails hands the pass to the next one, with the reason recorded, and never loops (§8).
8. **Pollination is a drone made from a second template** on the same shape (§3.5).
9. **Runs is the record**: each dream or pollination run records, per agent, its runner, credential label, tokens, cost
   and verdict (§4).

## 1. What exists today (read in code, `origin/main`)

| Piece | Where | What it does |
|---|---|---|
| The proposer's call | `dream_model.rs` | Runs `claude -p` once: no tools, one turn, nothing saved, Dreams' own system prompt, `CLAUDE_CONFIG_DIR` set to the agent's account folder. An account that is signed out or at its limit **skips** the pass (`CallFailed::skip`); no other account is tried. Cost is plan quota (tokens only). |
| The private route's call | `model_oneshot.rs` (`ask_once`) | One call through the gateway to a catalog route and model, with the route's Vault key, the route's daily caps and spend counted to the named agent. Prices known. |
| Settings | `dream_run.rs` | `dreams:enabled`, `dreams:route` (`cli` or `bedrock`), `dreams:model`, `dreams:checkmodel`, `dreams:mode`, `dreams:maxtokens`, `dreams:reviewfirst`, `pollination:enabled`. No per-agent scope. |
| The checker | `dream_runner.rs` (`Checker`) | A second model of **another maker** than the proposer, through the private route only; verdicts kept per operation. A pass whose families are equal or unknown is held before any call. |
| Caps | `dream_budget.rs` | $0.25 a pass, $0.50 an agent a day, $5 a day for the fleet, counted only where a price is known. A plan call is limited by tokens. |
| The record | `storage/dreams.rs` | A dream row with `model`, `account_id`, tokens, `cost_usd`, `cost_known`, state, `error`; one check row per operation. One proposer model per dream; the checker's model is on the check rows; no attempt list, no fallback record. |
| MuxAPI | none | Dreams has no tool of its own; the only action that queues passes is `MoveIn run` with `dream: true`. |

**Reconciled with the Dreams v2 spec (read 2026-12-20).** What this spec keeps from v2 unchanged: autonomous passes
with the hard rules first and a checker second; the checker's maker must differ from the proposer's and a pass whose
makers are equal or unknown is held; a checker that cannot be read refuses an autonomous pass and a never-checked pass
is never applied on its own; the measured bytes-per-token rate, pinned files and first-object parser; the caps; one
pass at a time per agent; undo per pass and per operation. What it changes: v2's two-value privacy class (`private` or
`third_party`) is replaced by the three levels of the privacy spec (§5); v2's rule that a second model counts only when
the private route's key is in the Vault (`second_model_ready`) becomes "an eligible checker runner is ready" (§3.3),
so the default is unchanged on a machine with the private route and a person with another private or local checker is
no longer stuck in "wait for me"; v2's checker lab (its step 0: reject two real bad proposals and two synthetic ones,
approve the good one) becomes the **runner test for a checker** (§2.2), so a new checker model proves itself on the
same five proposals before it may make a pass autonomous; and v2's concurrency (§7.4) is applied per runner (§8).

Two gaps follow directly: the call site is hard-wired to one CLI, and the record has one model and one account, so a
pass that tried two runners could not say so.

## 2. The runner

### 2.1 Shape

```json
{ "id": "muse-own",
  "kind": "harness",                 // or "route"
  "harness": "muse",                 // kind harness: a harness id with a Dreams adapter (§2.2)
  "route": null,                     // kind route: a catalog route id (bedrock, openrouter, anthropic, ...)
  "model": "muse-ember-1.1",
  "credential": { "kind": "own" },   // own | account | vault
  "caps": { "pass_usd": 0.25, "agent_day_usd": 0.5, "night_usd": 5, "max_input_tokens": 100000 },
  "spend_down": false }              // §7
```

`credential` is one of:

- `own`: the dreamed agent's own harness and account (what the agent runs on today). The default and the only
  credential a group's runner needs.
- `account`: any signed-in account on the machine, by its stable id (`Identity accounts`): a harness runner reads
  that account's own config folder, as `dream_model` does for Claude. Never a value; a recorded id.
- `vault`: an entry of the Vault by its label, for a route runner (an API key). It is used through the Vault's usual
  path (recorded in the entry's history as used by Dreams; the pace limit applies); Dreams never sees the value.

A runner has an **id** for the record and the config; two runners may differ in model or credential only.

### 2.2 Kind 1: a harness run once, on its own login

The harness is started in its non-interactive mode (Claude's print mode, Codex's `exec`, OpenCode's `run`, and so on),
with the pass's prompt on stdin, and its single answer read from its output. The call is **only the pass's text**:

- **No tools, no file access, no session saved, no project instructions read**, and a scratch working folder of its
  own, so the call never lands in an agent's history (everything `dream_model` does for Claude, per harness).
- AgentMux applies the proposal; the harness is never asked to write a file. The notes in the prompt are untrusted
  text (v1 §6): a harness that could act on them is a way for a note to attack the machine.
- Each harness has an **adapter**: a small table of how to start it one-shot, how to select the account (the config
  folder or home variable that harness reads), how to disable tools and instruction files, how to read the answer and
  its token counts, and which words in its failures mean the account cannot be used (`ACCOUNT_UNUSABLE` today for
  Claude). One adapter per harness, one parser, tested against a stub of that harness's output.
- **A harness with no tool-less one-shot mode has no adapter and is not offered**, with the reason shown in the
  runner picker ("this harness cannot be run without tools"). The adapter list starts with the harnesses whose
  non-interactive mode can be verified, and each adapter's flags are **verified against the installed binary as the
  first step of its PR**, not assumed from documentation.
- **A runner test.** `Dreams runner_test` sends one fixed, harmless prompt with no memory in it, and checks: the
  login works, the answer is the schema, the token count is read, and **no tool call appeared** (the prompt asks
  for one; a call recorded fails the test). A harness runner is usable in autonomous mode only with a passing test
  from the last 14 days; a failing or stale test leaves it in review mode (§6). The test costs a few tokens and is
  recorded like a pass.
  **For a checker** the test is v2's five-proposal lab (two real bad proposals and two synthetic ones it
  must reject, one good one it must approve); a checker that fails it is never used for an autonomous pass.

### 2.3 Kind 2: a model through the gateway, on a Vault key

`ask_once` already takes any catalog route and model with that route's key and caps. This kind generalises its two
inputs: **any catalog route** (Bedrock, OpenRouter, the Anthropic API, Vertex, a local server, DeepSeek's own
backend, whatever the catalog holds; a route added to the catalog is available to Dreams with no Dreams change) and
**which Vault entry** supplies the key (default: the route's own, as today; or a labelled entry of the right kind,
chosen in the runner). Caps and the day's spend come from the gateway's existing per-agent and per-route counters, so
a runner cannot spend outside them. Prices are known on a route runner, so the dollar caps apply.

### 2.4 What the call returns

Every runner returns the same `ModelAnswer` the runner already takes (text, tokens in and out, cost if known) plus a
**usage note** for the record: for a harness runner, plan tokens; for a route, tokens and dollars. Each runner also keeps its **measured bytes-per-token rate** (v2 §6), learned from its own reported usage, so the
input cap fits each model's real context. The pass code
(`run_with`) does not change; it is given a different function to call, which is the design the module already states
("the model call is a parameter").

## 3. Dreams as drones

### 3.1 The shape

A dream is a **drone made from the Dream template**; Pollination is a drone made from the Pollination template (§3.5).
The Dream template's graph is four nodes:

```text
Trigger  ->  Agents  ->  For each  ->  Dream
(nightly, or N new notes)   (who)      (one per agent)   (locked step)
```

- **Trigger**: the drone's own "when to run" (the Drone pane's triggers: nightly in the person's local night, when N new
  notes have been written, by hand). An **ordinary trigger**: one fire starts one run of the drone, with the drone engine's
  existing overlap and catch-up rules. It carries no dream logic.
- **Agents**: the selector of §3.2. Its output is a list of agents.
- **For each**: the existing block that runs the next node once per item of a list.
- **Dream**: one **locked step** (§3.3). **Everything that is per agent lives in this step and the runner layer, not in the
  trigger**: one dream at a time per agent, the idle and host-pressure holds the nightly sweep has today, the caps and the
  number of passes at once that a runner's kind allows (§8) are decided by an admission check inside the step, so a
  For each that runs agents in sequence or in parallel is held back the same way, and one run of the drone may take an
  hour overnight for twenty agents, as the nightly sweep does now. The drone engine needs no per-agent fan-out, no
  per-agent serialization and no host-pressure trigger.

What the person can edit on a dream drone: the **trigger**, the **selector**, the **runners** (§2) and the **mode**
(autonomous, review, or wait for me). What they cannot: the graph (no step removed, reordered or skipped, and no copy
into an editable graph; to make another dream drone they make one from the template).

### 3.2 The Agents node

Today's drone blocks have no group node: the Agent block runs one agent, App query reads one, and For each runs a block
once per item of a list. The **Agents node** produces that list.

- **Output**: a list of agents, each `{ id, name, host, seat, provider, model, runtime, privacy_level }`, ready for For
  each or any block that reads a list.
- **Selector**: **include** clauses are united; **exclude** clauses are subtracted. A clause is a set of predicates that
  must all hold. Predicates:
  `all`; `group` (the agent groups `Tasks` already has, `target_group`); `seat` (role, qualifier or area, by substring);
  `host` (this machine or a LAN peer; a Dream step runs only on its own machine's agents and records `not_here` for an
  agent that lives elsewhere); `provider`; `model` (substring); `runtime` (native or container); `account`; `privacy`
  (a level); `state` (running or stopped); and `ids` (an explicit list).
  Example: include `{provider: muse}`, exclude `{ids: [agent-a]}`.
- **One engine, two surfaces.** The predicates are the filters `Agents list` and `Agents status` already take (state, model,
  provider, runtime, account, seat) plus `group`, `host`, `privacy` and `ids`. They are implemented once, in a shared
  `agent_selector` function, so the node and the tool cannot disagree about who a filter matches.
- **It previews who is matched**: in the builder the node shows the matched agents now, with the clause that matched
  each (and the exclusion that removed one), and the count. The preview is a read (`drone.agents_preview`); it calls
  no model and starts no agent.
- **It is resolved when the run starts**, not when the drone is saved, so a new agent that matches is included at the next
  run, and an agent that no longer matches is not. The run record keeps the resolved list.
- It is a general block: any drone may use it to message, query or task a group.

### 3.3 The Dream step

One locked step that does what one pass does today, for one agent: reads the memory (pinned files first, within the
runner's input cap), has a runner propose, applies the hard rules, has a runner **from another maker** check, then
**either the review gate or apply**, with **undo**, the **privacy routing** of §5 and the **caps** of §7.3. The code
behind it is the existing pass (`run_with` and what it calls); the step is a thin wrapper, so a pass behaves and tests
as it does today.

- **The runners are two ordered lists**: proposers (the fallback order, §8) and checkers. **The checker is picked per pass**:
  the first checker whose maker differs from the proposer that actually produced the answer and whose privacy level
  allows the memory (§5); a pass with none eligible is held before any call is made. **`own`** is a built-in runner
  meaning "the dreamed agent's own harness and login": first in a list, it says "dream on my own model while it is
  available, then fall back". A group's runners (for example Muse for the Muse group) are what make one dream drone differ
  from another.
- **Its editable settings** (the drone's parameters): `runners` (the proposer list and the checker list, §2 and §3.1),
  `mode`, `max_input_tokens`, and per-runner cap overrides. Nothing else.
- **Locked, enforced inside the step and the runner layer, not by the graph**: privacy routing, the other-maker
  checker, no autonomous apply without a second check, the review gate, undo, the caps, the trust ladder (§6).
- **What the Runs view shows inside it**: the stages of the pass (Pack, Propose, Rules, Check, Gate or Apply) as the
  per-block status of an ordinary drone run, so a person can see where a pass is.
- **`dreams:reviewfirst`** (memories the person put on review first) stays as a per-agent flag the step reads.

### 3.4 Several dream drones, and one rule for overlap

A person fine-tunes by making several dream drones from the template: for example one on Muse for the Muse agents, one
on the agent's own harness for the Claude agents, one on a private route for agents whose memory must not leave it.

**An agent dreams once a night.** When an agent is matched by more than one dream drone, **one drone wins**:

1. The drone whose selector is **most specific** wins, in this order: an explicit `ids` match, then any other
   predicate (group, seat, host, provider, model, privacy, account, state, runtime), then `all`.
2. If two drones tie, the one **higher in the Dreams list** wins (the person can reorder it); a drone made later starts
   at the bottom.
3. An agent a drone excludes is not its to dream. An agent flagged "never dream" on its card is excluded from every
   dream drone.

The winner is computed **at the start of a run**, over all dream drones that fire in that window, so the losing drone's
For each simply does not include the agent. The record says so ("dreamed under drone X; also matched by Y"), and the
agent's row in the Dreams list shows which drone dreams it and which others also match, so an overlap is visible and
never silent. A pass that was requested by hand always runs, under the drone that would win.

### 3.5 The Pollination template

Pollination (knowledge moves from the agent that picked it up to the specialist whose seat owns it) is built from dream
passes today (an offer is written by the source's pass and decided by the receiver's). It is a second template on the same shape:

```text
Trigger  ->  Agents  ->  For each  ->  Pollinate
```

- **Pollinate** is a locked step for one source agent: it finds notes outside the agent's specialty (the shortlist and
  rules of `pollination_match`: what may move, to whom, no echo), has a runner judge them inside its own call, and writes
  **offers** to the owning specialist. It writes no memory file.
- **The receiver decides in its own Dream step**: its pass keeps, merges or declines each offer, with the same checker, the
  same record and the same undo. Nothing leaves a source until a receiver demonstrably holds it (unchanged).
- **A receiver no dream drone covers cannot decide**, so an offer to it waits and the record says "receiver is not
  dreaming"; the Dreams list shows offers waiting by receiver so a person sees which agents to add to a dream drone.
- The Pollination drone's runners and selector are edited like a dream drone's; privacy routing is the same code (a
  source's notes go to a runner at least as private as the source, and the offer text counts as the source's material).

### 3.6 Where it is edited, and who may change it

- **In the Drone pane**: the templates are in the Drones list ("Dream", "Pollination"); a person makes one, opens its
  builder and edits the trigger, the Agents node (with its preview), the Dream step's runners and mode. Runs is its
  history. A machine-level **runner list** in Settings > Memory > Dreams holds the saved runners (signed-in accounts
  and Vault keys with their level and last test), so several dream drones pick from one definition and a runner's test
  result and trust are kept once.
- **MuxAPI**: `Dreams` (list the dream drones and who each dreams, `runners`, `runner_test`, `queue` an agent, `get` a run
  with its attempts); `Drone` for editing a drone as it already does. An agent may read and test; a change is recorded
  as the agent that made it.
- **A change that sends memory somewhere new** (adding a runner whose privacy level is below `private`, or widening a
  selector so more agents' notes go to a runner) takes the existing review path for sensitive changes (the super agent
  reviews, the person has a countdown and a veto), because notes leave for a third party. Reads, tests, reordering and
  narrowing go ahead at once.

### 3.7 Until the drone engine can host it

The first builds do not wait for the drone changes. The scheduler that runs dreams today keeps running them, but its
configuration has the **final shape**: `dreams:groups`, a list of groups, each `{ id, selector, runners, mode, rank }`,
where `selector` has exactly the shape of the Agents node (§3.2), resolved by the same `agent_selector` function, with
the overlap rule of §3.4. When the template lands, each group **becomes one dream drone, verbatim**: its selector is the
Agents node's setting, its runners and mode the Dream step's, its rank its place in the list. One move, no second
redesign. Until then the Settings > Memory > Dreams panel edits the groups; afterwards the drone builder does, and the
panel links to it.

## 4. Records

### 4.1 What is kept per pass

A new table `db_dream_runs`, one row per **runner attempt** of a pass, keyed to the dream:

| Field | Meaning |
|---|---|
| `dream_id`, `attempt`, `role` | the dream, its attempt number, `proposer` or `checker` |
| `runner_id`, `kind`, `harness`, `route`, `model`, `maker` | what ran, as configured at the time (a copy, so a later edit does not rewrite history) |
| `credential_kind`, `account_stable_id`, `vault_label` | which credential, **never a value**; a label and an id only |
| `privacy_level` | the runner's level when it ran, as the one function answered |
| `outcome` | `ok`, `skipped` or `failed`, with a reason code from §8 |
| `input_tokens`, `output_tokens`, `cost_usd`, `cost_known` | as `ModelAnswer` |
| `quota_before_pct`, `quota_after_pct` | the account's window use before and after, when its quota is readable (`null` otherwise; never a guess) |
| `started_at_ms`, `ended_at_ms` | duration |
| `verdict` | for a checker: the counts of operations agreed, refused and unchecked |

The `Dream` row keeps `model` and `account_id` as the proposer that **produced** the answer, so every existing reader
still works; `db_dream_runs` is the full story and is where a failed first attempt is visible.

### 4.2 Where it shows

- **The Dreams section of the Memory tab**: each pass says "Proposed by Muse Ember (OpenRouter, free), checked by
  Bedrock gpt-oss", with the tried-and-failed attempts one line each ("Muse: out of credit until 03:00") and the
  tokens or cost. A pass's detail lists its runs with the fields above.
- **Runs, in the Drone pane**: each dream or pollination run lists, per agent, the runner (harness or route, model),
  the credential label, tokens, cost or quota used and the verdict; a run opens into its pass and its stages. The
  per-attempt facts stay in `db_dream_runs` (one source) and a Runs row links to its dream, so Runs and the Dreams section of
  the Memory tab read the same records and cannot disagree. Nothing is copied.
- **MuxAPI**: `Dreams get` returns the runs; `Dreams list` has `runner`, `outcome` and `since` filters so an agent can
  answer "which runner dreamed this agent last, and what did it cost?" in one call.
- **Totals**: the fleet's day spend (today `dream_spent_micro_usd`) is computed from `db_dream_runs` so every runner's
  known cost counts in one budget.

## 5. Privacy: what each runner sends, and where

### 5.1 What is sent

Per pass, to the proposer: the agent's notes up to `max_input_tokens`, the pass's instructions, and for a lessons
pass the titles of Global Memory entries and any Pollination offers. To the checker: the proposer's operations and the
notes they touch. A **Global Memory** pass sends the workspace-wide entries. A **history** pass (Move in) sends session
text. None of it contains a secret value (no level adds one).

| Runner kind | Where it goes | Under whose terms |
|---|---|---|
| Harness on its own login | the harness vendor's service | the vendor's terms for that plan; AgentMux cannot read the plan or its training setting, so the level is the person's (default `trusted` for a vendor sign-in, as the privacy spec says) |
| Route on AgentMux Corp's private route (Bedrock) | the cloud provider | the private route's terms: level `private` |
| Route on a free or third-party route (OpenRouter and others) | the route's provider, possibly a model maker that trains on it | `limited` unless the person set otherwise |
| Route on the person's own key | the provider that key belongs to | the person's own terms: the level the person set |
| A local server | stays on the LAN | `private` |

### 5.2 The rules (checked in code at selection time, never by prompt)

1. **The runner's level is at least the agent's level.** An agent's level is the lower of its provider's and its
   route's (the privacy spec's one function). A `private` agent's notes go only to `private` runners; a `trusted`
   agent's to `trusted` or `private`; a `limited` agent's to any. A candidate that fails the rule is not skipped
   silently: it is recorded as an attempt with `privacy_refused`.
2. **A DeepSeek runner (the DeepSeek harness, or a DeepSeek model on any route) dreams only agents that themselves
   run on DeepSeek.** It never receives the notes of any other agent, whatever the levels say, and never a Global
   Memory or history pass.
3. **A history pass requires a `private` runner** (the privacy spec §7), proposer and checker alike.
4. **A Global Memory pass requires a `private` runner** for both calls, because those entries are written for every
   agent.
5. **The checker's runner satisfies the same rule as the proposer's** for the memory it reads.
6. The person lowering a level (a vendor sign-in whose plan trains on content) takes effect at the next pass: levels
   are read when the runner is chosen, not cached.

## 6. Trust per model

A proposer model that is new to Dreams starts in **review**, even when the person set `autonomous`, and earns
autonomy by the checker's agreement and the person's lack of objection.

- **State per (harness or route, model)**, not per credential or agent: `new` → `review` → `trusted`, and `demoted`.
  Kept in `db_dream_trust` (passes, operations proposed, operations the checker agreed, operations a person reverted,
  operations an invariant refused, `state`, `since`).
- **New** (never run): every pass is in review mode: it waits for the person with the checker's verdicts shown.
- **To become trusted**: at least **5 completed passes**, **at least 90% of its operations agreed by the checker**,
  **no operation reverted by a person**, **no operation refused by an invariant** (`dream_invariants`, `dream_index`:
  an index entry removed, a file emptied), and a passing runner test (§2.2) for a harness runner. The numbers are
  settings with those defaults.
- **Demoted at once** to review by: a person reverting an operation the model proposed and applied, an invariant
  refusing an operation, or the checker's agreement over its last 10 passes falling under 70%. A demoted model needs
  the same bar again from zero.
- **Shipped starting state**: the two models the lab measured (the default Claude proposer and the Bedrock proposer
  named in `dream_run.rs`) start `trusted`; every other model starts `new`. An open model that proposed destroying
  index entries is exactly what the invariants and this ladder are for: it can never apply on its own in its first
  five passes, and an invariant refusal sends it back.
- **`dreams:reviewfirst`** stays: a memory the person put on review first stays on review whatever the ladder says.
- The pane shows each model's state in the runner row ("new: 2 of 5 passes", "trusted", "demoted: a revert on 12-21").

## 7. Quota-aware choice, caps and accounts that must not be used

### 7.1 Choosing among the eligible runners

After the privacy, trust and test filters (§5, §6, §2.2), the order is:

- **`order: fixed`** (default): the list as written.
- **`order: quota`**: runners are ranked by **use-it-or-lose-it**: first those whose credit expires soonest and has
  headroom for the pass's estimated tokens, then those whose window resets soonest with unused room, then runners
  with no expiry (pay-per-use keys). Ties keep list order. The inputs are the account and route quota facts the
  quota view (#50578, #50579) shows; a runner whose quota is unknown ranks after those that are known, never first.
- **`spend_down: true`** on a runner marks credit the person wants used up (for example an expiring trial credit): it
  may be used past the reserve below.

### 7.2 Never harm the person's own work

- A plan runner is **not used when its account's window is above 70% used** (a `reserve_percent`, default 30), unless
  the runner is `spend_down`, so Dreams never takes the room the person is working in.
- **An account marked `never_failover` is never chosen** as a fallback, by the quota order, or by an explicit
  `account` credential: the pass is not moved onto it. It may be used only as `own` for an agent that already runs on
  it, which is no move. A configuration that names such an account elsewhere is refused with the reason.
- An account that is `limited` or `signed_out` is skipped with a recorded reason (§8) and not retried until its
  reset or until a sign-in event.

### 7.3 Caps per runner

The existing caps (pass, agent a day, fleet a day) apply to every runner whose price is known, counted from
`db_dream_runs` (§4.2). A runner may lower any of them. A plan runner has no price, so it is limited by
`max_input_tokens` and the reserve above, and an optional `pass_percent_of_window` (a pass may not be expected to use
more than that share of the account's window; default 10%).

## 8. Failure handling: the next runner, with a reason, never a loop

A pass walks its proposer list in order (as ranked by §7.1) and records every attempt in `db_dream_runs`:

| Reason code | Meaning | Then |
|---|---|---|
| `not_signed_in`, `quota` | the account cannot be used now (words from the adapter) | next runner; the runner is skipped until its reset time or a sign-in |
| `harness_missing`, `no_adapter`, `not_tested` | cannot run here | next runner |
| `model_missing`, `route_refused` | the provider does not serve it, or refuses the key | next runner; the runner is marked failing for an hour |
| `cap_reached` | a cap held it | next runner |
| `privacy_refused`, `account_never_failover`, `trust_review_only` | a rule excluded it | next runner (these are recorded though the runner was never called) |
| `tool_use_detected` | the harness ran a tool | runner disabled until a passing test; next runner |
| `timeout`, `bad_answer` | the call ended badly, or the answer was not the schema | next runner (a `bad_answer` is tried once more on the same runner only when it was a truncation) |

**Concurrency (v2 §7.4, per runner):** one pass at a time per agent; up to 2 passes at once on a private route runner,
none while the host-pressure signal is high; **one at a time per account on a harness runner** (it spends the person's
plan) and one at a time on a local or third-party route.

**Bounds:** at most **3 attempts per pass**, and **3 passes per dream per night**. If the list is exhausted the dream
is `held` with the reason "no runner could take this" and the attempts, and is queued again with a back-off (1 h, then
3 h, then it waits for the next night); a runner failing for an account reason is skipped until its recorded reset, so
the same runner is not called over and over. After two exhausted nights the Dreams section shows a notice with the
reasons (not a modal). **A checker that cannot be read leaves the operations `unchecked` and the dream in review**, as
today: a pass is never applied on its own without a second check, whatever failed.

## 9. Migration

On first read of a machine with the old keys, they are translated and written once, then removed (alpha: no legacy path
is kept beyond that read). The first step writes `dreams:groups`; the step that lands the template (§11, B2) turns each
group into a dream drone.

| Old | New |
|---|---|
| `dreams:enabled: true` | **One dream drone, "Dreams", with the selector `all`**, on the current runners, with today's trigger set (nightly, after a compaction, idle) and `mode` |
| `dreams:enabled: false` | the same drone, **off** |
| `dreams:route: "cli"` (or unset), `dreams:model: X` | its proposer: one harness runner on the Claude harness, `credential: own`, model X |
| `dreams:route: "bedrock"`, `dreams:model: X` | its proposer: one route runner on Bedrock, model X |
| `dreams:checkmodel: Y` | its checker: one route runner on Bedrock, model Y |
| `dreams:mode`, `dreams:maxtokens`, `dreams:reviewfirst` | the drone's `mode`, `max_input_tokens`, and the per-agent review-first flag |
| `pollination:enabled: true` | **one Pollination drone, selector `all`**, on; `false`: the same drone, off |
| existing passes | unchanged; they have no `db_dream_runs` rows, and Runs shows the old single model |

Before the template lands, the same rows become `dreams:groups` with one group, `all`: the first step changes who dreams
only for a person who then adds a group. Behavioural change, said in the release note: an agent on a non-Claude harness
whose pass used to fail on the Claude CLI now fails with the reason recorded and the next runner tried, once the person
adds a runner for it; the migrated list has one runner, so it fails with the reason, not with the Claude CLI's wording.

## 10. Decisions

**Settled by the operator** (relayed 2026-12-20): a dream is a drone template, Pollination too, and the drone engine gets
a node that stands for a group of agents (§3). **Open, each with a recommendation:**

1. **Runner = (harness or route, model, credential), two kinds (§2).** *Recommend:* yes.
2. **Harnesses with no tool-less one-shot mode are not offered (§2.2).** *Recommend:* yes: a note's text must never
   reach a harness that can act on it; an adapter is added only after its flags are verified on the installed binary.
3. **The Agents node's predicates (§3.2).** *Recommend:* the filters `Agents list` has, plus `group`, `host`, `privacy` and
   `ids`, with include and exclude; resolved at run start; previewed in the builder; one shared function.
4. **Overlap (§3.4).** *Recommend:* an agent dreams once a night; the most specific selector wins (explicit ids, then any
   other predicate, then `all`), then the drone's rank in the list; "never dream" on an agent's card excludes it from all;
   the record and the Dreams list always say which drone won and which also matched.
5. **One locked Dream step, not a graph of system blocks (§3.3).** *Recommend:* one step: the graph stays the template's
   four nodes, and the pass's internal stages show as per-block status in Runs; this keeps the safety rules out of the
   graph where an edit could drop them.
6. **Pollination's receiver side (§3.5).** *Recommend:* the receiver decides in its own Dream step; an offer to an agent no
   dream drone covers waits and says so; the Dreams list shows who is uncovered.
7. **Privacy rule (§5.2).** *Recommend:* runner level at least the agent's level; DeepSeek runners only for agents on
   DeepSeek; history and Global passes need `private`; the checker follows the same rule.
8. **Trust ladder numbers (§6).** *Recommend:* 5 passes, 90% agreed, zero reverts and zero invariant refusals; the two
   measured models start trusted; every other model starts in review; a new checker passes the five-proposal test first.
9. **Quota order (§7.1).** *Recommend:* `fixed` by default; `quota` an opt-in; `reserve_percent` 30; credit marked
   `spend_down` may be used past the reserve.
10. **`never_failover` accounts (§7.2).** *Recommend:* never chosen as a fallback or explicitly; usable only as the agent's own.
11. **Which changes need a review card (§3.6).** *Recommend:* only a change that sends notes to a runner below `private`,
    or widens a selector so more agents' notes go to a runner; reads, tests, narrowing and reordering go ahead.
12. **A new `Dreams` MuxAPI tool (§3.6) rather than more actions on `Memory`.** *Recommend:* a new tool; the drone editing
    stays in the existing `Drone` tool.
13. **Migration (§9).** *Recommend:* today's settings become one Dream drone scoped `all` on the current runners, and
    one Pollination drone; nothing else changes for a person who does nothing.
14. **Per-model trust shared across machines?** *Recommend:* no: per machine, as the notes are per machine.
15. **Order and timing (§11).** *Recommend:* Phase A (the runner layer, selector, groups and records) first and before
    the January beta, because it fixes the all-agents sweep and the Claude-only call and does not touch the drone engine;
    Phase B (the drone template and nodes, §11.2: four small engine extensions, no Model node and no per-agent fan-out) in the
    drone owner's order, after the drones own their triggers (#50787), and before the beta only if the operator wants it in it.

## 11. Build order: separate PRs, each useful alone

### 11.1 Phase A: no drone-engine change

These stand whatever the drone engine does, and the scheduler keeps running dreams.

A1. **The selector, the groups, the records and the migration.** The shared `agent_selector` (and `Agents list` refactored to
    call it, with its existing tests unchanged), `dreams:groups` with the overlap rule, `db_dream_runs` written for the
    existing two runner kinds, the migration of §9 into one group `all`, the Dreams list's "dreams under drone/group X"
    column and the pane's "proposed by" line, `Dreams list/get`. No new runner capability. Tests: the selector against a
    fixture of agents (every predicate, include and exclude, resolved at run start); the overlap rule (specific beats
    `all`, rank breaks a tie, "never dream" excludes, a manual dream runs under the winner); each trigger obeys the
    groups; migration of each old shape; a pass on the Claude CLI and one on Bedrock each write the right run rows; no
    credential value is in any row (asserted); the fleet day total equals the run rows' sum.
A2. **The harness adapter contract and the first adapters.** `dream_model.rs` becomes the Claude adapter behind the
    contract; others only after their flags are checked on the installed binary; the runner test (tool-use detection;
    the five-proposal lab for a checker); account selection by config folder. Tests: stub binaries per harness; a stub
    that emits a tool call fails the test; a stub that ignores the account folder is caught; no adapter, not offered.
A3. **Route runners on any catalog route and any Vault key.** `ask_once` takes the credential and any route; the Vault use
    is recorded; `runner_test` for routes. Tests: a fake gateway per route kind; caps counted from run rows; a Vault
    entry of the wrong kind is refused; no value is logged.
A4. **Selection: privacy, trust, quota, fallback.** §5, §6, §7 and the walk of §8 with its bounds and back-off. Tests: every
    privacy pairing (nine) and the DeepSeek rule; trust transitions including demotion; `never_failover` never chosen;
    ranking by expiry with unknown quota last; a list that always fails ends `held` after 3 attempts and does not loop;
    a checker of the proposer's own maker is never used.
A5. **The Settings panel and the `Dreams` tool's write actions.** Groups with the selector and its preview, the runner
    list with level and test result, the review card for a lower-level runner (a panel in the settings, not a modal).
    Tests: vitest for the picker, reorder, the group list and the preview.

### 11.2 Phase B: the drone half

**What the drone engine has and lacks (read by the drone owner, 2026-12-20).** The Agent node spawns a harness with an
agent reference and a tool limit (the wrong shape for untrusted notes); there is no Model node, no built-in or locked
drone, no system-only tier of nodes, no per-agent fan-out and no cross-table run reference. A run joins the job ledger and
`db_drone_runs` in one Runs read model, with a `links` object that can carry references. This spec asks for the **smallest
set of extensions**, each named here so none is assumed, and avoids three of the five it first looked like it needed:

| # | Engine extension | Needed? | Why |
|---|---|---|---|
| E1 | **Agents node** (new node kind) | **Yes** | the group selector; its preview is a read RPC (`drone.agents_preview`) |
| E2 | **A system-flagged template instance**: a drone made from a built-in template whose graph is read-only and whose only editable parts are a **server-side whitelist of parameters** (trigger, selector, runners, mode), enforced in validation and shown read-only on the canvas | **Yes** | the dream drone is locked and editable in three places |
| E3 | **System node kinds** (Dream, Pollinate): registered kinds that the add-node palette hides and validation accepts **only inside a template-derived drone** | **Yes (small)** | so a custom drone cannot assemble a Dream step into an unsafe shape; the step is also safe by itself because its safety rules are inside it |
| E4 | A typed run reference: a Runs row's `links` carries `dream_passes: [dream_id]`, each For each iteration's step output carries `{agent_id, dream_id, outcome}`, and a dream pass keeps the `run_id` that started it | **Yes** | Runs and the Memory tab key to the same ids and read one source (`db_dream_runs`); no general cross-table model |
| E5 | A generic **Model node** (no tools) | **No, not for dreams** | the Dream step calls the runner layer directly; a Model node is a separate, later drone feature, not on this path |
| E6 | Per-agent fan-out, per-agent serialization and a host-pressure trigger | **No** | moved into the Dream step's admission check (§3.1) |

**B1 can start at any time; B2 to B4 wait for the drones to own their triggers and Jobs to become Runs (#50787)**, because
the Dream template's trigger and the Runs record are those. The engine extensions are the drone owner's code, or reviewed
by them, and are ordered after #50787 (tray #50709 first, then #50787).

B1. **The Agents node (E1)** and its builder preview: on the shared `agent_selector`, resolved at run start, with
    `drone.agents_preview`. For each over its list needs no change. Tests: the preview matches the selector's own
    tests; resolved at run start, so a new matching agent is in the next run; the node is usable in any drone.
B2. **The Dream template, the system flag and parameter whitelist (E2), the Dream node kind (E3), the migration.** The
    template graph, the step as a wrapper of the existing pass with its admission check, the drone's parameters, a
    read-only graph with the whitelist enforced server-side and on the canvas, the migration of each `dreams:groups` group
    into a dream drone, and the scheduler's own loop removed once the drones run. **Needs #50787.** Tests: a dream drone
    made from the template runs a pass per matched agent; a request to change the graph or a non-whitelisted parameter is
    refused by the server; the overlap rule across two drones; one dream at a time per agent whichever way For each
    runs; a drone from the template with the selector `all` is equivalent to the migrated setting.
B3. **The Pollination template and the Pollinate node kind (E3)**, and the migration of `pollination:enabled`. **Needs B2.**
    Tests: an offer is written for a matched source; the receiver's step decides it; an uncovered receiver waits and the
    record says so.
B4. **Runs for dreams (E4).** The typed reference, the `run_id` on a dream pass, and per-agent rows in the run's steps
    showing the runner, credential label, tokens, cost and verdict, linked to the pass. **Needs #50787 and B2.** Tests:
    one row per agent; the row's pass opens; Runs and the Memory tab show the same numbers.

E4 and B4 are not optional: **dream and pollination records live in the Drone pane, under Runs**, whichever way the pass is
hosted. If B2's whitelist or system tier turns out to be larger than expected, the fallback is option (b): dreams keep
their own scheduler (Phase A is already the working system), and Runs **still shows each dream's records** (per agent: the
runner, credential label, tokens, cost and verdict, read from `db_dream_runs` through E4's typed reference), not only a link
to them.

Each PR: a changeset, user docs in the same PR, `gen-rpc-stubs --check` and `gen-mux-events --check` where RPC or events
change, Rust tests run off the operator's own machine.

### 11.3 End-to-end acceptance (a real account and key, through the real front door)

On a testbed host (not the operator's machine), with agents on two harnesses and a signed-in login for one:

1. Make a dream drone from the Dream template with the selector `provider: <the non-Claude harness>`: the Agents node
   previews exactly those agents; only they have a nightly run.
2. Set that harness's own login as the first proposer and a private route as the fallback and the checker.
3. Run it by hand: Runs shows, per agent, "proposed by <harness model>, checked by <route model>", with tokens and quota
   used; the run rows have no credential value.
4. Sign that login out and run again: the first attempt failed with its reason and the fallback proposed; nothing loops.
5. Make a second dream drone with the selector `all`: an agent matched by both dreams once, under the more specific
   drone, and the list says so.
6. A model new to dreaming runs in review for its first passes and the record shows "new: n of 5".

The report says which steps were done end to end and what, if anything, was set up by a script. This is a functional
acceptance of what Dreams used and recorded, not a performance measurement.

## 12. Not in scope

- Dreams' own prompts, operations and invariants (unchanged); which memories a dream reads.
- Billing the person for a runner's spend; the caps stay as they are.
- Running a runner on another machine (each machine dreams its own agents; the Agents node may list another machine's
  agents, and a Dream step records `not_here` for them).
- A general graph editor for the Dream step's inside: the step is locked; only its parameters are edited.
- Letting a runner use tools, even to read notes itself.
- Choosing a runner by judging a model's quality: the ladder in §6 earns trust from the checker and the person only.
