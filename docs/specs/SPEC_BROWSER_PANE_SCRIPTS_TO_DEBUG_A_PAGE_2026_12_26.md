# Spec: an agent looks inside a page with a script, to find what is wrong with it

**Status:** living: the approved design. Slice 1 (Watch and Read) is built with this file; Run (slice 2) is not built.
**Area:** browser panes
**Date:** 2026-12-26.
**Related:** `SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md` (§5.4, committing clicks), `SPEC_BROWSER_PANE_BYPASS_2026_10_16.md` (the timed OK), `SPEC_BROWSER_WEB_TERMINAL_TYPING_2026_10_23.md` (§3, powers), `SPEC_BROWSER_RETAKE_AND_COMMANDEER_2026_11_04.md`, `SPEC_ATTACH_TO_LIVE_INSTANCE_2026_12_19.md`.

## 1. What it is for

When a page in a browser pane misbehaves, an agent can find the cause in that pane, while it happens. The person does nothing more than they must.

Today it can't. `Browser` `eval` is refused in every pane an agent drives, because a script could press a button the person should be asked about. A page that jitters can only be described from screenshots.

## 2. Three ways to look

| | What it does | Can it change the page? |
|---|---|---|
| **Watch** (`Browser` `watch`) | AgentMux's own reading, for 1 to 10 seconds: what scrolls, resizes and jumps, how often, between which values, and **which script and line did it** | No |
| **Read** (`Browser` `eval`) | The agent's script, run by the browser in a mode that stops it at the first thing that would change or send anything. Its answer is made into text in the same mode, so an object of the script's own never leaves it, and a script with an `async` function isn't run | No |
| **Run** (`Browser` `eval` with `run: true`) | The agent's script, as the page's own scripts run | Yes |

An agent starts with Watch. An answer looks like this, for a list that jumps:

```
Watched 3 s, 180 frames.
#list  scrolled 60 times, between 1000 and 1012, turning back 59 times
    scrollTop set by keepAtEnd (https://shop.example/app.js:4:38), 60 times
#foot  changed height 25 times, 20 to 44 px
```

Watch returns element names, numbers and script addresses. An address comes without its query (what follows a `?`). It never returns the page's text or what is in a field.

## 3. Who is asked, and when

| The pane | Watch | Read | Run |
|---|---|---|---|
| The agent's own profile, Incognito, a background session | at once | at once | **asks**, also on a page of this computer (decision 2) |
| A profile of the person's that agents may use | at once | **asks** | **asks** |
| Personal, once the person let the agent drive it | at once | **asks** | **asks** |
| A popup window | as the pane that opened it | | |
| A pane this agent doesn't drive | it takes control first, as today (`take_control`), which doesn't reload the page | | |
| Paused, or waiting for the person | refused | refused | refused |
| AgentMux's own pages | never: the `Debug` tool is for those | never | never |

A **container agent** has the same rules.

**One question covers it.** It is the question an agent asks today for its clicks (`request_auto_approve`), with a new power, `scripts`:

![The question in the pane: Willow asks to run scripts in this page, with what a script can do, on which site, for how long, and the buttons Allow scripts for 15 min and No](SPEC_BROWSER_PANE_SCRIPTS_TO_DEBUG_A_PAGE_2026_12_26_ask.png)

- **Read sees what the page's own HTML holds, inline scripts and hidden inputs included.** So it is for the agent's own profiles and Incognito, and it asks in any profile with the person's sign-ins.
- Until the question is built (slice 2), Read is refused in every pane that isn't an agent's own profile or Incognito, and the answer says to use a pane of the agent's own profile.
- For the sites it names, 15 minutes unless the agent asks for 60. No "Always", and no standing grant in Settings.
- It includes the clicks, because a script can press a button. So a script is never a way round the question a click asks: the person has answered that question too.
- It adds one sentence when the pane has sign-ins: "A script acts as whoever is signed in there."
- The text of today's question says that the agent can't run scripts. That stays true for a grant without this power, and is left out of one with it.

## 4. What a script never does

