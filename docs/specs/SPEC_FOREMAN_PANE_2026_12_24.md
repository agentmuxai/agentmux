# Spec: the foreman's pane

**Status:** active. Approved, D1 to D4 as recommended; steps 1 to 3 of section 7 are built. The role itself is #11309.
**Builds on:** the foreman role (part 1), and `SPEC_ATTENTION_TOAST_WITH_LINK_TO_AGENT_2026_11_02.md`.

Pictures (mocks, not the app): [dark](SPEC_FOREMAN_PANE_2026_12_24_dark.png),
[light](SPEC_FOREMAN_PANE_2026_12_24_light.png).

![the foreman's pane, dark](SPEC_FOREMAN_PANE_2026_12_24_dark.png)
![the foreman's pane, light](SPEC_FOREMAN_PANE_2026_12_24_light.png)

## 1. What it is

The foreman's pane is an ordinary agent pane with one thing added: a strip at the top that lists what
needs you. You talk to the foreman below it, as you talk to any agent.

## 2. The strip

**What it lists.** Everything that waits on you on this computer: questions, permission requests,
approvals, sign-ins, clicks asked for in a Browser pane, the other cards a pane raises, and tasks on the
Kanban that need you. Agents in other windows and agents with no pane are included.

**Where the list comes from.** It is the same list the status bar and the toast already use
(`frontend/app/statusbar/use-summary.ts`, over `frontend/app/notification/attention-list.ts`). No second list. The app draws it from the real requests;
the foreman does not write it, so it can't be out of date or wrong about who asks. The Kanban's tasks that need
you are counted in it, and the strip shows them as its last line, with **Open board**.

**A row** says who (the agent's name in its colour), what, and for how long, oldest first. **Go** opens
the place where it is answered. Nothing is answered inside the strip. The foreman's own requests are left
out: they are already in the pane.

**Size.** At most three rows, then "+N more", which opens the rest in a part that scrolls and takes less
than half the pane. When nothing waits it is one line: "Nothing needs you."

**Narrow panes and 200% zoom.** The strip goes by the width of the pane, not the window. A row becomes two
lines with **Go** beside it. In a short pane the strip folds to "4 need you" with **Show**. No sideways
scrolling; every button stays reachable by keyboard.

**AgentMux Web.** The same strip from the same list. Where a place can't be opened in the browser tab, the
row says where to answer it instead of offering **Go**.

## 3. Contact, not a gate

Every agent still asks in its own pane, and you can still open it and answer there. The status bar keeps
the full list when the foreman's pane is closed. The foreman does not answer for you and nothing waits for
the foreman to act.

## 4. How you get a foreman

**A new install, one agent.** Nothing changes: one agent needs no foreman. When you make a second agent,
a panel inside the first agent's pane asks: "Make <name> your foreman?" with **Make foreman** and
**Not now**. Asked once.

**An install that already has a leader you talk to.** Nothing changes by itself. If exactly one leader has
no lead above it, the same panel appears once in that leader's pane. Otherwise you choose in **Seat…**, or
tell an agent to do it.

**Which agent is asked about.** Never while there is a foreman, and never with one agent. It is the one
leader with no lead above it; or, with exactly two agents and no seat between them, the older one. A worker
an agent spawned doesn't count. Either button ends the offer for good (the `agent:foremanoffer` setting).

**Changing the foreman.** In the new agent's **Seat…**, choosing Foreman while there is one offers
"<name> is the foreman now. Move it to <this agent>?" One save changes both seats; the old one becomes a
leader. A second foreman is still refused everywhere else.

**What the foreman is told.** Today a seat is a label: the agent isn't told what it means. What each role
is told, and how an agent gets and keeps those rules, is the subject of a separate spec for every role's
built-in rules; it is not decided here. Once the foreman's rules say that it decides how many leaders,
workers, specialists and testers there are, the New agent text can also say "Your foreman decides how many
of each you need."

## 5. Not the super agent

The super agent reviews sensitive requests; the foreman takes your work and hands it out. One agent can't
be both (part 1 refuses it). The strip does not list requests that are with the super agent, only what is
waiting for you.

## 6. Several computers

Each computer's roster has its own foreman, at most one. The strip lists what waits on this computer. When
you have several, the strip's title names the computer, and a later step adds one group for the others
("Pip on <computer> waits"), which opens the Swarm at that agent. The other computer makes its own sound.

## 7. Build steps

1. The strip in the foreman's pane, fed by the existing list.
2. The Kanban's "needs you" tasks in that list.
3. The two offers, and changing the foreman in one save.
4. Later: the group for other computers, and this computer's name in the strip's title.

Tests: the list each row comes from and where **Go** leads; the strip only in the foreman's pane; narrow
and short layouts; the offer appears once; changing the foreman leaves exactly one.

## 8. Decided

| # | Question | Decision |
|---|---|---|
| D1 | A strip on an ordinary pane, not a new kind of pane | Yes |
| D2 | One line "Nothing needs you" when empty, rather than hiding the strip | Yes |
| D3 | A foreman is offered, never set by itself | Yes |
| D4 | On a change, the old foreman becomes a leader | Yes |
