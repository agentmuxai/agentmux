# Spec: a pin change nobody vouched for goes to the super agent, with a countdown and a veto for the person

Author: Lazo, 2026-12-20. Read against main at `0ddc63e4f7`.

**Status:** active. Approved 2026-12-20; the first part is built in #10781, and the review path (sections 4 to 7) in the change that adds this line. Public text: behaviour and tests only.

## 1. What this guarantees (the whole public contract)

1. **An agent can ask to change a pin, and nobody has to click.** When an agent asks, through `Agents ask_pin_change`, to move a pin to the key or install that was refused for a name, or to forget a pin, AgentMux files it as a sensitive request. The super agent reviews it against what AgentMux itself knows. If it approves, the person sees a banner naming the agent that asked and the super agent that approved, with a countdown and a Veto button. When the countdown ends unvetoed the pin changes. No click is required.
2. **Some requests are refused at once, with no countdown.** When what AgentMux knows says the change would let a different party speak for the name (the name's own computer answers and holds it under another key; the same name is arriving from two installs at the same time; the key is one the name moved off before), the request ends refused, the pin stays, and the agent that asked is told why in one sentence. The super agent is not asked. A forget is held to the same checks: it lets the next key shown for the name be accepted.
3. **It is recorded as the agent that decided, never as the person.** The pin log names the agent that asked, the super agent that approved, and that the countdown ended unvetoed. A veto is recorded as the person's.
4. **A name with a pending change stays unproven.** Messages from the agent keep the unproven mark until the change is applied or ended. Nothing about a message gets more trusted because a request is open.
5. **The common causes of "nobody vouched" are fixed at their source**, so most agents never need this path (section 3).
6. **A vouched move is unchanged:** `Agents pins adopt`, the vouch by the install that hosts the agent, and the automatic move on a message are as they are, with no review and no countdown.

## 2. What exists (read from the code)

- A pin says which key (LAN) or install (WAN) may speak under an agent's name. `lan_continuity::move_if_vouched` moves a LAN pin with no person when the install that hosts the agent vouches for the new key with a certificate and this computer trusts that install (`instance_trust`: the account's directory, paired as my own, or pinned before pairing). `bound_install_allows` then lets only the install the pin is bound to, or one it handed over to, move it. A WAN pin is the first install the account's presence list shows speaking for `(agent, channel)` (`wan_verify::check_agent_instance_pin`); another install's message fails, and the last such install is kept with a count (`conflict_*`).
- Everything else goes to the person. `Agents ask_pin_change` (`app_api/pin_ask.rs`, `backend/pin_asks.rs`) builds a card from srv's own record of the pin and the refused key, shows it in the asking agent's pane, and applies it when the person clicks Allow (`pins.ask.answer`, window only). No answer in 10 minutes is a no.
- The sensitive-request path already exists (`SPEC_SUPER_AGENT_2026_10_25`; `backend/sensitive_ops.rs`, `sensitive_requests.rs`, `sagas/sensitive_window.rs`, `sensitive_handlers.rs`): the request goes to the super agent, which approves or denies; approval opens the banner with a countdown; the runner for the operation runs at the end unless the person vetoes; with no super agent running the countdown doubles and says so. `vault_place_add` (`server/vault_place_hold.rs`) is the pattern for an operation srv builds from its own record: the facts come from srv, a side table keyed by request id holds what the runner needs, the runner re-checks everything.
- `sender_key_repin` is already a row in the operations table (agent, old fingerprint, new fingerprint). **No runner is registered for it**, so today an approval of it is refused ("can't be run from here yet").

## 3. Diagnosis: why an agent's own install does not vouch

The diagnosis comes first, and the gap is fixed at its source. What the code allows is below. The build's first step (section 9, PR 1) records the cause of every refusal, so the list is confirmed from the fleet's own refusals and not guessed.

### 3.1 Two installs of one computer

- AgentMux can be installed more than once on one computer (a stable install and a headless one, say), each with its own install identity. An agent can be run by either: the agent definitions and the per-name LAN keys are shared by the data home (`agent_lan_keys::aligned_name_key`, `host_lan_keys`), the WAN agent keys and the install identity are not (`wan.db` is per install). Both installs report the same host name.
- A split shows on the **peers'** side: a peer that pinned a name while one install ran it later sees the other install speaking for it, and the pin is bound to the first. That is cause 1 of section 3.2. The build's step 1 records the cause of every refusal (section 9), so the count by cause is measured, not assumed.
- A computer whose install identity changed shows up in the same way: its older install identity is no longer running and cannot vouch for, or hand over to, the new one.