1. **No script runs on a page that holds a value from the Vault or shows a secret once.** This is today's rule, for all three ways. It is lifted when the page is left. For Read, the whole page is judged, as a script sees all of it: a secret counts where the page doesn't draw it as well (in code, in a read-only field, beside a Copy button, and, only while it isn't drawn, beside a Reveal or Show button, also when such a button, an element beside it or the element whose shadow root it is in holds it in an attribute; an element named for copying is a Copy button, and all its attributes count; so does undrawn text between the tags of the element whose shadow root the button is in), and so does whatever a snapshot withholds, by the snapshot's own rule. That goes for frames of the page's site, open shadow roots and templates too. AgentMux looks right before the script and again after it. A page that can't be judged, or not in time, isn't read.
2. **Read and Watch never return** cookies, stored values (local and session storage, databases, caches), or what is in a secret field (a password, a code, a card, bank or ID number, a key). While such a field holds something, Read doesn't run and the answer says so and why. A field is an input, a text area, a dropdown or an editable box, also one in a template; a value the page wrote on a radio button, a checkbox or a dropdown's entry counts when it has six digits or more. Text anywhere else on the page is the page's text, and Read reads it. A form's own hidden anti-forgery token is not such a field. A Read script works beside the page's own scripts, not among them: it sees the page's HTML and how it is laid out, and not the page's variables.
3. **Run is refused on a page that shows a payment**, also with the person's OK. A payment is asked about every time, as with clicks.
4. **What Run returns** has the page's cookies and stored values taken out where they appear.
5. A page is not a safe place for a secret from its own scripts, and a script the person allows is one of them. The question says so in plain words: it "can read and change anything on the page".

## 5. What the person sees

![The pane with scripts allowed: the red strip with a Scripts chip and the time left, and the Log with one script opened to all its lines](SPEC_BROWSER_PANE_SCRIPTS_TO_DEBUG_A_PAGE_2026_12_26_log.png)

- **The Log** has a row for every Watch, Read and Run, refused ones too, with the reason. A click on a row opens the whole script. Up to 8,000 characters are kept, and a longer script is refused.
- **While one runs**, the strip says "running a script" with the seconds.
- **To stop it:** Pause, Stop and Take over end a running script at once.
- **Afterwards:** what a script has set going (a timer, say) stays until the page reloads. When the time is up or the person takes over, and a script ran in this page, the strip says "Scripts ran in this page" with a **Reload** button. AgentMux doesn't reload it by itself, as that would lose what the person typed.

Everything is in the pane. There is no window over it. The two pictures are the real pane with the proposed words put in; the final ones come with the build.

## 6. Limits

| | |
|---|---|
| Time | Watch 1 to 10 s (3 unless asked). Read 2 s, with the check of the fields right before the script; each look at the whole page, before and after, has 8 s of its own, and all of it 25 s; the answer says whether the check or the script took too long. Run 10 s. |
| Never ends | The browser stops it at the limit. A script that only waits is given up on, and the answer says so. The page goes on in both cases. |
| The page moves on | The script ends, and the answer says that the page was left. It isn't run again. |
| Answer | 32,000 characters, then cut, with a line that says so |
| At once | One per pane. A second is refused, and the answer names the one that is running. |
| DevTools is open | Watch is refused, and ends when DevTools is opened: both would use the page's debugger. |
| Not on screen | The browser draws a hidden page only about once a second. Watch says how many frames it saw and that the pane was hidden. It doesn't bring the pane forward. |
| Frames | Watch looks at the page itself. A Read script also reaches frames of the page's own site. The answer names the sites of the frames inside the page. |

## 7. Where it lives, and how an agent finds it

In the **`Browser`** tool, where the pane is. `Debug` stays for AgentMux's own window, and its description gets one line: "For a page in a browser pane, use Browser watch."

The words in `Browser`'s description:

> **watch** (seconds): when a page jitters, jumps, resizes by itself or feels wrong, look here first: what moved, how often, between which values, and the script and line that did it. Changes nothing and asks nobody.
> **eval** (script): read something from the page with a script. It is stopped if it would change or send anything (use querySelector: getElementById, closest and matches are stopped too). With run: true it may change the page: that needs the user's OK (request_auto_approve with powers ["scripts"]).

The refusal an agent meets today names the next step in the same way.

## 8. Measured on this version

On the CEF version in use (Chrome 156), in a browser pane of a development build, with a made-up page:

- **The read-only mode held in all 40 tries** to change, press, send, load, leave or schedule something: nothing changed and the server got no request. 33 ordinary readings worked (text, sizes, scroll positions, styles).
- It is stricter than needed: `getElementById`, `closest`, `matches`, `matchMedia`, `var`, the list of animations and the timing entries are stopped too (`const` and `let` work). Watch covers what these are needed for.
- **Naming the line works without pausing the page.** Setting `scrollTop`, `scrollTo`, `scrollBy`, `scrollIntoView` and `focus` were each traced to their function and line, and nothing was left in the page afterwards.
- An endless loop was stopped from outside in half a second, and the page went on.

The Read and Watch tests of section 10 run in the shipped browser runtime on every change of it, and block the merge when one fails (`scripts/browser-look-check.sh`).

## 9. Slices

1. **Watch** (scrolls, sizes, jumps, focus, with the line that did it) and **Read**, in a pane the agent drives. This finds the cause of a jitter with no question at all.
2. **Run**: the power, the question, the Log's opened rows, the strip and Reload.
3. **Later, each on its own:** which script caused a re-layout or a style change; frames inside the page; decision 4.

## 10. Tests

- Read: every try of section 8, as a test against the real browser, with a server that counts requests. Cookies, stored values and secret fields never come back.
- Watch: a page that fights over a scroll position gives the element, the two values and the line; the page's functions are as before afterwards; a hidden pane says so.
- Run: refused without the power, on another site, after the time is up, on a payment page and on a page with a Vault value; Pause, Stop and Take over each end one that runs.
- The table in section 3, row by row, with a container agent.
- By hand: the two pictures on macOS, Windows and Linux.

## 11. Decisions

1. **Reading without a question**, in the agent's own profiles and Incognito only. *Recommended: yes.* A reading script can change nothing. It sees more than `snapshot` does, as it also reads inline scripts and hidden inputs, and a site can write something of the signed-in person there. So in Personal, and in a profile of the person's that agents may use, it asks.
2. **On a page of this computer (localhost), Run asks too.** *Recommended: yes, ask.* A script there can press a button that a click would ask about, and one OK covers 15 minutes of work. The other choice is no question for a native agent in its own profile, as these are mostly pages the agent is building.
3. **One OK for 15 minutes**, never "Always", never on a payment. *Recommended: yes.*
4. **A pane another agent drives:** the looking agent takes control, as today, which ends the other's hold and asks the person. A lighter "let it look for a moment, the driver keeps driving" could come later. *Recommended: as today, for now; an agent can also ask the driver to run Watch and send the answer.*
