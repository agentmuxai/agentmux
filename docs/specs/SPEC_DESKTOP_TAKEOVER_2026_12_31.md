# SPEC: Full control: an agent takes the mouse and keyboard until the person presses Esc

**Status:** active. Approved by the operator on 2026-12-31 (§2). Being built for Windows.
**Date:** 2026-12-31
**Author:** Manoz@Area54
**Builds on:** [`SPEC_DESKTOP_DRIVING_2026_10_20.md`](SPEC_DESKTOP_DRIVING_2026_10_20.md) (the `Desktop` tool: a grant per app, blocklist, limits, Stop, audit). Windows only today.

## 1. What the person gets

An agent asks for full control. The person gets one card: which agent, which apps, for what, for how long. After OK and a 3-second countdown:

- the person's mouse and keyboard do nothing; only the agent moves the pointer and types;
- every screen shows, large, at the top right: **"NOVA HAS CONTROL"**, then an **Esc** key and **"to take back"**;
- every screen has faint red strips for as long as the agent has control;
- **Esc**, and only Esc, ends it at once (the operator's choice). Strips and indicator go, the agent is told, and it does not act again until it is allowed again.

"Nova" stands for the agent's name. Pictures (dark and light):

| Picture | File |
|---|---|
| The card | `card.png` |
| Two versions of the indicator | `indicator.png` |
| Strips A: a soft red band along all four edges, two monitors | `strips-a.png` |
| Strips B: faint diagonal strips over the whole of each monitor | `strips-b.png` |

## 2. Decided by the operator

| Question | Decision |
|---|---|
| Strips | **A**, the soft red band along all four edges of each monitor |
| Indicator | Solid red, large letters, top right of every screen |
| What takes control back | **Esc, and only Esc** |
| How long at most | 10 minutes; the agent may ask for up to 30 |
| Which apps | Only the ones named on the card |

### What must hold

1. **Esc works whatever else fails**: the agent, srv or the window hung or gone, another app in front. Where Esc cannot be guaranteed (an administrator's window in front), control does not start, or ends there, and the card says so.
2. **Control ends by itself**, with input back and the band gone, on every item of §3.3. Never a band without control, never control without a band.
3. **Only a person's click on the card starts it.** No agent, message or setting can.
4. **Each system says what it cannot block** (§5, §6). No text promises more than the system does.
5. **The person's input during control is dropped**, never replayed later.

## 3. Behaviour

### 3.1 Asking

`Desktop` gets two actions: `take_control` (`windows`, `reason`, `minutes`) and `give_back`. `take_control` answers `pending` and the card appears in the agent's pane, built as today's desktop request card: drawn from AgentMux's own record, answerable only by the person, out of the agent's reach.

- It is its own yes. An app grant never turns into full control, and there is no "always allow".
- It needs `desktop:enabled` (off by default).
- The agent's reason is shown as the agent's words.
- The default button is **Don't allow**. The other button ignores clicks for the first second.
- One takeover at a time on a computer, also across two AgentMux copies.

### 3.2 While it lasts

- The agent uses the same `Desktop` actions, on the apps named on the card. The blocklist still holds. Another app is refused, not asked about.
- No card can be answered while the mouse is blocked. So **anything that needs the person ends the takeover**: the agent's own question or tool approval, any new app grant, and anything that goes ahead unless the person stops it (a countdown, an upgrade). Another agent's card that only waits keeps waiting. The per-grant limit of 200 actions does not apply during a takeover; the time limit and a cap of 1,000 actions do. Two actions a second still applies.
- Nothing blinks or moves in the strips or the indicator. Clicks go through both.

### 3.3 Everything that ends a takeover

1. The person presses Esc, with or without other keys held.
2. The time is up, or the action cap is reached.
3. The agent calls `give_back`, or its turn ends (it stays between turns for 3 seconds).
4. The agent stops, is stopped, crashes, or its pane closes.
5. Stop is pressed for that agent from anywhere (for example the phone).
6. Something needs the person (§3.2).
7. AgentMux quits, upgrades or crashes, or stops answering for 3 seconds.
8. The screen locks, a UAC prompt or other secure desktop appears, the computer sleeps, the user is switched, a remote session starts or ends.
9. A window running as administrator comes to the front.
10. A monitor is added or removed.
11. The guard (§4) can no longer prove that it is blocking input, or any AgentMux process it depends on exits.

In every case: keys and buttons the agent holds are let go, input is given back, strips and indicator are removed, the agent gets the reason, and the audit log gets a line.

## 4. Design (Windows)

### 4.1 A separate guard process

srv starts a small process of its own for one takeover. It owns three things and nothing else: the input hooks, the overlay windows and a watchdog. Keeping them in one process is what makes them disappear together, and Windows removes a process's hooks and windows when it exits, however it exits.

- srv talks to it over a pipe and sends a heartbeat every second. Pipe closed, or 3 seconds without a heartbeat: the guard exits.
- **Esc needs nothing but the guard.** It sees the key, stops blocking and removes the overlays itself, then tells srv.
- A watchdog thread in the guard pings the hook thread and the overlay thread. No answer within half a second: the whole process exits, so hooks and band go together.
- The overlays are up before the hooks go in. If either cannot be made, control does not start.
- The guard answers each heartbeat. 3 seconds without an answer: srv kills it.

### 4.2 Blocking the person, letting the agent through

- Low-level hooks, `WH_KEYBOARD_LL` and `WH_MOUSE_LL`, on a thread that does nothing else.
- The agent's `SendInput` events carry a random per-takeover value in `dwExtraInfo`. The hook passes events with that value and swallows all others, including input injected by other programs: a remote-desktop or keyboard-sharing tool that injects input is the person's input too, and its Esc ends the takeover.
- The value stops mistakes, not attacks: another program on the computer could copy it.
- `BlockInput` is not used: it gives no documented way to see Esc while input is blocked.

**Esc.** The person's Esc is swallowed, so it closes nothing in the app underneath. The agent stops at the press; input, strips and indicator are handed back together once the key is released (or after 2 seconds), so the app gets neither the press nor the release. The agent's own Esc carries the mark: it goes to the app and never ends the takeover. Every other key of the person's, Ctrl+X included, is swallowed and does nothing. Esc during the countdown cancels.

**The agent's leftovers.** An action may still be sending when control ends. The guard removes the band and the indicator, then stays 2 more seconds, passing everything of the person's and dropping what carries the mark.

**No stuck keys.** Control starts only once the person holds no key or button (up to 2 seconds, else it does not start). The hook lets a key-up through for anything that was down before.

**A hook can vanish quietly.** Windows calls a slow hook no longer than a limit (at most 1 second since Windows 10 1709) and may then remove it without telling the program. So the guard sends itself a marked event that does nothing, once a second and before each agent action, and ends the takeover if its hook does not see it. A hung hook thread is ended by the watchdog. The one case where the band could outlast the blocking is a guard frozen as a whole (a debugger, say): Windows gives input back within a second, and srv kills the guard within 3.

### 4.3 Strips and indicator

One layered, topmost, click-through window per monitor that never takes focus. A monitor added, removed or rearranged ends the takeover.

**The agent's screenshots.** `look` captures one window's own pixels, so the overlays are not in it; a test must prove it. They are deliberately not hidden from other screen capture (`WDA_EXCLUDEFROMCAPTURE`), so someone watching the computer remotely sees them too. If a full-screen `look` is ever added, it must exclude them.

### 4.4 The rest

- **srv** stays the single gate: it holds the takeover (agent, apps, end time), starts and ends the guard, answers `authorize`, writes the audit lines.
- **mcp** adds the mark to the events it sends during a takeover.
- **Frontend:** the card, and "Nova has control" with the time left on the agent's pane bar.

## 5. What it cannot cover

Say these in the user docs, and the first two on the card:

- **Ctrl+Alt+Del always works.** No program can block it.
- A program the person cannot see is not stopped: full control blocks input, it does not restrict what other programs do.
- Windows running as administrator and the UAC screen: the takeover ends instead.
- Touch and pen may get past the hooks. To be measured on a touch screen before the build is called done.
- A full-screen game in exclusive mode can draw over the strips and the indicator.
- Whether Win+L gets past the hooks is to be measured; locking the screen ends the takeover either way.

## 6. macOS and Linux

Built later, after Windows. The `Desktop` tool has no input on either yet.

- **macOS:** possible with an active event tap (`CGEventTapCreate`), which needs the Accessibility permission. Own events are marked in the event's source user data. macOS reports a tap it disabled for being slow, which must end the takeover. Secure keyboard entry hides keys from taps, so it must end the takeover too (not yet checked).
- **Linux X11:** a normal grab is wrong, because it also takes the agent's input. Grabbing the physical devices (`EVIOCGRAB`) needs access to `/dev/input`, and the kernel releases it if the process dies. Disabling devices through XInput is ruled out: they stay disabled if the process dies. Not checked against a running system.
- **Wayland:** not supported, as for `Desktop` itself.

## 7. Audit

One line when control is asked for, allowed or refused, started and ended: agent, apps, minutes, the reason it ended. Actions are logged as today; typed text never.

## 8. Tests and the try

**Automated:** the decision "pass, swallow, or end" for a sequence of events (marked and unmarked Esc, press and release, other keys, keys held at the start); every end reason in §3.3 releases held keys; heartbeat loss ends it; no `authorize` without a live takeover's apps.

**On a test computer with two monitors**, never on another person's computer without their OK, and with a second way in ready in case input stays blocked (a remote shell, and a timer that kills the guard):

1. **Kill each process in turn during a takeover** (guard, srv, mcp, the app): mouse and keyboard work again within seconds and the strips are gone. This comes first.
2. The person's mouse and keys do nothing; the agent's work goes on. Their Ctrl+X does nothing. Their Esc ends it and closes nothing in the app underneath (try with a dialog open). The agent's Esc closes that dialog and ends nothing. Esc from a remote-desktop tool ends it.
3. Lock the screen, raise a UAC prompt, sleep, switch user, start a remote session, unplug and plug a monitor, bring an administrator's window to the front: each ends it.
4. A `look` during a takeover has no strips in it.
5. Small text under the strips is readable in dark and light.

## 9. Sources, and what is unchecked

Checked on Microsoft Learn, 2026-12-31: `LowLevelKeyboardProc` and `LowLevelMouseProc` (timeout, silent removal, message loop), `KBDLLHOOKSTRUCT` (injected flag, `dwExtraInfo`), `BlockInput`, `SendInput` (UIPI), `SetWindowDisplayAffinity` (Windows 10 2004 for exclusion). Apple: `CGEvent.tapCreate`, `tapDisabledByTimeout`, `eventSourceUserData`.

Not checked anywhere yet, to measure with the build: how the hooks behave with an elevated window in front, Win+L, touch and pen, exclusive full screen, and everything in §6 about Linux.