### 3.2 Causes found in the code, most likely first

1. **A pin bound to one install, a key vouched by another.** `bound_install_allows` refuses a certificate from any install but the bound one (or one it handed over to by a signed revocation or by `lan_handover`). The agent that moved between two installs of one computer (stable to headless, or back) shows up with the other install's certificate, and the install that bound the pin is stopped and cannot say anything. WAN has the same shape: the pin is the first install, and only the person's window moves it.
2. **A re-created install.** A reinstall or a wiped data home makes a new install id; the old one never signs a hand-over.
3. **No certificate to check.** The peer's lookup answer carried no `lan_cert` (an older peer; a lookup answered by a peer that has the agent but not this install's certificate, since the lookup takes the first answer and drops the rest), or the certificate is older than 10 minutes (a cached answer; a clock that is off), or older than the pin it would replace.
4. **The vouching install is not trusted here:** not in the account's directory, not paired, not pinned (`instance_trust`), or the directory could not be asked within 3 s.
5. **A name that moved off.** `moved_off` withholds the old install's certificate on purpose after an agent moved to another computer; the move's own statement (`lan_handover`) is memory-only and lost when the receiving computer restarts before the new key appears.

### 3.3 What changes at the source

- **A. Record the cause.** `lan_refusals` and the WAN pin's conflict gain a `cause`, chosen from the list in 3.2 from facts srv already has when it refuses, and `Agents pins` lists it beside the refused key. This is what makes 3.2 measurable, and what the review's evidence uses.
- **B. Ask the host.** When a refusal is recorded for a name whose host is a known peer, srv asks that peer's AgentMux once (a lookup of that one name, uncached, to that one peer, rate-limited like the existing lookup) what it says about the agent: it holds the name with this key, with another key, or not at all, and under which install. For WAN, the same question is answered from the account's presence list: whether the pinned install and the refused install are listed live and not revoked. The answer is kept with the refusal as `host_says`, and is part of the evidence (section 5).
- **C. Installs of one computer.** The two installs of one computer and data home vouch for each other's agents, with no review: when install B is created in a data home where install A already exists, each signs, and publishes through the same channels as its other certificates, a statement that the two share this home; a peer that trusts A accepts B's certificate for a name pinned under A when it holds both statements, and says so in the pin log. When the statements were never made (installs that existed before this change), the move goes to review as in section 4. The build checks first, on a computer that runs two installs, that this is the cause it finds (3.2 item 1) before it ships C.
- **D. Handovers survive a restart** of the receiving computer: the statement of section 3.2 item 5 is kept, not only held in memory, for as long as its own expiry.

- **E. Receipts settle across the two installs.** A receipt is a message from the receiving agent to the sending agent (`jekt_receipt_out`), checked against the pin like any message. When the receiving computer's agent speaks through the install the sender's pin is not bound to, the sender cannot verify the receipt, so a message it already delivered stays unsettled and is re-sent on schedule (a receipt that cannot be verified leaves the message re-sent on schedule). Once C makes the second install vouched, the receipt verifies and settles with no further change; the build confirms that with a test, and if the receipt path has a check of its own that C does not cover, E closes it in the same PR as C. A re-sent message that arrives with a message id already delivered is answered with the receipt again and not delivered twice.

C, D and E are separate PRs after the review path (section 9), so that the review path does not wait for them.

## 4. The flow

