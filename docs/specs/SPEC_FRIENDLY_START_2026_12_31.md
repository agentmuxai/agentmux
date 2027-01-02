# SPEC: A friendlier start: the empty tab and the first start in one style

**Status:** active. Approved 2026-12-31: the box, with "Pick up again". Built: the column of §5 (PR #11971) and the empty tab with "Pick up again" (§8). Remains: folder rows. **Author:** Sable.
**Amends:** `SPEC_FIRST_START_PROVIDER_THEN_FOREMAN_2026_12_28.md` ("the first start spec"). That spec's screens, order and failure lines stay; this gives them one look and adds what an empty tab shows.

## 1. Today

An empty tab shows a faded logo, `user@host` and the version. Nothing to press. A person who closes their last pane, or opens a new tab, gets no next step.

## 2. What an empty tab shows

One centred column, the same one the first start uses:

```
                [logo]
   What would you like to get done?
   [ Ask the foreman...                  ] [ Ask ]
        [ What did I miss? ] [ Start something new ]

   Pick up again
   ?  Pixel         Waiting for you: which date format?   4 min
   o  Nova          Fixing the checkout total              now
   /  orchard-shop  ~/projects/orchard-shop              today

   New agent   Open a folder   Terminal   Browser
              Don't show this on new tabs
              user@host, version
```

- **The box** has the keyboard when the tab opens. Enter sends the words to the foreman.
- **The words are the person's own.** Box and buttons send through the same path as typing in the foreman's pane and get the same header. There is no second way to send as the person.
- **The buttons** are the person's message, as in the first start spec §3. With nothing done yet they are "Work on a project I have", "Start something new", "Show me around".
- **Pick up again** appears once there is something to pick up: at most three rows, agents waiting for the person first, then the agents and folders used last. An agent's row goes to that agent where it is open, or opens it in this tab if it is not (a running agent whose pane was closed comes back where it was, as everywhere in the app); a folder's row opens New agent with that folder filled in. When more agents wait than the rows show, a quiet line under them, "4 more waiting for you", opens Fleet. It is a short list, not the Fleet pane.
- **New agent, Open a folder, Terminal, Browser** do what the same items in the menus do.
- **Waiting is told in words** ("Waiting for you: ..."), and its row has its own colour and icon. Colour is never the only sign.
- **The version line** (`user@host`, version) stays, small and faint at the bottom, with the text it has today.
- **A new tab is empty.** With the screen on, `+` and Ctrl+Shift+T add a tab with no panes, which shows it. A window's
  first tab, restored and torn-off tabs, and tabs opened for a pane or by an agent are made as before. An agent that presses the new-tab keys is using the shortcut itself, so it gets what the person would.
- **Switched off** (the link, or Settings > Appearance) an empty tab looks as before, and a new tab opens with the
  three default panes (agent, CPU, Fleet).

### 2.1 When the foreman can't answer, and a second window

Words that were not delivered stay in the box while the tab is open. Closing the tab or restarting AgentMux drops them. The failure lines are the first start spec's §4.

| State | What the empty tab shows | Enter does |
|---|---|---|
| No foreman (first start skipped, or no AI yet) | No box. One button, "Choose your AI". | The button opens the first start, which makes the foreman. |
| Foreman there, its AI not signed in | The box, and under it "You're not signed in to (provider) yet." with Sign in and Use another AI. | Opens sign-in; the words are sent after it. |
| Plan used up | The box, and "Your (provider) limit is used up." with Use another AI; "until (time)" only when the time is known. | Keeps the words. |
| Foreman stopped | The box, as usual. | Starts the foreman, goes to its pane (below) and gives it the words. If it does not start, the line says so with Try again. |
| Foreman busy with a turn | The box, as usual. | Queues the words, as typing in its pane does. |

**Where the person lands.** No pane is pulled out of a tab it is already in. If the foreman is open somewhere, in this window or another, AgentMux takes the person to it there with the words sent; if it is not open, it opens in this tab. An agent's row does the same.

**A second window's empty tab** shows the same screen and the same rows; what is typed in one box is that tab's own.

## 3. Rules

- **At once.** Logo, title, box, buttons and links are fixed text, drawn with the tab. Rows come only from what the window already holds; if it holds none yet, there is no row and no spinner. Rows sit under the box, so nothing above them moves when they arrive.
- **Only an empty tab.** A tab whose panes reopen from last time never shows it, not even for a frame. To be checked in the build.
- **Keyboard alone:** Tab goes box, buttons, rows, links, in reading order; Enter acts. App shortcuts keep working while the box has the focus.
- **Narrow:** the same column at the pane's width; a row's text goes under the name, on one line, cut with an ellipsis.
- **Only the person** can use the start screens: what is pressed there is sent as theirs, so agents' UI query,
  click and keys are refused on them.
- **Every system:** no key names or system-specific words. No promotions, "Updated" badges or sign-in box.

## 4. First start in the same style

Screen 1 ("Which AI do you use?") and the foreman's greeting are drawn with the same column: logo, one large title, one stack of rows or one box, quiet links below. The greeting's four buttons are drawn with the same button, in two rows of two so none is left alone on a line.

## 5. What changes in the first start's first slice

1. The column (logo, title, body, links) is one component, made in slice 1 and used by screen 1 and the greeting. The empty tab then reuses it and is not built a second time.
2. Screen 1 still fills the agent pane a new install opens with; the column adapts to the pane's width.
3. The empty tab is a new slice right after slice 1, since its box needs the foreman: the column, the box, the buttons, the links and the switch first; "Pick up again" second.

Nothing else in slice 1 changes.

## 6. Test

In a test copy: a new install from screen 1 to the greeting, then a new tab. Box focused, Enter reaches the foreman; words sent from the box and from a button arrive with the same header as words typed in its pane (an automated test); with agents present the rows show and open; the switch survives a restart; a restored window shows no flash; wide and narrow, dark and light; macOS and Linux looks.

## 7. Decisions, taken as recommended

| # | Decision | Taken |
|---|---|---|
| 1 | Which version? | **The box, with a short "Pick up again".** It is the same screen as the first start and the least to read. A full welcome page is more to read and its getting-started list stops being useful; a team board repeats Fleet and Kanban. |
| 2 | Where is the person after Enter? | **With the foreman where it already is;** its pane opens in this tab only if it is open nowhere. Moving an open pane would break a layout the person made. |
| 3 | Every empty tab, or only the first one of a window? | **Every empty tab,** with the switch on the screen itself. A new tab is exactly when a next step helps. |

## 8. The empty tab as built

- **Delivery.** The tab shows the foreman's pane (where it is open, else in this tab) and offers it the words over a channel every window hears. The pane sends them with the function its composer sends with, once. With none taken in 60 seconds they stay in the box.
- **Signed out:** the pane holds the words and sends them after sign-in. Closing it drops them.
- **"Use another AI"** takes the person to the foreman's pane, where the ways to change it are.
- **Open a folder** asks for a folder and opens the Files pane there.
- **Pick up again** lists agents only. Folder rows wait for two things that do not exist: a folder field in New agent,
  and a record of folders used. Agents moved to another computer get no row, and a spawned worker gets one only while it waits for the person.
- **The switch** is `window:emptytabstart` (Settings > Appearance). It is read when the new tab is asked for; settings
  not yet loaded count as on.
- **Keys pressed while the new tab is made** are typed into its box, not into the pane still on screen. Enter pressed
  then is dropped.
- **A pane that takes the tab** while words are in the box keeps them for when the tab is empty again, and says so.
- **AgentMux Web** shows the box when there is a foreman, and no "Choose your AI" when there is none (first start spec §9).
