# Spec: a privacy level per provider and route, and a trimmed startup context for agents on providers we trust less

**Status:** active. Approved; built in slices B1 to B3 (section 9). Built: the one function (PR #10298), the Settings rows and the card mark (PR #10313), the Global Memory filter (PR #10318), the share switch (PR #10323), the withheld list and the task notice (PR #10326) and the credential refusal (PR #10335). Not built: a Settings row for the private task kinds, and the notice to a leader when a limited agent uses a private repository's credential (the refusal covers a brokered one). Companion: Dreams v2 step 3b (the privacy class per route), which reads this setting instead of making its own.

## 1. The requirement

Everything an agent reads goes to the vendor that runs its model. For a few providers and routes, a person may not want their business material (company records, plans, hosts, accounts, private repositories) to go there. They still want those agents for work whose result is public anyway.

AgentMux therefore needs:

1. a **privacy level** (`private`, `trusted` or `limited`) for every provider, model route and harness, with sensible defaults the person can change;
2. a **startup context for a limited agent** that carries only what is marked safe to share, and says which entries it carries;
3. **notices** (not blocks) when work that looks private is handed to a limited agent;
4. no change to how secrets are kept: a secret value never reaches any agent's context, at any level.

## 2. Guarantees

These are what the build promises, and what its tests pin.

- **G1. One setting.** There is one privacy level per route and per provider, and one function that answers it. Nothing else in AgentMux (Dreams included) keeps a second copy.
- **G2. Stricter wins.** The levels are ordered `private` > `trusted` > `limited`, and an agent's level is the lower of its provider's and its route's. A trusted harness on a limited route is limited; a limited harness on a private route is limited; a trusted harness on a private route is trusted.
- **G3. Defaults are conservative.** A provider or route with no entry in the default table is limited, never trusted or private.
- **G4. A limited agent's startup context contains only Global Memory entries marked "share with limited providers", plus AgentMux's own system entries that its build marks as shared.** An unmarked workspace entry is absent from the startup file, from the session-start delivery and from the section list, byte for byte the same on every path (the existing "one block on every path" rule).
- **G5. The person can see what a limited agent gets.** The agent's card shows its level; the Global Memory view lists, per entry, whether a limited agent receives it; an agent's own view lists the entries it received.
- **G6. A level change takes effect at the agent's next start**, and the card says so while a running agent's level and its delivered context differ.
- **G7. Secrets are not part of this.** No level adds or removes a secret value from any context; a test asserts no secret value appears in a limited agent's composed context.
- **G8. Notices, not blocks.** The guard rails in section 6 tell the task's owner or the agent's leader; they refuse nothing, except where a refusal is trivial and exact (a tool call that names a private repository to a limited agent's own git credential).
- **G9. Not a sandbox.** The level narrows what AgentMux puts in an agent's context and flags. It does not stop a limited agent from reading files in its working directory, and it says so in Settings.

## 3. The setting

### 3.1 Values

Three, ordered from most to least trusted:

- `private`: the material stays on a cloud account or a machine the person owns (their own cloud account, a model server they run).
- `trusted`: a vendor the person has chosen to give their work to and whose terms they have accepted (the vendor's own CLI login).
- `limited`: a provider or route the person trusts less, or does not control, including one that passes the request on to a host the person did not name.

The startup context (section 5) draws one line, between `limited` and the other two. Features that send a person's history somewhere (section 7) draw the other, between `private` and the rest.

### 3.2 Where it lives

App settings, next to the existing per-route keys:

| Key | Holds |
|---|---|
| `model:privacy:<route id>` | the person's level for a model route (OpenRouter, Bedrock, a local server) |
| `provider:privacy:<provider id>` | the person's level for a harness or CLI login (Claude, Codex, Gemini, the DeepSeek Harness, Pi, Grok, ...) |

Absent means "the default table". An override is the person's own, set in Settings, in the same place as the route's spend cap, with the one-line meaning under it and the G9 sentence.

### 3.3 Defaults

| Level | Providers and routes |
|---|---|
| private | a cloud account the person owns (Bedrock); a model server the person runs on their own machine or network |
| trusted | Anthropic and OpenAI logins (the vendor's own CLI sign-in); Google's Workspace and API terms, where a sign-in is known to be one |
| limited | the DeepSeek Harness and DeepSeek's own backend; OpenRouter, for free and paid models alike (it passes the request on to the model's host); Grok and Muse (and Muse Code); a personal Google (Gemini app) sign-in; any provider or route not in this table |

**Harnesses with no vendor of their own** (Pi, OpenCode, Hermes) run on whatever model route the person points them at. On a route they take the route's level, unless the person set a level for the harness itself; asked on their own, or with no route, where the material goes is not known, so they are `limited`.

OpenRouter paid models are limited too, because the host behind the route is not one the person chose by name.

**Where the classes come from.** A reading of each vendor's own published terms (first-party pages only) covers what happens to content an assistant reads through a connector. The class it proposes for each vendor is the table above, with two conditions the table cannot show:

- **The plan matters.** Anthropic's commercial plans and OpenAI's Business, Enterprise and Edu plans do not train on this content (trusted). Claude's consumer plans are trusted only with "Help Improve our AI models" off, and ChatGPT Free, Plus and Pro train by default (limited until the person opts out). AgentMux cannot read a person's plan or toggle, so a vendor's own CLI sign-in defaults to `trusted` and the person lowers it in Settings when their plan or toggle says so. The agent card and the Settings row for such a sign-in say so in words: the level shown depends on the person's plan and its training setting, which AgentMux cannot read, with a link to where the person lowers it.
- **Grok and Muse stay `limited`.** On the evidence read, neither can be trusted with private material: Muse trains by default on everything it reads, connector content included, and allows human review; Grok's consumer terms and defaults are not readable first-party. Each is revisited when the gaps in the published terms are filled; the default table changes then, not before.

### 3.4 The one function

In `srv-core`, `privacy_of(subject) -> Privacy { Private, Trusted, Limited }` (ordered, so `a.min(b)` is the stricter), where the subject is a route, a provider, or an agent (which applies G2). It reads the table and the person's overrides, and is the only code that does. Dreams, the Global Memory filter, the card chip and the notices call it.

## 4. The agent card

A limited agent shows a small "Limited" chip on its card and in the pane header's agent line, with a tooltip: "This agent runs on a provider you trust less. It receives only the Global Memory entries marked for it." A trusted agent shows nothing (the common case is quiet). The chip's tooltip names the cause (its provider or its route) so the person knows what to change. For a vendor sign-in, the card's level line adds that the plan and its training setting decide what the vendor does with the content, and links to where the person lowers the level.

## 5. The startup context

### 5.1 The mark

Each Global Memory entry gets one more field: "share with limited providers". Default off for a workspace entry; AgentMux's own system entries carry it from the build's manifest (the operator-config entries a limited agent needs to work at all stay on). The Global Memory view shows the mark as a switch on each entry, with a count ("12 of 31 shared with limited providers").

A limited agent must still receive the rules that constrain it (for example, that it works only on what ends up public), or it cannot follow them. An entry that mixes such a rule with private detail is split into two entries, one marked shared and one not, rather than shared whole.

### 5.2 The filter

The existing single choke point that narrows Global Memory for an agent (`global_bundles_for_agent`, which the startup file on both launch paths, the session-start delivery and the section list all call) takes the agent's privacy level as well as its kind, and drops an unmarked workspace entry for a limited agent. A `private` and a `trusted` agent are treated alike here: both receive Global Memory as they do today. No path composes Global Memory around it; a test enumerates the callers and fails on a new one that does not use it.

### 5.3 What else a limited agent receives

- **Personal Memory**: unchanged. It is the agent's own, written by it.
- **The agent's own definition** (its startup text, skills, picked instruction sets): unchanged. The person wrote or chose them for that agent.
- **Skills and tool descriptions** that AgentMux supplies: unchanged; they describe AgentMux, not the person's business.

Anything beyond this list a build finds is added to it in the PR, with the reason (open question C).

### 5.4 Seeing it

An agent's memory view lists the Global Memory entries it received and, for a limited agent, the ones it did not and why ("not marked for limited providers"). The launch-cost note already shows the startup size; for a limited agent it shows the smaller one.

## 6. Notices

Each notice goes to the leader or filer, once per cause, in the place that person already looks (the task's card, the agent's conversation). None blocks.

1. **A task for a limited agent that names a private repository.** When a task is filed with `target_agent` a limited agent and its `repo` field is a private repository (GitHub visibility, cached; an unknown repository counts as private), the filer gets a notice that the agent's provider receives everything it reads. The text of the task is not scanned.
2. **A limited agent using a private repository's credential.** Where AgentMux already mediates git for an agent (a container agent's brokered GitHub token, the publish guard's `gh-agent`), a limited agent cloning or pushing a private repository raises the same notice to its leader. A native agent's own git is not mediated, and this spec does not claim it is (G9).
3. **Tasks of a kind the person marks private** (Vault, sign-in, Jekt trust): by the task's `kind` field only, with a list the person can edit in Settings; no text matching.

The trivial refusal in G8 is this: a limited agent asking AgentMux's own brokered credential for a private repository is refused with the reason and the way to change the agent's level, because there the answer is exact.

## 7. Dreams v2 and other readers

Dreams reads `privacy_of(route)`. A history dream requires `private`: it runs only on a route whose level is `private` and is refused in code on `trusted` and `limited` routes alike. A memory dream follows Dreams' own rule for the routes it may use (a `limited` route only where the person chose it). Any later feature that sends a person's material to a model (summaries, search, ambient digests) reads the same function, states which level it requires, and takes that line: a feature that sends history requires `private`; a feature that sends only what the person has marked shareable may run on `trusted`.

## 8. Tests

- The default table: DeepSeek, OpenRouter, Grok, Muse and a personal Google sign-in limited; Anthropic and OpenAI logins trusted; Bedrock and a local server private; an unknown provider limited.
- G2: every pair of levels for provider and route (nine), the result being the lower.
- Dreams: a history dream is refused on a `trusted` route and on a `limited` route, and runs on a `private` one.
- G4: a `private` and a `trusted` agent get the same Global Memory block as each other.
- G4: for a limited agent, the startup file, the session-start delivery and the section list are byte for byte equal and contain only marked workspace entries plus the system entries marked shared; for a trusted agent they are what they are today.
- The caller-enumeration test for the filter.
- G7: no secret value in a limited agent's composed context.
- A level change is shown as pending on a running agent and applied at its next start.
- Notices 1 to 3: raised once per cause, never blocking, nothing in them from the task's text.
- The card chip, the per-entry switch and the entry counts (component tests).
- A vendor sign-in's card and Settings row carry the plan-and-training-setting note and the link to where the level is lowered (component test).

## 9. Build split

1. **B1, the setting:** keys, defaults, `privacy_of`, Settings rows, the card chip. Dreams v2 starts on this.
2. **B2, the startup context:** the mark, the filter on the choke point, the Global Memory switches and counts, the agent's memory view.
3. **B3, the notices:** the three notices and the exact refusal.

B2 and B3 can run in parallel after B1.

## 10. Decisions

All five questions in the draft are settled.

- **A. Three levels.** `private`, `trusted` and `limited`, all from the one function (3.4). Dreams keeps no list of its own.
- **B. Paid OpenRouter models are `limited`,** like the free ones.
- **C. The list in 5.3 stands** as written.
- **D. The workspace default stays off.** A limited agent receives only the entries marked "share with limited providers". The person marks the workflow entries they want shared.
- **E. A vendor sign-in is `trusted` by default,** and the person lowers it. The agent card and Settings say that the plan and its training setting decide what the vendor does, and link to where the person lowers the level (3.3, 4).