1. The agent calls `Agents ask_pin_change` with the same arguments as today (change, kind, agent, channel, expect, reason). The tool answer changes: the statuses are below.
2. srv builds everything from its own record, as the card does today: the pin now and the install it is bound to, the key or install refused for the name and its install, how many times and when it was seen. The agent's reason is the only text of the agent's, quoted as theirs. A request whose pin or refused key is not what the agent saw is refused as now.
3. srv runs the refusal checks (section 5). A refusal ends it here.
4. srv files the request, as the agent, with `sensitive_handlers::file_request`, and keeps what the runner needs in a side table keyed by request id (the pin shown, the refused key or install shown, the asker). A request for the same change that is already open joins it (the registry's rule); the countdown's clock never restarts.
5. The super agent is sent the request with the **evidence**, built by srv: pinned and refused fingerprints or installs, how long ago and how often each was seen, the refusal's cause (3.3 A), what the host says (3.3 B), and whether the refusal checks passed. It approves or denies with a reason, as for any sensitive request. It may check more, as it can for a widget or a Vault entry.
6. Approved: the banner and the countdown (30 s; twice that, and saying so, when the name's computer did not confirm it; twice again, up to 2 minutes, when no super agent reviewed it in 2 minutes), the person's Veto, as in `SPEC_SUPER_AGENT`.
7. At the end of an unvetoed countdown the runner checks again that the pin is the one shown and the refused key or install the one shown, and re-runs the refusal checks (what was true at filing may not be true now). If any fails, nothing changes and the asker is told. Otherwise it applies the change with the same code the person's window uses (`pins::change`), and records it (section 7).
8. The agent calls `ask_pin_change` again with the same arguments for the answer, as now:

| status | meaning |
|---|---|
| `in_review` | the super agent has it |
| `countdown` (with seconds left) | approved; the person can still veto |
| `allowed` | the change was made |
| `declined` (with the super agent's reason, or "the person stopped it") | denied or vetoed; not asked again for 10 minutes |
| `refused` (with the one-sentence reason) | stopped by the checks of section 5 |
| `expired` | nobody reviewed it and the fallback did not start (for example no agent held the seat and the window closed) |

`Sensitive request` for `sender_key_repin` and the new `sender_pin_forget` is refused for a direct call ("ask with `Agents ask_pin_change`; AgentMux builds this request"): the facts of these are only ever srv's own, so the super agent is only ever shown what AgentMux itself recorded.

## 5. Refused at once

A request is refused with no review and no countdown when what AgentMux holds says any of these, at filing and again when the countdown ends:

- **The name's own computer denies the key.** The host of a name pinned on the LAN answers and holds the name under another key.
- **The same name arrives from two installs at once.** The pinned install and another install both speak for the name within a short window.
- **The key was retired.** The name moved off this key before. Only the person's window can take it back.

A forget is refused too, when the host still holds the name under the pinned key or the name arrives from two installs at once; one that goes to review is shown the same evidence as a move. Every refusal, at filing or when the countdown ends, is written to the pin log.

An answer from the host that cannot be had (unreachable, rate-limited, a directory that cannot be read) is stated in the evidence as "no answer" and does not refuse by itself. The windows and what each check compares with are in the build's code and its tests.

## 6. Facts, wording and where it shows

- `sender_key_repin` (a move; LAN or WAN) takes the facts: `agent`, `pin` (`lan`, or `wan <channel>`), `from` (fingerprint or install now pinned), `to` (fingerprint or install refused), `host` (whether the name's computer confirmed the change). New row `sender_pin_forget` takes `agent`, `pin`, `from`, `host`. When the computer did not confirm it (for a move, only its holding the new key does), and for a WAN pin, the banner says it did not confirm the change and the countdown is twice as long. The whole key or install id, not the short form shown, is compared when the countdown ends. Both are `reviewed`, 30 s, buttons "Don't trust / Trust now" and "Keep it / Forget now". The old facts (`old_fingerprint`, `new_fingerprint`) go; nothing else refers to them (alpha: no legacy).
- The banner's words are built by AgentMux from these facts: "Lazo asks to trust a new key for example-agent (lan, from aaaaaaaaaa to bbbbbbbbbb)", never from the agent's words. The volatile evidence (counts, times) is not a fact, so the same change asked twice joins the open request instead of making a second one; it is in the message to the super agent only.
- The card in the asking agent's pane, `pins.ask` / `pins.asks` / `pins.ask.answer` and `backend/pin_asks.rs`'s waiting list are removed, with their frontend. The person's pins screen (`pins.change`, window only) stays and is the way a person acts at once.

## 7. Recording

- `logs/pin-changes.log` gets, for a change that was refused, who asked, which pin, from what to what and why; for a change made by the review path, `by` (the agent that asked), `approved_by` (the super agent), and `countdown: "ended"`; for a veto, `vetoed_by: "person"`. A change the person makes in the window is as now. The audit log has the request's own steps under the agents that took them (`sensitive.*`).
- A pending change shows on the pins screen beside the name ("a change is under review"), with its request id.

## 8. What does not change

- The person can still change any pin in the window at once, and Veto any countdown.
- `ask_pin_change` is still a gated call in a turn marked by a message that needs the person (`SPEC_SENSITIVE_JEKT_TURN_GATE`, section 4): a marked agent cannot file it.
- A name with no pin still takes its first key only through a vouch, or by `Agents pins adopt` as today; a retired key is still never taken back.
- A message from a name whose pin does not match still fails as now, whatever is open.

## 9. How it is built

1. **PR 1: the cause and the view.** 3.3 A and B, the `Agents pins` fields, and a read of the **peers'** view of the names a computer has run on both of its installs (the build makes it repeatable): for each such name, what a peer has pinned (LAN bound install, WAN install) and what the refusal's cause is. Reported with the count by cause. The counts confirm it before C is built. The spec is committed in this PR.
2. **PR 2: the review path.** Sections 4 to 8 (the runner, the side table, the refusal checks, the two rows, the tool's statuses, the removal of the card and its RPCs).
3. **PR 3: installs of one computer (3.3 C and E)**, if PR 1 shows it is the cause.
4. **PR 4: handovers kept across a restart (3.3 D).**

Each is a changeset-carrying PR (`scripts/changeset.sh`), a Jekt-trust change, so it gets a second check by another reviewer before it merges. Its Rust tests run in CI or on a test machine.

## 10. Tests

1. **A vouched rotation adopts silently.** An agent whose hosting install vouches for the new key is moved by the existing path; no request is filed, no banner.
2. **An unvouched move goes to review and a countdown.** `ask_pin_change` files `sender_key_repin` with srv's own facts; the super agent is sent the evidence; approval opens the banner; at the end of the countdown the pin is the refused key, the log has `by`, `approved_by` and `countdown`.
3. **A veto keeps the old pin.** The pin and the retired list are unchanged; the log says the person vetoed; the agent's next call says `declined`.
4. **The host denies the key: refused at once.** No request is filed, the super agent is not told, the pin stays, the agent gets the one-sentence reason.
5. **One name from two installs: refused at once.** Same, for a name seen from the pinned install and another one within the window.
6. **Re-checked at the end.** Between approval and the end of the countdown the host starts denying the key (or the pin changes by another way): nothing changes, the asker is told.
7. **Unvouched forget** takes the same path (`sender_pin_forget`), and a forget the pin no longer matches is refused.
8. **No super agent:** the countdown is the doubled one and says no super agent reviewed it; the same change asked twice joins the open request.
9. **A direct `Sensitive request` for these two operations is refused**, and the facts a request carries are exactly srv's.
10. **Unproven while open:** a message from the name, while a request is open, is still unproven; after the change it verifies under the new pin.
11. **Diagnosis:** every refusal records one cause; the host's answer is kept with it; an unreachable host is "no answer" and refuses nothing.
12. **A marked turn cannot file it** (the turn gate's table has the call; unchanged).
13. **PR 3 (if built):** an agent run by the second install of a computer, with both statements present, moves the pin with no review; with one missing it goes to review.
14. **PR 3 (if built), receipts:** a message sent to an agent whose pin is bound to the first install, answered by a receipt from the second install under the shared home, settles (no further re-send); a re-sent message with a delivered id is not delivered twice and is answered with the receipt again.
15. **PR 4 (if built):** a hand-over statement taken before a restart still moves the pin after it; one past its expiry does not.

## 11. Open questions (each with what I will do unless told otherwise)

1. **Who is asked when the super agent is also the asker?** Per `SPEC_SUPER_AGENT` it approves its own request and the countdown is the oversight. I will keep that, and say so in the banner.
2. **A forget with nothing pending.** A forget only removes a pin, so the next vouched key can pin the name afresh. I treat it as sensitive (a pin is the name's identity); if you want forget left to the person's window alone, drop `sender_pin_forget` from section 6.
3. **PR 1 first, as a reading step.** If the review path is wanted first, PRs 1 and 2 swap; neither depends on the other.
