# SPEC: First start: choose your AI, then the foreman is there and explains

**Status:** active. Approved 2026-12-31. Slice 1 is built (§11, PR #11971); slices 2 to 6 (§9) remain. **Date:** 2026-12-28. **Author:** Sable.
**Amends:** `SPEC_FIRST_RUN_GUIDED_SETUP_2026_12_03.md` ("the December 3 spec"): replaces its §4.1 (start from a goal) and §4.7 (a Setup guide pane), answers its D1, and reorders its §9. Everything else in it stands: what AgentMux installs and what it hands over, consent, and every failure in its §5.
**Related:** `SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md` §5 (the factory offer), `SPEC_SERVER_KINDS_DESKTOP_HEADLESS_WEB_2026_12_04.md`.

## 1. What changes

A new install today opens on an empty agent pane and says nothing. The December 3 spec starts by asking what the person wants to do and ends on a first agent. This turns it around:

1. **Connect one AI.** One screen. Installing the tools it needs is part of the same step.
2. **The foreman is the first agent.** It is made and opened for the person, on that AI, and speaks first.
3. **Everything else comes later,** offered by the foreman when something the person asks needs it.

So the person answers one question about AI, then one about their work.

## 2. Screen 1: choose your AI

It fills the agent pane that a new install already opens with. It is not a modal and not a new pane type.

```
+-----------------------------------------------------------+
|  Which AI do you use?                                     |
|  Your own account or key. AgentMux charges nothing for it.|
|                                                           |
|  [ Claude ]          your Claude plan              Sign in |
|  [ ChatGPT ]         your ChatGPT plan             Sign in |
|  [ GitHub Copilot ]  your Copilot plan             Sign in |
|  [ More ]            Grok, Antigravity and others        > |
|                                                           |
|  [ I have an API key ]                                  > |
|  [ I don't have one yet ]   a free model to start with  > |
|                                                           |
|  Skip for now                                             |
+-----------------------------------------------------------+
```

- **The rows come from a list** that says, for each provider and each place AgentMux runs, *available*, *available with a note*, or *not offered here*, with the reason. The screen draws what the list says.
- **Each sign-in is the vendor's own program and the vendor's own page.** AgentMux has no sign-in of its own for any AI and never sees a subscription's token. Where the browser is on another computer (a server, AgentMux Web), the same row shows a link and a code.
- **An API key** goes into the person's Vault: Anthropic (runs in Claude Code), OpenAI (Codex) or OpenRouter (a model route).
- **The free row** is OpenCode on one of its free models, with its terms on the row (decision 2). **Not verified: that a free model answers with no account.** A recorded signed-out session of the pinned version (1.19.6) lists the free models, but holds no answer from one, and OpenCode's own page shows signing in first. Slice 2 proves it on a fresh machine before the row ships; if an account is needed, the row says so and links to it. AgentMux sets the model itself: signed out, OpenCode picks one (Big Pickle) whose terms allow training on what is sent.

### 2.1 The same row, opened: tools and sign-in in one step

```
+-----------------------------------------------------------+
|  Claude                                             Back  |
|                                                           |
|  This computer needs three things first:                  |
|    git            the agent uses it for your code    size |
|    Node.js 22     Claude Code runs on it             size |
|    Claude Code    Anthropic's program                size |
|  From: your system's package manager, npm.                |
|                                                           |
|  [ Install and sign in ]                                  |
|                                                           |
|  > git ..... done                                         |
|  > Node.js ..... installing                               |
+-----------------------------------------------------------+
```

This is the consent the December 3 spec asks for (R2): what, why, how big, from where. Nothing runs before the button. A tool that is already there is not listed; with all of them there, the row goes straight to the sign-in. A step that only the person can do (an administrator prompt, the macOS developer tools dialog) is named in the list before the button.

## 3. Screen 2: the foreman

After the sign-in the same pane becomes the foreman's conversation.

```
+-----------------------------------------------------------+
|  Foreman                                  Claude | Sonnet |
|-----------------------------------------------------------|
|  I'm your foreman. Ask me for anything here: I do it, or  |
|  I set up agents and give them the work.                  |
|                                                           |
|  Ready on this computer: your Claude sign-in, git,        |
|  Node.js.                                                 |
|                                                           |
|  What would you like to get done?                         |
|                                                           |
|  [ Work on a project I have ]   [ Start something new ]   |
|  [ Set up a team for a goal ]   [ Show me around ]        |
|-----------------------------------------------------------|
|  > type here                                              |
+-----------------------------------------------------------+
```

- **The foreman** is an ordinary agent in the existing `foreman` seat (one per computer), named "Foreman" until the person renames it, running native, with the factory rules its seat already gives it.
- **The greeting is text AgentMux draws,** not a model's reply. It appears at once, costs nothing, and cannot fail. The foreman's startup context carries the same words, so it knows what it has already said.
- **"Ready on this computer"** comes from AgentMux's own tool and sign-in checks. No folder is listed or read until the person chooses one.
- **A button is the person's message.** Clicking one sends those words, as if typed. "Work on a project I have" opens the folder picker first. "Set up a team for a goal" is where the factory offer of the December 20 spec §5 belongs for a new install.
- **Offers come on request.** A request that needs GitHub, a container engine, a second AI or a phone makes the foreman say so then and open that step (the December 3 spec's steps, one at a time). Containers, phone and other computers are not asked about up front.

## 4. When it can't work

The first message never needs the model. The line below is AgentMux's own, in the pane, with its button.

```
+-----------------------------------------------------------+
|  Foreman                                  Claude | Sonnet |
|-----------------------------------------------------------|
|  I'm your foreman. I can't answer yet: AgentMux can't     |
|  reach Claude. Check your connection.                     |
|                                                           |
|  [ Try again ]   [ Use another AI ]   Copy details        |
+-----------------------------------------------------------+
```

| Cause | What it says | Buttons |
|---|---|---|
| No network | AgentMux can't reach (provider). Check your connection. | Try again, Use another AI |
| Sign-in failed, closed or expired | You're not signed in to (provider) yet. | Sign in, Use another AI |
| Plan used up | Your (provider) limit is used up until (time). | Use another AI |
| A tool failed to install | (tool) didn't install: (cause). | Try again, Copy details |
| The harness does not start | (program) didn't start. | Try again, Copy details |

What the person typed stays in the box and is sent once it works.

## 5. Who sees it

- Only a new install: no agents of the person's own, no foreman, no saved state. Someone upgrading never sees it.
- "Skip for now" leaves the ordinary New Agent panel, and the screen does not come back by itself.
- It opens again from the command palette ("First start") and the Help menu, and from My Agents while there is no foreman.
- Closed halfway, or rebooted, it comes back at the same step (the December 3 spec §4.6).

## 6. Desktop, server, browser

One step everywhere. What differs comes from the list in §2: which rows are offered, and whether the sign-in opens a browser here or shows a link and code. Where the image already has the tools (AgentMux Web), the install part is absent. A server or web install that already has a foreman goes straight to it.

## 7. Cost and model

- **The greeting costs nothing.** The person's plan is used from their first message on.
- **That first turn** carries the foreman's startup instructions as well as the message. Its size is not measured here; slice 1 records it from a test run.
- **Model:** the provider's everyday model at its default effort (for Claude, Sonnet), changeable in the pane (decision 3).

## 8. The test

A fresh machine with nothing but AgentMux, to the foreman's first answer, on Windows, macOS and Linux test computers.

- **Start state:** as the December 3 spec §7.1.
- **Passes when:** the screen opens by itself; the tools install after one consent; the sign-in completes; the greeting is there without a model call; the first answer arrives; no restart is asked for on the way.
- **Also run:** network off, a closed sign-in window, Skip then reopen, and an upgraded install (must not show).
- **Accounts:** a test account for the signed-in rows. If the free row proves to need none, it can run unattended.
- The December 3 script (`agentmux setup --check --json`, `scripts/first-run-check/`) records pass or fail per step.

## 9. Build order

1. **The smallest useful one:** screen 1 with Claude and ChatGPT, using the install and sign-in parts the New Agent panel already has; the foreman made, seated and opened; the greeting, its buttons and the failure lines; Skip and reopen; only on a new install. With it, the two things a bare machine needs to finish in one go: Windows PATH refresh after an install, and a version check against what the harness needs.
2. **The other rows:** Copilot and More, API key, free model. Disk check and download retries.
3. **Resume** after a closed window or a reboot.
4. **Server and browser:** the per-place list and link-and-code.
5. **Offers on request:** what the foreman says and opens for GitHub, containers, phone, other computers. The December 3 container and network steps are built behind these.
6. **The recorded run and tutorial** (December 3 §7.3).

Each slice is its own PR with its tests, and is tried on a fresh machine before it merges.

## 10. Decisions, each with a recommendation

| # | Decision | Recommendation |
|---|---|---|
| 1 | Who writes the foreman's first message? | AgentMux, fixed text. A model-written greeting costs a turn before the person has asked for anything, is different every time, and can't appear when the sign-in or network fails. The model takes over at the person's first message. |
| 2 | Offer a free model under "I don't have one yet"? | Yes, but only one whose provider says it does not train on what is sent, said in one line on the row. On 2026-12-28 [OpenCode's list](https://opencode.ai/docs/zen/) had free models that state this and others that train on the data or ask for no private material. Free offers are limited in time and by region, so the row is hidden when none qualifies. None has been tried in this flow yet. |
| 3 | Which model does the foreman start on? | The provider's everyday model (Claude: Sonnet). The strongest one uses up a small plan quickly, and a foreman mostly hands work on. |

## 11. Slice 1 as built

Screen 1 (Claude, ChatGPT), the foreman, the greeting and its buttons, Skip and reopen. Where it differs from the sections above, this is what runs:

- **§2.1:** no download sizes are shown. AgentMux still asks before each system tool it installs, after "Install and sign in".
- **§2.1:** the sign-in runs in the foreman's pane, through the pane's own sign-in panel, started by the same click.
- **§3:** the ready line names the sign-in, git and Node.js, and shows once the sign-in is confirmed. The "type here" box is the pane's own composer. Where the pane has lines of its own (a sign-in notice, an error), the greeting leaves them in view below it.
- **§6:** AgentMux Web does not show the first start until slice 4.
- **Name:** where an agent already has the name "Foreman", the new one is "Foreman 2".
- **§4:** sign-in, usage limit and network failures use the pane's existing failure rows, which have no "Use another AI" button yet. A button sends nothing while the person is signed out.
- **§5:** "First start" is in the command palette's Help group. The My Agents link shows on a new install that skipped and has no foreman.
- **Resume** (§5, last point) is slice 3.

