# AgentMux Version History

## 0.60.49 — 2026-11-30

- A floating pane has an icon in the status bar after the network indicators, in the icon and colour of the tab it has selected; clicking it brings the floater to the front
- history: a report-only pass lists the provider session files no segment log names, with why each can or cannot be removed, behind history:sessionfilereport
- Agent pane watermark: each agent pane shows the agent's name, large and faint in its own colour, as one repeating background image (setting agent:watermark: off, subtle or strong; default subtle; Settings > Appearance and the command palette). Spec: docs/specs/SPEC_AGENT_PANE_WATERMARK_2026_11_30.md
- The status bar wraps onto a second row instead of dropping items, and stays there until the window is resized
- Split the websocket incoming-frame handler into one function per frame type, with tests for the bus frames
- Compression is no longer held off by a lab or task dev instance that keeps its shared data in a home of its own, and the status bar popover names a running build that does hold it off (its pid, when it started, where it runs from)
- A deep link's place claims its pane's focus from the moment the pane opens: a field that focuses itself on open waits, and a check keeps new on-open focus going through it
- history: a conversation file that ends in a torn line is migrated once it has been idle for an hour
- Split the floating-pane redock handler into argument parsing, target placement and stack docking, with tests for its errors and answer
- Notification sounds: the three-voice cap follows the audio clock and counts both notes of a two-note tone
- Deep links: a link to a Kanban task marks its card and keeps the caret on the task's drawer, not in the Find box
- History compression takes every stream (the session files imported from the provider, the sidecars) as soon as a block is behind a 1 MiB live tail, with no wait of hours
- Deep links: the Audit row a sound or message opens is marked as a link's place and takes the caret, not the agent filter
- Enlarging a video in an agent conversation shows its picture at once and reuses what the inline player already read
- Deep links: Help's Customize and Set links mark the shortcut's row as a link's place and keep the caret on it, not in a search box
- Deep links: a link to a Connectors card shows the card, opens its details on a person's click, and keeps the caret out of the filter
- On macOS and Linux a floating pane torn from a tab is renamed like on Windows, so it gets its status bar icon and Instance row
- The perf log reader can name a released build's slow scripts by source file, line and function, from the build's own source maps
- A block of conversation history is compressed seconds after it leaves the live conversation: an append that puts a whole group behind the live tail wakes the compressor
- Split the reactive register handler into its own module, one function per step, with tests for its refusals and renames
- The page now writes a once-a-minute census line of what ran most per typing key (resize reports, sampled DOM changes, websocket messages), with the ones that run more than once per key marked
- One reader for the typing telemetry: percentiles, stalls over 250 ms by cause, the slowest scripts, the top re-run suspects, and the before and after of two runs
- Deep links: a link to a Memory agent marks the agent's header, and the Swarm reads its supervisor and broadcast section links
- Split the bundle import preview into one function per section, with tests for its requirements, MCP servers, context files and name check
- A history store that is not incremental asks for the one-time rewrite that gives free space back by itself; the next start that finds no other AgentMux running does it, so that one start takes longer (tens of seconds on a large store)
- A stall record now says whether the wait was the page, a busy host or a slow call to the host: the host's CPU over the window and where each slow call's time went
- The host's sampler reports this server's and the desktop host's own CPU beside the machine's, and the stall record carries their peaks
- The history total can be broken into messages, jekts, thinking, tool calls and tool results: the srv that owns the history store counts them in the background, a file once and then only what is appended, and the usage answer carries them
- The typing lab's default run is now the stress run: ten streaming panes, a hundred keys a second, a held key and the re-run census; the lab scripts move into the repo
- A tab or window modal now sits above a floating pane set to Always on top: tacked floaters step under it while it is open and return when it closes
- The history panel shows one total labelled conversation history and what it is made of (messages, jekts, thinking, tool calls, tool results); the other stores, the free-space row, the compression counts and the largest-histories list are gone from the panel and the Audit Storage section
- Split the create-agent-from-template core into name, template and clone steps, with direct tests for what the clone keeps and resets
- The perf reader tallies the stall records by side (page, busy host, slow call to the host) and the host load around them, and compares them between two runs
- A nightly report-only job runs the typing stress scenario on the latest Windows portable and writes the count of frames over 250 ms to its summary
- The status bar, the Swarm and Kanban buttons, Settings and Help keys, the palette's Settings and Toolchain entries and two pane buttons now open their view through the one deep-link resolver
- A task link, a held task chip and the palette's Conversations entry open their place through the deep-link resolver, as every other link does.
- Split the floating pane open into cap check, block creation, tear-off and broadcast steps, with tests for the new workspace, an unknown tab and a window-less workspace
- The status bar's last sound and the Messages panel's Open in Audit open their Audit row by a deep link, through the resolver.
- The Vault's Answer button and the status bar's Vault row open the waiting request by a deep link, agentmux://vault/waiting/<id>, through the resolver.
- The Jobs list's Open graph and a drone made from a template open the drone's graph by a deep link, agentmux://drone/graph/<id>, through the resolver.
- The nightly typing stress summary counts only the phases whose panes were busy enough, so the held-key phase no longer voids the whole run
- A reload or crash with a modal open no longer leaves Always on top floaters under the window
- Split the pane-shell attach into its connection check, resync and exited-shell steps, with tests for its refusals and pointer clearing
- A message the person types reaches the agent marked as theirs ([USER:FROM=user TS=...]), so a harness label around queued text no longer hides who sent it. Spec: docs/specs/SPEC_AGENT_INPUT_ORIGIN_MARKS_2026_11_24.md
- The command palette's entries for Settings, the Vault, Connectors, Memory, Kanban, the Swarm, System Info and Files come from the deep-link registry: each reads Open <name> in the Open group, with the registry's icon.
- The docs screenshot tool works with the current UI: its selectors, the demo widgets file location and the WebGL terminal note
- Another agent's Kanban action on a task (start, send back, answer, reassign) reaches the target agent under a [KANBAN:FROM=<agent> BY=agent] mark that no message body can forge.
- A flaky server test that read the transcript withhold registry while another test rebuilt it no longer fails
- ci: the PR Ubuntu job's first nextest attempt gets 40 minutes (a healthy run is about 33), and the step and job limits follow, so PR runs stop being ended and rerun
- srv takes a deep link another program hands to AgentMux (POST /api/v1/host/deeplink_open, the host only) by the operating system's rules: no file or folder, no place in a private view, five a minute, each recorded in the Audit.
- A link from another program opens its pane without taking focus, and a Memory, Vault or Audit pane it reuses with nothing selected
- A link to agentmux:// that another program opens reaches the running app, in the window used last
- Take curve25519-dalek 5.1.0 (the AVX-512 scalar multiplication fix) and list the 4.1.3 copy in the advisory ignores
- A Desktop request for several apps no longer reports another agent's answer in the call's note, and a second window of an app already asked for in the call is counted in that call's note
- A Kanban card's drawer shows the tokens its task used: the total, the kinds and what is not counted (waits for the server's counts)
- Pin a pane to its window: the server keeps the pin list, a hidden pin shelf tab holds the pinned panes, and pin and unpin move a pane without closing a tab
- feat(srv): one shared usage_of parser for provider token usage, read by the Audit, the context meter and the translator (#48385 PR 1; adds docs/specs/SPEC_TOKEN_ANALYSIS_PER_KANBAN_TASK_2026_11_22.md)
- The nightly tag detector accepts a bump-form release title only up to an optional PR number, and the stable-build guard accepts a release title with an agent prefix
- An agent can be saved as a portable archive file with Agents export: its definition, Personal Memory and conversation, signed by this computer (the first step of moving an agent to another computer)
- ci: the release's Ubuntu full-suite job gets limits sized from its measured run time (first attempt 40 minutes, step 57, job 65)
- ci: a PR run builds the core and the server layer once, not three times (the staged builds were thrown away by the last one)
- A link from another program that reuses a Vault pane no longer leaves a request marked in its Requests list
- feat(srv): a per-task token ledger (db_work_spend), counted per call at transcript append for Claude, and an optional tokens tally on the Kanban card (#48385 PR 2)
- A pane can be pinned to its window: a thumbtack in the pane header, the pane menu and the command palette keep it on screen in every tab, in a band along one edge; unpinning leaves it in the tab you are on
- agentmux:// links clicked in a browser, a mail or a chat open in AgentMux on Windows and Linux
- agentmux:// links clicked in a browser, a mail or a chat open in AgentMux on macOS
- feat(srv): the token ledger counts a call by the task it names or its leader holds, keeps the rest as per-agent daily overhead, and keeps each counted call durably (#48385 PR 3a)
- Agents import: an agent saved with Agents export can be placed on this computer from the file, as a move or a copy, with its history and memory (#48546, step B)
- An agent can pin and unpin a pane with Pane pin and Pane unpin, and Pane whoami and Pane layout know a pinned pane: whoami says pinned and names the tab that is showing, layout lists the pinned panes under the window, and opening next to a pinned pane lands in the tab that is showing
- Token analysis: calls of a host Codex agent are counted per Kanban task from its session file, and a worker's call that names a task moves to it
- A deep link can name the computer its place is on (host=); AgentMux says where it is and opens nothing for another computer
- A link a person clicks that AgentMux refuses now says why, and what would work
- Typing in a pane pinned to the window stays in that pane, and the split shortcuts do nothing on a pinned pane
- A deep link to a view AgentMux Web or Mobile lacks says so and what would work; every view of this build is on the web
- Token analysis: each counted call carries what made it (the message's stamped origin, the tool whose result it follows, a compaction, a subagent)
- agentmux setup is easier to read, asks to open AgentMux in your browser, keeps secrets in the keychain by default where there is one, and offers to fix a folder another account can change; the install makes its own folder private
- Token analysis per task: the weight of each tool's answers, the waste counts (rework, CI, outside review rounds, repeated reads, compactions) and the cause of a prompt srv wrote

## 0.60.48 — 2026-11-29

- Deep links: a place link an agent writes in a reply opens that place, and shows where it really goes when its words say otherwise
- Deep links: text in AgentMux that names a place now links to it, and a check keeps new text that way
- An agent can open a background browser session on macOS too (Browser open with visible: false), as on Windows
- Dreams, the groundwork: srv keeps a record of memory-organizer passes and the file changes each one proposes (nothing runs or shows yet)
- Fix a flaky pane-select test: the guard's staged attribute changes depend on a 6 ms time budget, so the test now holds the clock
- AgentMux keeps the startup files it writes for an agent out of the commits of the git repository the agent works in
- A memory write cannot record a label only AgentMux assigns, and a start removes the old signing keys left in agents' start files
- Dreams: the Memory pane's two read commands for the record of memory-organizer passes (window only), and paging that skips none
- An agent can put a floating browser pane back in the background (Browser hide), and a background session's open, show and hide are in the Audit
- Memory has a Dreams section: a read-only list of the passes that tidy what agents remember, each opening to what it proposes per file (#48767)
- A browser pane reports the Google Chrome brand like Chrome does, and a sign-in provider's page a click opens as a tab gets a real popup window with its opener
- A burst of notification tones can no longer clip: a limiter after the master volume, at most three event tones at once, and one log line per sound naming its window
- The page logs how long each typed key takes to reach a painted frame, per surface, once a minute, and names what filled the slow ones (#48810)
- The window no longer stops for half a second or more about every 10 minutes: the idle garbage collection runs only in a minimized window, or once in a window left unused for 10 minutes (#48863)
- The typing probe times a key pressed between a frame callback and its rendering against the next frame (#48864)
- Antigravity is no longer offered as a harness: Google's terms do not allow third-party tools to use its login. Agents that used it stay, with their history, and show as unavailable and do not start.
- Saga recovery on startup: recover_saga is split into small steps, with tests for each way an unresolved saga ends
- The release tag detector also accepts the bump-form release title, so a release PR without the chore prefix is still tagged
- A window's one idle garbage collection is no longer used up when recycling is off or a dialog is open (#48865)
- The record of memory passes can be read: its tables are created in every store the server reads it through, not only the identity store
- A memory pass's proposed changes are checked before they are recorded: names, protected files, quotes that must be in the text read, and added text that looks like a command, a link, a credential or a rule that widens what an agent may do
- A memory pass's proposal that adds a command inside a shell code block now needs a person to apply it
- Vault pane route: handle_host_vault is split into one function per operation, with tests for the operations nothing covered
- The status bar's history number is now only the compacted conversation history; the other stores are listed under Not in the total
- An agent's pane open reaches only panes in its own window tab: a pane in another tab named to open beside or stack onto is not reached, and the open goes beside the agent's own pane
- The tab-switch swap log line also says how long the first frame took to arrive, and the tab-switch log reader prints it (#48725)
- A source-tree dev instance starts with notification sounds off until its own settings turn them on; the installed app is unchanged
- A check keeps places opened through the deep-link resolver: a new ad-hoc pane opener or hand-written section meta outside the framework fails it
- The Dreams section's content starts at the same inset as the other Memory sections
- Account failover stays on by default: an agent whose account is out of quota moves to another signed-in account of the same provider, as before; the setting agent:accountfailover turns it off.
- Settings opened from the status bar, a LAN peer row, a missing widget and other buttons goes through the deep-link resolver, so it reuses the Settings pane already open in the window
- Browser vault fill: handle_vault_fill is split into small steps, with tests for the page reformatting the value and for a request that names no entry or both
- Settings > Messaging now says a Discord bridge should use a plan or API key whose provider does not train on inputs.
- The Kimi sign-in guide now says a Kimi Code login is for interactive use and an API key is for unattended work.
- Connectors and Memory opened from buttons, menus and notices go through the deep-link resolver
- The perf log readers keep a long frame's last script and its forced layout when the line ends with a page-state or not-logged note (#48876)
- The synthetic typing capture script defaults to 100 keys a second
- A Vault entry a link opens keeps the pane's focus while it is marked: the Vault's filter no longer takes the caret from it
- The page keeps the last 15 seconds of what it was doing and writes one record when a stall of 250 ms or more happens
- The Vault at a section and the Audit at a section open through the deep-link resolver

## 0.60.47 — 2026-11-29

- The "Earlier conversations preserved" row label follows the theme colour, so it reads in the light theme
- The command palette opens, closes and runs a command after the frame that shows it: no forced layout in the key's task, no entry animation, and a guard with a timing line for each open
- model gateway: a refused request says whether it carried no credential, another credential, or a gateway token this srv does not hold
- Recovery after a kill between the catch-up and the deletion of a block's fallback live file does not replay the fragments already copied to the shared one
- On Linux an agent's floating pane gives the foreground back after the window manager re-asserts it, and never hands it to another watched floater
- history: the provider session files of a deleted agent are removed within the hour, not after the idle limit (behind history:sessionfilesweep, off by default)
- Windows service: agentmux service update, doctor lines, Windows Event Log entries, agentmux uninstall refusal, and install.ps1 says the update command
- history: provider session files that no segment log names are proved against the store and ended when exactly one agent's zones hold their lines (behind history:sessionfilesweep, off by default)
- The Discord bridge sends the WebSocket handshake headers, so it can connect to the Gateway; run_session is split into small handlers
- An agent can open a background browser session (Browser open with visible: false), list its browser panes, and show a session to the person
- Chrome zoom is faster with many window tabs open: the pane headers and the status bar are fitted by one frame callback after a step, and window tabs that are not shown skip layout while it steps
- Dragging a tab or a floating pane over a window: the pane tab bar flashes only when the pointer is on it, a pane body docks only through its four side guides, a floater shows the landing guides at once and turns see-through over a drop
- Windows service: a Windows-runner check that installs the service, uses it, updates it and removes it
- history: the compact-form upgrade keeps a line that is not UTF-8 as it is, cuts a very long stretch with no turn boundary where no reply is in flight, plans legacy zones in a dry run, and reports kept fragments by cause (behind history:compactmigrate, off by default)
- Windows service: it restarts when it was installed by the built-in Administrator account, and its own errors go to server.log
- The page's websocket cost lines name the 40 to 200 ms messages too: a one-minute window is written from 100 ms of handling and a slow message from 40 ms.
- A singleton tile in a fresh pane now moves the open pane here from any tab of the window, stacked or minimized too, with its state kept

## 0.60.46 — 2026-11-28

- A container agent holds its own copy of its account's sign-in, never the account's file: a refresh in one container reaches the account and the other containers' copies in the same step, and a copy the account has moved on from is replaced at once.
- A Ctrl+wheel zoom tick no longer makes the page lay out inside the wheel listener: the zoom amount is placed, and the pane's anchor put back, once at the next frame
- The toast about an agent that keeps running without a pane closes itself after 10 seconds and shows the countdown
- bind account keys to non-reusable Vault entry identities
- History: a provider session file is proved against the store, imported where it differs, and removed by session id (module only, not yet called)
- History: provider session files of ended sessions are removed by session id behind a setting that is off by default, and an archive settles a leftover live file
- The border-content perf line also reports what each mid-drag catch-up cost the page; measure only
- Tests: a connection holding only the instance key, or an agent's connection, is refused the window's input commands
- A Settings switch floats every agent browser, and Pane layout shows each docked pane's share of its tab and whether a floating pane is tacked
- Tests: the api poll concurrency test no longer depends on wall-clock time
- Browser handoff takes floating: true, which puts the pane in a window in front of the person (the page reloads there, so ask before filling anything in)
- Fix a flaky self-test: the install helper's signed-release case failed when the random temp folder name contained "api"
- history: a cut-off reply is recovered from the per-channel copy, the archive keeps a live file with its conversation, and the sweep skips a running agent
- history: new transcript data is written once, to the agent's zone; the per-channel copy and its setting are gone
- Add the history guarantee harness: a fake provider, a temporary AgentMux home and a byte scanner that prove conversation text with marker strings (tests only)
- An agent can ask the person to move or forget one pin: a card in the agent's own pane shows what is trusted now and instead, and the pin changes only for what the card shows, when the person clicks Allow
- Deep links: a link component for places in AgentMux; the voice transcription notice links to the setting that fixes it
- The Claude transcript retention AgentMux seeds is the idle limit plus 30 days once the history migration flag is on; until then it stays at 36500
- The history store's folder and every file in it are owner-only at every start: mode 0700 and 0600 on Linux and macOS, an access list of the user and the system on Windows
- A Browser pane on about:blank shows the faded AgentMux logo an empty Editor shows, and it goes when a page has loaded
- No log level carries conversation text: the per-line debug stdout logs are removed and a stranded message is logged by length only
- Exporting an agent with its history carries the history store's compact conversation, never a provider's session file
- Add the container path for ending a provider session: stage a container agent's session files out, prove and import them, then remove them in the container by session id
- A defined agent's session export, transcript endpoint and block archive read the agent's single copy of its transcript, and the block's own copy when there is none
- A pre-upgrade snapshot of a channel's store no longer includes any conversation: transcript zones are left out of the copy
- A fresh session that continues from AgentMux's record gets the tool calls and their output, shortened, within the packet's budget
- A copy of the conversation store that is removed (the rewrite a reclaim or a repair builds, the original it replaces, their logs) is first overwritten with zeros and flushed to disk; a damaged original whose rebuild read every row is erased instead of kept
- Track E specs: Status lines record the Windows readings that were taken
- history: the transcript store commits with a full fsync, every store deletes for real, the write-ahead log can be scrubbed, and the store's structure is checked at start and every half hour
- history: the compact-form upgrade's swap and per-zone reduce worker, off by default (PR 6a of #48526)
- No log carries a CLI's stderr text or an ambient reply's text: they are logged by length only
- Delete the extracted-text cache of the attachments a provider session named when that session ends
- Pane layout shows the size each docked pane is drawn at, in CSS pixels
- history: a swap leaves the readers' positions where they were: the upgrade keeps a position map, and the pane snapshot, the history record and Agents watch follow it (PR 6a part 2 of #48526)
- history: the compact-form upgrade's follow-ups: Agents watch reads one file, a preview starts no count, the byte map knows the blank lines of the copied tail (PR 6a part 3 of #48526)
- Minidumps of a wedged srv go to the user's own folder, one dump is written at a time, and dumps older than a week are deleted (newest 3 kept)
- A click on a pane's Minimize, Maximize or Close writes one click-to-paint line (action, pane kind, ms, input delay, handler time, worst frame), so a slow control says where the time was
- The border-content perf line no longer counts a body whose frame returned to its held size as behind at release (#48775)
- The tear-off gate-hold log line says it timed out from the gate's own timer, not from how long the drag was held
- A second agent asking the same pin change gets its own card in its own pane, and an agent is told a change was allowed only for exactly what it asked
- Tests: two containers of one account refreshing at once cannot overwrite each other's refresh
- On Linux, an agent's floating pane no longer keeps the foreground when it opens: the window you were typing in gets it back
- The tab-switch-dirty line counts a burst of events in full, and the swap line waits for a gate the commit raised again
- An Atlas card of a running agent without a pane lists the tasks waiting for it
- A selection drag switches at most a few outside roots per frame, not every subtree in one (#48734)
- A peer that answered with blank text keeps the host name, channel and system its older entry at the same address and port had, so a host named in a remote operation still resolves
- The srv crash monitor writes its dumps to the user's own folder, one per instance, keeps the newest 3 and deletes any older than a week
- The editor tab strip drops its edge fades when the selected tab is wider than the room between them, so its close button is not dimmed at the narrowest pane
- sync members: a lost branch's key epochs are discarded from the epoch where that branch started, so two replacements in one batch leave no stale key
- History repair: finishing an interrupted swap that erased the original no longer leaves the record naming a file that is gone
- Agent pane: the fragments of a streaming reply reach the parser in one pass when a pane was held, as positioned lines do, instead of one parse per event
- Pane layout reports no size for a pane in a hidden tab slot that the window keeps laid out
- kanban: a card quotes the operator only when their message started the turn and the task is the first filed in it; a task whose claims ran out after a pull request merged is held, not failed
- Give each history guarantee harness test its own block id so the tests no longer interfere when they share a process
- History: a session whose segment never ended (a crash or kill) is swept once idle; the agent's lease decides whether it runs
- The frame-sample log line says what the frames were sampled for (scroll, key or pointer), so scrolling and typing are counted apart; a script reads the page's perf lines per version.
- On Linux an agent's floating browser keeps the foreground for a few seconds after it opens, not only the first moments
- History: a per-channel copy of an agent's conversation is deleted once every kept line of it is in the shared store, what the store lacked put there first (behind the migration setting, off by default)
- A defined agent's transcript keeps a local fallback when the shared store refuses a write, and sends the lines it holds only locally to the shared transcript before the next append
- A blank Browser pane's backing matches an empty Editor's on macOS too
- kanban: a task parked as held after its claims ran out keeps one attempt, so it can be claimed again once the hold is lifted
- A widget pane keeps running when it is magnified or moved in the layout, instead of stopping with 'left its page'
- The perf-line counting script reads the host's JSON log records and summarizes very long logs without overflowing.
- On Linux the first agent floating pane of a session, opened with the pane pool empty, no longer takes the foreground
- history: lines recovered from a per-channel copy keep the times they were received at
- Archiving a conversation keeps the fragments of an unfinished reply a refused write left only in the block's copy, and recovery adds the block's live file only for a defined agent's stream
- history: a message recovered from a per-channel copy stays in its session, and an agent's conversation is seeded from a copy only while it has none
- A blank Browser pane restored at app start shows the logo, not the white native page: the overlay's clip is sent again when its pane registers
- A truncate checkpoint made apart waits for the background checkpoint's pass, so it runs to the end instead of stopping early
- Fix a test that failed once the free sign-up guide's check date was over 30 days old: the create-panel behaviour test now holds its clock

## 0.60.45 — 2026-11-27

- Tidy Vault imports and documentation after obsolete card removal
- history: the compact form's rules and checks as a pure module (stream fragments of a complete reply, interrupted replies, and checks L1 to L4); nothing calls it yet, and the spec lands with it
- history: new agent output holds a reply's streaming fragments in a live file, not in the transcript; a cut-off reply is kept as one interrupted line and a kill is recovered at the next start
- Windows releases keep the debug symbols (a PDB per version, never shipped), so a crash or freeze dump of the AgentMux background service shows function names
- srv no longer freezes when a message starts a stopped agent that has history: building its continuation packet waited on the message handler's lock its own thread held

## 0.60.44 — 2026-11-27

- Selecting text no longer stalls the first move of a drag: the selection guards stop restyling the whole page (the field keeps the pointer by capture, the rest of a pane drag is switched off a few roots at a time), and each drag logs its lag (#48733)
- Back and Forward now follow the whole trail: a link that opens the Kanban on a task, and a card opened or closed in it, are steps of the window's history, so the mouse side buttons walk back through them in reverse, with the card put back
- Connectors: the Anthropic API key form no longer asks for the provider, the kind or a default model
- Model gateway: every refused request and every ended token is written to the log, with its reason, agent and account
- Connectors: an API key added with Save and validate is kept as an api-key entry in the Vault, and the account row holds only its id; accounts that keep their key in the OS keychain are unchanged
- Log gateway tokens ended by renewal without exposing token values
- Keep normalized non-GitHub repository keys stable
- Dragging a pane border logs how far behind its frame each pane's content was (a [perf] border-content line); measure only
- Keep older Vault agent changes visible after entry and seen filters
- Windows: when AgentMux restarts a frozen background service, it first saves a small diagnostic dump of it so the cause of the freeze can be found

## 0.60.43 — 2026-11-26

- Desktop: a minimised window is restored, the foreground is taken more reliably, each look has a number and scale, look can zoom a region, and actions can return the fresh look
- A machine that returns under a new key or version at the same address is one peer, so a host-addressed call (a task, Global Memory sync) no longer fails with "fits more than one instance"
- A hand-off to the person in a Browser pane carries its whole reason, up to 600 characters, and refuses a longer one with the limit instead of cutting it at 300
- A Browser hand-off tells the agent which files the person attached (names only), and a file chooser the agent left waiting is let go when the pane is handed to the person
- Each window-tab switch logs a [perf] tab-switch-dirty line: what the page was busy with in the second before the click
- The three bus send routes (send, inject, broadcast) refuse a request that carries no agent token
- Each window-tab switch logs a [perf] tab-switch-swap line: the time from the click to the swap being painted, and the longest task in it
- The tab-switch-swap line marks a switch that a newer one superseded, and waits for the backend to commit a cold tab
- The status bar no longer fits its width again every second while agents play sounds
- Agent conversation: the Earlier conversations preserved row uses the history icon, not an hourglass
- Desktop: ask for several apps in one call, each its own request, with one note naming every answer
- A pane border drag's release no longer lays the whole page out again: the commit uses the container size the drag held, which took 130 to 320 ms in a window of many panes
- A border drag no longer waits for a long transcript to lay out while the pointer keeps moving: a heavy body catches up on a pause or the release only, which cost an 80 to 100 ms late frame every 2 seconds
- An agent's first browser opens in a pane of its own; its later browsers are new tabs of that pane
- The install scripts are published as agentmux-install.sh and agentmux-install.ps1 only; use agentmux.ai/install.sh

## 0.60.42 — 2026-11-25

- Vault sync: records are sealed with the layer's own seal, so a removal's re-issue at the new key epoch opens them
- Vault merge: a later edit that beats a held delete has its own tags
- A process srv starts for an agent or a pane does not inherit the container's cloud credential variables
- Buttons that start a slow action (installs, saves, decisions, updates) now lock and show a spinner while it runs
- A websocket command that is not open to every connection is called only by the AgentMux window
- Editor: tab strips measure their neighbours in the row's own pixels at any chrome zoom, and tabs with no icon keep a few letters of their label at a narrow pane, the strip scrolling before they shrink to slivers
- A files, editor, Kanban or Swarm pane takes a backdrop, like the agent pane: its washes, info and accent-fill text, file-tree text, syntax and file-icon colours follow it and read on it
- Connectors: deleting an account asks in a panel under its row instead of a pane modal, and each connector card's control is a square at its right edge
- ci: a change to a docs file a Rust test reads runs the Rust job instead of being treated as documentation-only
- A container agent's pane never starts its CLI on this computer through an ACP, MSP or app-server controller; the CLI installer's npm runs in its install folder; and a probe of a catalog MCP server that runs only in containers says so instead of starting it on this computer.
- Atlas: each agent's node lists its Kanban tasks as links, held ones first, then those waiting for it
- A quiet note about an agent on another machine keeps the agent's whole name, up to 64 characters
- docs(skills): ui-confirm-panels says pane modals are decided one at a time, not banned
- Vault: Import, Export and the note on what may ask you are buttons in the Vault's body, not in the pane's tab
- Editor tab strip: the selected tab with no icon keeps a few letters of its name next to its close button at a very narrow pane
- Pane tab strip: the selected tab keeps its buttons and the start of its title; the other tabs give up width before it does
- A floating window closes itself after its pane is docked back, even if the window's own update fails, instead of staying open and black
- Clicking a widget whose view already has a block in the tab but no pane now opens a pane at once, the notice for a slow tab says what to do, and the layout doctor closes such a stray block of a management view
- An agent pane going away no longer throws inside the framework while it saves its scroll place, which could leave other updates undone
- Pane tabs show only their icon, title and close: the pane's own buttons are rows of its right-click menu, and an agent's tab has an immediate card
- Atlas: a node's last task line keeps a little room above the node's bottom border
- A floating window closes at once after its pane is docked back even when the redock's reply arrives before the tab update, by reading the tab again from the backend (#48685)
- Desktop: a drag action, so an agent can wire ports, move faders and work a canvas
- A headless srv keeps browser sign-ins across a restart: digests only, owner-only file, refused and cleared when it cannot be trusted; sign out of every browser from the page
- A widget click on a view whose block is still being placed waits for its pane instead of opening a second one
- UI check rule 18 (discarded button clicks): skips commented-out code and counts handlers with typed parameters
- i18n: the Seat panel and roster import, the My agents row panel, the Swarm fleet toolbar and stopped agents, and the transcript's inline rows read from the dictionary (batch 8, #21624)
- An MCP server records who added and last changed it, and a binding records who bound it and when; Connectors shows them
- A replaced stray block shows no failure notice when a widget is clicked
- A widget pane takes a backdrop: the theme variables a widget gets come from its pane, with three more (--am-surface-raised, --am-fg-faint, --am-info), and are sent again when the backdrop changes
- The layout doctor puts a management view's block that is in no pane back in a pane, instead of closing it
- An agent that closes a browser tab or a pane through Stop pane or Browser close now closes only the tab it names; the pane's other tabs stay, and the pane closes with it only when it was the last one
- A call to the host's credential or registration service that is refused or fails is recorded in the audit log
- A pane drop no longer measures the layout's container again after its own writes
- The service route refuses to delete or clear the session history and to define an agent
- Tear-off on Windows: the pane's picture is cut out of the window's picture in the host, so the page no longer decodes and re-encodes it
- On macOS a new browser pane's page is first laid out at the pane's own width, not at twice it
- i18n: the attachment tray, the composer strip, the agent's question panel, the History navigator and the browser download strip read from the dictionary (batch 9, #21624)
- A harness the person installed themselves (install kind path) with a bare command such as demo-acp now launches: its command is resolved to the absolute path it has on PATH when it is registered
- The Swarm view reads its tracked blocks once per 150 ms window of process and registration events, not once per event (#48684)
- docs(skills): ui-confirm-panels points at the reusable inline confirm panel (ConfirmPanel) for the next confirm or conversion
- A measuring setting, off by default, names the code that makes the page lay out while a websocket message is handled (#48684)
- The start file written for an agent's MCP server holds references, not values.
- Sync members: a fork further back than the head settles after one branch was extended
- i18n: the Audit pane, Memory pane, memory confirms and the restart-to-update popover read their text from the dictionary
- A pane with a backdrop: the selected tab stands off the header (a hairline edge when its label leaves no room), the + hover shows on dark backdrops, an agent-coloured focus ring reads on the pane, selected Files rows keep their grey cells readable, and code colours keep a margin under the editor's active line
- i18n: the image viewer, system overview, jekt needs-you card, message image preview, browser navigation and agent launch cost read their text from the dictionary
- Command palette: an agent's row wears its provider's logo instead of a text glyph that read as an X; Redock has its own icon
- Vault: an agent's adds and edits (import, batch, capture, machine-copy changes) ask nobody; the history line is the record, with a per-agent pace and an unseen mark on values an agent had the Vault read
- An agent that opens a pane (Pane open, Browser open, Widget open, the Editor) and names no place now gets a new tab in its own pane group, not a split
- Each agent's signing keys are issued again once at upgrade, and its MCP server asks srv for them again after a rejected signature. After this update each agent's signing keys are new; a peer that shows an agent as not bound moves its pin in the pins screen.
- Vault: an agent sets a login's site, realm and proxy on a login it made and proposes it on any other; the details an edit replaced are kept 7 days
- Vault: a strip of changes by agents (Review, Undo, Seen, Accept, Dismiss), a mark on changed entries and a line on a use card for a value or place an agent set
- Tear-off on Windows: a dev-only measurement of a native copy of the window, for a faster picture at the press
- A pane's drag ghost is made when the pointer rests on its header, not anywhere on the pane
- Tear-off on Windows: a pane's picture is the host's own copy of the window (about 15 ms, the page's frames not held) instead of the page's screenshot, so a click on a pane's header costs nothing and a drag starts at once; browser panes and a tab dragged alone keep their path
- Vault: the batch and link question cards, which nothing asks any more, are removed (4 of 4, #48657)
- The agent pane's hover panel keeps the scroll wheel when it can scroll: the transcript behind it no longer moves, so the row stays under the pointer and the panel stays open
- Dragging a pane border follows the pointer: the panes' bodies catch up one at a time in spare frames and when the pointer pauses, the browser pane's position poll waits, and each drag logs how far the border lagged (#48711)
- A right-click on a document tab shows only the tab's own menu, ending at Close to the Right
- Two srv tests no longer depend on running in a process of their own, so the nightly's single-process cargo test passes again
- Update dompurify (used by Mermaid diagrams) from 3.4.17 to 3.5.0
- Provider CLI pins move to the 2026-11-24 drift report: Gemini 0.71.1, Qwen 0.28.4, OpenClaw 2026.11.10, Copilot 1.0.115, Pi ACP 0.0.35, Kilo 7.8.32, Cline 3.0.75, OpenCode 1.19.6, Goose 1.60.2, Grok 1.0.92, DSH 0.2.2-rc.5, Crush 0.102.0, and Node 24.22.3; Claude, Codex and Muse stay at their pins
- PRs that change a srv crate also run the srv tests in one process, so a test that only passes in a fresh process fails on the PR, not in the nightly
- Dragging a pane border: a transcript catches up only when the pointer pauses or every 2 s, and the pane tab strip measures once at the end of the drag, so fewer frames draw the border late (#48711)

## 0.60.41 — 2026-11-24

- A file a message names becomes a link in the agent pane when it is in the agent's own folders: srv checks it read-only and rate-limited, a missing or outside file is a muted word with the reason, and a click opens it as the agent's folders allow (#48249)
- Restart resume no longer starts a host agent that shares a folder with a container agent until the person has gone ahead
- A host agent in a folder a container agent can write is given fixed values for the git settings that name a program (fsmonitor, pagers, ask-pass, ssh command, editors, signing programs, ext remotes, credential helper, proxy command)
- Vault sync: a record from another machine is taken into the Vault, a conflict keeps both values, and a delete or a later change settles the same on every machine
- Vault sync: a Vault's collection tells entries, activity lines and site grants apart, and takes another machine's activity lines
- Vault sync: an entry is one record whichever link ids it has, and a machine follows the record with the smaller id
- Vault sync: a machine's activity lines and site grants are written into the Vault's records
- Vault sync: a site grant from another machine is made here, and a revoke ends it
- Drone: a drone is refused when it is turned on if outside text reaches a write with no Approval on the way (the Rule of Two); saving a drone's graph is checked the same way for every job that is on and runs it
- Drone: turning on a drone job that changes things outside AgentMux or sends a Vault credential, or runs an agent on text from outside, asks you first, listing what it will do
- An agent's pane.open for Reviews on a window that already has a Kanban applies the open-pull-requests filter and the task to show (#48505)
- A leader or filer that sent an urgent message naming a task is told when the agent has gone quiet without answering it; only the sender, recipient, task numbers and time are kept, and only for a proven sender (#48288 phase 3b)
- Files: copying, cutting, trashing or dragging a folder together with the rows opened inside it takes the folder alone; middle-click on a nested folder opens that folder; a folder watch asked before the pane moved elsewhere no longer takes the place of a same-named folder's
- A wide History search answers inside its time limit with what it has: complete is false, time_limit says why, and a hint says how to narrow, instead of a timeout (#48607)
- Dragging over the Atlas map no longer restyles the whole window at the first move
- Sync: a write held as void under a removal that lost its fork is applied, and a void record dated far ahead is refused without moving the clock
- fix(statusbar): the update and restart controls and the hosted workspace stop panel take input from the person only
- A numbered agent name stays one link when a task or pull request has the same number, and a several-word name with a number no agent has is not linked as the plain name
- A browser pane takes Ctrl+T (Cmd+T) for a new tab and Ctrl+W (Cmd+W) to close its tab
- The command palette is more compact, with 24 px rows and 16 visible, and an agent's row is marked in the agent's colour
- fix: a Stop, replacement or pane close during an eager resume's credential gate cancels the resume instead of starting a child nobody can reach
- The quiet-agent watch does not nudge an agent that waits on its own background command, names that command in its note, tells a leader once for each quiet, and stops for an agent holding on purpose while quota mode is tight (#48605, #48606)
- ci: a merge queue entry that changes only documentation or frontend files no Rust crate reads skips the Rust job
- Ctrl+F (Cmd+F) in a browser pane opens a find bar that searches the page and shows the match count
- A pane with a backdrop keeps the attention magenta on its own hue: the filled attention button and the Swarm's needs-you stage no longer paint the window theme's colours there
- fix(editor): the note that shows more of a cut line shows the link hand
- Pressing a pane header's button (minimize, close, menu) is no longer treated as the start of a pane drag, so the drag-preview picture is not started for it (#48231)
- Editor: the tab strip counts the file tree toggle beside it when it decides how much room its tabs have, so tabs give up their labels in time
- An installed or portable build no longer writes its instance key or host token to disk, and the browser approval banner is person-only
- Text selected inside a pane starts at once in a busy window
- fix: an eager resume refused by the credential gate no longer lets its stop cancel the next message's own spawn
- A bare name that is also a web site, such as one ending in rs or sh, links to the site when the agent has no such file, instead of being shown as a missing file
- A splitter drag that starts while hidden tabs are catching up pauses the catch-up instead of emptying its queue
- Tower's Panes, Agents and Memory views, the pinned senders, outdated agent ids, Global Memory and Widgets settings read their words from the language files
- The agent pane's working-status text, spinner and progress bar keep the pane's identity colour but take the lightness that reads on a pane's backdrop, so they are no longer faint on a white or light backdrop
- A Reviews pin that became the Kanban keeps opening it on open pull requests after the bar's pins are saved again
- Open with default app in the Files pane asks first for programs and scripts, and names the container agent whose folder holds the file
- The find bar in a browser pane shows over the page on macOS and Linux too
- Files: a filter that matches nothing offers Clear filter, so a filter whose box is hidden can still be cleared (also in the columns view)
- A headless sign-in confirm is taken only from a process found outside every agent's tree; an unknown peer or a proxied one is refused
- A word that ends like a source file and a country, such as parser.rs, is plain text when the agent has no such file, instead of a link to a site; well-known sites and www. names still link
- A lead on another machine is now told, over the LAN, when an agent that owes it work has gone quiet
- Drone: a verify-release template, a job that checks a release and asks before it posts
- CI: the Linux dependency install finishes an interrupted dpkg before a retry and the queue's budget allows a third attempt; the container image build retries once when it fails on the base pull. Report: docs/reports/REPORT_CI_QUEUE_AND_RELEASE_TIME_2026_11_24.md
- ci: the merge queue no longer builds the core crate's test harness twice
- A pane with a backdrop has a header and tab pills that match it: the header takes the backdrop's surface and text, and a pill keeps its identity hue with a fill fitted so its label reads on the pane's side
- The git settings given to a host agent's pane keep every GIT_CONFIG entry the environment already carries, even with a hundred or more, and still add each of their own
- The block stats badge, Typed history, Help tips, attachment preview, session stats and skill import read their words from the language files
- CI: vitest runs in four shards instead of two on pull requests and in the merge queue
- An agent's connection creates and deletes sub-blocks only under its own pane, and no longer writes a tab, window or workspace's meta
- UI check: a Button whose onClick throws its promise away (void) no longer passes unnoticed; the count may not go up
- agent.send, which puts text into an agent's input as the person's own turn, is sent only by the AgentMux window
- The job editor and update diff, PDF viewer, inline media notes, instance panel, token usage popover and LAN peer rows read their text from the language files
- Dragging a text selection out of a pane over a field or handle no longer makes it leap back over other panes
- Drone: an Agent block starts its CLI with only the tools it is allowed: reading tools and no MCP servers, plus exactly its allow_commands lines
- The Messages panel, memory history, hex viewer, file info card, agent install step and skill script review read their text from the language files
- Files: the buttons in a notice (Clear filter, Try again) work with Enter and Space, and a found row keeps room for its folder at a narrow pane
- Docs check: an exception for a doc matches whole path parts (memory.md no longer excuses agent-memory.md), and an invalid regular expression in the deny file names its line
- A picker card's Click to install ribbon no longer sits over the caption line at any pane width
- A hyphenated bare name such as my-script.sh with no file is plain text like the other bare names, and a file made after the first check becomes a link on a later hover without a reload

## 0.60.40 — 2026-11-24

- The job editor can set a job to run a drone, from the Jobs tab
- A container agent can start a fresh session (Agents fresh, and a model change with fresh), as a host agent does
- Screen mode: frames come at the steady rate while a page animates (the gap runs from the start of the last frame), and an address interrupted by a new window is not submitted
- Screen mode: the browser's whole process group is ended with its pane, and a new first pane waits for the old browser to be gone before the one-browser check
- The sync layer keeps a collection's membership chain in the store, checked again when it is read back, so a restart forgets no member, removal or unsettled fork
- Screen mode: tests that a paste from the person's clipboard reaches the page exactly (the pane's paste event, and a real run into a text box)
- The sync layer's requests and answers have a JSON form, with a record's body as base64, for the transport that carries them
- Screen mode: a paste from the person is exact (any text, fast) through the remote screen's clipboard, and what they copy in the remote browser (Ctrl+C or Ctrl+X) is brought to their own clipboard
- A machine answers sync.hello, sync.pull, sync.push and sync.members for a collection's members, while its install holds the computer's sync lock
- docs(security): SECURITY.md says to report a vulnerability through GitHub's private vulnerability reporting
- CI checks Cargo.lock and package-lock.json against published advisories on pull requests that change dependencies and nightly; known advisories fixed or ignored with a review date
- Addresses that carry a blob: address inside another blob: address have no origin and are not allowed, wherever AgentMux decides from an address's origin
- fix(update): the Linux package helper holds a release to its signed upgrade floor itself
- A host agent opened from My Agents, the Swarm, the palette, a layout restore or an import in a folder a container agent can write is held until the person has gone ahead, and its pane asks them in place
- Agents can open a pane as a floating window with a size and a place: Browser open and Pane open take floating, width, height, spot, x and y, answer where it went (placed), keep the user's focus, and are limited to four floating panes each
- Vault: a Vault's entries are written into the sync layer's log as sealed records, one per entry, only when they change
- A file sent with a message is held to its delivery tier's size limit on receipt and send, and a file from a sender that is not verified is stored unread and only derived when opened
- The sync layer keeps a collection's keys per key epoch and hands them to another member sealed to its box key; a removal makes the next key before it is signed, and sync.join and sync.keys are answered
- An agent that is refused for a host agent sharing a folder with a container agent can ask the person to go ahead: the ask is a card in its pane, answered with one click
- Screen mode: an opt-in image build (SCREEN_BROWSER=1) with the virtual screen, window manager, Google Chrome and the browser's policy
- A host agent's go-ahead for a shared folder is recorded in the audit log, and a kept choice with no record no longer counts
- The Editor gives a language server a Windows network path as a proper file address, and no longer shows a document that is not a file as a crash
- agentmux-mcp doctor hands the shell prefix the command line the way the CLI joins it, with an unsafe word in single quotes
- The service route's stop countdowns follow the same who-may-stop-whom as Stop agents (an agent token is required), join one countdown per agent, and are limited per agent
- The service route's stop answer says a countdown is open and nothing is stopped yet, and an agent that asked is told how the request ended
- The service route's shutdown preview answers an agent's token only for its own pane
- A video or audio player in a reply, the lightbox and the media viewer no longer offers the native Download and cast entries, which did nothing in the app's own windows (#48541)
- Pane border drag: the pane's body repaints while the border is dragged, browser panes included, and a press no longer waits on a page layout
- Pane resize, move and place: an agent sets the size and place of a floating pane it opened, and Pane layout reports each floater's rect
- Large text viewer: turning Match case or Regular expression on or off with a text typed searches again at once
- A custom harness manifest and a runtime layer of the provider registry: srv can read and validate harness.json and register a custom ACP harness. Nothing registers one yet (BYO harness steps A and B).
- Browser pane request banner (agent asks, page dialogs, auto-approve) text moves into the translation dictionary
- Long-lived secrets srv keeps (keychain entries, the cloud sign-in, relay credentials, bridge tokens, keys written in an agent's environment) are withheld from transcripts and the paired-device feed
- Browser pane driven-by strip, auto-approve confirmation and action log text moves into the translation dictionary
- Large text viewer: a Follow button keeps the last line of a growing log on screen
- Memory skill manager (list, details, import check, create form) text moves into the translation dictionary
- Vault sync: a record from another machine is taken into the Vault, a conflict keeps both values, and a delete or a later change settles the same on every machine
- The build-slot shims let a call that only asks a tool to describe itself (--version, --help) skip the queue
- The sync layer can run a round with one peer: it learns the membership changes each side lacks, takes missing keys, pulls and pushes records in batches, and a machine that was removed learns who removed it
- Hidden tabs of a pane also skip layout while a splitter is dragged, and catch up one by one afterwards, so a drag no longer slows down with the number of tabs
- A leader gets one note listing every agent of its that needs a look, and an agent that has gone quiet shows a quiet time in the agent facts
- feat(files): pinned folders and recent folders in the Files pane's Places, with Pin to Places in the folder menus
- The Audit pane now holds History's views as sections (Events, Conversations, Typed, Storage); a section loads when first shown, and the chosen one is remembered per pane
- Large text viewer: click the note on a cut line to show more of it
- feat(files): Undo for a move in the Files pane, when the move is certain to have put each item at its own name in the destination
- Editor: a small file whose first line is too wide for the text editor opens in the Large text viewer
- An agent that has gone quiet shows "quiet 22 min" on its Swarm row and on its claimed Kanban card
- Vault sync: a Vault's collection tells entries, activity lines and site grants apart, and takes another machine's activity lines
- An agent's limit failure no longer reads as an unknown error: the cause Claude Code writes in its own message is read when the turn's result frame names none, so the card carries the limit and its reset and clears once the reset has passed.
- The History pane is gone: its views are the Audit pane's Conversations, Typed and Storage sections, and a saved History pane, pin, widget entry, layout file or agentmux://history link opens Audit on Conversations
- Agent picker: the captions of the first-class harness cards say how each is billed: on your plan for Claude, Codex and Copilot, how it signs in for Grok and Muse, and that the key is the bill for Gemini, Kimi and Qwen
- A click refused because a cover nobody can see (opacity 0, hidden, an inactive tab panel) holds the point now says so and names the keyboard way; a not-visible refusal says why
- Kanban task drawer (facts, actions, move, history) text moves into the translation dictionary
- An approved Submit is no longer refused because a hidden anti-forgery token or timestamp the page rewrites changed; a refusal after approval names what changed
- An agent's window commands (pane meta, controller restart, stop, container pre-start) act only on the pane that agent runs, and say what to do instead when refused
- feat(files): a tree view in the Files pane: folders open in place, with Right and Left to open, close and step through them
- Machines that share a collection on the LAN now sync it: a loop plans a round with each member it can see when something changed, and each round lends the store one step at a time
- Vault sync: an entry is one record whichever link ids it has, and a machine follows the record with the smaller id
- A test of the transcript viewer's attribution of a container's lines gives the same answer in a one-process test run as alone (test only).
- Pane tabs that run out of room shrink in steps: labels are clipped, then dropped from tabs that are not selected, then icon only, before the header scrolls
- The streamed browser's pane releases the pages it claimed when it is dropped, not only when it finishes
- Tower view (machine picker, headline, pairing, process lists and filters) text moves into the translation dictionary
- Pane dock and float: an agent docks a floating pane it opened into its own tab, or floats a docked one into a window of its own
- A chord's kept second key no longer swallows the typed character when its release went to another pane
- Four srv-core tests (a container's copy of a sign-in, a device token's withholding, a slow container start, a handle-leak count) no longer depend on what other tests running beside them do (tests only).
- Vault use question: its title, notes and buttons come from the language dictionary
- A card's description no longer contradicts its Free tag: Gemini CLI says a free AI Studio key works and Grok Build says it is free to try (#25060)
- Two more srv-core tests (an agent's lease, a staged Vault import) no longer depend on what other tests running beside them do; in a test run the staged-import table holds more than the four a person gets (tests only).
- The README describes the Audit pane's four sections (Events, Conversations, Typed, Storage) and no longer lists History as a pane
- A sync round writes again, at the new key epoch, what a removal cut off, so the other members get it
- Editor: a CSV or TSV file can be shown as a table
- CI: the branch-changes test no longer fails on a PR whose base is not main
- Container AWS: a grant may take one session tag from the caller, with a prefix and characters the grant fixes
- On Windows, dragging a file row from the Files pane to Explorer, the desktop or another app hands over the real file
- Job editor fields: their labels and help come from the language dictionary
- A runtime stall line says what the machine and srv were doing: CPU shares, srv's reads and writes, memory load (Windows)
- Agent picker: a Preview harness's card has room for its Preview tag beside Free and Local, so it is no longer folded into +1.
- Vault import dialog: its labels and help come from the language dictionary
- Vault export dialog: its labels and help come from the language dictionary
- Settings → Advanced has a Conversation history row that opens the Audit pane on Storage, and Settings search finds it
- A pull request the Kanban cannot follow (a private repository) now has a Connect GitHub button in the task drawer that opens the Accounts pane
- Job dry run, cloud reporters, the Vault entry form and entry list: their labels and help come from the language dictionary
- The palette's Find in conversation row shows the key of Find in pane
- A repository on a host other than GitHub is no longer read as the GitHub repository of the same name: the Kanban never looks up its pull request numbers on GitHub
- Atlas: the host rings of two adjacent container agents no longer meet (a container's ring is 1 px wide)
- refactor(files): the tree rows model and the tree key map move to app/fs/tree, shared by the Editor's tree and the Files tree view; no change in behaviour
- An agent fires a drone it made or was given at once; any other drone asks the person first, with a countdown they can stop (drones that existed before take the countdown)
- A narrow pane's header keeps the agent's Messages and the terminal's Start and Restart reachable
- A person, or the agent that made a drone, can give it to other agents from the Drone pane, so they fire it at once
- The AgentMux menu and the header's right-click menu take the name, key and action of New Tab, New Window, Command Palette and Reload Window from the command registry (#47900)
- The Drone canvas has a Once block: do this once for a key; the first run goes on, a later run with the same key takes the other branch
- feat(files): find by name in the folder shown and the folders under it, from the filter box, best match first
- Hints for Enter, Shift+Enter, F2, F3, F5 and Esc in search bars, close buttons and the PDF viewer are written from the key formatter, and a check keeps them from being typed by hand (#47900)
- The palette's Close Tab and Close Pane run what their keys run, so Close Tab asks for confirmation as the key and the tab's X do (#47900)
- The palette's Split Right, Split Down, Next Tab and Previous Tab run what their keys run (#47900)
- The palette's Toggle Magnify runs what its key runs (#47900)
- Every menu's rows share one set of metrics: the context menus of Files, Remotes and the Editor now have the same row height, text size and padding as the other menus
- On a light theme, mermaid diagrams and Read, Edit and Files previews use the light colours instead of the dark theme's near-white ones
- AgentMux Web shows how long is left before a hosted workspace stops, and why, in the status bar
- Drone: an Approval block stops a run until the person says yes or no on a card that marks outside text; only the person's own window can answer, and silence rejects
- The agent pane's line count no longer holds a runtime worker while the stores are busy: it is answered on the blocking pool.
- AgentMux Web's stop chip opens a panel with Keep running and Stop now
- Swarm, Toolchain, CLI disk space, bundle form and agent history views read their words from the language dictionary
- Browser close's answer says the pane closed and that its user was given a few seconds to keep it, instead of a sentence that reads like an error
- Browser wait takes snapshot: true: it waits, then reads the page in the same answer
- MCP server detail, jobs manager and Atlas views read their words from the language dictionary
- A Reviews pin kept from before opens the Kanban on the cards with open pull requests, also when a Kanban is already open (#48506)
- A wait or a hold of 250 ms or more on the object store's lock is logged with where it was taken, so a store that stalls srv can be read from the log.
- An agent pane whose transcript's line count has stood still asks srv for it less often, back to every five seconds when it moves.
- A stored sync collection whose entries are all gone but whose head row remains is reported as altered when every stored chain is read, instead of being left out.
- A waiting status line with until_minutes and a leader's Agents mute_quiet stop the quiet watch for a stated time (#48288)
- Backend status, Remotes and App-skill views read their words from the language dictionary
- Browser open says when the agent already has a pane on that site, with its id
- The warning for a read of a closed Show or Match now carries the reader's stack in its text, and a pane's unseen-turns dot no longer reads its Show through an accessor.
- Copying out of the remote browser in screen mode writes through the app's clipboard, so it works in the desktop app
- In screen mode on a Mac, Cmd+C, X, A, Z, F, L and R reach the remote browser as its Ctrl shortcuts, and Cmd+C and Cmd+X copy out
- feat(files): the Files pane can show a folder as columns: choosing a folder lists it in the next column, with Right and Left to step between them
- Two windows becoming ready at the same moment can no longer end up bound to the same native window handle (Windows)
- The agent decision panel reads its words from the language dictionary
- A Reviews pane saved before it became the Kanban counts as the window's Kanban, so opening the Kanban or Reviews brings it back instead of making a second one (#48512)
- A sync membership change moves the key epoch and the stored chain in one store write, and leaves both as they were when the write fails.
- The View panel's hover tips now sit beside the panel, level with the control, so they no longer cover the rows above
- The local sign-in page starts again when a new code arrives in the same tab, and takes a pasted code; agentmux open also prints the short address and the code on their own lines
- In screen mode, keys still held when the stage loses focus are released, so a Control pressed there no longer turns later typing into shortcuts
- Bundle import preview, session notices and the keyboard shortcut recorder read their words from the language dictionary
- A message from a sender AgentMux cannot show as an agent keeps the name it claimed in the stored origin, marked with ?, and the agent pane and side question show it as a claim, not a proven sender (#48369)
- A sync push is refused for the lock and membership before the collection's kind is looked at, so a caller that fails them learns nothing about the collection.
- Ctrl+Wheel over a floating pane zooms it again
- Pressing Connect on a connected connector card opens its Connect section above its accounts, the Connect button is larger, and the in-app sign-in has padding
- The command palette opens faster: it builds its first rows at once and the rest, with the cut-label check, after the first frame is drawn
- A card's pull request flow keeps its notices: a new link takes the repository id srv already knows, and learning an id replays the notices left unplaced for want of it (#48490, #48491)
- fix(editor): a wide-first-line file that changes on disk stays in the Large text viewer
- test: the resume-from-session argv tests wait for the stub to write its file instead of a fixed 10 s
- The palette's New Tab and New Window run what their keys run: one implementation each (#47900)
- An agent's name in a message is linked whole and longest first: a numbered name such as one ending in a number sign and a digit links to that agent, never to the plain name, and a name two agents share is not linked

## 0.60.39 — 2026-11-22

- docs check: a denied term can be a regular expression, and one doc can keep a denied term with a stated reason
- Every button gives pressed feedback at once, and a button whose click handler returns a promise locks and shows a spinner while it runs
- A selection that starts in a pane stays in that pane: drags, Shift+click, Shift+arrows and Select all
- A leader is told when an agent that owes it work goes quiet; the note at every silent turn end is gone
- fix(startup): the splash says it is connecting when a start waits more than three seconds, and the new-agent panel keeps its install progress in view in a small pane
- Deep links: one registry of every place AgentMux can open, with a parser on each side that reads agentmux:// links the same way (no visible change yet)
- scripts/preflight.mjs runs every pre-push gate in one command, and the docs gates answer the same before and after the commit
- A pane type's own header buttons (the agent pane's Find and Messages, the terminal's Start and Restart, the Vault's Import, Export and Info) are drawn inside the selected tab, right of its name, and leave when another tab is selected
- A headless sign-in's confirm is refused when it comes from inside an agent's process tree, and each confirm is recorded in agentmux status
- The Large text viewer's find can ignore case and take a regular expression (UTF-8 files)
- The Drone pane has a New from a template panel: approve a Drone template, set its settings, and a drone made from it opens on the canvas
- agentmux doctor takes --port, to check the port you mean to run on
- Atlas: a line that passes behind a card shows through it as a faint stroke, so its two ends can be followed in a big fleet
- A template's approval prompt in the Jobs pane is the person's own answer: the UI tool's click and key paths refuse it
- Mark the Tower pairing control and the Swarm broadcast control as the person's own, so an agent's UI tool leaves them alone
- A host agent opened in a folder a container agent can write asks the person first, and an API call to do the same is refused
- fix(editor): Close Others and Close to the Right ask about every tab with unsaved changes first, and close nothing if any is refused
- Palette: a failed first load is retried by the next press, and rows that join the list while it is open are built
- A resized browser pane that is closing, or has no zoom, no longer logs a warning about its zoom
- Open here no longer leaves the red "already open in another pane" line at the top of the new pane: srv leaves that one expected refusal out of the pane's history
- Open here: closing the pane the agent moved out of no longer says the agent keeps running without a pane
- A token srv hands an agent that is renewed, or a sign-in's access token that is refreshed, no longer stops the old one being hidden from transcripts before it expires
- fix(startup): a pre-warmed window never gets the splash's connecting line, from its first load
- fix(editor): the file tree keeps the row under the pointer within half a pixel through a run of zoom steps, where each step used to leave its own leftover
- In the Jobs pane's New job list a Drone template makes a drone: it asks for its name and settings and opens the new drone, instead of offering Clone to a job
- Deep links: the app opens a link's place in the right pane, beside an agent's conversation without taking focus
- A singleton tile in a fresh pane moves the open pane of that view into this pane when it is in this tab, instead of bringing it back where it is
- Browser: a page address that carries a sign-in redirect's state, nonce, code or token is shown to the agent as its host and path only
- Post refusals fold look-alike characters, read a value first and say how to post anyway; the Vault activity log writes an agent as agent:<id>; a reserved sender name from the LAN or WAN without the relay's signature is shown as ?name (#48326)
- Dragging a pane border now moves the border and pane frames at once and lays the pane's content out once on release, instead of on every move
- Kanban: unlink a pull request from a task, add one by name, and list pull requests not matched to any task, from the board menu
- Vault: a backed entry reads its value from AWS Secrets Manager at each use and keeps no copy; identity accounts can name a Secrets Manager secret too
- The sync layer's core: a signed change log of versioned records that a collection's copies on several machines converge on (nothing is sent yet)
- The New Agent picker lists the Preview agent CLIs in one collapsed section under the first-class ones, each marked Preview
- An agent out of quota is not given relay notices: they stay at the relay unclaimed, and it is told once when it can work
- An agent can replace another agent's identity token (Agents rotate_token): the old token stops working at once and the agent restarts with the new one
- Two core tests that set the data folder no longer fail beside tests that set the root folder
- Object updates that arrive as events are applied at the next frame in one reactive flush, in slices, so a burst no longer blocks the page
- The sign-in values of Codex, Grok and Muse that srv reads from their files are hidden from transcripts
- Deep links: an agent opens a place with MuxAPI's Pane open and a link, through srv's guard
- A replaced refresh token or API key in a sign-in file stays hidden from transcripts, and a deleted account's sign-in values are released
- Vault pane: an entry backed by AWS Secrets Manager is marked as managed there, readable outside the Vault, and keeps its mark when saved
- Atlas: no box per host; each node says its host and wears a ring in the host's colour, with a legend for two hosts or more
- Deep links: a UI window capture of an AgentMux window blacks out its Vault, Audit, Memory and personal-browser panes and the panels that show them, read from the same instant as the frame; a container agent is told what to use instead
- Vault: a synced record is sealed with the Vault's collection key for its Vault, record, version and key epoch, so nothing readable leaves the machine
- Remove the account usage strip from the top of the Swarm; on the account's panel, show the date of a reset more than a day away, name the model-specific weekly window plainly, never cut a window name with an ellipsis, and say where the numbers come from and how old they are
- The Preview agent CLIs section in the New Agent picker stays closed once closed with a chip filter on
- A sign-in value the CLI refreshes is hidden from transcripts within moments of the write, not at the next account tick
- The Swarm's top is the Filter, a plain Broadcast input (Enter sends) and the selection's row with Stop and Mode; the Supervisor's switch and settings move to a Supervisor section of the Settings pane; the mode menu shows each mode's explanation on a wrapped line and opens the Supervisor settings; agent icons show when the Supervisor is switched off
- Fix a flaky layout test of the My Agents tiles: its fixture read the clock once per row, so a millisecond tick reordered the rows and measured another layout
- Vault: the rules for a synced record that arrives from another machine: two changes made apart are both kept and the later is current, a delete never beats an edit it did not see, a rotation in progress is not overwritten, 90-day tombstones, activity lines and site grants as records, and a sign-in's browser profile carried by name.
- A sign-in value a container's CLI refreshes into its staged copy is hidden from transcripts within moments of the write
- The registry of values hidden from transcripts is bounded and never turns hiding off: an oversized value is refused, and a matcher that cannot be built falls back to an exact search or hides whole lines
- Deep links: each Vault entry has an opaque link id, so a link to an entry says nothing about it; the Vault pane and an agent's Vault list carry it, and opening such a link shows the entry
- Vault: an entry's link ids travel in its synced body, so a link made on one machine of a shared Vault opens the entry on the others; two ids given before syncing are both kept, and an id is never reassigned or reused.
- Transcript withhold: the matcher is rebuilt off the registry's lock; values registered meanwhile are withheld at once
- Transcript withhold: an owner holds a bounded number of values with an expiry, and an expiry far beyond a token's life is not trusted
- A forwarded Swarm broadcast is confirmed only by an AgentMux instance, not by a process inside an agent's process tree; if the instance cannot be identified the forward arrives as an ordinary message and the audit says so
- Transcript withhold: an owner's expiring values and its release are matched by the exact owner, not by name prefix
- Browser pane: a screen mode where the browser is an ordinary Chrome on a virtual screen and the pane's mouse and keyboard reach it as a person's would (off unless enabled; a prototype)
- The While you were away line above the agent composer hides itself after 10 seconds and shows the seconds left
- Sysinfo Everything: the four summary tiles go from one row of four straight to two by two as the pane narrows, with no three-and-one step
- Status bar: the UI busy pill is gone; the Graphics item turns red while this window's page is busy (the panel keeps the figure)
- Browser pane screen mode: a new window is noticed, typing is held for half a second after one opens, and the pane asks for the mode with ?screen=1
- GPU panel: a virtual display adapter is no longer listed as a second GPU
- An agent's id that is only another word no longer links that word as the agent: Pulse is plain text and Pulp links (#48391)
- The sync layer's records name the version they replaced, a conflict says which side is current, and a member that missed an epoch's last record can still catch up
- Zooming the title bar, status bar or a pane header is about twice as fast on a crowded window: steps in one frame are applied together, the zoom indicator no longer forces a full layout first, and tabs with no minimized pane skip a layout pass
- A Swarm broadcast sent from a window with no agent running is also confirmed by its instance, so it reaches agents on other channels as the person's words
- Vault: a shared Vault's link-id aliases and retired ids, and the activity lines other machines made, are kept in the store: a link made on another machine opens the entry, an id names one entry, and a removed entry's ids are not reused.
- OS notifications no longer show a stale summary line: the line under the agent's name is its own status line when recent, else the task it holds, else none
- The Kanban's tasks are written into the sync layer's change log, one record per field, when a capture runs (nothing is sent)
- The Vault list reads properly at every width: the label keeps its room, the id is one line, agent chips stay whole, and a row changes layout instead of squeezing (#48403)
- The Kanban's pull request intake reads the relay's own field names for a pull request event
- Vault: the Vault's merge rule is now an adapter of the sync layer: an edit on top of what the other machine holds is applied, changes or deletes made apart keep both with the later one current on every machine, and a rotation in progress is not overwritten.
- feat(headless): agentmux service install, uninstall, start, stop and status make AgentMux Headless a Windows service that starts when the computer does
- A task's card now keeps what review, checks and merge notices said of its pull requests and what each waits on, so it survives a restart. Spec: docs/specs/SPEC_FOLD_REVIEWS_INTO_THE_KANBAN_2026_11_22.md
- The sync layer can seal a record's body for the version, base and epoch it is written at, and a catch-up brings the oldest versions first
- The sync layer keeps a collection's members as a signed chain: a change no member signed, or one that does not extend the chain, is refused
- Screen mode: the start-up check of the browser's policy also requires the extension block and browser sign-in off (every key the policy names)
- The sync layer has a computer-wide lock, so only one install on a computer acts as its member
- Screen mode: frames are made when the screen says a part of it changed and only that part is read (a still page costs next to nothing), and come quickly for a moment after the person's input
- A Kanban card with an open pull request shows who it waits on, with review and checks chips; the drawer lists each verdict and its commit; a Waits on filter and a search by pull request number or branch.
- The Reviews pane is part of the Kanban: a saved Reviews pane, pin, link, deep link or agent request opens the Kanban on cards with open pull requests; the Reviews route stays.
- The sync layer has the bodies of its sync ops as pure functions: hello, pull, push, members and join, with capped answers and a membership check before every op
- A fire of this AgentMux's own scheduler arrives as a proven message (host-verified, naming the job and who it runs for) instead of self-declared
- Screen mode: a window that opens stops the paste being typed, and a start without the browser's own sandbox is refused

## 0.60.38 — 2026-11-21

- On macOS a toast over a browser pane no longer takes the page's keyboard or makes the whole pane ignore clicks: the page keeps both, and the mouse goes to the toast only over its own pixels
- A message re-sent after a failure shows once in the conversation, and a rate-limit wording or a later usage-limit reset no longer misleads the wait
- New keys: Ctrl+Shift+O (⌘⇧O) then a letter opens Terminal, Files, Swarm, Kanban, Vault, History, System Info, Connectors or Memory; Back and Forward to the panes you focused.
- A host Claude Code agent whose folder a container agent can write takes its settings, hooks, instructions and skills only from AgentMux, and its scheduled prompts are off there
- Account usage: how much of each usage window is used, with its reset time, in an account's panel and at the top of the Swarm
- The record's flags are said: a quiet Long-run record note in the status bar's performance notices and one held note for each steward agent
- Rows just past the edge of a long transcript's drawn window show as empty boxes of their own height, so a fast scroll no longer meets blank space
- The agent pane's composer and its other controls (the permission and question panels, the queue, the banners, the activity dock, the composer strip, the find bar) now follow the app's chrome zoom, while the conversation keeps the pane's zoom
- Settings > Kanban: dragging a stage shows a readable picture of the row in a dark theme
- shortcuts verifier: Escape is tried on the replace-pane confirmation again
- The status bar's panels (the version and instance panel, host, backend, CPU, disk, GPU, usage and update panels) stay inside the window at a large chrome zoom or a short window: a panel taller than the room scrolls inside itself, so its top rows are no longer cut off
- Save As offers a free file name when the default one already exists, so Return never opens the replace prompt (macOS stray popup)
- The Jobs tab's Open graph button opens a Drone job's graph in the Drone pane
- A second AgentMux started beside another no longer reads, records or logs the memory of agents it does not run
- Connectors: the filter stays in the list's block on wide panes, opened accounts keep a readable width, the agents with no Connect get their own heading, and the add section has one heading
- The Jobs tab lists a Drone graph that has run (it read the wrong store for the drones)
- Only the AgentMux window can answer a question an agent asked the person or answer a tool permission: an agent's connection, or one that is not the window, is refused
- Settings fills a wide pane with several columns of readable width; a narrow pane is unchanged
- Key chords (Ctrl+Shift+O then a letter, the split chord) now work while a Browser pane has focus
- Screenshots are captured at twice the pixel density, a capture below that is refused, and check-crisp.mjs fails an image that is under twice its slot (Spec: docs/specs/SPEC_WEBSITE_DOCS_MEDIA_REFRESH_2026_11_20.md)
- fix(browser pane): an agent's zoom of a pane follows the pane's size again when the pane is resized (the follower was only called by a path the page no longer uses), and a skipped refit is logged
- Menus, submenus, popovers and drop-downs stay fully solid at any window opacity on Windows, macOS and Linux: the window opacity is carried by the page's own backgrounds instead of a whole-window alpha, and floating panels paint the opaque menu fill. Text keeps its sharp sub-pixel smoothing at 100% opacity: the page carries the opacity from the start only after a window has been below 100%, and a window lowered in a session that started at 100% fades with the system until the next start, which the Opacity menu says
- agentmux --home <folder> keeps a headless server's whole data root (its own and the shared agents, accounts and history) in a folder of its own, for the CLI, the server and its login service; setup and the spec now say what a channel shares
- An agent's output lines are stored with a signed stamp of the runtime that wrote them
- Settings schema lists every key the code reads; the settings-key check no longer lets a family stand in for a key
- Links: one recognition layer that finds agent names, task numbers, pull requests and web addresses in text and builds their links from the entity, never from the text (no surface uses it yet)
- A window tab's agent panes are drawn while the pointer rests on its pill, so the tab shows every pane at its latest content when you click it (setting window:drawtabonhover, on by default); spec: docs/specs/SPEC_WINDOW_TAB_SWITCH_DRAW_ON_INTENT_2026_11_12.md
- Swarm: a coloured tag for each agent's seat, and the model tag component (shown once the runtime reports the model)
- A model change on a route agent can start a fresh session with a handoff (fresh and handoff on Agents update and agent.model.switch), and one that resumes the conversation says so
- Split handle_misc_service into named per-namespace handlers and cover its methods with tests (#436)
- A terminal pane's AGENTMUX_LOG_DIR is the instance's own log folder, not the launcher's home folder
- Split bundle_import_commit_impl into named helpers and cover the commit response with tests (#436)
- docs/linux.md says where AGENTMUX_LOG_DIR points; a test pins the log folder a pane gets to the instance's own
- The upgrade floor is now signed in a release's manifest, and an update check or download that reads the signed files uses it
- Settings columns: a header that starts a column sits level with the rest, a group's last row stays with the row before it, and the scrollbar test guards the narrow rule
- Split agent_define_core into named helpers and cover its if_exists and stub handling with tests (#436)
- Clips are recorded from frames at twice the page's size and kept at it: an H.264 file of at least 1080 lines plus a WebP poster, a clip that is too small or would be enlarged fails, and check-crisp checks a recordings manifest
- The Editor's disk-conflict test no longer races the fake disk read on a slow runner
- The docs reference check compares the provider table of the Provider CLI page with the providers in the code
- Agents can read what each agent on this machine actually runs on: Agents list gains model fields, filters and paging, and Agents status gives a compact glance (spec: docs/specs/SPEC_MUXAPI_AGENT_LIVE_FACTS_2026_11_20.md)
- Kanban: agent names, task numbers, pull requests and web addresses in a card's text are links, and the holder's name on a card opens its pane
- A container agent's workspace and volumes may not be the AgentMux folders or a folder that holds them
- A running release build can list each browser's page role, visibility and running animations through a new host route, the first step of muxspect browsers
- muxspect browsers shows which page each renderer draws, with its CPU, visibility and running animations, on a running release build
- On Windows the first Save As for a pane download opens in Downloads, as it does on macOS and Linux
- A fork's copied history is signed for the fork, and its mark records which runtime wrote the copied part
- Swarm: the model tag shows each agent's running model, read from the runtime row's live facts
- An agent's connection can no longer type into a terminal or send Stop and resize to a pane through the window's input commands: it is refused with what to use instead (the Terminal tool, Message send)
- docs check: the pane type table in the docs is compared with the views of the default widgets
- A running language server no longer opens a file that resolves into a folder a container agent can write, and is stopped when its project folder comes to hold one
- The update row no longer tells you to answer a dialog while the app restarts: it says what is true for the install
- Values AgentMux holds secret (its keys, an agent's token, a Vault value handed to an agent's process) are never written into an agent's conversation record or shown from one to a paired device: each is replaced by a mark
- The status bar's disk item shows the free amount as well as the percent: Disk 13%/45GB free
- A workflow step that runs an agent in a folder a container agent can write, or has run in, is not started on this computer
- A message a container agent wrote reads only that agent's folders in any pane: the runtime of a line's writer reaches the viewer, and a fork of a container agent's history is attributed to it
- Agent names, task numbers and pull requests in an agent's messages are links to their pane, the Kanban card or the pull request
- A container agent is refused the MCP server commands that would start a program on this computer
- The streamed Browser pane shows a window a page opens (a sign-in pop-up), with its own address, and tells you when it closes a window or dismisses a message box
- Each agent harness now has a tier: the eight first-class ones, and the rest as Preview, shown in a separate group in Tools.
- settings: the shutdown chime's description gives the 30 second window (15 when an agent quits itself)
- Split dispatch_event in the object-update bridge into per-object handlers and pin its frames with tests (#436)
- Links and link-like openers show the hand pointer: anchors without an href, role=link elements and text-styled buttons that open something; a name that does not resolve keeps the arrow
- A long Kanban column draws only the cards near the view, so a board with thousands of tasks stays fast
- A conversation read from the record and a session exported with an agent never hold the values AgentMux keeps secret: they are replaced by [withheld]
- Kanban, narrow layout: a bar at the top of the list links to each section with its count and colour, and Collapse all folds every section
- Agents list and Agents status can ask another machine: host names a LAN peer or all, each peer answers a new read-only agents.status op, and a peer that does not answer is listed by liveness only (spec: docs/specs/SPEC_MUXAPI_AGENT_LIVE_FACTS_2026_11_20.md)
- feat(headless): agentmux service run, the Windows service entry (hidden), and the spec for Headless as a Windows service
- Split bind_listeners_and_network into named startup steps and cover its startup effects with tests (#436)
- A drone saved, run or replayed by an agent is recorded as that agent, only the person's window answers a run that needs attention, and a drone can read a Global Memory entry or see who works on a repository and add a note to a task it filed
- A Swarm broadcast sent to an agent on another channel of the same install reaches it as the person's words only when the sending channel confirms the person's window sent it; anything else arrives as an ordinary agent message. Upgrade note: both channels need this version for a cross-channel broadcast to arrive as the person's words; from an older channel it arrives as an ordinary message.
- A fresh agent pane's picker offers Open here for an idle agent that is open in another pane: it moves into this pane with its session kept, and the old pane closes
- Posting a bulletin or a channel post is no longer refused for the word tokens used as usage units, and a refusal says which word or phrase it matched
- A task or message to an agent name nobody answers to now offers the closest agent ids, such as the id behind a workspace folder name
- An agent's own run call is held to what an agent may fire, a Drone delete and a wait's end are logged as the connection that made them
- Windows builds: the Taskfile's backend, host, bundle and dev steps read cargo's output from CARGO_TARGET_DIR when it is set (a target folder on another drive works), and a CI gate keeps a literal target/release out of the Taskfile
- The model panel has a Start a fresh session choice: turn it on and the next model change starts the new model without the earlier conversation
- Split the WebSocket connection loop into per-branch methods and cover it with live-socket tests
- The Drone pane shows a Trigger card at the left of the canvas: a run by hand and each job that runs the drone, with its trigger and a way to open the Jobs pane
- sound: the audio device is opened once the app has drawn and is idle, never with sounds off, and the open's cost is logged
- Split create_shell into named steps and cover it with router-level tests
- Only the person's window changes the settings that waive or widen consent, keeps a stopping agent running, or writes typed history and drafts; an agent's call is refused and recorded as that agent
- An agent's UI click or key press is refused on a prompt that asks the person (a question, a tool permission, a sign-in save), and the refusal tells it to ask them
- An agent cannot be created, renamed or defined with a name that reads as the person or as AgentMux, and the account-switch, sensitive-window and cron records name an agent with its prefix
- The agent runtime store keeps a signal for each agent, so an event for one agent re-runs only what reads that agent, and an event that changes nothing re-runs nothing
- A model switch asked for during a turn shows on the agent's runtime row as the model it is switching to, until it applies
- Fix: dragging a text selection out of the agent pane's composer (or any text field) now selects to where the pointer is, in any pane, instead of collapsing
- On Windows a Browser pane fades with the window when the window is below 100% opacity, instead of staying a solid rectangle while everything around it fades
- Split create_default_contents into named steps and cover it with direct tests
- More of the values srv makes for an agent's process or files are withheld from transcripts and the paired-device feed
- Kanban: a card keeps a list of all its pull requests, in every repository, each with its state; the poll and every link write to it
- A Kanban card with several pull requests shows how many have merged, lists them in its drawer, and says when it waits on its holder
- A workspace file's run-commands answer now comes only from the person's own window, and a Global Memory write is recorded as the person's only when their window made it
- A shell or PTY shell call acts only on the calling agent's own pane: the pane comes from the caller's token or signed identity, never from a field of the request
- feat(editor): a document tab's menu pins and unpins it, copies its path, and closes the other tabs or those to its right
- Split the browser terminal handler into named steps and cover it with handler-level tests
- On macOS a window that is below 100% opacity keeps its see-through panes after another debugging client, such as an agent browsing, connects and disconnects
- task dev: a CI gate fails when a cargo build line in the Taskfile loses the dev settings (LTO off), so task dev cannot silently build full LTO
- Only the person's window accepts the terms; a service call with no agent credential is recorded as unproven; a remote's settings write is recorded with the connection and key names
- Kanban: a pull request is matched to exactly one card by its task reference and agent tag, or listed as unmatched; the intake of pull request events trusts only the integration's own signed events
- The Drone's trigger card and trigger-field checks read the jobs that run a drone from the store jobs live in, so they no longer fail on a home without a jobs table in its own store
- A two-srv test harness: a second srv instance with its own state and viewer listener that a paired viewer can pair with, read the feed from and send through, over the pinned certificate
- The command palette opens in the key press's own task and a typed character costs only the rows that changed
- The agent runtime store's test counts how many readers an event wakes, not how long it takes, so it does not depend on the speed of a shared runner
- Kanban: the operator links, unlinks and dismisses pull requests on a card (kanban.act pr_link, pr_unlink, pr_unmatched, pr_dismiss); a task's holder takes one off with Tasks update links.unpr
- The Atlas no longer draws the Pull requests node (the review bot and CI) or any line to or from it: the map is agents, their containers and what passes between them
- Open Agent History and Open in Audit show the link hand pointer
- A bulletin or channel post that holds a value AgentMux knows to be a secret, or a credential name such as access_token with a value after it, is refused, and the refusal names the rule and never the value
- A message from the relay no longer starts a turn for an agent that is out of quota or signed out: it goes back to the relay and is delivered after the reset
- The values srv hides from transcripts are now dropped when they stop working (expired, revoked, replaced), the GitHub and AWS session values it hands an agent are hidden until they expire, every stored agent key is hidden from start-up, and a Claude sign-in file's tokens are hidden each time the file is read
- The agent pane's View panel shows an instant tooltip on every button and link, saying what choosing it does, on hover and on keyboard focus
- Only the person's window shuts an agent down from its composer or menu; the service route opens the stop countdown in the caller's name instead

## 0.60.37 — 2026-11-20

- Connectors is one list of cards, one per connector, with Connect on each; a connected card opens its accounts in place, and the cards reflow from a thin pane to a very wide one
- A file opened from a Files pane that shows a container agent's folder, and a link to a path in such a folder, opens as a read-only copy
- Copy on an image in the Editor, in an agent's reply and in the media viewer puts the image on the clipboard; video gets Copy frame, and a file gets Copy path
- A hosted workspace now removes the version folders older than the one before the running version, two minutes after it starts, and only when this version carried the previous one's data forward
- feat(skills): a non-Claude agent's skills index names each Agent Skill's SKILL.md and tells it to read the file before acting
- The command palette's arrow keys wrap, its opening key closes it, an input method composing is not cut short, and a screen reader announces its list, groups and rows
- AgentMux Web warns when free space on the data volume is low, at the same levels as the desktop, once per crossing, in a panel on the Disk readout
- fix: the sign-in over an agent pane follows the pane's zoom and scrolls when the pane is small, and closes by itself once signed in
- A host agent whose folder a container agent can write starts only the MCP servers set in AgentMux: Claude Code gets AgentMux's own config and reads no other, other harnesses are not started on the host there, the pane names the folder's servers that are left out, and agentmux-mcp doctor starts no command from that folder's own config
- macOS start at login can be a Login Items entry (SMAppService) with a needs-approval state in Settings; off until the release bundle id is stable
- Host log and the page's slow-call line say whether a slow call from the page waited to reach the host, was slow in the host, or waited on its way back
- Internal: the cli, toolchain and widget RPC handlers are named functions instead of closures inside one 700-line register function, with tests that pin their answers
- Settings: a problem in settings.json shows its line, and Fix in editor opens the file on it
- The Audit's This machine scope also lists the rows another channel on this computer keeps in its own file, asked over loopback every ten seconds
- The server package's macOS signing job runs in the apple-signing environment, and the programs it signs and packs are checked against digests from the jobs that made them (signing stays off until its repository switch is turned on)
- Linux: the status bar GPU panel reads AMD, Intel and NVIDIA adapters and per-process GPU use (sysfs, DRM fdinfo, NVML when present)
- Test: the browser's credential calls answer a shared HTTP-prompt sign-in end to end
- Shortcuts verifier: each row also checks that the window shows a change after the command runs
- Settings: Advanced lists the keys of settings.json that are not settings, with a suggestion for a typo and a Remove button
- The Swarm list rebuilds at most once per animation frame, so a burst of agent events no longer rebuilds it once per event
- fix: the Editor and Files control bars (tree toolbar, document tab bar, mode and viewer bars, the Files top bar) follow the chrome zoom; the tree rows, document and file list keep the pane's
- The desktop build's macOS signing job calls jq, curl, awk and base64 by absolute path, like its other tools
- Swarm: a broadcast to many agents is sent over a few seconds instead of all at once, and shows how many have been sent
- The Browser pane of a server that runs the browser for each person asks for it first and waits while it starts, and gives it back when the pane closes
- macOS packaging: the Login Items agent ships only in a Developer-ID-signed bundle
- An agent that is out of quota waits for the reset instead of re-sending: a 429 that names a plan window (the 5-hour limit, the weekly limit) is a usage limit whose reset time is read from the message in its own time zone, the row says when it lifts, the waiting message is sent once after the reset, and a failed turn's end no longer restarts the retry ladder
- A right-click on a video or audio element never opens the engine's own menu, which could block the window on macOS
- feat(windows): start at login for the Microsoft Store package through an MSIX startup task, shown in Settings with the state Windows gives (start-with-OS phase 4, Windows MSIX half)
- Shortcuts verifier: rows that need a text field out of the way or one kind of pane say so, and a prompt left open is named
- the nightly memory lab records what is alive in each allocator beside what it holds, per process, and a night's comparison shows both by allocator
- Pane focus, swap and resize keys work from a text field with nothing typed in it, such as a Shortcuts pane's filter, instead of being swallowed as text input
- Dev script: a UI-level layout stress run that checks the window against the stored layout
- The release skill ends with bumping the Homebrew tap, so brew installs get the new version
- Agents and the person can read how much of an account's usage windows is used (percent and reset time) from Claude Code's own report, and an account's leaders get one note at 75% and 90%
- A confirm that is the person's own action (replace a pane, close one, shut an agent down) no longer stops the shortcut API: only requests that answer an agent's ask are operator-only, and only in their own pane; Escape always goes through
- The record's hourly rules write a flag for many or long stalls and for a size that grows two days running, and App record says them in words
- Browser pane downloads: the strip says how many downloads of a burst were skipped, and a skipped download no longer adds a cancelled row
- The command palette lists the commands you ran from it first, under recently used, and a new command clears that list
- Internal: the agent-definition RPC handlers are named functions instead of closures inside one 700-line register function
- The record of a long-running AgentMux outlasts an upgrade: it lives in the channel's folder, and what older versions kept is brought into it
- The signed server package's check of the macOS programs now fails when Apple's notarization does not cover one of them
- feat(editor): right-click a document tab to show its file in the computer's file manager (Reveal in File Explorer, Reveal in Finder, Open Containing Folder), and Linux selects the file where the file manager supports it
- Transcript messages for an agent pane are applied once per frame, in order, at the pane's own rate
- Agent panes nobody can see (a hidden pane tab or window tab) place their incoming transcript records in one pass about every quarter second, and when shown, instead of parsing every message as it arrives
- Pictures, video and files in a container agent's messages are read and opened only from the agent's own shared folders
- A container agent's backgrounded Bash call is checked inside its container, so its dock row ends when the process does and carries the call's own description instead of Bash
- The streamed browser host ends itself after ten minutes with no pane open
- Kanban stage colours are stored under role names (Muted, Research, Info, Active, Attention, Review, Done, Shipped); sets stored with the older hue names still read
- The Audit's LAN scope lists the rows of paired computers on your network, when their owners share their Audit
- dev script: the layout stress run aims its header drags at the drop guides and reports drags by target kind
- Files: a running copy or move's progress line wraps in a narrow pane, so the name and percentage stay readable above the bar and Cancel
- UI screenshot and record: a container agent gets its own copy of the file, so it can open it and attach it to a task or message
- macOS: the stable app now has one fixed bundle id (ai.agentmux.stable) for every release, so upgrades keep Screen Recording, Accessibility, folder and notification permissions and the Login Items entry. The first upgrade from a per-version install asks macOS for those permissions one last time.
- The UI-stall probe's once-a-second ping no longer makes a file lookup on the UI thread, which could hold it for seconds, and a stall it watched is never recorded as shorter than it saw
- macOS: the quit warning is an alert with the AgentMux icon instead of osascript's generic one (#48213)
- Browser pane downloads: a Save As window that cannot open no longer leaves the pane waiting; the download is saved without asking and the strip says so
- CI: pushes to main share one concurrency group, so a burst of merges is tested at its head and a run in progress finishes
- CI: the advisory Windows and macOS jobs start after the docs and frontend gates have not failed
- A refused Kanban stage change from a stale revision now says what the stages are now and which revision to send
- The Store listing check names the package version the Store serves and which releases are newer, and the release run's summary gets a WinGet line like the Store's
- macOS release builds: the identity check expects exactly ai.agentmux.stable, so a lost channel variable cannot slip through
- The release skill lists one read-only check per distribution channel to run after a release is published
- Editor: when a file with unsaved edits changed on disk, a panel offers Reload or Keep mine, and a save no longer overwrites the other change silently
- The release collects each package file only from the artifact that makes it, and stops on one found in any other artifact
- An agent can leave a note on a Kanban task nobody holds, without claiming it
- macOS quit warning: the answer reader's doc comment says what the alert prints (#48213)
- A link to a path in a container agent's message is opened from the agent's own folders; a refused picture says why
- Right-clicking an inline video or audio in a reply gives Copy frame and Copy path, before it is played as well as after
- Jobs: the watchdog gives up on a local job's slot that passed with no row, as missed (not_started)
- Settings > Kanban: rows for closing a task when its PR merges and for Review's limit
- A pane that follows the bottom no longer reads its scroll position on every document change, which forced a layout of the rows just written
- A flush that touches only the live end of a long transcript no longer redoes the work for every row above it
- CI: a red main-red report for a push run lists the commits since the last run that finished
- Save As: the dialog runs on the app's Tokio runtime so it opens on Linux, opens in the default folder on macOS, and a cancelled download keeps its file name (#196)
- A waiting Vault request in the status bar no longer holds back every pane's commands from an agent's shortcut API; only a prompt in the pane or over the window does
- A Drone tool lets an agent list, read and fire the drones on its computer (a fire is recorded as that agent) and read their runs
- Settings > Kanban: a stage's colour is a button with its swatch and name, opening a menu of named swatches
- The update download no longer flashes to 99% near the start: the Store's progress is read over the whole update, and a download's figure only goes forward
- A container agent's turn on a machine with no container runtime now ends with the reason in the pane instead of sitting in Working
- net-fault README: record the boot-time offline scenarios run on current main
- Two CI tests that failed on a loaded runner are steadier: the 4,096-colour backdrop sweep runs as 16 short tests, and the wheel test waits for a slow notch instead of sending another
- The Maintenance section lays out every update state the same way: the message takes the full width and its buttons sit under it when they do not fit beside it
- The Audit's Secrets list stacks each row in a narrow pane (when, agent and what first, then the entry, where and the outcome) instead of scrolling sideways
- Settings > Kanban: a gap between the stage-history lines when they wrap
- Linux file dialogs run in a helper process, so the portal accepts them and they have a title and a start folder (#196)
- A throw in a pane's header, body or view model is now logged with the pane and which part threw (and a view model's own computations no longer abort the window's updates silently), so one pane's fault is reported with its pane
- macOS: clicks on the main window work again while a Browser pane is open (#48237)
- Internal: bundle.import_for_agent is split into named steps instead of one 285-line function
- A menu's button now tells a screen reader that it opens a menu and whether the menu is open
- A window whose panes stopped following its layout (a pane the layout holds that stays unmounted for several seconds), or that keeps throwing errors it cannot contain, now offers a Reload, like the one for a window that stopped switching tabs; it never reloads on its own

## 0.60.36 — 2026-11-20

- The composer strip keeps its tallest line count at a pane width until the width changes, so the CPU and memory readout changing by a character no longer flips it between one and two rows
- A message waiting behind a container agent's background command offers "Stop it and send now" in the pane
- Windows: the installer and portable build now include the WebGPU shader compiler (dxcompiler.dll, about 24.6 MB), so WebGPU pages get a working device instead of an adapter with none
- The history store writes codec 3: delta lines that carry an api_message_id are cleaned too, and the store is stamped version 4
- AgentMux no longer writes a Bash(agentmux-bashwrap *) allow entry into each agent's project settings: it had no effect, and the CLI ignores it while the workspace is untrusted
- Removing a window from the instance panel works on a row whose window id has not arrived yet, instead of doing nothing
- The Vault pane shows one line, "too narrow", below 160 px of its own width instead of a cut-off Vaults row and a list one word wide
- A toast stays at the bottom right when the only blocks in its way are in a window tab that is not shown: it no longer comes up in the middle of the window over a pane
- A menu that opens beside its anchor, such as the Pane Color submenu, now stays inside a narrow window instead of being cut off at the edge
- Kanban boards keep a history line when their stages change, listed under the editor in Settings > Kanban
- Container agents can create, change, pause, delete and run their own message and task jobs in Schedule; a spawn or Drone job is refused with a reason and what to do instead
- A Drone template that reads a Vault credential in its graph or trigger now counts it for the Rule of Two, and its approval prompt says so
- Browser panes: an agent driving a pane is told when a page asks for an HTTP sign-in (the site, the realm, and whether a saved sign-in waits for the person's approval, was used, was refused or was denied), a refused saved sign-in is no longer deleted in such a pane, and the refusals for an HTTP-prompt sign-in say what to do instead
- The Audit's Secrets list shows everything an agent did with an entry (sign-ins, rotations, captures, imports and shares as well as fills and commands), shows more on request and says how far back it reads
- A container agent's AWS credentials wait up to 50 s for the host's mint (a slow mint of 20 to 26 s used to be stopped and refused), and the refusal names the wait
- Vault: a sign-in for a site's HTTP prompt or a proxy can be shared with an agent; the browser answers the prompt in the agent's own browser profile, asking the person each time or, if they chose Always, without asking
- An agent's HTTP sign-in prompt is answered from the Vault without a per-use approval window when the person already chose always for that agent and profile
- A container agent that is refused its GitHub token or AWS credentials now has the reason in its pane (a line that stays until the credential works again, with a link to Connectors for GitHub)
- Two timing-dependent tests that failed on a slow macOS runner no longer race their own clocks
- agentmux-srv can run as a server that serves one person's streamed browser pane and nothing else, opened only with a signed lease token that works once
- The streamed browser's image has Noto fonts, so pages in Arabic, Chinese, Japanese, Korean and other scripts show text instead of empty boxes
- Vault: a request card taller than the pane (a long card in a narrow, zoomed pane) scrolls, so its buttons can always be reached
- Vault: a login's list of sign-in grants names a shared agent by its name, not its id, and says which sign-in prompt a grant answers
- The shipped Docker images' base images are pinned by digest, and a weekly check opens an issue when a tag moves
- Vault: the Shared-with chip of a login no longer breaks an agent's name in a narrow pane; its words wrap at spaces
- An agent marked out of quota is looked at again as soon as anyone shows the plan works: a clean turn on its account, a Check now on its row or Identity check_limits; a Swarm broadcast to it is kept and sent when it can work instead of refused
- The windows list no longer brings back a window just closed, or blinks a held row at the periodic refresh
- The status bar's disk pill says what the figure is: Disk 98% free, not a bare Disk 98%
- A window removed from the instance panel leaves the list at once, instead of staying as a row with no opacity slider until the host has finished closing it
- Instance panel: a window the host has just closed no longer reappears for a moment when the host registers its label again (#48099)
- A release that does not reach the Microsoft Store now says so in its run summary, and a daily check keeps one issue open while the Store is behind
- A change to the AWS grants file that container agents use is recorded in the Audit view, and a new or wider grant is held until an agent or person allows it
- The Store listing check only treats an issue the Actions bot opened as its own, so a same-titled issue from anyone else is never edited or closed
- Git reads for the Files pane and agents' work facts never fetch a missing object and allow no transport.
- The Audit links each row to the Kanban task its agent was working on and that task's PR
- Git facts of a container agent's folder are not read on the host. A temporary limit until they are read inside its container: a container agent has no git facts or overlap notes, and its folder has no git markers in the Files pane.
- Git facts of a container agent are read inside its container: its work facts, its overlap and PR notes and the git markers of its folder in the Files pane come from git run in the agent's container, for every folder the agent can write (its workspace, its memory folder, its writable volumes). No git is started on the host for such a folder; there are no facts while the container is not running.
- A container agent's memory folder is named from its workspace path alone, never from files inside the workspace. A workspace that is not a repository, or is a repository of its own, keeps the folder it had; a workspace below a repository's top, or a linked worktree, gets the folder of its own path in place of the repository's shared one.
- No language server is started on the host for a file in a container agent's folder; the Editor says so
- Dragging a pane to the top centre or bottom centre of a tab shows a second set of guides for placing it across the whole top, bottom or middle
- The first press in a window no longer freezes the page while the sound system opens the audio device, and a drag during which the page was frozen is cancelled instead of tearing the pane off into a window
- Upgrade: a restart nobody confirmed says so: the launcher logs how its dialog ended, the status and App version say when and why, and the agents that asked are told (#48125)
- Upgrade: an approved upgrade restarts after the in-app countdown with no second launcher dialog; the spec's rule that a restart always takes the user's own Yes is replaced (#48126)
- The command palette hangs from the top of the window with no backdrop, in plain rows with key caps and the group named once
- Tests no longer announce a fake LAN peer on the real network: a test build's discovery controller never opens an mDNS daemon, so a developer's test run can't add an entry to the peer list of an AgentMux on the same machine
- A container agent's compaction now runs ahead of its message queue, and the compaction backstop covers container agents; the context size is logged with the note and the compaction
- A container agent's dock no longer keeps stale background-task rows: they end when its container is started again, and a row nobody can vouch for reads "seen X ago" and leaves the dock 10 minutes after it turned unknown
- The macOS release build compiles in one job and signs in another, and the app inside the DMG now carries its own notarization ticket, so a Mac that is offline can open a fresh download. A notarization that Apple does not accept now fails the macOS leg of a release instead of shipping a signed-only DMG: the release has no macOS DMG until that is fixed, and the leg can be re-run
- CI: the shell-gate tests no longer read the pull request's base branch from the environment, so a stacked pull request is not red for a reason that is not its change
- install.sh refuses a "latest" below the SSH-signature floor unless its Ed25519 signature is checked; the signature parser refuses length fields that run past the end; a test keeps the tests-only ssh-keygen switch out of the workflows
- Settings: a CI check keeps schema/settings.json and the code that reads settings one to one, and two settings the code read without listing them (agents:defaultruntime, editor:lsp.enabled) are now in the schema and the generated settings.json
- Settings shows who owns the start-at-login entry, and offers Repair for an entry whose file is gone or Use this build for another build's
- macOS: the in-app .dmg upgrade now shows an "Updating to <version>" window while the app is swapped, instead of nothing on screen for several seconds
- Global Memory fleet sync keeps a separate record for each machine, so every machine on the network gets synced and not one per ten minutes
- Upgrade: an agent that asked another machine for an upgrade is told once, in a note, how it ended: denied, stopped by the person, not confirmed, or restarted into the release (#48133)
- Settings: 31 more settings in schema/settings.json and the generated settings.json now carry a description or a stated default, and the one-to-one check treats a typed setting nothing uses as unread (it lists 16 such settings for the owner to wire up or remove)
- A nightly test of the signed update source no longer depends on the runner's CPU, so it passes on Apple Silicon
- Status bar: the UI busy figure counts slow frames, so a stuttering page reads as busy even when no single piece of work is long
- A file sent to a container agent is never listed under a host path when its pane can't be found: the sender is told it was not delivered
- build: the frontend typechecks with TypeScript 7 (tsc 7.0.2); the tools that read the compiler API (typescript-eslint, knip, organize-imports, the gen scripts) stay on the TypeScript 6 API package, and tsconfig.json drops the options TypeScript 7 removed (baseUrl, downlevelIteration)
- An agent is told of an upgrade once, even when a restart restores it into a new pane, and the upgrade line is logged only by the start that made it
- A hosted or headless srv whose carry-forward of the previous version's data fails now stops with a plain message and leaves that data untouched, instead of starting with empty data
- Screenshot tool: a sysinfo suite for the System Metrics page and the tab-close selector fix
- fix(windows): start at login can be turned on without elevation, and an uninstall removes the login entry (start-with-OS phase 4, Windows installer half)
- A login's saved site matches the page's origin with or without a trailing slash, in any case and with a default port, in every place that matches a login to a page

## 0.60.35 — 2026-11-18

- The magnified pane size is held to 0.5 to 1 of the layout area, so a value like 3 no longer makes the pane larger than the window
- The command palette keeps the row you move to with Up and Down in view, and a new search starts at the top of the list
- A retried resume's continuation packet now lists the tasks an agent holds on the work queue's own store, as it does in a build where that store is separate.
- Vault: in a very narrow pane the filter bar, the section heads and a row's action buttons wrap, so the list no longer scrolls sideways
- Pane drag and drop: the drop guides are sized by the pane they are over, larger on a larger pane
- The real-browser input tests wait until the page has been drawn before sending input, so the first test of a cold browser no longer misses its wheel notch
- ci: the Windows, Linux and macOS builds install go-task from its pinned GitHub release (checksum, retries), and a step fails at once when a build tool is missing instead of minutes later
- Container agent panes: a pasted or dropped image goes to the attachment tray, with its thumbnail, like a native pane
- The menu logo in the top left sits a little lower in the title bar
- Agent pane: a clicked image or video opens in a preview over the whole tab, with actual size, video enlarge and stepping through a message's media
- ci: the dev port claim no longer relies on mkdir failing for the second caller (uutils mkdir, Ubuntu 26.04, let several picks take one port), which made vite-port.test.sh fail at random
- The pane Backdrop menu is a panel of colour swatches like Pane Color, and the Pane Color and Backdrop menus stay open when you pick, so colours can be tried one after another
- AgentMux Web: a headless server takes its one allowed browser origin from the AGENTMUX_ALLOWED_ORIGIN environment variable (https only, and it must agree with --allowed-origin if both are given), so a launcher can set it per run
- ci: the shared build slot's claim no longer relies on mkdir failing for the second caller (uutils mkdir on Ubuntu 26.04 can report success to a caller that lost the race); build-slot.sh is version 10
- Kanban: a board can keep its own stage set (names, colours, which columns it shows); API and Tasks board_edit only, the editor follows
- Check for update now downloads the release it finds, so the Download click is no longer a second step
- Status bar: a GPU meter beside CPU and Mem and a GPU panel (use and memory per adapter and per process, Windows), and a UI busy meter
- Kanban: set your own stages: how many, their names and colours, in Settings → Kanban, opened from a cog on the board
- A headless server answers its registered external host's signed calls for activity, a graceful shutdown and a stop notice (host routes, signed by the host)
- CI: a PR that changes what the agentmux-cef crate is built from now runs that crate's tests (advisory, Linux)
- The launcher logs one line each time it paints the splash: its version, channel, and why it is showing
- An in-app upgrade of a setup.exe install shows an Updating to <version> window while the installer runs, so the screen is never empty of AgentMux
- Agents can read their workspace's pending stop and ask for it to be put back (App workspace and keep_running)
- Windows browser panes: during a window resize each pane's view stays at the page's last rect, inside the window, until the page lays out, instead of moving ahead of its frame
- The nightly is green again: the docsite doctest imports the right crate, the macOS config-path test resolves the temp dir, and the nightly's timeouts fit its build time
- Drone: three more starter drones, triage a failed nightly, re-run a flaky job once and flag a merged pull request whose task is still claimed; a template's trigger can use its parameters
- The wheel test sends a notch again when the browser dropped it on a cold start, so the nightly stops failing on a slow runner
- Window tab colours: the picker shows the tab it makes, one paint module for every state, no filter or !important on a coloured tab, a CI guard
- Global Memory sync: an entry whose name another entry on the peer already holds is reported and skipped (a removed entry's name is freed), one failed entry no longer stops the rest, a write says which peers are not in step, and a provenance object needs no source
- The agent pane's waiting-messages banner shows one clock: how long the oldest queued message has waited
- A worker note is sent only for a turn that just ended, quotes only that turn's words, and Agents watch takes an agent's name as written
- A message held for an agent that was refused at its spawn is released once the agent has a model endpoint of its own
- Windows setup removes old versions' files from runtime\ in an all-users install, where the unelevated launcher cannot
- Drone: a callee's spend is kept on its block across a restart, so the run's cost does not lose a failed call
- Drone: a called drone's waits are shown on the caller, so the key that ends a wait on an event can be used
- A temp file left by an interrupted registry write is removed at start once it is old, and is never read as an agent record
- The audit totals warning now says why a file couldn't be read, and a day file that was pruned is not a warning
- fix: two AppImage starts at once no longer lose a channel entry: the account-wide AppImage channel record is read, changed and written under a file lock
- A container agent is now told to compact at a large context, as a host agent is: the same turn-end note, with no offer to start a fresh session there
- On Linux, a click in a browser pane's page now closes the menus and popovers over it and selects the pane, also when the pane already had focus: the page reports the click itself instead of waiting for a focus change.
- A browser pane names the agent that drives it, and the agent it can be given back to, by its name instead of its id
- A slow websocket message in the log now names the slowest subscriber that handled it
- Pointing an agent from one custom model server to another now starts a new conversation: a conversation is kept per server address, so the next launch cannot resume one held with the other server
- The Restart-to-update panel no longer blinks every couple of seconds while it is open, and its text has room at the edges
- CI pulls its Docker base images from a mirror that needs no sign-in, with retries, so Docker Hub's anonymous limit no longer fails a job
- The magnified size entry in Settings stays in view when the Settings pane shrinks with it
- Settings > Kanban: drag a stage row by its grip to reorder the stages (the up and down buttons stay)
- Drone: a long saved drone name no longer pushes the toolbar buttons past the pane's edge in a thin pane
- Agents list names a host agent by its definition when its row has no name of its own, so it is no longer a nameless entry
- Memory: a version's history row wraps in a thin pane, so a Global or Personal entry no longer scrolls sideways
- The TEAR OFF words read on the pale error reds of the Catppuccin and Tokyo Night themes
- Headless srv: logs the fingerprint of the external host's public key it registered at boot (the key itself is never logged)
- Pane tab pills take their fill, hover and bar from the same colour call as window tabs, so hover no longer turns a coloured pill white in the light theme, and the Pane Color menu's swatch shows the pill it makes
- A container agent's gh no longer loses its GitHub login when the host's token mint is slow: srv waits longer, lets the mint finish, and logs a refused token
- A Drone run restored from an old checkpoint no longer counts a branch skipped in a later loop pass as failed
- Windows: the WebGPU shader compiler is not bundled for now (a revert; it returns after the next release)

## 0.60.34 — 2026-11-18

- The Vault is one list of coloured sections, one per type of entry, under a single filter that narrows all of them; Kept by AgentMux and Activity are folded sections at its end
- Large text viewer: Ctrl+F finds text in a file of any size, shows its line and marks the match
- Removing a login's share answers a sign-in card waiting on it No, and a request still waiting when a share is removed and made again types nothing.
- The model panel keeps the Claude models and effort together and puts the OpenRouter models behind one row at the bottom that opens in place
- A running Claude agent's AgentMux-owned startup file is rewritten within 20 seconds of a Global Memory change, so a compaction no longer resends the entries that changed. The memory delivery also keeps a note that names a too-large Global entry, says how to list Personal files an index could not fit, always keeps Operator Config entries, and admits `deliver: always` files by modification time.
- Menus, popovers and the lists that drop from a control now share one opaque surface that stands out from the pane in every theme: a lifted fill, a 3:1 edge, a ring and a shadow
- Gmail: a mail body or raw header block cut by exactly one character is now reported as cut
- The Editor's file tree and its document zoom separately: scroll over either to zoom it, and the zoom keys follow the one that has the keyboard
- Account form: its labels, placeholders, options and key notes are translatable
- Hidden agent panes flush their streams at the slow hidden rate and a shown pane catches up at once; the page logs a per-minute tally of websocket handler time by message kind
- Gmail: the window that asks to send a draft replying into a thread names the thread and who is in it, and warns first when none of the recipients has taken part in it; get_thread counts unsent drafts
- The nightly performance check now finds a run you choose with --a-run or --b-run even when it is older than the latest twelve nightly runs, instead of measuring the other build alone
- The agent pane's View options open from an eye button that is always in the composer row, next to the NATIVE or CONTAINER label; the View popover no longer jumps when an option is changed; the pane's right-click menu no longer lists View or Bundles
- Accounts tab, agent identity links and the account form's labels: text from the dictionary, and field labels follow a language change
- A leader's note about a worker no longer quotes an older turn's words when the worker's last turn was only tool calls, Agents watch reads the same transcript as Agents transcript when an agent's shared copy has stopped receiving lines, and Agents transcript says when a known agent has no open pane instead of a bare not found
- Browser locate and click_at: for a part of a page the snapshot can't describe, point at a screenshot and get the element there as a reference, or click it
- The literal-text ratchet counts strings chosen inside a template's interpolation, so its baseline no longer hides them
- A container agent can ask the person to share a login with its own browser profile (Vault share), the Vault pane has a Share button and a list of who each login is shared with, a login an agent generates belongs to its own profile, and no writer of a login can bring a removed share back.
- Settings > Browser: the agents-on-sites list shows empty instead of an error when the backend's answer leaves out a field
- A skill for the rule that confirms are panels inside the element that asks, not window modals
- A slow tab switch now logs where the time went: the backend's wait, reducer and save, and how long the window's main thread was blocked
- Global Memory fleet sync: a newer write replaces an entry that was machine-only only by default and the Memory list shows, per peer, which entries were not applied and why
- Settings > Advanced has a daily cap for each model route (OpenRouter and Anthropic API keys), so raising one no longer leaves key-account agents stopped at the default, and its rows show a "Saved" note that fades after a change
- The model panel shows which row the keyboard is on
- Startup-file refresh: a home-relative pane folder is expanded, a pane keeps the name it was launched under, and a folder is used up only after a Claude pane is refreshed in it
- Browser panes: a Downloads button lists finished downloads, an Ask where to save each download setting, and the last Save As folder is kept across restarts
- A container that stops outside AgentMux now ends its agent's API-key gateway token, and the gateway keeps one replaced token per agent
- Large text find: Next and Previous step through the matches on one long line, marking and scrolling to the current one instead of the first
- Closing a pane with its X button now fades the pane out and glides its neighbours into the space, as closing it any other way does (Windows)
- A message that waits for an agent's running command now says so and how many are ahead of it, instead of 'reaching the agent any moment'
- Agents have a default daily spend cap of $50 and routes of $500, and a person can set, remove or reset one agent's cap in My Agents (Spend cap...)
- A container agent's model-gateway token now works only from its own container on Docker Desktop too, through a small gateway forwarder on the agents network
- The Linux server package check pulls its Debian image with retries and two fallback sources, so a registry rate limit no longer fails the release leg
- A release is published only when every package job has succeeded, so none goes out missing a file; a failed one is fixed with Re-run failed jobs
- The time and token hover panel no longer stops the mouse wheel: a panel that fits sits above the pointer and takes no pointer events
- Browser pane Downloads menu: long names are cut so the menu fits a narrow pane, every line has an icon, and a cancelled Save As dialog is not listed
- text: AgentMux Cloud is spelled with a capital C in messages and settings that name the web services
- A container agent can never be given a container runtime's socket, pipe or control folder through any mount: a definition's volumes, its workspace folder or an imported definition
- The model panel's View popover fits inside a pane narrower than itself
- A container agent can import a login's user name and password from one AWS secret with one approval, and ask for the new login to be shared with it
- perf: the frame sample ignores a pane's own follow-scrolls and drops its pending frame when the window is hidden
- App record: the events kind is listed in the tool's schema, and the stall totals in the summary say when they cover only the newest 500 (#47906)
- Browser panes: a value typed from the Vault into a page stays out of everything an agent reads from it, even if the page changes the field
- Memory view: an "Over days" chart of AgentMux's memory, window JS heap, elements and rows by the hour over 1, 7 or 30 days, with srv restarts and stalls beside it (#47820)
- Find in an agent pane: a bar brought back after a recycle keeps its saved match until older rows have loaded, then takes it (#47840)
- Agent pane: the memory delivery card's rows no longer cut the size and chips off at the card's edge in a narrow pane; they wrap under the name (#47959)
- Renderer recycle: an open dialog, a waiting agent and a drag now show in the state line and the decline text with how long they have held the window (#47869)
- UI-stall log line: on macOS the free RAM is read at the stall (from vm_stat), not shown as unknown (#47872)
- The host hang dump test waits for a started child instead of dumping a process still loading, so it stops failing intermittently on Windows
- Streamed Browser pane: Chromium's only way out is an address proxy that refuses the metadata address, private ranges and the server's own ports; Chromium gets an environment allow-list, no UDP, blocked file and internal schemes, and starts with its sandbox unless told not to
- AgentMux Web hides the window grip in the header, since a browser tab has no window to drag
- AgentMux Web: a headless server accepts the attestation of a registered external host, so operator-only actions work for a signed-in person's window
- A tall hover panel stays inside the window when its row scrolls past an edge, and keeps its own scroll position when the transcript scrolls
- AgentMux Web: an operator-only action whose proof lapsed proves the window again and is sent once more, and a refusal that stands is shown to the person
- A stale read of a <Show> or <Match> accessor no longer throws and drops the window's queued updates; it answers with the last value and logs the reader's stack
- A hover panel for a row that a wheel notch scrolled under a still pointer now opens above the pointer, not level with it
- Atlas: a card's hover label stays while the pointer rests on it through live updates, on the menus' opaque surface
- Vault: the Details column of an entry keeps room for a few words in a list 600 to 900 px wide, and breaks between words
- Closing a pane goes on to the backend when a computation throws while the tree commits, instead of stopping half way, and the edit's intent is still sent
- Swarm: the spend chip opens the Spend cap panel, so a person sets, removes or resets an agent's daily cap from its card; its tooltip says the figure counts a model route or an API key
- Files: Ctrl+= and Ctrl+- zoom the Places list and the file list on their own, each with its own level
- Streamed Browser guard probe also checks WebRTC candidates and Chromium's own environment and flags
- Large text find: srv skips UTF-16 matches that start between two code units inside its scan, so a search takes one call however many there are
- Hover labels: a label that is open follows a change of its text while the pointer rests, instead of keeping the first
- Status bar summary: agents signed out and agents out of quota each get a part and a row in the Waiting on you list
- Vault: the details cell drops its minimum width in the stacked layout, and a card's brand badge wraps between words, not inside one
- Large text find: a file in Shift_JIS, GBK, Big5 or another multibyte legacy encoding is not searched, since an ASCII byte can be half of one of its characters
- Editor: a click on the file tree's toolbar or blank space keeps the zoom keys on the tree
- Streamed Browser guard probe: canaries for Chromium's environment, the final command line, and the blocked schemes
- Status bar summary: agents with messages held for them because they are not running get a part and a row; srv answers the counts (jekt.held.summary) and says when they change
- The streamed Browser image also installs Chromium's sandbox helper, so its sandbox can start where the container allows it
- A file sent with Message to a container agent is copied into its workspace, and its path in the message is the path inside the container.
- Every Settings section now shows the Saved note after a change, not only Advanced
- Drone polls: api polls run in their own task, a few at a time, so a slow or down site no longer delays local polls or the dead-man's-switch checks
- The all-panes zoom toast says which way it went when the panes are at different levels, not a range of their sizes
- Command palette: Open Editor, Open Browser, Open Drone and an Open entry for every other widget (the messengers included), Bundles and Backdrop…, a named entry for each keyboard-bound command (New Pane, Rename Tab, Swap Pane, Keyboard shortcuts…) and the Files, Editor, Documents, Browser and Terminal commands while their pane has focus; two tests keep every pane view and every key-bound command in the palette
- Pane open with a line opens a large text file at that line in the Large text viewer
- An account switch no longer leaves a stale pending choice when its window ends first, counts tasks claimed on the work queue's own store, and hands a prepared handoff to non-Claude agents too.

## 0.60.33 — 2026-11-17

- Pane backdrops: a dialog about a pane with a backdrop, and a toast about it, are drawn in that pane's colours on its overlay surface
- The memory record keeps each window's page figures (heap, elements, panes, rows) and the exact time of each hour's last line, so a restart between hours is read from real times
- An Anthropic API key can now be used by container agents: the container never receives the key, only the gateway's address and a token for that agent and account that works from that container alone (on Linux; on macOS and Windows from this machine). Agent containers no longer have the raw-socket capability, so tools such as ping may stop working in them, and a container made before this is recreated once.
- Worker-note throttle and sender failure notes: senders who only joined a turn (absorbed) are told of a retryable failure, and a note held by the one-a-minute worker throttle no longer silences the sender's own note
- Vault: the person can share a login with an agent, which then signs in with it in its own browser profile once the person approves (the Share button in the Vault pane follows)
- The Large text viewer reads a page with a gigantic line once, not once per line
- The memory record keeps stalls of the window host's UI thread and of srv's runtime for a year, and App record lists them
- The macOS menu bar's Settings… opens the Settings pane, and its items show their keys
- A dev-build test instance can save a download without the Save As panel, into its own data home, so the download strip can be checked off screen
- Browser pane: when a page has a frame from a site the agent's pane isn't limited to, the pane's banner asks the person to allow that site, so the agent can act in the frame (Allow loads nothing)
- Deleting an agent's own browser profile also removes the logins shared with that agent and the Always it was given.
- Editing the profile a shared login is saved for asks the person again before an agent signs in with it.
- Browser pane: a second frame site no longer replaces the first's unanswered Allow notice; it is shown after the first is answered
- Browser pane: two frame sites reported at the same moment can no longer replace each other's Allow notice
- The colour picker with a "no colour" swatch: the colours are two rows of 7 with the swatch alone in its own column
- The Personal Memory an agent gets after a compaction or in a new session is an index of its files, not their text, and Global Memory its startup file already carries is no longer sent again
- A dev-mode wheel diagnostic for the agent pane: with dev mode on, a wheel event that moves nothing although something under the pointer could move logs one line saying what was under the pointer and what each scroller did (to find the dead-wheel spots no test reproduces)
- The dev-mode wheel diagnostic starts a new run for each stuck gesture, after an idle gap or on another transcript, so a later reproduction still logs

## 0.60.32 — 2026-11-16

- Agent pane: the wheel no longer goes dead where a preview slides under a resting pointer; a preview holds the wheel at its edge only after the wheel scrolled it there
- The Editor opens a text file over 10 MB in a new Large text viewer: numbered lines read a page at a time, go to a line (Ctrl+G), long lines cut short
- Browser: wait for a page still loading no longer says it loaded, and a call that ran out of time says the page may still be loading
- App record says when a window was cut, no longer shows a row new to the top six as growth, and finds a restart between two hours
- Linux: a click in a browser pane's page closes the saved sign-ins list and other menus, and selects the pane, as on Windows and macOS
- Pane backdrops: a menu, popover, tooltip, find bar or hover panel opened from a pane with a backdrop takes that pane's colours, and a Black backdrop's menus and cards can be told from the pane
- A container agent's Vault and Terminal-secret calls are proven by its token, as Browser's are, so its Vault update and the rest are recorded under its own identity
- Whoever sent a message is told if its turn died of a retryable error (rate limit, overload, network) with nothing to redeliver it
- The hex viewer's wheel moves a file of over 400,000 rows by the distance a trackpad moved, not a row for every small move
- The Large text viewer shows a file in a Windows or East Asian code page (Windows-1251, Shift_JIS...) with its real encoding instead of Windows-1252

## 0.60.31 — 2026-11-16

- release and install: each release carries a second signature of its envelope in SSH signature form, made by the same key, so a stock Mac's ssh-keygen can check the release when its openssl cannot; install.sh uses it and refuses a release from the first one that carries it that lacks it
- A headless server can show a Browser pane in its web UI: a Chromium on the server streams the page as JPEG frames over a WebSocket and takes mouse, wheel, keyboard and paste back (off unless the server is started with AGENTMUX_STREAMED_BROWSER=1; this slice is the server side and a probe, the pane in the web UI follows)
- Pane backdrops phase 1, part B: a Backdrop… entry in the pane menu opens an inline picker with the 16 built-ins, a custom colour, polarity, a contrast readout, live preview and Reset; the kit Swatch grid's arrow keys follow its buttons after its options are removed or reordered
- agentmux version names the commit the build was made from
- The web UI of a headless server can show a Browser pane: the page runs in a browser on the server and is drawn on a canvas, with the mouse, wheel, keyboard and paste going back and the pane following its size (when the server is started with the streamed browser on)
- Vault: export the linked entries alone to a .vault file with no value in it, and an import now takes a linked entry instead of skipping it
- The Claude sign-in panel says why a sign-in could not be kept (no macOS login keychain, or a code that was sent without the sign-in finishing) instead of "The login link timed out"
- AgentMux Headless: the server package gets one name everywhere (agentmux-headless files, install.sh --headless, agentmux-headless command), agentmux update and uninstall, and the install scripts are also published as agentmux-install.sh and agentmux-install.ps1
- The agent picker tile's last prompt no longer shows a background task's notification or other notes the CLI adds to the user turn
- A working mark in the Swarm no longer freezes when another computation throws: the shared clock calls each animation directly
- README: the install commands are the site's with a link to All Downloads, the provider lists name only what the picker offers, and voice input is described exactly; the API getting-started page and the CEF maintenance doc corrected
- Voice input switched off in Settings > Recording is off everywhere: the Ctrl+Shift+V shortcut no longer starts it, switching it off stops a recording, and the server transcribes nothing
- A Kanban card, its drawer and the agent pickers show an agent's display name (Tess), not its id (tess-2) (#47775)
- A window tab click no longer does nothing when a binding throws during the switch, and each switch logs one line with its timings (#47767)
- agentmux status shows how many browsers are signed in, asked of the running server (a signed /auth/sessions route and an agentmux-srv sessions command)
- A slow colour-sweep test no longer times out on a busy CI runner and drops a release from the merge queue
- With voice input switched off, the Ctrl+Shift+V shortcut says so and points to Settings > Recording, and a microphone test that is running in Settings stops
- A window tab click clears its switch intent when the backend refuses, even if a binding threw while the intent was shown (#47785)
- Vault batch card: the card in the agent's pane and the one in the Vault pane share their ticks and Vault choice, one key is said as one, a long list of agents is counted, and who may use the Vault follows a change made while the card is open
- History: the store can read frames that clean the streaming deltas of current Claude lines (a message id after the uuid); writing them follows one release later
- Atlas By seat: in a tall pane the agents with no lead stand in the columns that match the trees' width, so the right half is no longer empty (#47748)
- Vault: a linked entry is said to be one in the import preview and in the delete dialog, the export formats line up, and a links-only export is confirmed by what was written
- A release proves the full test suite on the tagged commit in its own job, so a release commit that has no push run of its own (merged in the same push as another pull request) can still be released
- A switch of an agent's account now asks the agent to reach a safe point and leave a handoff first; the composer chip counts down and can switch at once
- Vault: a KeePass export and import carry a linked entry, a batch of links only says recorded, and each other place of a key says what its newest check found
- CI: every build and release workflow installs clippy and rustfmt with the Rust toolchain, so rustup no longer adds them in the middle of a build (the 0.60.30 Linux build failed there)
- Swarm: in a narrow pane a row with no pane keeps its name and role badge (the No pane mark, age and context size give way first), and agents that report to a lead get a guide line down their rows
- Atlas By seat: in a wide pane the agents with no lead may stand in more than six columns, so the cards can grow
- Reviews pane: two tasks that name one pull request both show its review, checks and merge state, checks of an older commit are no longer shown as the current ones, and the task banner has a gap before its Show every task link
- Vault: the check of an entry whose key is a CI secret (a GitHub Actions secret of a repository or an environment) says whether the secret is there and when it last changed, read with the GitHub CLI signed in on the computer. A container agent's check reads it only for an entry the person answered Always for; every read is a line in Audit
- Swarm: the guide line down a lead's reports runs unbroken between rows
- The Audit view shows fleet actions (an AWS credential grant, a seat change, a rename, a pane close) as action rows: who did it, what, to what and how it went, with no byte count or token estimate
- Vault: in an agent's pane, a batch import's card lists its rows before the account and the Vault, so a narrow or zoomed pane shows what the answers allow
- Drone replay: a handled failure in the source run fails again in the replay and takes its error edge, a stubbed for-each keeps its taint, and the loop's elapsed time starts over
- Drone: a run restored from a checkpoint written before failed branches were kept still knows which Join branch failed
- The agent pane's tab no longer shows an unread-messages pill; the count beside its Messages icon stays
- README: cmux is credited for the tabs inside each pane
- Vault: in an agent's pane every Vault card scrolls as a whole above its answers and may take 70% of the pane, so it can be read in a narrow, zoomed pane
- The update button says what it does: Open the download page, with the page for this system and the reason it can't download here; the check retries soon after GitHub's limit ends
- AgentMux Headless runs on Windows: agentmux start, status and stop work there (the server is found by its program, stop asks it over the signed channel, start returns even when its output is a pipe)
- Swarm broadcast: Enter sends (Shift+Enter adds a line), and a Select all on host button selects only this computer's agents
- AgentMux Headless on Windows starts at sign-in: agentmux setup registers a per-user Scheduled Task that runs as you with no administrator rights, through a small program that shows no console window
- Connectors: Reconnect for a Claude or Codex sign-in that stopped working, xAI and Moonshot tiles (text), Copilot under GitHub (text), and an Other agents list
- AgentMux Headless on Windows keeps its data and sign-in key to you alone: a channel folder that others can open is refused with the command that fixes it, the key file is limited to your account, and the server's address is bound for its own use
- When GitHub's API limits update checks, the check reads the new release's files and checksums from its signed manifest, so the download is still offered
- AgentMux Headless for Windows: the package workflow builds, packs and runs a Windows x64 zip, and the release publishes it
- The streamed Browser pane follows a resize while the pane is dragged, no longer reopens a closed page on a resize, and shows a refused address over the page instead of pushing it down
- A window that has been idle for a long time can now reload itself to free memory even with a find bar open: the bar comes back with its text and match, and a pane scrolled into older history, a stuck upload or a forgotten dialog no longer hold the reload for ever
- The agent pane's question panel fits a narrow, zoomed pane: its header wraps, the options keep their height and the answer buttons stay in view
- A failed action in the Audit view says why: its row ends (failed: the reason) instead of just (failed)
- CI: a PR that changes a script test the specs-index job runs, or a script it imports, now runs that job on Windows too
- Atlas: boxes are tighter, the gaps between them close as you zoom in so more of them are in view, and the last-sound line has no note sign
- The streamed Browser pane keeps a server error readable when the connection ends
- Test fixtures that looked like API keys, tokens and private keys are now built from pieces, so the container push guard no longer refuses a push that carries them
- The release-signing tests run on Windows, macOS and Linux with a named stand-in signer, and a test can no longer reach the real signing service
- A test build started with AGENTMUX_TEST_OFFSCREEN=1 now makes no sound and opens no audio output, whatever the sound setting says, and its start line says so
- Toasts: the stack has a row at its top with a clear "+N more" and a "Dismiss all" button, which stays in place while an expanded stack scrolls
- A new widgets.json starts with instructions and a worked example inside it; the file may carry comments, a mistake in it is shown in Settings with its line, and adding a pinned entry keeps your comments
- The Audit pane's last-sound line names the agent, as the status bar's line does, when the sound's row is not in the list
- The Gmail tool shows whether each mail's sender was proven: Google's own SPF, DKIM and DMARC verdicts with their domains, the Reply-To, ARC for forwarded mail and warning flags, plus the raw header lines on request
- Backdrop picker: a previewed backdrop leaves the pane when High Contrast or forced colours come on while its swatch is still focused, and the preview follows a polarity change
- AgentMux Headless on Windows: uninstall removes the install folder and its PATH entry, and setup checks that the program folder is the person's own
- Agent picker: a tile shows your newest prompt when that prompt starts with a quoted CLI block (a task notification, a command's output) and then has your own words
- CI: the Linux test job's last build runs with one job and the retry with one, so its two rustc no longer overlap at 14.7 GB
- The agent's question panel in a narrow, zoomed pane shows the question and the first answer before you scroll, with a smaller header and two compact rows of buttons
- A resync that replaces an agent's controller no longer holds the messages queued behind its turn: the replacement runs them, and what a stopped agent held is dropped when its block is deleted
- Atlas: the zoom buttons no longer slide a map that still fits in the pane sideways on the first click from the fit
- Tooltips: a tooltip goes away when you click its control and stays away until the pointer leaves, including a top-bar widget that is redrawn under the pointer by the click
- AgentMux Headless on Windows: the helper that removes the program file after uninstall starts outside the install folder, so running uninstall from inside it still removes the folder
- CI: a job on main that was cancelled or timed out, with nothing failing, is reported to one standing ci-stalled issue even after main has moved on, and no longer opens a main-red issue
- An Anthropic API key added in Connectors > Accounts can be picked in an agent pane's account menu (marked API); the agent reaches Anthropic through AgentMux's gateway and never holds the key. Spec: docs/specs/SPEC_AGENT_PANE_API_KEY_ACCOUNT_SWITCH_2026_11_16.md
- Colours: the shared palette is 12 evenly spaced hues plus Black and White (14 in place of 16); colours already chosen move to their nearest of the 12, and the pickers show two rows of seven (docs/specs/SPEC_SHARED_PALETTE_12_HUES_BLACK_WHITE_2026_11_16.md)
- The host log now records, every five minutes per window, what is inside a renderer: JS heap, element count, mounted agent panes with their rows and find bars, and how long each recycle blocker has held.
- The host log now says when the UI thread stops for seconds: how long, how big the host was, free memory, swap and disk, and on Linux what the thread was waiting on.
- AgentMux Headless: uninstall is blocked only by another channel whose running server or login service is a program inside the install folder
- Agents update takes model and effort for a Claude agent not on a model route (this machine or another, with host), as the pane's picker sets them; Agents env_set refuses ANTHROPIC_MODEL where it has no effect
- Tooltips: hover tooltips keep showing after an option is picked in a native select with the mouse
- The Windows Headless package leg tests the install layout and uninstall on the CI runner
- install.ps1 -Headless installs AgentMux Headless on Windows: the signed zip, checked against the release's manifest, unpacked for this user only with a current link and one PATH entry; install.ps1 also checks the SSH signature where there is no OpenSSL 3
- AgentMux Headless: the uninstall guard finds an install path in a login service definition as its writer spells it (a % in a unit, an & in a plist or task)
- AgentMux now keeps a local record of its own memory for weeks: every five minutes one line (machine totals, AgentMux's parts and largest rows) in a file for the day, 14 days kept, nothing sent anywhere.
- Release docs: the README's release-assets row and the release workflows' comments say Headless and install.sh --headless
- An AppImage moved or renamed by AppImageLauncher's Integrate starts in the same channel, its Start at login entry follows it and runs without AppImageLauncher's Integrate dialog, and a login entry whose file is gone is logged
- Pane open takes viewer, line, offset and page, so an agent can open a file in the hex viewer at a byte, a PDF at a page or a text file at a line
- The memory record keeps an hourly rollup (min, median, p95, max) for a year, no longer writes window or page names, and no longer skips a line after a slow sample
- A worker's failed turn now tells its leader the cause (rate limit, usage limit) and what happens next, and an agent in error shows the class of its last failure
- Browser pane: a profile's badge is at full strength in the profile menu, and the toolbar's profile icon is readable for a Black or White profile
- Pane colours: a Black or White agent's name reads clearly on every theme, and a focused pane's ring is always stronger than an unfocused pane's border, whichever two colours sit side by side
- Pane open refuses a viewer other than text for a file on an SSH host, which the other viewers can't read
- Agent pane: a transcript row's time and token panel no longer opens under a pointer left resting where a menu just closed; it opens once the pointer moves on the row
- App record: read the memory record (summary, hourly series, export), and the rollup checkpoint survives an empty month file
- A new fileindexlines command tells the Editor where a run of a big text file's lines is, the first piece of the Large text viewer
- Agents update refuses an empty model or effort by name before it changes anything, and ANTHROPIC_MODEL and a model pick follow the definition's own model server
- Agent pane: a tool result's frame goes around all of its text when lines are long (a Tasks claim or Tasks list answer), instead of crossing it

## 0.60.30 — 2026-11-16

- Dragging a single pane tab over another pane's body now reflows the layout live, as dragging a whole pane does, and the tab lands where it was shown
- i18n: the literal-text ratchet covers every .tsx file and the strings written in braces, so its baseline is the real translation work still to do
- The sensitive-message card's Show message button always answers: it scrolls to the message and marks its row (also when the row is already on screen), closes the Messages panel that covered the conversation, and opens the panel on a message the conversation has no row for
- Browser panes: a new pane asks for the keyboard once, when its page exists, instead of up to six times while it opens
- Vault: an entry can record where its machine copy lives (an AWS secret, a GitHub Actions secret or another place). Agents see the place in the Vault's list, and a check says whether that copy still holds the entry's value (same, different or could not read) without showing either
- A very large agent history no longer leaves its pane blank: srv counts an uncounted transcript once, the pane waits for it, and a fork copies only the newest part of its parent's history
- Editor: find in the hex viewer. Ctrl+F searches a file for hex bytes (with ?? for any byte) or text (UTF-8 or UTF-16), on srv, so files of any size can be searched
- A drone's API block can send a Vault entry as its Authorization (or another) header: the person is asked the first time, the call goes only to the https site the drone names with no redirect, and the response is cleaned of the value.
- The nightly performance check can be started with a chosen A build, to place a change between two nights that are not neighbours
- An expect trigger's long gap, kept through the weekly sweep, no longer counts again toward its hourly limit, so a new gap within the hour still alerts
- A file pasted into an agent's working folder is moved to the Trash when its @mention is taken out before the message is sent
- swarm: a stale cloud record of a reinstalled machine is hidden once the LAN lists that machine under a new id, instead of showing for up to ten minutes
- task dev and task init install with npm ci, so they can no longer rewrite package-lock.json
- Browser tool: a link's click answer says something a reader can use, a label's own input no longer reads as covering it, and a wait for idle isn't fooled by a page that says it is still busy
- Help and the shortcut settings name the Meta key "Super" on Linux, as the other key labels already do
- Connectors: OpenAI offers Sign in with ChatGPT as well as an API key, and Anthropic, OpenAI and Google say what each way to connect is, the plans it works with, what it costs and where to get a key
- A Codex App Server agent now sees the pictures attached to a message (localImage inputs before its text), besides the numbered path list
- Shift, Ctrl, Alt or Cmd with an arrow key in the agent input box always selects or moves the caret and never recalls another message
- Keyboard shortcuts: Show puts the caret back on the row, Export without a clipboard tool shows the text to copy, the change notice names the agent, and an import with or without a platform no longer leaves two entries for one command
- Drone: a Run block runs a fixed command in a locked-down container (no network, no mounts, no shell), and refuses values from outside the drone in its command line
- Browser pane: clicking or pressing Up or Down in a login field opens the list of your saved Vault sign-ins under the address bar; the page keeps focus, and nothing opens while an agent's input is reaching the pane
- A drone's API block can be filled for a common GitHub read or write from a preset, and a {{reference | jsonstr}} filter keeps text inside a JSON string
- Check that new global migrations are additive: a test over the registry, and a rule in the migrations docs
- The agent pane's shell drawer is resized from a clear line on the input box's bottom border, above its header row
- Editor: the hex viewer's find drops a search that was running when the file changed, and its narrow find strip keeps the close button with the status text
- A restarted agent's continuation record is cut by section, so what is in flight and the identifiers survive, and it carries what AgentMux knows right now
- A toast over a browser pane now shows above the page on macOS and Linux, not under its native window
- Remove the shell integration folders of instances that are gone, and stop creating the unused db_migrations table in new identity stores
- Drone Run block: keep a command's early output when it says more than a megabyte, and keep the cleanup armed while the container is removed
- The status bar's Restart to update chip no longer shows a tooltip that drew over its panel's buttons
- A Browser click that starts a navigation now waits for the load of the frame that navigates, so its answer names the new page, not the old one
- The macOS server package can be signed with the Developer ID certificate and notarized, so a downloaded tarball is not blocked by Gatekeeper (off until a repository variable turns it on)
- The server's launchd and systemd service files set HOME and a minimal PATH that starts with the package's own folder, and setup --no-service says it removed the service
- Attachment tiles in the composer can be dragged into a new order, and the drop overlay says how many of the dropped files fit
- Atlas: the zoom buttons keep the map centred in the pane, and the wheel zooms about the pointer inside a zoomed pane and for line-step wheels and pinch
- Shell integration cleanup: read an instance's recorded data folder verbatim, so a folder name ending in a space isn't mistaken for a deleted one
- Atlas: the map is formed for its pane's shape on first load, so it fills a tall, square or wide pane with cards a person can read
- A job's poll can ask a site's list over https with a Vault key the person already gave the drone, and a poll never asks the person
- Drone: replay a finished run from a step as a new run (replaydronerun): its blocks that send, file or start say what they said before unless asked to run for real
- Windows releases publish the frontend's source maps as one archive beside the installer, and scripts/source-maps.mjs checks a build's maps and decodes a stack from an installed build against them
- Reviews pane: every task's pull request and its review state in one viewer (GET /api/v1/reviews)
- A browser that is not signed in to a headless server now says so and names the command (agentmux open), instead of a reconnect loop ending in Press Restore
- agentmux start, setup, status and doctor now say when another AgentMux version holds the shared folder and what to do, and the service no longer restarts the refused server every few seconds
- Attachments for container agents: copies go into the pane's working folder instead of being refused
- Atlas: the pane zoom keys and Ctrl+scroll now scale the bar and the cards, and the map is fitted to the room that is left
- Drone: a Join reads which branches failed per pass of a loop, not from what a branch last left behind
- An attached PDF's tile shows its first page and an attached video's tile its first frame, drawn in the window from the stored file
- Internal: the server's core now builds as its own package (agentmux-srv-core) next to the server layer (agentmux-srv); no change in behavior
- A forked agent keeps its parent's running summary when only the newest part of the history is copied, and a long summary is read back whole
- install.sh: uses an OpenSSL 3 from Homebrew or MacPorts to check the release signature when the system openssl cannot, and says plainly which check ran; refuses the macOS Intel server up front; says to install ca-certificates when curl cannot check certificates; prints the full path and the PATH line after installing into ~/.local/bin
- Agent pane: the picker (no agent chosen) and a history tab no longer show the "agent is running, its history is loading" banner after 20 s
- Linux: removing the .rpm takes its folders under /opt/agentmux, and the release's upgrade check removes the new package and checks nothing is left
- A press that starts on a button (pane, window-tab, pane-tab and document-tab close buttons and the rest) never starts a drag or a tear-off
- A drone's node says which {{trigger.…}} fields it reads are typed and which are outside text, from each job's trigger
- The headless server finds agentmux-bashwrap beside itself in the server package, and serves the web UI's files only on its own addresses
- A browser that used one headless server version shows the new interface after an upgrade on a normal reload: the page and the files without a hash are revalidated by their content, and no file carries a fixed date
- Agent pane: an attachment tile in a sent message reads the same as in the tray (it no longer washes out on the message's inverted bubble) and a sent PDF's tile shows its page count
- Keyboard shortcuts: the import preview no longer says merging replaces your keys for a command it only adds a key for on the other platform
- agentmux: logs --since, status shows the service, doctor checks the Node.js minimum, sign-in probe gives up after 3 seconds
- A new agent is linked to its account when it is created, so its first start finds it and does not come up Not signed in; a signed-out agent's failure row offers its linked account
- Fix a stray non-UTF-8 byte in the tab drag code that broke the Linux frontend build
- CI checks that every tracked source file is valid UTF-8
- The status bar counts every pending Vault request whatever pane asked, and no longer counts a Vault wait twice
- Show in Help's shortcuts goes to the Settings pane you already have open in another tab, and a pane opened from the widget bar is no longer hidden behind a magnified one
- Keyboard shortcuts: importing a key with no platform that only one platform takes (a ⌘ key on a Mac) now imports for the other platform instead of being refused
- Pane backdrops phase 0: the pane colour scope (properties, registry, PaneScope), the aliases it re-resolves, and the colour-literal ratchet's per-file list
- The log now has a per-pane frame-time sample while the person scrolls or types, and a slow-flush line that names the pane
- Tasks: a new get action returns one task whole (the brief it was filed with, its card and history), so an agent can re-read a brief after a compaction
- A websocket message handled in 200 ms or more is named in the log (kind, size, block), so a long UI freeze says which message caused it
- A colour Swatch and SwatchGrid in the UI kit: a choosable colour sample with radio semantics, a ring on the chosen one, arrow-key focus and a hover or focus preview
- The Windows installer honours /NOICONS (no Start Menu folder), and an installed AgentMux removes the files of versions older than the previous one from its runtime folder ten minutes after it starts
- Pane backdrops phase 1, part A: a pane's backdrop record in block meta, read into the pane's colour scope on its frame (nothing in the UI sets one yet)
- Atlas: in a narrow or square pane, a leader's reports wrap into rows so a large machine fits at a readable card size
- The status bar shows one summary of what waits on you: agents running, asks, browser, Vault and Kanban tasks as an icon and a number each, with one list that goes to each
- A container agent is never made from the retired agent-claude image (it becomes the base image, never the developer one, and a container already made from it is recreated), a container whose image lacks agentmux-bashwrap or agentmux-mcp is refused at start with a plain message and stopped, and update_container changes the image the next start uses
- Agent pane scrolling stays smooth while several agents stream: a frame flushes at most three panes and stops once its flushes take 8 ms, and a pane nobody is looking at can flush less often
- Dragging a pane or a pane tab shows drop guides over the hovered pane: each spot is a small picture of the layout its drop leaves, and a drop into another window tab lands once, from a pinned tab too; on Windows the carried pane fades over the guides
- Attachments for container agents: a document's extracted-text companion is rehomed too, not left pointing at a host path
- Swarm: a parked agent whose pane is back no longer shows a red "its tab is still loading" note; a slow show after a successful open is a short info notice
- A test build started with AGENTMUX_TEST_OFFSCREEN=1 creates every window off-screen and never saves that position, so a tester's window no longer shows on a real display
- Pane backdrops: the agent pane's panel, modal, hover, tab strip, solid-block and grey colours follow a pane's backdrop, and a test fails when the pane reads a fixed colour the backdrop does not reach
- Pane backdrops: toneMove makes a colour read on a surface by moving its lightness only, proved over the terminal palette on a pale and a dark surface
- CI: a PR that changes more than Rust files and documentation runs the production frontend build, so a break only the bundler sees cannot reach main
- Kanban: a task's brief is kept whole when it is edited or filed from the board (it was cut at 4000 characters), and text over a limit is refused with the limit named instead of cut
- Pane backdrops: the agent pane's transcript colours from the terminal palette are moved to read on a pane's backdrop, from the active theme's own palette, read once per theme change
- The status bar's list keeps the asks that ended in the last two minutes, so a tone you heard after it was answered elsewhere can still be traced
- A stopped container agent keeps its queued messages instead of restarting; a send to a container agent mid-turn answers queued, not injected; Agents delete says the workspace folder is kept; a fake-image test covers the missing AgentMux tools
- The status bar's list also keeps asks that only another window's agent reported, and keeps the requester's name when its pane closes first
- Kanban: a task's drawer has an Open PRs button that opens the Reviews pane at that task's PRs
- The status bar's ended-asks list no longer records a hidden Browser wait as answered, or one ask twice
- CI: the Linux test leg builds the core and the server layer once; the two alone builds now name the same packages as the run after them
- The status bar and the waiting tone now cover a browser pane's camera, microphone, location and notification prompts: a person's own pane says what the page wants, and an agent-driven one is announced for its countdown
- A macOS test build with AGENTMUX_TEST_OFFSCREEN=1 now never shows a window (every way to order one in is blocked, and a watchdog stops it if one is on the screen), instead of refusing to start
- Vault: an agent's show of an entry leaves out the AWS profile its machine copy is read under, and a check whose place was changed while it was being read says so instead of answering for the new place
- Browser pane: the saved sign-ins list under a login field now closes when you press anywhere else in the app (another pane, the address bar, the tab strip)
- The status bar's last-sound item redraws at most once a second, which gave back about a fifth of the UI's CPU in busy windows
- Browser pane: no saved sign-ins list in a user name field that has no password field yet (the first step of a user-name-first sign-in), where a pick could not fill
- Vault: an agent can copy up to 40 secrets from AWS Secrets Manager under one approval (import_batch); the card has a row and a tick per secret, and Activity shows a batch's lines together
- Browser pane: after you pick a saved sign-in with Tab, focus stays where Tab sent it instead of jumping back into the filled field
- Vault: a linked entry records where a key lives and who reads it, and holds no value. It has a check that reads only the place's description, badges in the pane, and a batch import can make one per row without reading anything
- A sent message's attachment strip wraps onto more rows when its +N is opened, so every tile is reachable, and folds again with a Show fewer tile
- A pane backdrop keeps primary text at 4.5:1 on a hovered or selected row, for mid-tone custom colours too
- A container agent's gh works through timeout, xargs, env and scripts too: gh on PATH asks AgentMux for the repository's token, and a gh command with no repository says to add -R owner/repo
- Vault: a batch import card says which agents may use the Vault it saves to, lets you send the list to another Vault, and a batch of links goes to your Fleet Vault when you have one
- A hidden window still drains its streaming panes when it is hidden after a frame was requested
- A backdrop's transcript colours read at 4.5:1 on all three of the pane's layers, on mid-tone custom colours too
- A macOS test build with AGENTMUX_TEST_OFFSCREEN=1 is now an accessory app: no Dock icon and no activation
- The Store install's update row now says what Update in the Store does and that a Restart now button appears once it is downloaded; the Store check logs what it listed
- Swarm: the minute log line says how many animated marks are on screen and how many are behind the clock
- README: the widget tables rebuilt from widgets.json (Settings on the bar, Atlas and Reviews added, Media and Jobs removed from More), and the menus, sections, MuxAPI counts, Local-first, architecture, build, release and artifact sections corrected against the code

## 0.60.29 — 2026-11-15

- A Drone run can be cancelled, which stops its Agent block's process, and a block can have its own timeout; a drone job can use a timeout and cancel_other
- A drone block can retry infrastructure failures, route a failure down an error edge, and a run announces each loop pass and each limit it meets
- An event-triggered job starts at most max_per_hour runs in any hour (default 30): the events beyond it are one collapsed skipped row with reason rate, and the first raises the usual alert.
- Compact in the narrow composer strip has its own icon (four arrows in to a dot) instead of the size glyph the tool panel uses.
- Auto-approve lasts what was asked for or less, a Save or Update click asks in or out of a form, a click answer says when no approval was asked, and the Save prompt marks values the page already had
- Pane rename takes target "file": an agent renames a file or folder in its folder and every Editor tab open on it follows (spec: docs/specs/SPEC_EDITOR_TAB_RENAME_2026_11_14.md, section 14)
- A drone job can start when AgentMux reports an agent's turn ended or an agent failed (the app_event trigger)
- Browser generate_password on a password-change form: asks the person every time, keeps the new password beside the saved one until the form is sent, and the old one 7 days
- A drone job can start when files in a folder change (the file_watch trigger): one run per burst of changes, names only
- Editor: a hex viewer for any file (offset, bytes and text, go to offset, selection and copy, data inspector), Show As on a tab's menu, and srv serves parts of files past 500 MB
- A file_watch test no longer expects two folders made in the same clock tick to differ on Windows
- Drone jobs can start from a local script: a webhook_local trigger runs on a POST to this computer's own address, checked by a secret, and the run reads the JSON body
- Drone jobs can start when AgentMux starts: an app_event on app.started, with upgraded and the version it came from, so a health check can run after an upgrade
- A file_watch trigger on Windows notices a folder that was removed and made again at once, by its file id and not its creation time
- A release tag is built only when the push run of CI on main for its own commit has finished green
- A Drone template checks the machine after an upgrade: agents running, MuxBus connected, LAN peers answering, then one line to the leader or a task for the steward; the App query block can list all agents
- Vault: choosing another Vault key for a setting takes the setting off the key it used before, and the Vault's history says so
- A window whose tab display stops no longer stays blank: the display check repairs it and offers Reload Window, errors in a window-focus handler no longer stop the screen from updating, Reload Window is in the menu and the command palette, and an agent pane that has not started says so with a Reload button
- The specs index groups by area, shows each spec's status and what replaces it, and lists the history and compaction specs under their areas
- A job can poll AgentMux's own state: a poll trigger asks the tasks, jobs, agents or LAN peers question every so often and starts one run for each new item.
- A job can be a dead man's switch: an expect trigger starts a run when a watched job has had no good run within a set time.
- A poll trigger's first look claims its marker and the items already there in one step, so a crash or a second instance cannot start runs for them.
- fix(srv): one panic under the message handler's lock no longer stops all agent messaging until a restart; the build-slot idle note is delivered inside the runtime
- A notification bubble is no longer drawn behind a native browser pane: the toast stack cuts a hole in the pane like a menu does
- The status panel's channel row is labelled Channel again (it read Data in); the build kind stays
- A pasted, dropped or picked attachment in the agent composer now always shows its remove (x) button, not only while the mouse is over its tile.
- The command palette's search row is balanced: the magnifier has the same room on its left as ESC has on its right.
- Browser capture can save text that has no ref of its own: by the label beside it (near), with a prefix or pattern guard, or from the page's own copy button without the system clipboard; a revealed secret in a secret row is listed as unread with a ref; unnamed icon buttons get a hint from their tooltip or icon
- Drone runs keep a checkpoint after every block, so a run's state is stored step by step (first step towards resuming a run after a restart)
- An expect trigger finds a watched job's last good run even behind many newer failed runs, and a gap that lasts past a week does not start a second run.
- The hex viewer shows full rows again when a file gets shorter while scrolled to its end, and leaves a sideways swipe to the browser in a large file
- A Drone run notes in its checkpoint that a step with effects is running, so a restart can tell it may already have acted
- feat(srv): srv counts its own panics and the app shows a storm (status bar dot and notice, a note to agents); /health and app.health report the messaging path as ok or degraded
- The status bar's backend dot turns amber or red, with a notice, when srv is panicking repeatedly (it can leave agents unable to hear each other)
- A Drone run left running when AgentMux restarts goes on from its last checkpoint instead of being marked interrupted
- srv: a panic storm while the message handler's lock is stuck no longer stops the panic reports (the note to the agents is delivered on a thread of its own)
- The status bar's srv panics warning clears when the backend restarts, instead of staying until AgentMux is restarted
- A Drone run stopped inside a step with effects waits for an answer: run the step again, skip it with an output, or cancel the run
- Drone: an API request that times out is no longer retried, and a loop left at its limit no longer takes its guard's error edge
- Drone: the cost a person or agent supplies when skipping an interrupted step counts against the run's cap
- Drone: a Wait block stops a run for a time or for an event, keeps where it waits, and goes on after a restart
- Drone: a Wait block's own time limit is kept across a restart instead of starting over
- Drone: a Drone block calls another drone as a step, on the caller's remaining budget
- Drone: an event wait whose limit already passed fails before it opens its key again
- Drone: a Join block brings branches back together (all, any, n of m), and can leave a failed branch out
- Drone: branches that are ready together run together, up to four at once with one agent at a time, and a restart asks about each block that was running

## 0.60.28 — 2026-11-14

- Kanban: pick, create and manage several boards from the pane, move a task to another board, and copy a task's full ref
- the release builds the AgentMux server package: a tarball per platform for Linux and macOS, x64 and arm64
- Comment density Phase 1: condense most of the second half of server/reactive.rs (code unchanged)
- Importing a Chrome or Google Password Manager export makes its logins usable in the browser: each site becomes an exact origin, you pick the browser profile, and the logins go to that profile's sign-in Vault
- Drone Condition: tests pin that a {{reference | filter}} reads its filters in the expression and simple forms
- Comment density Phase 1: condense the schema version history comments in storage/migrations.rs, second part (code unchanged)
- Core tests: route_credits and worker_notes tests run commands through the core fixture's reducer state instead of server::AppState, and the worker-of content type comes from backend::agent_seat (prep for the srv-core split)
- Internal: the transcript tail reader moves from the server to backend::transcript::tail so the modules below the server can use it (prep for the srv-core split)
- Update the HTTP client (reqwest) from 0.12 to 0.13: outbound HTTPS now checks server certificates against the operating system's trusted roots instead of a bundled list, on the same ring crypto
- Comment density Phase 1: condense the last comments in swarm-model.ts (code unchanged)
- srv: the identity and ambient code reach the sign-in hook, the CLI locator and the auth-dir helper through the core, not the server layer
- Browser address bar: the completion shown after what you type stays highlighted while you type its next letters, instead of blinking off and on at every key
- task dev's Vite file watcher skips every directory it never serves (crates, docs, any target-<name> build dir) instead of holding a handle per file in them
- Skill cards and details show the installed version of the app and flag drift from the version the skill was last tested on
- Atlas: select agents on the map (Shift and drag a box, or the Select toggle) and Broadcast, Stop or set the Supervisor mode on them, with the Swarm's own confirmation and results
- srv: the agent message route and the headless start flag live in the core, so the supervisor and the build cache cleaner no longer reach into the startup code
- the .deb and .rpm require ca-certificates, and agentmux doctor says plainly when a Linux machine has no system certificates
- Atlas: a message between two agents draws a line from its sender to its receiver as it happens, and a task one agent hands another a dotted, numbered line
- Internal: the container listener's router tests and the Docker listener and turn checks move from backend::container to the server's tests, since they build the whole router (prep for the srv-core split)
- muxspect instances lists the AgentMux instances running on this machine, and muxspect --channel <name> reads another one's list, describe, dock, layout and verify-sender
- srv: the held-jekt request, the session snapshot and two RPC request types live in the core, and the route-table tests live in the server layer
- scripts/release.sh reads every pending changeset in one awk process instead of two per file, so a release with 150 changesets no longer spends minutes starting processes on Windows (output unchanged, pinned by a new byte-for-byte test)
- Run test on an installed computer-use skill files its test task for an agent you pick
- Comment density Phase 1: condense the last comments in server/reactive.rs (code unchanged)
- Internal: the Tower viewer-pairing test and the move-here tests move to the server's tests, with test-only helpers on the persistent controller and the peers module (prep for the srv-core split)
- Comment density: move the storage schema version history out of migrations.rs into docs/architecture/STORAGE_SCHEMA_VERSION_HISTORY.md (code unchanged)
- Host: the browser pane label format is read and written in one place (no change in behaviour)
- The Vault imports Proton Pass (zip, JSON, CSV), Enpass (JSON, CSV) and Sticky Password (XML) exports
- A computer-use skill's reference crops are checked against the installed app version, not only the last test
- Comment density: move the reasoning behind agent-pane-state fields, commands and events out of types.ts into docs/architecture/AGENT_PANE_STATE_NOTES.md (code unchanged)
- Atlas: an agent's card shows host or container, its branch, the tasks it holds with their pull requests, and for an agent on another machine its account and who else is on it
- srv: the relay delivery and controller teardown tests get plain stand-in hooks defined in the core, not the server layer's
- Tests: the page's new-password rules and the agent's signup probe are run on the same forms and must agree
- Memory > Skills: a computer-use skill's detail can show each reference crop image
- A pane dropped on, or opened in, a tab whose panes are all minimized now arrives expanded there; before, the drop was refused and the pane went back
- Agents and the other instances' agents now say whether they run on the host or in a container (the Atlas map and the Swarm read it)
- Internal: a release builds the server package only for Linux x64, Linux arm64 and macOS arm64, so it never waits on a scarce runner; the Linux build runs under the memory guard, the no-certificates check pulls from Amazon's public mirror by digest, and the programs carry a build time stamp
- Vault: an agent's new account can be allowed with Always for that agent on that site, kept in Settings > Browser with Revoke
- Atlas: two task numbers that would land on the same spot (two tasks handed to one agent, or a task and one handed back) now sit next to each other instead of one hiding the other
- Release builds no longer restore or save a build cache; they use their own
- Atlas: reviews, check results and merges of agents' PRs arrive as review-flow, checks-flow and merge-flow events and GET /api/v1/pr-flow (ids, states and times only)
- Swarm: in a narrow pane a row no longer pushes its Supervisor button past the pane's edge when the status chip is long (a question, with its seconds); the context size, then the name, give way first
- A late notice (SIG=expired) reads 'signature expired (arrived late)' in muted tone on the Needs-you card and the message tags, not 'Sender not proven'
- Memory > Skills: a skill card's facts wrap instead of cutting off the installed version
- Hand-started builds build main's history only, as the macOS build already does
- This machine's agent containers and the container runtime's state reach the frontend: a container-status and a container-runtime event, and GET /api/v1/containers (names and states only)
- Atlas: a review, CI or merge notice may carry a short list of flow objects, so a ready-to-merge notice shows both the approval and the passing checks
- Swarm: a seat badge sits right after the agent's name, and a wide row's parts give way so its Supervisor button stays inside the pane
- The release is uploaded as a draft and published in one step
- srv: the server's core is its own library target, so the core's tests and the server layer's tests are compiled apart (no behaviour change)
- A resumed agent is told truthfully that a tool it loaded before an upgrade keeps its old description until a new session (loading it again returns the old one), instead of being told to load it again
- Swarm: a seat badge with too little room is cut with an ellipsis, then not shown at all, never as a stub that costs the status word its room
- The Swarm lists the account's other machines that are not on this network as a cloud tier (read from the relay, verified, display only), and Presence who reports their agents' states
- The updater's install-kind test no longer fails on a host whose umask makes new folders group-writable
- Release builds print a phase table and a memory line
- CI: a shipped build never has the test-only feature (a check on the build commands, a check on the resolved features, and a release build with it on does not compile)
- Pane header: focusing a pane or working in it brings its active tab back into view after the header was scrolled away, and a revealed tab no longer lands under the edge fade
- Atlas: a container agent has its container as a frame round it, the review bot and CI are nodes with a line to each agent whose pull request they worked on, and the account's other machines are marked as the cloud tier
- A LAN peer's advertised WAN instance id tells apart two machines with one name and channel in the Swarm's cloud tier
- Fix: the server and the MCP server no longer crash at start on a Linux machine with no system certificates; https requests fail with a message that says to install ca-certificates
- Browser hand-off: the answer, handoff_status and the pane Log say how long the banner was up and who answered, and a Done within 5 seconds tells the agent to check the page really changed
- The status bar's last-sound click now pages back to the sound's row when 50 or more entries were written since it
- Tasks: an edit that names who a task is for is refused, a refused claim by id says where its target stands and how to go on, and the list says who a task is for and who holds it
- Browser snapshot: the text of a label that no field is named by (a sentence beside a Yes, update button) is shown, not hidden
- Jobs can now be triggered by events: a job definition accepts an event trigger (source and filter), and a firing event starts the job's drone run once per event id through the normal admission checks.
- Browser: a click on a brand or plan with Pay in its name (Kakao Pay, Apple Pay, Pay-as-you-go) no longer asks as a payment; a real payment under auto-approve says why it asks
- Files: renaming on an SSH host can no longer replace a file made at the new name at the same moment; the rename itself now refuses a taken name
- Browser key: the answer says when a custom list closed or took an option, instead of reporting that the focused field did not change
- Editor: double-click a document tab to rename its file in place (also F2 and the tab's menu); an untitled document is saved under the typed name. Every Editor tab on a renamed file follows, in any pane or window. Spec: docs/specs/SPEC_EDITOR_TAB_RENAME_2026_11_14.md
- Internal: the HTTP client's certificate tests run on Linux only, where the SSL_CERT_FILE variable names the certificates
- An event-triggered job can carry a delay of up to a week: its run waits as a scheduled row and starts when due, and an event's data is now kept with its run, so a delay, a wait for its turn or a restart does not lose it.
- Voice input reads its Groq key from a Vault entry instead of plain text in settings.json; a key already there moves into the Vault
- Test: the agent pane's first-screen history tests run on fake timers, so a loaded CI runner can no longer time them out
- Browser snapshot no longer repeats a label's text when the label wraps a field that has a value
- Browser reads never return secret-shaped or secret-labelled hidden text; capture saves it
- Status bar: the Kanban's Needs-you tasks show in the waiting count and as a row in the list of what waits on you
- Test: the composer strip's compact-form choice counts the anchor row's own wrap
- The Messages panel's unread count now also shows on the pane's Swarm row and its tab, and a message in the panel has an Open in Audit link that opens the Audit at its row.
- Vault import from AWS no longer fails on Windows when a secret's fields hold characters outside the console code page

## 0.60.27 — 2026-11-13

- ci(release): the winget job opens the AgentMux.AI version-bump PR in winget-pkgs per release, off until WINGET_SUBMIT_ENABLED is set
- A registry lookup keeps refusing two launches of one template as a collision (#46578)
- The add-account form's Name and Display name hints now follow the chosen provider instead of staying GitHub's
- fix(drone): save a numbered graph version on every drone save
- A template package can carry a Drone graph (graph.json): the graph is checked when read, and the approval prompt gets a summary of it
- A Drone template can be made into a drone (jobs.templates.make_drone), and a job made from one runs that drone
- Drone module B: run state reducers and checkpoint diff encoding
- AgentMux ships three Drone templates: a scheduled report, a check that files a task only on a problem, and a two-agent hand-off
- Claude sign-in: a pasted code no longer hangs up the login helper before it can finish, and a sign-in that ended says so instead of reporting a timeout
- A container agent's gh command is read after a leading -R/--repo, so gh -R owner/repo pr merge, release and api commands take the same container steps and text check as without it
- A container agent's push sends the remote ref it updates and whether the push creates it, so the host's guard also checks the name of a new branch or tag
- Drone: write the Transform evaluator (module A)
- A container agent's gh merge reads the whole repository named with -R, --repo or GH_REPO and takes only OWNER/REPO or github.com/OWNER/REPO, and the attached -Ro/r form names the repository for the token and owner-tag steps
- The macOS packaging test follows srv's helper-app signing step again
- Linux: after an in-app upgrade of a local-build channel the AppImage registers its desktop entry under the recorded channel, so the taskbar shows the AgentMux icon instead of the generic cog
- A drone's Notify block tells the operator with an OS notification: a fixed title and a text whose outside values are quoted
- Dragging a single pane tab over another pane's body now reflows the layout live, as dragging a whole pane does, and the tab lands where it was shown
- A guard test keeps every pane view under the one Suspense boundary that leaves it in place while a read is pending
- Splitting the agent-CLI install task into named steps and testing it against a fake npm changes nothing a user sees
- dev-seed prints its usage for --help and -h and refuses an unknown option, instead of seeding an agent
- The dev-seed home guard refuses a home it cannot resolve, and falls back to the JS realpath before it, so a Windows junction alias of the real data folder is not let through
- A floating pane's edge-resize cursor no longer restyles the whole document when the pointer crosses the edge band
- Connectors' GitHub section says this computer's gh-agent gives agents their GitHub identity when it does, instead of a note under every status
- A registry lookup keeps refusing two launches of one template as a collision
- The network popover keeps its header and MuxBus section on a short window: it fits the window and the LAN peer list scrolls inside it
- A headless srv that serves its own UI signs a browser in on loopback: agentmux-srv open mints a one-time code, shows a check phrase and asks the person to confirm it before the session goes live
- The MCP config ownership check follows symlinks and junctions before it collapses .. in a working directory, so a project reached through link/.. is not read as AgentMux's own folder
- i18n: the Keyboard, Notifications, Sounds and Recording settings and the Advanced placeholder read from the dictionary
- Dragging the Editor's tree divider in a narrow pane starts from the width the column is drawn at, so the divider follows the pointer
- A drone's App query block reads AgentMux's own state: MuxBus delivery, one agent's availability, and Kanban tasks by holder, state and PR link
- The overlap note when you open a PR no longer names agents whose branch is already merged, and ignores the changesets a release PR deletes
- App logs: a contains text keeps its spaces, so " store " no longer matches "storefront", and a text of only spaces is a real filter
- A pane that is fading in keeps fading when another pane opens, closes or is swapped during its fade, instead of disappearing and fading in again
- Settings > Advanced has a field for the model route's daily spend cap, and the stop card says where to raise it
- i18n: the history usage popover, the history search in the composer and the AgentMux connect panel read from the dictionary
- The agent view keeps the topmost visible row, or the hidden-rows line that now holds it, in place when you change what the pane shows
- Drone module B follow-ups: exact mixed-sign sums, declaration cap, diff round-trip guard and step ceiling
- An agent stopped at its route cap that leaves the route and returns the same day gets its stop card again
- Splitting the MuxBus sign-in token loader into named steps, with tests first, changes nothing a user sees
- fix(drone): serialize drone version saves and the definition write
- A failed title-recovery call waits its back-off from when the call ends, not from when it started
- A Drone Condition splits its expression at the operator it was written with, so a reply or field that holds == or < can no longer change what is compared
- The spend cap ends an agent's turn with the harness's interrupt, so its process stays up, instead of killing it
- The container push guard reads an annotated tag's message by what is pushed, whatever the ref is called, including a tag wrapped in tags
- Hardening: a Windows srv started with a bare environment gives itself and its children a SystemDrive, so the shell no longer has a literal %SystemDrive% folder to make (#2524, not yet reproduced)
- Vault cards: a card field in a payment provider's frame (Stripe, Braintree, Adyen) is filled in the frames of that provider, asked about and granted as that frame on that page, and typed key by key when the field ignores a set value
- Tasks: an update or submit without an attempt on a task that was asked about is told the attempt it holds
- A Claude sign-in's PTY writer is put back only while its own login is still the current one
- Browser: a click on a page that is not being shown (a minimized or covered window) no longer answers "done" when nothing was clicked; a click the page never receives is reported as not delivered
- Compact, then switch: the switch is cancelled when its compaction fails or is interrupted, instead of waiting for any later compaction
- Archiving or clearing an agent's conversation now forgets its cached image count, so a new conversation in the same zone is counted from its top
- A Drone can loop: a cycle must pass through a Condition, which limits it by iterations, cost and time, and a run now goes block by block through a step scheduler
- Two drones that each have a Task block with the same node id, target and dedupe key no longer share one open task
- A drone's Message block sends the way an ordinary message does: to an agent in another instance, over the LAN or the relay, or held for an agent that is out of quota or not running, instead of failing the run
- Splitting the stale-resume state machine's update into one function per event, with its whole transition table tested first, changes nothing a user sees
- CI: the Ubuntu test step's watchdog also ends the step when the runner is out of memory with swap to spare, and the merge queue's tests are killed after 2 minutes
- The container push guard refuses a push whose object is not a commit
- Tasks release takes handback: a task outside your area goes back to the pool with no attempt used, is never parked as failed, and an unnamed claim won't offer it to you again
- A drone's Spawn block starts a worker of an agent with a brief, through the same path an agent's own spawn takes
- i18n: the History pane's Storage tab reads from the dictionary
- A terminal that prints without end no longer lets the store's write-ahead log grow on a slow disk: the writer's own checkpoint waits for the background one instead of being skipped
- The Drone pane's node types and buttons no longer clip in a thin pane: they get their own rows and the types collapse to icons
- Message-flow event and recent list: srv reports which agent messaged which (ids and times only) for the Atlas map
- The loop guard's interrupt goes only to the process whose reader saw the loop, so a replaced process can no longer interrupt its successor's turn
- A browser the person signed in to a headless srv can close an agent pane: it counts as their window for the window-only actions, until it registers as an agent
- agentmux-srv open proves it holds the key to a headless srv, and the srv proves itself to open at its own address, before open sends anything; the key is never sent, and open finds the web port beside the key file
- Split the stale-subagent reconcile pass into named steps, with its outcomes pinned by tests first (no behaviour change)
- A drone's App query block can read the LAN peers and the recent runs of a job
- A Drone can keep state with reducers (append, merge, add), shape lists with a Transform block, run a block once per item with a for-each, and a graph where two parallel branches replace one variable is refused
- Dragging a pane over a tab with a browser page no longer shows the page for a moment on top of the moving panes: the layout waits until the page is really hidden, not for two frames
- A signed notice that waited at the relay for a host that was off is no longer read as forged, and a signed message is accepted once
- On macOS and Linux a browser pane now moves with the other panes while a pane is dragged, and a dragged browser pane shows its TEAR OFF sign as soon as its page is out of the way
- Vault cards: a command's output can be captured into a whole card (number, expiry, security code, name, ZIP) or into the expiry of a card that exists, and the output is cleaned of every part
- New Atlas pane: every agent on every machine as a map, by machine or by seat, with lines from each lead to its reports
- CI: the merge queue's Ubuntu test job is ended after 28 minutes, not 50, so a stalled one holds the queue for 33 minutes at most
- A turn the loop guard or the spend cap ended now shows why it stopped in the transcript, instead of a generic agent error
- A model route agent whose context stays more than 1.5 times its compaction budget is sent /compact between turns, and its pane and leader are told if two tries do not bring it down
- Task-flow event and recent list: srv reports tasks filed, reassigned, started and handed back (names and numbers only) for the Atlas map
- Every close or dismiss control is one kit CloseButton that turns red on hover, press and keyboard focus, in the pane header, tabs, panels, banners, lightboxes and dialogs; a repo check keeps a hand-built close control from coming back
- A pane's dialog backdrop fades out when it closes instead of vanishing in one frame, so the conversation behind a sign-in panel no longer flashes bright when the agent moves to the new account
- Move the agent shutdown event types and the reason cleaner into the srv core, the first step of splitting the srv crate (no behaviour change)
- The headless web UI's served policy allows the code highlighter's WebAssembly engine (and nothing else of the kind) and base addresses on its own origin; index.html's two inline scripts are a file; a session also ends a week after it was confirmed; a signed-in browser can sign itself out (command palette: Sign Out of This Browser)
- A click on a system-info chart (CPU, memory, disk, network) now gives its pane focus; uPlot was swallowing it
- The detail line under a session divider (Session continued, reconstructed context) and the day chip in history read in every theme: they use the secondary text colour instead of a white wash that was invisible on light themes
- Voice input: clicking the mic with no transcription engine set up now says so in the pane, with a button to Settings > Recording, instead of turning red and doing nothing; while it listens, the mic shows how loud it hears you, and srv logs once when voice is asked for with no engine.
- A message to a running pane no longer takes a model change's trial from the pane that relaunched on the new model
- Windows: the input-watch no longer warns that keys "went to the app" for every key typed with an overlay pane selected, and the log shows which view Views gives the focus when a pane page takes it or a click lands
- Browser: a click that starts a navigation answers, and wakes a waiting agent, with the page it landed on, not the page it left; the MCP says the signing key is still being fetched in the first seconds after it starts
- The New agent form defaults to a container when nobody chose, following the agents:defaultruntime setting like spawns do
- Internal: the drone types and the drone store move into the storage layer, as step 2 of splitting the srv crate
- Vault cards: Browser capture can save a card a page shows (a virtual card, a bank's show card details) as one new card entry, each part read from its own element and never returned
- The status bar keeps the token count's red dot, which says AgentMux's own model calls are failing, at the narrowest fit tiers: the counts go first and the dot is left
- The Memory pane's token strip toggles end a too-long option in an ellipsis in a narrow pane
- Internal: the jekt seal and the arrival check move into the backend layer, as step 3 of splitting the srv crate
- agentmux, a command that runs and manages the AgentMux server on the headless channel (start, stop, status, open, logout, logs), and agentmux-srv logout
- A Swarm agent row in a very narrow pane shrinks its name and end chips instead of overflowing, and its summary line stays on one line
- A pane dragged over a browser pane on Linux gets its landing zones: a hole that covers the whole page now hides the pane instead of leaving a one-pixel strip that kept the page as the drag target
- agentmux setup, doctor and a systemd or launchd user service, so the AgentMux server can start at login
- Tests: the muxbus wan_lease holder tests no longer fail on a machine whose host name is the literal they used (#2550)
- A signed notice whose genuine signature failed only the age rules now reads SIG=expired, not SIG=invalid; it keeps TIER=sensitive and the stop
- The build slot keeps the order in which waiters arrived on a slow machine: a waiter whose process is alive is no longer dropped from the line for being slow to touch its ticket, and a ticket removed by mistake is written again in its place
- Tasks list and the Kanban drawer no longer show a claimed task's earlier hand-back reason (agent stopped, agent quit) as if its running holder stopped
- Internal: the relay's delivery path reaches the server's holds and file steps through a hook registered at startup, as step 4 of splitting the srv crate
- A request an agent takes back records who ended it in the same step that settles it, so a person's Cancel is never read as the agent's own
- The composer strip's account never shows a shorter form in a wider strip: once collapsed it takes the widest address form that collapsing the view chip makes room for
- Vault cards: when no card is saved, an agent can ask the person to type one (Browser request_value, kind card): the approval question shows a card form, fills every card field of the page, and keeps the card only if the person says so
- The close-button check also covers .ts files, more icon names and glyphs, controls labelled Close or Dismiss, and a stylesheet overriding the red hover, and widgets get an am-close button class that goes red on hover
- Tests: a chip redocked to another tab, run through the whole redock on one app state, stays a chip, arrives expanded in an empty tab, and takes the pane's state when dropped as its tab
- The agent pane's Activity Dock shows a background task with no process id that nothing has confirmed for two hours as unknown instead of running, and it no longer keeps the pane's progress ring in its background-work state
- AgentMux ends a background task that nothing reports on any more: one whose process has gone, or one with no process id that nothing has seen for a day, now shows as stopped instead of running forever
- The restart splash shows why a stage warned or failed under its row on Windows, macOS and Linux, and the Window paint row's final time covers the whole wait
- Comment density Phase 1: condense the comments in the first half of server/reactive.rs (code unchanged)
- Swarm: an agent that ended its turn with a Browser request still open (a click to allow, a hand-off) shows as waiting for you, in its Swarm row, the status bar's count and the list of who waits, which points at the Browser pane where you answer
- srv writes one rate-limited WARN line for an incoming LAN request that is refused, hangs or times out, naming where it stopped, and App health counts them
- Browser panes on Windows are child-window panes again by default, as before 0.60.26 (AGENTMUX_PANE_BACKEND=views selects the overlay panes); a page may trail the window border for a frame during a resize again
- The attachment tile's remove button sits inside the tile's corner (it was cut to a quarter circle) and now goes red on hover and press like the other close buttons; a stale comment in the activity row styles is fixed (#47571)
- A drone's Agent block can declare the few short fields its reply must carry, and the next block reads them as fields instead of prose
- Internal: four more copies of the SHA-256 hex helper in agentmux-srv now call the one in memory::record (same output)
- A build-slot holder whose process tree has used no CPU for 10 minutes shows in build-slot status as idle and its agent is told once
- Internal: the events that put a countdown or question in front of the person, and a drone run's event stream, move down into backend/ so the core no longer names the sagas or the drone layer for them; wire shape unchanged
- Internal: three hand-written double animation-frame waits (search reveal, tab reveal, spring-loaded tab switch) call one afterTwoFrames helper
- Browser pane: a page's location request is refused at once instead of timing out; Linux: Copy Link Address works without a clipboard tool or says it can't, and a pane placed at a display scale above 1 sits where it should
- Browse shows whether each skill's app is on this computer and which version, against the version it was tested on
- AgentMux ends a background task's row as soon as its command exits, with the real exit code, even when no agent pane is open
- Drone Condition blocks accept && || ! grouping, contains, matches, in_set and exists, reading each reference as a typed value
- An agent can make the password for an account it signs up for: the Vault makes it, keeps it, and types it, after the person says yes
- Drone templates take filters on any reference: {{a.log | tail:20}}, head, json:path, lower, trunc, default
- Comment density Phase 1: condense the comments in the first part of the Swarm view model (code unchanged)
- The New activity pill in the agent pane keeps an opaque fill on hover, so the transcript text no longer shows through it (#47581)
- Comment density Phase 1: condense the comments in the first part of the agent pane state types (code unchanged)
- Help: tips for the Files column edge, the Memory editor divider, and the Atlas and Drone canvases
- A dev launcher or host started by hand without an isolated data home now refuses with one line instead of running on your real AgentMux home
- A background task's process id now reaches AgentMux even when the agent's pane is closed or parked, so a task that stops without telling anyone is noticed and ended sooner
- Split pane.open's metadata builder into one helper per view, with tests pinning each view's keys (no behaviour change)
- CI: the Linux test build uses two LLVM threads, and the memory sampler reads /proc without starting processes
- CI: the Linux test build runs in a cgroup with a memory ceiling so a runaway compile cannot freeze the runner
- Windows overlay browser panes: a click in a pane's page selects the pane and gives it the keyboard (docs/reports/REPORT_BROWSER_PANE_TYPING_REGRESSION_RCA_2026_11_14.md)
- npm and npx builds queue for the build slot only in a Rust tree: a site-style repo's build runs at once and is noted in the slot's unqueued.log
- Browser panes: every pane open and navigation logs one [pane-open] line with its phases (queue, create, engine, load), so a slow open shows which part was slow
- A source-tree (task dev) build no longer freezes for seconds at every page load in a browser pane, and the host log now warns when its UI thread stalls (Windows)
- Comment density Phase 1: condense the schema version history comments in storage/migrations.rs, first part (code unchanged)
- Internal: the shared-folder guard and the previous-version carry-forward move out of bootstrap into registry and migrations, so the core no longer reaches up into startup code; behaviour unchanged
- A computer-use skill that is exactly what the AgentMux catalog listed says so in its detail and in each script's review
- Comment density Phase 1: condense the comments in AgentDocumentVirtualList.tsx (code unchanged)
- Core tests: card_target, native_drift, upgrade_notice and durable_ssh tests build the store, file store, event bus and broker they need through a shared core fixture instead of server::tests::test_state (prep for the srv-core split)
- agentmux doctor names the command as it was run and checks the libraries the agent tools need; setup --no-start leaves the macOS service stopped
- Internal: the claim-release helpers, the orphan-sweep counters and the controller code's calls into the agent teardown move down so the core no longer names sagas or the server for them; behaviour unchanged
- Comment density Phase 1: condense the comments in the second part of swarm-model.ts (code unchanged)
- Comment density Phase 1: condense the comments in the second part of agent-pane-state/types.ts (code unchanged)
- Opening a pane is quicker and cleaner: a pane type's code loads when the pointer reaches its widget, a new browser pane's address bar no longer blanks for a moment, a new pane is no longer fetched from the backend a second time, and the log times the window's part of an open ([pane-open:fe])

## 0.60.26 — 2026-11-12

- A Claude Code agent pointed at its own model server launches without a linked Claude account
- A job can run a Drone as its action, handing it what fired the job as trigger fields; rundrone takes an optional input
- A model route that is out of credits (HTTP 402) now shows every agent on it as limited, holds their messages and tells each lead once
- A background title-recovery call that fails is retried after a growing wait (up to half an hour) instead of every 20 seconds, its failure reason is logged, and an agent on a model server of its own is no longer tried
- After an app upgrade or restart, a container agent that was up comes back instead of staying wanted-running and stopped
- The restart popover names the agents it waits for, never says 'waiting for 0 agents', and says 'Restarting now' when the wait ends
- A message to a peer that answers polls but not the message is held and sent again, and a peer's check of a message from another machine no longer waits for a stuck cloud login
- Every Settings search result, row label and description, and the group headings of Keyboard, Sounds, Notifications, Recording, Devices, Widgets, Advanced and Agents read from the dictionary, so they can be translated (#21624)
- The background title recovery leaves an agent on a model route alone, as it does one on a model server of its own
- Vault cards: an agent can fill a whole card into a payment form after one question (number, expiry, security code, name, ZIP), including month and year lists; in a narrow Vault pane each entry row stacks, so its value and buttons stay in view
- An agent signed out by an expired login now signs itself back in once the login is good again, instead of staying 'Not authenticated' until a person types to it
- A 402 out-of-credits failure that lands after a model switch made during the turn is now attributed to the route the agent was running, not the one it switched to
- A standalone agent that hit an out-of-credits error and then worked again is told to its lead again if it runs out a second time
- The DeepSeek Harness loop guard keeps its count when the agent rejects a steering prompt while an earlier prompt still runs, instead of forgetting it and cancelling the same turn twice
- Settings: the Browser page's keep-awake and profile text and the Terminal page's dropdown options now follow the chosen language
- The builds use the CEF 156 r2 runtimes: overlay panes can be clipped to a set of rectangles, and Chrome's browser autofill is no longer attached to pages
- A fresh start of an ACP agent no longer kills a message that was accepted at the same moment: the message either keeps its turn or waits for the next launch
- An agent with one pane relaunched on a new model route and another still on the old one: an out-of-credits error on the old route no longer marks the relaunched pane
- The person gets one notification when a model route runs out of credits, naming the route and what to do, and it comes down when the route works again
- A container agent's publish check is switched on only where the host's gh-agent can judge a push, and a push from a container whose AgentMux is older than the check says so instead of passing silently
- A pane dragged out of the window already shows the tear-off in its window: the other panes close over its slot, and open again if the pointer comes back or the drag is cancelled
- Drone engine interfaces: tainted values, run state and reducers, checkpoints, the Transform node and graph versions, with their acceptance tests (no behaviour change yet)
- A browser pane stays live under a menu or tooltip on Linux, and on Windows with overlay panes: the covered part is cut out, where the whole pane used to hide behind a still picture (AGENTMUX_PANE_CLIP=off for the old way)
- Panes glide into place when a pane opens, splits, is minimized or restored, or two are swapped; a new or restored pane fades in
- The token count's red dot says what is failing in plain words, and Reset counter asks inside the popover instead of in a window modal
- A fast instance-panel poll (closed windows, window slots) is logged at debug, so a panel left open no longer floods the host log
- Clicking a widget whose pane is already open flashes that pane on every click, even while the last flash is still showing
- Browser panes on Windows are overlay panes by default, so a page stays inside its pane border while the window is resized (AGENTMUX_PANE_BACKEND=hwnd goes back to child-window panes); on Linux a pane under a menu keeps its cut-out through a window resize
- Update in the Store now shows the Store's download percentage and size, then says the update is downloaded; Restart now asks in the row (naming the agents in the middle of a turn), raises the window for the Store's own prompt or installs silently, and arranges for AgentMux to open again on the new version (before, the row stayed on Asking the Microsoft Store and the app was not reopened after the update).
- A pane no longer blanks to a spinner and loses its scroll position while part of it loads: the view stays in place, and the loading mark appears over it only after half a second
- Dragging panes with a browser pane in the tab: the browser pane moves with the others while a drop is previewed, and a dragged browser pane keeps its header and address bar in hand
- On macOS, Quit in the app menu and Cmd+Q ask before stopping agents that are working, as the tray's Quit does
- Connectors: the GitHub choices say what they are (AgentMux's GitHub App, muxagent, or a personal access token), the duplicate API key kind is gone for GitHub, and a GitHub account's details say who agents act as
- A pane dragged over a smaller landing place is shown whole at a smaller size, instead of cut off at the edge (Windows)
- A dragged pane stops at the edge of the monitor its window is on, instead of jumping whole onto a second monitor (Windows)
- Dropping a pane no longer plays a shrinking landing-zone animation, which could appear on a different pane than the one it landed in
- Dragging a pane across other panes no longer flickers: the shown drop is kept while the pointer crosses between panes, and the layout is not dimmed for a moment between drops
- Update in the Store no longer sends a version the host ignores, and a second Restart now request can no longer clear the guard of the first
- A browser pane woken while an earlier wake's page was still loading no longer stays on the restoring card
- A pane dragged over its own layout is shown in hand as it will land: laid out for the landing site, not squashed to its shape (Windows)
- The "keeps running without a pane" toast has a Shutdown button next to Open, with its status and result in the toast
- Tearing a pane off no longer changes the size of the window it leaves
- A dragged pane's own place says TEAR OFF, in red, until the layout first shows a drop or closes over it
- A browser build of the frontend (npm run build:web) with a browser host that reaches srv on the page's own origin
- The pane + menu shows each widget's icon in the widget's own colour (Settings > Appearance > Widget colors), and the empty-tab menu does too
- Settings works in a thin pane: the widget colors' swatches wrap under the chip, paired devices are cards, and nothing needs sideways scrolling down to 200 px
- Once a pane drag has rearranged the layout, the pane's own place is a drop zone like any other: released there, the pane goes back where it was
- The History and Tower panes fit a thin pane: History's agent list stacks as cards, Tower's view tabs become icons, its headline wraps and its memory rows keep their names, with no sideways scrolling down to 200 px
- A model route out of credits now reads as that, not as a plan quota: the Swarm chip and row, the Agents list line and the spend chip say the route has no credits left, and the pane card offers Retry instead of an account switch
- Merging a pane's tabs into a neighbour whose tab strip is full no longer flies tabs past the pane: the flying copies are cut off at the strip's visible edge
- Zooming a pane shows the amount centred on that pane, not on the window
- The Memory pane's Global tab in a narrow pane wraps an entry's name to a second line instead of cutting it
- The Files pane fits a narrow pane: toolbar buttons that have no room move into a More menu, the list drops columns instead of scrolling sideways, and Places stays collapsed until the pane is wide enough for it
- CI: a frontend-only PR no longer waits on the Rust test legs, and a stalled Ubuntu test step is ended, explained and retried once
- App logs can filter by a minimum level and a text match before the last lines are taken, and reads this machine's own logs too
- The desktop follows a cloud discovery document only to AgentMux's own cloud hosts
- container agents: on a machine with gh-agent, GitHub access is narrowed to one repository and one use (git writes contents, gh does not), gh pr merge is done by AgentMux, and raw API writes that change refs, tags, releases or files say to use git
- CI: the Codex review gate no longer cancels its own run when two Codex events arrive together, which left a failed evaluate check on the PR
- The browser host can be imported as @/web-host, so a host module built on it can wrap it
- The Vault works in a narrow pane: its header buttons move into the pane, every list (entries, Kept by AgentMux, Activity, a History dialog) stacks its rows, and long names, ids and dialog titles wrap instead of scrolling the pane sideways
- A route-credits note is not posted for an episode that already ended
- On macOS and Linux a browser pane stays where it is while another pane is dragged, as before; on Windows it moves with the others
- fix(linux): a dev build or app started by an agent no longer waits behind the AppArmor sandbox dialog: it stops within seconds with exit code 78 and a message naming AGENTMUX_UNSAFE_NOSANDBOX=1
- Browser: a call that needs the person's answer (a click that sends or submits, a handoff) returns "waiting for the person" after a few seconds so the agent can end its turn and the person can ask it questions; AgentMux carries out what they approve and tells the agent how it went (request_status, cancel_request)
- Memory pane Global tab no longer scrolls sideways in a zoomed pane (#47511)
- Swarm row chip for a stopped agent is cut with an ellipsis in a narrow pane, not past the row's edge (#47518)
- task dev now ends the Vite it started when its launcher ends (normal quit, failed start, signal), on Linux, macOS and Windows; scripts/dev-vite.sh records the Vite's PID and port, and a Vite it did not start is never touched
- A registry lookup that finds one record no longer opens the lease store (#46577)
- Vault cards: when an agent names no card and there is no default, or the person has more than one, the approval has a card picker; the person picks which card is filled
- A container agent of goose, Grok, Muse, Antigravity, Aider or Kimi installs its CLI in the container from a pinned, hash-checked download or a hash-locked uv install, as the npm ones do
- Browser: Save to Vault and saved sign-ins reach the pane again; the host's calls to srv now use a working address
- LEGAL.md: AgentMux Corp's California registration, with its Secretary of State entity number
- A container agent's log no longer says a macOS account 'will not be authenticated' when its Keychain login is staged at start
- Connecting through AgentMux's GitHub App now uses AgentMux's App even when a GitHub client of your own is saved
- The pane header's two stacked minimize buttons are gone: Minimize is one button again and merges a pane's tabs into its neighbour (Shift+click for the header chip); a lone pane has no Maximize button, a pane minimized to its header glides there, and the pane grip lights up only under the pointer
- Connectors Accounts fits a narrow pane: section headers wrap with the filter on its own row, and provider captions wrap instead of being cut off
- Minimizing a pane deals its tabs out round robin to the open panes instead of putting them all in one; the window header's right-click menu no longer offers Open widgets.json, and its Pin Widgets list shows each widget's icon in its own colour
- Drone: a job-run row closes only after its Drone run is saved (a Linux test race), and the Transform taint acceptance test uses a valid chain
- An agent stopped on purpose (the idle lifecycle, Agents stop, a shut down) shows stopped in Agents list, not error, even when the forced kill exits non-zero.

## 0.60.25 — 2026-11-11

- The merge queue runs vitest on the combined tree, so a JavaScript test broken only by two PRs together stops the second one instead of main
- A published release that kept a local build's data channel through an upgrade is shown as a release: peers, the network pill and App version say what kind of build it is from the build itself, and show the channel as where its data is
- Browser: an agent can zoom a pane it drives (zoom: factor, width, fit, reset), and a click that cannot land says why (outside the visible area, cut off by a container, covered by something) and suggests it
- The agent pane's hover panel (time and tokens) no longer swallows the scroll wheel: over a panel with nothing to scroll the wheel moves the transcript
- A running tool's Thinking... placeholder is now one output line tall, so the pane no longer jumps when the first line of output replaces it
- The nightly performance check installs its stand-in Claude where each build's own srv looks for it, so the older build is no longer unable to run, and a side that cannot run is named in the job summary with the reason.
- Migrations: retire the migrations older than the 0.55.0 upgrade floor (bootstrap stamping, legacy data dir, registry and transcript backfills, dedup, ambient-login grandfather, secret-ref repair) and the helpers only they used
- The Editor's file tree gives way in a narrow pane instead of pushing the document, its tabs and the viewer bar out past the pane's edge
- Settings → Agents has an Agent view block: the default for what an agent pane shows, a Full / Standard / Replies preset and one row per kind of row
- A click on the dimmed area of a pane whose question is waiting for you only selects the pane and no longer answers the question as no; closing a pane's dialog no longer leaves the keyboard with nothing focused
- Settings reads its section names, the Appearance section, the Language row and the search text from the dictionary, so they can be translated (#21624)
- Settings reads the Animations page and the Animations, Window, Browser and Terminal setting names from the dictionary, so they can be translated (#21624)
- The Windows, Linux and macOS builds use the CEF 156.0.8078.88 runtimes (Chromium 156), with the fork's patches carried over; spec docs/specs/SPEC_CEF_156_UPGRADE_2026_11_10.md
- CI: the Linux package steps retry apt and wait for the Ubuntu mirrors to resolve, so a short network outage no longer fails a PR run
- A message held for an agent is no longer tried, and counted as refused, while its pane has no controller yet after a restart; a message sent in that window is held and delivered when the agent is up
- Quitting on Windows no longer waits three seconds for a watchdog when the last window's close was counted after its own hide event, and the log no longer calls that quit a reducer desync
- A browser pane dropped elsewhere in the layout takes its new size at once on Linux (its page no longer stays short of the pane, black beside it, until the next layout change)
- Agent pane search: a dim mode that fades the rows that do not match, and the matching words highlighted
- After a crash, each window that reopens shows the tabs and agents it had, where it used to open empty with the old window listed as closed
- Closing a window with Alt+F4 or from the taskbar now warns first when it would stop working agents, as the window's own close button does
- The pane header's grip sits just left of minimize in every pane, right of an agent pane's own buttons and their separator
- The composer's model panel no longer times out on an agent with a big transcript: it uses the counted images and counts in the background
- Agent pane search finds the words of session dividers, errors, day dividers and ambient notes
- CI: a hung apt call costs one attempt, not the job: shorter limits, a hard kill, and a timeout on every apt step
- A window with many panes resizes more smoothly: pane headers and the status bar are fitted to their width together, and are only measured while nothing has to change
- An agent on the DeepSeek Harness (ACP) gets the loop guard, a context notice to its leader, and Agents list says its spend is not measured
- Agents fresh starts a new session for an agent on any ACP harness, and Agents compact on one says to use it
- Overlay browser panes on Windows (AGENTMUX_PANE_BACKEND=views) stay inside their borders while the window is resized: they move with the page's own layout, in one step
- CI: in the merge queue a hung apt install gets one retry (shorter queue limits, 12-minute step)
- The tray's Quit now warns first when agents are in the middle of a turn, naming them, like closing a window does
- Overlay browser panes on Windows (AGENTMUX_PANE_BACKEND=views): a browser pane in a floating window shows its page
- Dragging a splitter between panes is smoother in a window with many panes, and a resize of several panes is no longer redrawn from the stored layout over a rounding difference
- A browser pane's page title no longer becomes the app window's title (Linux, and Windows with overlay panes), and with overlay panes on Windows (AGENTMUX_PANE_BACKEND=views) a click in a page selects its pane
- After the person signs in again, an agent whose last turn failed on the expired login is told and answers with where it stands, without being asked
- Drone gets two new blocks: Message sends an agent a note and Task files a Kanban task, both quoting anything that came from outside
- A container agent's push to a public GitHub repository is checked by the host's publish guard before it is sent (the push's commit messages, added paths and added lines go to srv as data; nothing on the host reads the container's clone)
- Split the session handlers' register function into named recent-sessions steps and session-zone functions with direct tests, no behaviour change
- After an account move, a signed-out agent is told it is signed in only once its pane has restarted on the new account
- Kanban boards: an agent a board's list names by UID can act on that board's tasks (edit, move, cancel and the rest)
- Kanban: clicking through tasks no longer repaints the whole pane or resets the list's scroll
- Fix a session test that assumed a forward slash in a joined path, which failed on Windows
- When a pane closes, the other panes glide into its place and its frame fades, instead of every pane jumping at once (Animations Off keeps the jump)
- The Vault stores a full payment card: the number, expiry month and year, security code, name and billing ZIP, with the brand worked out, a default card, expiry reminders and a card form in the pane
- A pane in a hidden tab loads its older history in idle moments before the tab is first shown, so a window-tab switch no longer ends with the view replaced by older content a few hundred milliseconds later; a show cover that lifts at its cap is logged
- Cloud messages come back by themselves after a network fault: a stuck sign-in refresh can no longer freeze the cloud connection, a silent connection is closed and remade, and a dead connection loop is restarted
- A message to a stopped agent is held even when the sender stops waiting, and a send srv did not answer says whether it was sent
- A hidden pane's queued history-fill page checks again, when its turn comes, that the pane is still hidden and the person is not typing or scrolled up, so a late prepend cannot move what they are reading

## 0.60.24 — 2026-11-11

- Split the bundle form's per-provider instructions into a state file and view parts, behaviour unchanged (BundleProviderInstructionsSection 155 -> 42 lines)
- Split the Remotes pane's card details into view parts, behaviour unchanged (Detail 154 -> 19 lines)
- Confirming a Remotes action (add a host, remove or install the helper, end a session) or a system tool install is asked over the pane you clicked in, not in a separate approval window
- Adopting an agent's earlier memory, or releasing its claim on a memory folder, is confirmed over the Memory pane you clicked in, not in a separate approval window
- fix(agents): keep an agent's .mcp.json out of a user's project and never write keys there (#3680)
- Browser snapshot gives a ref (shown as clickable) to elements a page makes clickable with a script but that are not buttons, such as a div with a click handler
- The Windows and Linux builds use the CEF 154.0.8037.98 runtime, with Chromium's security fixes from 154.0.8037.58 to .98
- A route agent now stops at a daily spend cap: $20 per agent and $100 per route (the day is kept across restarts), the gateway refuses with a 402, its leader is told at 50%, the pane warns at 80% and the turn ends at 100%; a leader raises or resets the cap with Agents update spend_cap_usd
- A running agent that has fallen out of the registry is put back within a minute, so messages, conversations and transcripts reach it again
- The container image notes, the Build cache section and the Environment panel read their text from the dictionary, so they can be translated (#21624)
- A question from a pane that is not an agent's (Remotes, Memory) is named by the pane in the waiting toast and list, not as "An agent asks for your consent", and the memory questions' buttons use the standard accent tone
- An agent on a model route shows what it has used today against its cap as a chip on its Swarm card and in Agents list; at 80% its pane says so, and at the cap a card offers Raise, Reset today and Dismiss
- A message in an agent's history shows when it was written in its hover panel (with the date when it is not from today), not "just now" for every replayed jekt (#47389)
- Pane drag with layout:livereflow on: every pane takes its real size and place for the drop being aimed at, so nothing is cropped, stretched or left blank; terminals keep their size until the drag ends; the pane in hand is no longer blurred or padded with a blank band
- A mermaid diagram that fails to render no longer leaves a column in the page that shrinks the app
- Hovering the composer's CPU and memory readout no longer makes its panel flicker
- A LAN agent name's key moves on its own only on a certificate from the install that vouched for it, retired keys are refused as retired, and the pin screen says why
- A dev frontend that can't be reached no longer reloads the window in a loop or cycles pool windows: the window waits quietly, reloads when the address answers, and a dev build quits if it stays gone
- An urgent resend replaces the held copy of a relayed message even when the relay put its lateness prefix on the held one
- The composer's account chip shows the email cut in the middle when there is room, instead of one letter
- A person can allow a page's camera, microphone, location or notifications on one site for an agent for good, from Settings > Agents on sites > Page permissions; each first use is still in the Audit view
- The macOS release job's time limit is 240 minutes, and its long silent build prints a progress line every five minutes
- The macOS release build logs the time of each phase and writes the table to the job summary
- Revoking or changing a standing browser permission or grant now says so when the settings file could not be written, instead of showing it removed while the file still allows it
- The macOS build uses the CEF 154.0.8037.98 runtime, with Chromium's security fixes since .58
- A download an agent's own browser pane saves into its workspace is now one row in the Audit view (site, file, size), and a pane in the Personal profile keeps the Save As dialog
- Browser: a click is judged by the element's accessible name as well as its own text, so a committing button whose name comes from a title, an image or a child's label asks for approval; a click whose name can't be read asks too
- Microsoft Store installs: an update the Store lists is offered even when Windows reports it with the installed version; the panel no longer answers 'no newer version' for it
- A question that opens in a pane you are not in (from srv, an agent or a web page) no longer takes the keyboard from the pane you are typing in: it waits, shows in the waiting toast, and takes the caret when you go to its pane
- Every click, key press or focus change that takes 48 ms or more is logged with what was acted on (pane view, element role, no content), so slow interactions show in the log.
- Hovering or pressing a pane's header no longer logs an unhandled error when the pane holds an image that can't be copied into its drag picture (a browser pane's favicon); the picture is made without that image
- The slow-interaction log line shows the slowest event of an interaction, not the first one that crossed 48 ms.
- A hidden pane's attachment strips keep their tiles instead of re-laying them out on every resize report, and a press in a system-info chart no longer forces a layout.
- A text file attached to a message no longer blanks its agent pane while its thumbnail loads; with several attachments this could repeat every frame and stall the window
- Split the Files preview panel into a state file and view parts, with no change to what it shows
- The Swarm lists an agent once: a second pane of the agent that was closed because the agent is open elsewhere no longer gets its own row
- Messaging an agent no longer routes to a stale second pane of it: a second pane's register is refused while the agent's own pane holds it, and a broadcast copy that only the relay queued is reported as queued_unconfirmed, not delivered
- Split the Memory file view into a state file and view parts, with no change to what it shows
- A signed-in AgentMux Cloud install moves to the sign-in host the cloud publishes the first time a refresh works there, and the build's fallback sign-in pair is current; a published host that fails changes nothing
- Split the hover tooltip into a state file and a thin component, with no change to how it shows
- srv no longer warns at start that an agent pane's built-in shell has no tab: it belongs to the agent's pane, and nothing was lost
- The Files pane's right-click menu no longer offers Attach to an agent or Mention in agent (and Alt+K is gone); every Reveal action names the platform's own file manager
- A dev build whose page had already loaded now quits 5 minutes after its dev server stops answering, like one whose page failed to load
- The composer's model panel logs a failed request and says in the Model section why the other models could not be read
- The composer's CPU and memory readout goes compact in a narrow pane instead of running past its edge, and no longer shows a help cursor
- fix(agents): resolve relative MCP config paths and give the doctor its path (#47385, #47392)
- A spend stop or warning that is a day old goes at the UTC midnight, and an agent that left its model route loses its spend chip
- Dragging a pane: the other panes now move live to show where it will land (on by default; layout:livereflow false turns it off), and holding a pane over its own slot closes the layout over it to show the release will tear it off into a window
- Startup cleanup: the duplicate-column ALTER loops, the table-exists probes and the pending-migration count each have one implementation
- A flaky history-fill test no longer takes an earlier test's leftover fill for its own.
- Layout: srv converts the pre-display-mode minimize fields once when it loads a tree, and the window no longer carries its own copy of the conversion

## 0.60.23 — 2026-11-10

- Update rustls to 0.23.46 (TLS 1.3 key update, buffering, flush and Debug-output fixes)
- Nightly Linux test leg no longer killed by the runner: swap, line-tables-only debug and the srv test binary built alone, as in PR CI
- The frontend builds with Vite 8 (Rolldown) instead of Vite 6
- A jekt held for a stopped or unavailable agent is delivered with the agent's name in its TO= marker, not its uid
- Agent output renders with mermaid 12 and Shiki 4
- Agent CLIs AgentMux downloads itself move to goose 1.58.0, Grok 1.0.77 and Muse 1.4.14
- Update the bundled SQLite and its Rust binding (rusqlite 0.39 to 0.41.1)
- Update the OS credential store dependency (keyring 2 to keyring-core 1 with per-platform stores); stored credentials are found as before
- A worker spawned onto a model route no longer inherits its leader's Claude model, so its first turn is not rejected with a 400 on reasoning effort
- Dragging the window edge is smoother with several agent tabs open in a pane: the tabs you are not looking at wait until the drag settles
- The My Agents grid no longer forces a layout on every frame while you drag the window edge
- The network panel puts the LAN state diamond on the LAN discovery line, lines the host list up with the panel's labels, and keeps each host's expander independent (with a test)
- A routine message from a proven LAN peer is held for a cold session like a local one, and the cold hold's log says why it let each other message through
- A route agent that is thinking no longer shows as idle in the Swarm while its turn is active
- Split the editor handlers' register function into named file, scratch and agent-config functions with direct tests, no behaviour change
- Add a smoke test for the container developer image: tools, pinned Rust, cargo check and task dev on a virtual screen
- The model panel counts the images in an agent's whole conversation, and switching to a model that cannot read them is refused
- Provider logos: OpenRouter, xAI, Ollama and Meta get their own marks, and the small vendor badge gets a light ring so Zhipu/Qwen read at 100%
- A message to an agent of a LAN peer that is down is held for 24 hours and delivered when the peer returns, instead of being dropped by the cloud relay after 30 minutes
- DeepSeek Harness: an agent restarted on a Node.js older than 24.9.0 is told what to update instead of failing with dsh's own startup error
- Pane drag: a fast sweep across the window no longer moves the drop ghost until the pointer slows, and a layout changed under a drag restarts the target choice
- A pane's cover log now names the agent, says what a long cover waits on once a second, and logs why a pane's view went away, so a pane that goes black can be traced
- A routine message that arrives by the cloud relay is held for a cold session like a local or LAN one
- Kanban boards: a task with no card follows the default board's agent list, Tasks start and a move refuse an agent the board leaves out, and backlog reminders skip boards the agent can't see
- The agent turn-errored sound is a softer triangle tone, no longer far louder than the others
- Pane drag on Windows: the pane's own picture follows the cursor from the first move, inside the window and out, with no translucent ghost at any point; the faint shell drag picture no longer shows over the desktop or other windows, and a long-held drag opens the torn-off window on the picture that was shown
- A test of the standing-grant audit row no longer depends on how many rows earlier tests left in the audit log
- A change of an agent's model route or model is kept only after its first turn works; a turn the new place refuses puts the agent back where it was
- Clicking into another agent pane's input box no longer lags: the window keyboard-focus reclaim does nothing when focus is already on the app
- A message held for a LAN peer's agent is dropped, not sent, when its 24-hour hold ran out while the replay was looking for the agent
- Pane drag: behind the layout:livereflow setting, the other panes glide to where the drop leaves them while a pane is dragged, and the dragged pane's tile is hidden (live reflow phase 2, DOM panes)
- One agent recorded twice in the registry is no longer reported as a slug collision at startup; the record with a live lease answers
- The pane header scrolls as one range: tabs, the +, the grip and the aux controls together, with the window controls pinned
- Clicking into another agent pane's input box is as quick as clicking its body: the text-selection drag guard no longer restyles the whole window on every press and release
- Fix two macOS nightly test failures: an install whose program exits non-zero no longer counts as installed, and the login pty tests no longer lose output to a fast-exiting child
- A model change refused on its first turn is undone when it moved the agent onto its own sign-in, and only the relaunched pane settles it
- Fix task dev exit 58 on Windows: resolve a runnable ninja and drop a stale CEF CMake cache
- The agent pane says when a model change was refused and undone, and a model too small for the conversation can be picked with Compact, then switch
- A new agent made with Agents spawn or Agents create runs in a container by default when the harness has a container image and Docker answers; the setting agents:defaultruntime set to native turns it off
- A reopened agent pane keeps its tool rows closed instead of mounting every held preview at once, and a quiet window over 600 MB gets its garbage collected without a reload (#46547)
- Microsoft Store installs: log each Store update check (state, version, time) and say when a release is published but the Store has not listed it for this PC yet, with an Open Store page button
- A page's file chooser that is cancelled in a pane an agent drives now shows the person a notice saying why and to use Take over
- Browser panes keep up with the chrome around them on a shift-resize: the page sends their rects to the host over a CEF process message instead of HTTP, with HTTP kept as the fallback
- A route agent on a model with a 1M window compacts at 300K tokens instead of near the end of the window, so it stops re-reading a million tokens every turn
- A widget or palette click on a singleton pane already open in the current tab flashes that pane instead of doing nothing visible
- Presence status, claims and other calls that find the caller's pane now find it for an agent whose pane was resumed and is missing from the registry
- A route or Claude agent that repeats the same failing call five times, or repeats the same thought, has its turn ended and is told; a Tasks call without attempt now says which attempt to pass
- The company name is written AgentMux Corp, with no period, in LEGAL.md, SECURITY.md, the Windows file properties' company name, package metadata and the third-party notices
- A closing tool shell no longer unsubscribes its agent's running pane from cloud messages, so review and CI notices aren't lost
- Pane drag with layout:livereflow on: the dragged pane glides into its landing slot so no part of the layout is left empty, and on Windows the pane's picture in hand takes the landing slot's size, cut or padded, never stretched
- The restart splash shows one Window paint row when the page can't load, and says why, instead of adding a row per retry
- A pane that goes blank under the logo now logs whether the Suspense fallback or the transcript's show-cover was up, and for how long (#43938)
- The New agent screens (the picker, the create form, the harness cards, the in-app login panel and the free sign-up guide) read their text from the language dictionary
- The build's Shiki theme-trimming plugin matches Shiki 4's bundle-web.mjs, so main's vitest is green again
- A LAN agent name is pinned automatically only when a trusted install's certificate vouches for its key; a first key nobody vouched for stays unproven until it is accepted on the pin screen

## 0.60.22 — 2026-11-09

- An agent with the Enter and Space power on a granted site can press Enter and Space in a browser pane, taken as the click they are: a form's default button, a button, a link or a checkbox, checked like any click
- Browser panes follow the person's keybindings: a key bound in Settings is forwarded out of a focused browser pane, and one unbound goes back to the page
- The agent pane has a top band: a row across its top that lays out what is registered with it by priority, and the find bar is its first item
- Split scrubOrphanedInProgress into per-node-kind handlers
- Add SysinfoViewInner tests ahead of the function split
- Grok Build and Muse Code are OAuth-class: an account each, signed in through a credential-file check, with existing agents' shared login carried over to an account; an agent that runs only on XAI_API_KEY or META_API_KEY signs in once with grok login or muse login
- Split SysinfoViewInner into chart-samples, grid-layout, grid and table parts
- The locate flash now also plays when a pane is shown without taking focus (a file opened into an Editor already open, a dropped document tab that is already there) and when pane history lands on a pane
- The agent pane's CPU and memory readout is an item of its top band: it no longer sits over the find bar or the Messages panel's close button, and it shrinks to an icon and the CPU figure when the band is tight
- The agent transcript keeps 600 px of rows rendered past each edge of the viewport, so a viewport that grows when a message is sent no longer shows an empty gap at the top
- A pane's reveal bound firing logs a warning, not an error: restarts no longer record ~8 'Forcing reveal' errors in the host log
- The composer's model panel lists the models of every route that serves the agent's harness beside its own, with context, price and what each does; picking one switches the agent in place, and Back returns to where it was
- The Messages panel opens from a button in the agent pane's header at every width, and the vertical Jekt Messages bar is gone
- Agent pane: the session title no longer stays on an old topic in long multi-topic sessions: it is judged afresh after about nine messages or two hours, sees the session's recent activity, and the agent's own fresh status line shows in the pane first
- CI: only Codex P0/P1 findings fail the Codex review check; a round whose findings are all P2/P3 passes (muxreview lists them as follow-ups)
- fix(identity): an empty identity_id is a normal launch state, not a credential warning
- srv: held and deferred jekts honour the sender's expiry, so stale notices are dropped instead of delivered late
- launcher: a host killed after a long run is no longer counted as a repeat crash, so it stops silently degrading to --disable-gpu
- The landing screenshot script opens its Files pane and terminal in the new tab, so the workspace shot is taken again
- The agent pane's header icon shows the harness as the main icon and the model actually answering as its badge, and the badge follows a model switched in place
- DeepSeek Harness: its AgentMux tools get the agent's AgentMux environment (they all failed without the auth key), a session is taken back with session/resume, the pin moves to 0.2.2-rc.1 (Node 24.9 or later), and an agent with no AgentMux key is told to ask instead of search
- Startup: the launcher and the CEF host share one wait for srv's ready line and one srv binary lookup
- Startup: the splash self-test plays its fake stages from one place
- DeepSeek Harness agents: git works in their shells again (git config is handed over as GIT_CONFIG_PARAMETERS, which the agent's variable scrub leaves alone), so gh-agent finds its account
- Agents on a model route show their real model in the peer list of an agent's opening message (for example 'claude, DeepSeek V4.1 Flash via OpenRouter') instead of the harness's blurb
- An agent pane restored at startup sends its CLI lookup at once instead of after two other lookups, so a restart with many agents settles sooner
- install.ps1: one command installs AgentMux on Windows from PowerShell (winget, or a checked download of the installer), with tests that run on Windows in CI
- The status bar names the last sound an agent made ("♪ agent · Bash · 4s ago") for a minute, and a click opens the Audit at the row it came from
- srv: drop an already-expired inject before the cloud relay, and keep note invalidations that land while a message waits
- An agent starting an agent (or using an SSH host or a Google connector that asks first) now tells you in its own pane, with a 30 second countdown that goes ahead on its own and Stop it, Start now and Always allow, instead of opening an approval window; Settings > Agents has Agents may start agents
- panes: at ~318 px the agent picker keeps a readable name (badges wrap) and a lone tab shrinks with an ellipsis instead of scrolling
- Agent pane: the composer strip shrinks its account, context reading, Compact and Shell to compact forms before it wraps, and holds the CPU and memory readout as a slot beside the context reading
- An agent with the uploads power on a granted site can fill the file chooser a page opens from files in its own workspace (set_files with chooser true); without it the chooser is cancelled as before
- srv: a route agent's cost is OpenRouter's own usage.cost, per turn and per session, and agent.list exposes it
- Agents can point a Claude Code agent at another model server through env_set; the person's Claude sign-in is not sent to it, and a 30-second notice with Undo shows in the pane and My Agents
- feat(kanban): several boards: a board picker's backend, slug#12 refs, per-board numbers and agent lists, Tasks board parameter and board actions, move a task between boards
- fix(linux): agentmux --version prints the version and exits instead of starting the app
- A sensitive-operation decision's Audit row now carries the dialog's text, the exact answer, its risk level, and whether a remembered grant allowed it, as typed fields
- Landing workspace shot: a 1440 x 900 window so the agent picker shows its agents' names, and the terminal's CPU readout off for the shot
- Provider CLI pins moved to the 2026-11-09 drift report's latest (Claude Code 2.1.321, Gemini 0.67.0, Qwen 0.27.1, OpenClaw 2026.11.2, Copilot 1.0.108, Kilo 7.8.27, Cline 3.0.74, OpenCode 1.19.5), the Haiku row is labelled Haiku 5.5 and the Fable row 5.2, and the recommended Node is 24.22.2
- Permission and other sensitive-op decisions no longer count as delivered messages in the message statistics

## 0.60.21 — 2026-11-08

- Settings > Keyboard shortcuts: record a new shortcut by pressing it, with conflicts shown and a choice to replace the other command's key or limit where it works
- Agents can look at a Vault entry (Vault show), change its label, plain fields and tags (update), and check an entry or the whole Vault (verify, health), none of which returns a value
- The download strip in a narrow browser pane keeps each file name readable and moves its buttons to a second line instead of pushing the name out of the row
- Settings > Keyboard shortcuts: find a shortcut by pressing its keys, and export or import the keybindings
- The Audit marks the rows that make a sound with a speaker, lights the row a sound just came from, and names the last sound with a button to its agent's pane
- A status-bar list of who waits on you with a button to go there or open the agent, a toast that goes after ten seconds, and Do Not Disturb hiding it
- A browser pane an agent opened saves a download into the agent's workspace downloads folder without asking, and tells the agent what was saved or why not; a person's own pane still asks, and the browser:downloadagentsave setting turns it off
- Add tests for the type-ahead picker ahead of splitting it
- Split the type-ahead picker into small functions over a state object
- A page's location or notification request in a browser pane an agent drives now goes through the same countdown as the camera and microphone, instead of being left to the pane's default
- Agents can give a shortcut new keys or put it back on its default (UI bind and reset); the person is told and can undo it
- Add tests for the scroll follow binding ahead of splitting it
- Split the scroll follow binding into small functions over a state object
- Split the container turn function into small steps (no behaviour change)
- The agent pane's Messages panel is on by default, collapsed to a Jekt Messages bar, opens over the conversation at 95% opacity, and incoming jekts no longer show in the conversation
- An agent driving a browser pane is told when a sign-in prompt times out after 5 minutes, instead of just seeing a page that stopped responding
- A browser pane's profile button shows an agent's own profile as soon as the agent opens the pane, without clicking it
- Closing a pane with busy agents, or a browser page that asks Leave site, now asks inside that pane only; the rest of the tab and window stay live
- Add tests for the pane tab strip's remaining paths ahead of splitting it
- Split the pane tab strip into small functions over a state object
- Add tests for the pane chrome shell's remaining paths ahead of splitting it
- Split the pane chrome shell into small functions over state objects
- Add tests for the strip reveal controller ahead of splitting it
- Split the strip reveal controller into small functions over a state object
- Add tests for the composer row layout's remaining paths ahead of splitting it
- Split computeComposerRows into small functions over an anchors object
- Add tests for what the Swarm view model's constructor wires up ahead of splitting it
- Split the SwarmViewModel constructor into small listener methods
- Add tests for the pane tab pill's tooltip, drop side, landing bounce and drag start ahead of splitting it
- Split PaneTabStripItem into small pill components and hooks
- Add tests for the title tooltip's placement, hand-over, grace, warm start and listeners ahead of splitting it
- Split initTitleTooltips into small functions over a tooltip state object
- On Linux, the sandbox fix covers the real AppImage mount name, and the sandbox-blocked dialog no longer offers Fix it now for a build the fix cannot cover
- Add tests for the browser pane's freeze-frame ahead of splitting it
- Split useFreezeFrame into small functions over a freeze state object
- Add tests for the /btw overlay's streaming, reset, subscription and dismiss behavior
- Split BtwOverlay into a stream hook, a dismiss hook and a body component
- Agents: a leader may have 12 workers open at once (was 3), and the refusal names the limit
- Add tests for the sound service's install wiring: priming, volume, waiting-tone focus and the bus listener
- Models: an agent can be moved to another route or model in place, and the pane records the model that really answers
- Split installSoundService into priming, effect-binding and bus-handler functions
- fix(agents): Open on a parked agent no longer reports a workspace error when its pane comes back
- Add tests for the History pane's agents list: loading, rows, filter, sessions, refresh and live updates
- Split HistoryAgents into a list hook and small row, name-cell, bar and table components
- Add tests for the persistent shell row: elapsed clock, live tail, status, pin panel, Stop button and peek inputs
- Split PersistentShellBlock into view, peek and stop hooks plus summary and panel components, with no behaviour change
- Add tests for initHostMux ahead of its function split
- Split initHostMux into window, workspace and tab lookups plus dev-title and notice helpers, with no behaviour change
- Add tests for TemplateApproval ahead of its function split
- Split TemplateApproval into cloud, job, outputs and secrets fact rows plus an approval body, with no behaviour change
- Make the initHostMux test wait for the calls it depends on instead of a quiet period
- OpenRouter route: GLM 5.3, Qwen3.8 Max, Kimi K3 and Kimi K3.1 Pro join the DeepSeek models, with their price, context and flags
- Add tests for scrubOrphanedInProgress ahead of its function split

## 0.60.20 — 2026-11-07

- A Microsoft Store install asks the Microsoft Store whether there is an update and offers the version the Store lists; GitHub is only the release-notes link
- Pin the container agent turn with tests against a fake Docker daemon (no behaviour change)
- A dock row for a shell command with no description names what it runs in words instead of showing the raw command line
- Vault: an agent gives a reason (8 to 300 characters) whenever it uses or changes a Vault entry; it is shown on the approval and kept in the entry's history
- CI: muxreview reviews Dependabot and Renovate PRs by rule (no model) and says why when it cannot approve, instead of skipping them silently
- Windows: the Upgrade & restart confirmation now opens in front of the AgentMux window (owned by it, with the launcher allowed to take the foreground) instead of waiting as a button on the taskbar
- The CPU chart no longer shows gaps when the machine is busy: the sampler runs on its own thread and a late sample is drawn as a step, and the chart now runs to the left edge under the y labels with a fade
- Several downloads started at once in a browser pane now ask where to save one at a time instead of cancelling each other, and the download strip keeps at most six rows and clears cancelled ones
- An agent retakes a browser pane the person took over once they have left it alone for 60 seconds, not only after Give back
- On Linux, a download in a browser pane asks where to save with the app's own Save As dialog, so it no longer cancels at once when the system dialog is missing, and the download strip grows with the chrome zoom
- The Audit's Pause / N new bar stays on top of the rows that scroll under it
- Split the status bar's per-core CPU panel into a state module and small views (no behaviour change)
- The Audit shows this channel's entries by default, with a This machine scope that lists every channel on the computer in a section each
- Computer-use skills: AgentMux checks and shows who signed a skill, pins the publisher's key when you approve its first script, and never gives an agent a script until you review and approve it
- A pane that follows the bottom of a transcript no longer lets go when nobody scrolled: a pointer whose release was never seen, or a sideways wheel over a wide table, no longer counts as the reader scrolling
- Split the in-app login panel into a state module and small views (no behaviour change)
- Browser take_control and release: an agent can drive a browser pane it did not open (asking the user in the pane for their Personal sign-ins, another agent's pane or one they just used), and Pane layout shows who drives each browser pane
- Split the widget bar's More dropdown into a state module and row views (no behaviour change)
- Split the editor file tree into a state module, a node view and the inline name editor (no behaviour change)
- Split the identity RPC register function into named handlers with direct tests
- Add path tests for the Sysinfo time chart
- Split the agent pane's markdown block into a render-throttle hook, a peek hook and two views (no behaviour change)
- Split the Sysinfo time chart into small functions over a state object
- A browser pane's page that starts several downloads at once no longer has the later ones dropped and the pane's downloads blocked: each still asks where to save
- Split the job update diff into a state module and view parts, with the same markup and behaviour (180 -> 17 lines)
- Computer-use skills: export a skill as one .skill file (signature kept while the skill is unchanged) and import one from its path, with the same checks as a folder
- Split the find bar into a state module and a view, with the same markup and behaviour (180 -> 11 lines)
- Split the agent Seat panel into a state module and view parts, with the same markup and behaviour (178 -> 19 lines)
- The Sysinfo chart titles keep clear of the pane's buttons after the pane's zoom changes
- Split the agents-on-sites setting into a state module and view parts, with the same markup and behaviour (175 -> 24 lines)
- Add path tests for the Kanban card
- Split the Kanban card into small functions over a state object
- Split the inline video and audio player's state out of the markdown media file, with the same markup and behaviour (LocalAV 176 -> 20 lines)
- Memory > Skills: Browse the public catalog of computer-use skills and install or update one; the catalog's index is checked against a key built into AgentMux, and every download against its hashes and its author's signature
- Split the attachment preview into a state module and view parts, with the same markup and behaviour (AttachmentLightbox 170 -> 23 lines)
- Split the Pair a device panel into a state module and view parts, with the same markup and behaviour (PairDevicePanel 169 -> 10 lines)
- Split the Settings Devices section into a state file and view parts, behaviour unchanged (DevicesSection 171 -> 67 lines)
- Split the Settings Appearance section into view parts, behaviour unchanged (AppearanceSection 166 -> 33 lines)
- Add tests for the Vault entry form ahead of splitting it
- Split the Vault entry form into small functions over a state object
- The agent transcript never renders an empty window over its rows, and a pane at the bottom no longer has its scroll position moved by a row re-measure
- Split the status bar's system readouts into a state file and view parts, behaviour unchanged (SystemStats 171 -> 81 lines)
- Split the agent composer footer into a state file and view parts, behaviour unchanged (AgentFooter 167 -> 18 lines)
- Split the container limits panel into a state file and view parts, behaviour unchanged (AgentContainerLimitsPanel 160 -> 35 lines)
- Split the agent history search (Ctrl+R) into a state file and view parts, behaviour unchanged (InputHistorySearch 157 -> 11 lines)
- Agents can have the Vault copy a secret from AWS Secrets Manager into an entry (Vault import): the person is asked once, the agent never sees the value
- Split the install log into a state file and view parts, behaviour unchanged (LogView 157 -> 17 lines)
- Add tests for the My agents row ahead of splitting it
- Split the My agents row into small functions over a state object
- Memory > Skills > Browse no longer offers Install for a skill that is for another OS; it says which OS it needs
- A browser pane's driven-by strip no longer splits "(took control)" across two lines in a narrow pane
- Add tests for the account detail panel ahead of splitting it
- Split the account detail panel into small functions over a state object
- A page's own file chooser in a browser pane an agent drives is cancelled at once and the agent is told to use set_files, instead of an OS dialog the pane waits behind
- Agent pane search: the find bar searches an index of the whole transcript in slices off the long-task path, starts at the row on screen, counts rows, follows a transcript that is still growing, and lands a jump on a row it had not measured
- A streaming reply shows a link by its label from the first character of its destination, instead of the raw address that then collapses and pulls the feed back
- In the agent pane, an image opened from a message steps through that message's other images with the arrow keys
- Cargo.lock: move async-executor 1.14.0 to 1.14.1, chacha20 0.10.1 to 0.10.2 and spin 0.9.8 to 0.9.9, which replace yanked releases
- Keyboard shortcuts: the registry can list every command with its defaults, plan the smallest settings change for a rebind, find conflicts and flag reserved keys (groundwork for Settings > Keyboard shortcuts)
- Agent pane search: a magnifier in the pane header opens the find bar (also Ctrl+F and the palette), F3 and Shift+F3 step through matches, Esc returns focus to the magnifier, and the count is announced politely to screen readers
- Add tests for the Swarm agent row ahead of splitting it
- Split the Swarm agent row into small functions over a state object
- Log every cover phase change of a pane and what the follow controller saw at each size change, so a pane stuck under the cover or off the bottom names its trigger
- Help shows the default beside a shortcut you changed and Not set for one you removed; shortcut hints follow a rebinding at once; ListShortcuts reports defaults, changed and unbound
- Settings > Agents > Desktop driving: a switch for letting agents look at and control desktop apps, and the Desktop tool's refusal now names that place
- A Bash result with a line wider than the pane no longer shrinks its panel and then grows it again when it arrives
- The window's grip is a 4×4 dot grid, centred in the whole window header (panes' grips stay 4×3)
- Settings has a Keyboard shortcuts section: every command with its keys and default, search and filters, Reset per command and for all, and the entries that could not be used
- A page's camera or microphone request in a browser pane an agent drives is decided by the sensitive-operation countdown (os_prompt_answer): denied now and the agent told, allowed for 30 minutes once the person lets the countdown end
- Add tests for the tab content ahead of splitting it
- Split the tab content into small functions over a state object
- A toast names the agent that waits on you, in its colour, with a Go to agent link; one list from this window's requests and srv's agent rows; every sound is classified as an ask or an event, and a gate keeps sounds inside the sound service
- Background work, step 1: a shadow detector logs which idle agents would read Background (a declared background shell or a process tree left behind), with no change to any state, ahead of the Background state
- Background shadow: a declared background shell is counted once, not also as its process tree
- Add tests for the user input modal ahead of splitting it
- Split the user input modal into small functions over a state object
- In a browser pane an agent drives, a page's link to a program on the computer and a site whose certificate is not trusted are reported to the agent with what to do, instead of leaving it a page that does nothing
- Add tests for the Overview focus view ahead of splitting it
- Split the Overview focus view into small functions over a state object

## 0.60.19 — 2026-11-06

- A sensitive message that needs your confirmation now shows a card in the agent's pane and rings the pane's waiting tone, instead of sitting in the transcript unnoticed
- The agent pane can show its incoming jekts in a Messages panel beside the conversation, with a count, filters and the messages that need you above the list; off until turned on per pane from the command palette
- Agent CLI installs through npm now use the public registry and ignore the person's own .npmrc
- Split the agent pane's bottom panels into a state object and view parts, with what they draw and hand each panel pinned by tests; no change in behaviour
- Agent panes: one resync of a block at a time (a double start spawned muse serve twice), and a turn on a provider with no sign-in check no longer shows Logged in
- Add tests for the Vault import dialog ahead of splitting it
- Split the Vault import dialog into small functions over a state object
- srv: split the PtyShell create handler into named steps
- Agent CLIs run only from AgentMux's own copy; a Use the CLI on my PATH switch on each CLI's Toolchain row runs your own copy instead
- Dragging a pane tab shows a full-size landing rectangle instead of a thin line, the landing zone and the outlines of the other panes are much clearer, and the menu logo's cell is narrower.
- Memory > Skills: the App skill card no longer overlaps its status dot, the filter row lines up, a skill for another platform says so, and the script pill and route numbers read clearly
- Split the Jobs section's job history into a state module, view parts and a thin component, with its markup and calls pinned by a characterization test
- The More menu stays open when a slow pointer crosses toward a submenu, instead of closing on a one-pixel step near where it left the row
- A test or dev instance started with its own home keeps its secrets, the Vault key included, in files under that home instead of the person's OS keychain
- Split the Memory pane's Global section into a state module, view parts and a thin component, with its markup and calls pinned by a characterization test
- Split the object service handler into one function per method, with route tests for them
- Terminal jobs (capture, background) read a quoted argument with spaces as one argument on Windows, as the drawer does
- Vault: every entry has a history — each change and use with who, where, which version and why, in a chained record, in the pane and for agents (Vault history)
- Split Settings > Widgets into a state module, view parts and a thin component, with its markup and calls pinned by a characterization test
- Toolchain rows get Install and Uninstall for AgentMux's own copy of each agent CLI; the new-agent note no longer lists CLIs you must install yourself
- Split Settings > Advanced into its setting groups, with its markup and writes pinned by a characterization test
- In a narrow agent pane the Messages panel opens over the conversation from a header button instead of taking a column
- feat(agents): model gateway in srv: a harness on a model route reaches its model through srv, which adds the key from the Vault
- Split Settings > Terminal into its setting groups, with its markup and writes pinned by a characterization test
- Split the Kanban act handler into one method per move, with tests for the moves that had none
- Add tests for the Vault export dialog ahead of splitting it
- The low-disk notice goes only to agents with large build folders and to the host's steward, once per real drop, says which rule tripped, and only a critical level starts a turn
- Split the Vault export dialog into small functions over a state object
- Split the agent failure classifier into an ordered list of rules, with tests for their order and fallbacks
- Add tests for the agent session stats panel ahead of splitting it
- Split the block-file range read into its steps, with tests for its sources, windows and trims
- feat(agents): Agents spawn, create and update take harness, route and model; Agents routes lists the model routes; an agent on a route needs no account
- Split the agent session stats panel into small functions over a state object
- Split the token usage popover into a state module, view parts and a thin component, with its markup and calls pinned by a characterization test
- Split the agent picker into a state module, view parts and a thin component, with its markup, wiring and hook order pinned by a characterization test
- Split the CreateWindow handler into its steps, with tests for its workspace, label and restore paths
- Split the pinned activity row into a state object and view parts, with no change in behaviour
- Split the pinned activity dock into a state object and view parts, with no change in behaviour
- Split the Help pane's content into a filter model and view parts, with no change in behaviour
- Add tests for the Tower processes table ahead of splitting it
- Split the Tower processes table into small functions over a state object
- Split the MuxBus claim-and-deliver step of a pull into named steps (claim, verify, request, files); behaviour unchanged
- Split the persistent agent controller eager-resume attempt into named steps (stores, launch parts, admission, gate, settle); behaviour unchanged
- Add tests for the My agents row panel ahead of splitting it
- Split the My agents row panel into small functions over a state object
- Split the subagent watcher transcript-change handler into named steps (identify, read, record, announce); behaviour unchanged
- Add tests for the Kanban board ahead of splitting it
- Split the Kanban board into small functions over a state object
- Split the provider auth-login spawn engine into named steps (login state, piped run, PTY run, settle); behaviour unchanged
- Split the logo menu into a state object and view parts, with no change in behaviour
- Split the dev-mode reducer dispatch panel into a state object and small view functions, with no change in behaviour
- Split the Sounds settings section into groups of rows, with no change in behaviour
- Split the connection picker into a state object and item builders, with no change in behaviour
- Split the Notifications settings section into groups of rows, with no change in behaviour
- Split the agents consolidation backfill into named passes (no behaviour change)
- Add path tests for the agent picker's definition card
- Split the agent picker's definition card into small functions over a state object
- Split the diag panel's agent-pane perf section into a polling hook and one view per table (no behaviour change)
- Removed the vendor-installer button's code: every agent CLI is now installed by AgentMux itself, so the table was empty
- The Audit's totals count the tool, turn and thought rows (so a turn's cost shows), and a row's cost stays visible at mid widths
- Right-click a link or an image in a browser pane to save it: Save link as… and Save image as… open the Save As dialog and show the download strip

## 0.60.18 — 2026-11-06

- Dragging a pane tab out of its window on Windows now shows the pane following the cursor, and the floating window opens where it was dropped
- On Windows, dragging a tab or pane out of the window shows a normal arrow instead of the circle-slash cursor
- feat(packs): per-application knowledge packs for computer use (Word, Excel, Ableton Live, WaveLab, Blender) as example skills, with the format spec and the research report
- Editor session test: the language-server change debounce follows the test's own sleeps, so a loaded machine no longer changes the logs
- srv: split the block controller's resync_controller into named steps
- A submenu no longer closes while the pointer travels diagonally toward it across the row below, in context menus, title-bar menus and the kit Menu
- Ctrl+F in an agent pane now opens a hidden run that holds the match, and closes it again when the search ends
- New agent: Run installs Kimi, Antigravity, Grok Build, Aider and Muse Code with the vendor's own installer, after you approve it (srv downloads the script, shows its hash, runs that file; cancel stops it); goose's Windows install command for a copy you install yourself points at a file that exists
- Split the pane open handler into named steps with direct tests
- Fix a window that starts with Animations Off staying blank, and an error on every Animations change (a 0.60.17 regression)
- The Audit pane shows new entries as srv writes them, with Pause and an N new pill, instead of asking every 5 seconds
- Toolchain: an agent CLI behind its pin can be updated from its card; cards show their full name in a tooltip
- Rename packs to computer-use skills in the packs spec (Memory > Skills with an App filter), and add the public skill repository spec and the prior-art report
- The agent picker's Open it reveals an agent's pane in a closed workspace instead of opening a second one
- The Vault pane can hold several Vaults on one computer: pick one, move an entry between them, say which agents may use each, import into one, and choose the Vault each browser profile keeps its sign-ins in
- Layouts no longer store the unused leaforder field (nothing read it); older saved layouts still open
- History (agents) now updates live while an agent's transcript grows, a conversation is archived or an agent changes, without pressing Refresh
- AgentMux installs goose itself: it downloads the pinned release, checks its checksum and keeps its own copy, so the agent pane offers Install instead of asking you to install goose
- A check keeps window modals to the app-wide ones: a new dialog about one pane has to be a pane modal
- Add tests for the memory reinjection controller's races and the flags it releases, no code change
- Split the memory reinjection controller into small functions over a state object, behaviour unchanged
- An agent's request to control a native app is a card in its own pane instead of a window prompt
- Open on a parked agent whose workspace still exists reopens that workspace in a window with its pane focused; only a deleted workspace moves the pane into the current tab
- Agents list: an agent running in a pane of a closed workspace no longer reads stopped while its runtime state is idle
- A sensitive message that needs your confirmation now shows a card in the agent's pane and rings the pane's waiting tone, instead of sitting in the transcript unnoticed
- The docs screenshot capture scripts find the menus and the new-agent form again (menu selector, scrolling a 1280x800 window)
- Computer-use skills backend (stage 2): a skill can carry a manifest, files beside its SKILL.md, reference crops and test records; Skills get reads a file, Skills record adds a test record, Desktop apps points at the skill for a window, and a skill folder imports whole.
- A shared side panel in the UI kit, used by the Kanban's task drawer (no change to how the drawer looks)
- Workspaces: switching workspace keeps the old workspace's agents running (parked) and switching back puts them in their tabs
- A web-terminal grant can ask the person about each line: the agent's line is typed, shown in the pane with Run it and Don't run, and erased if they say no
- Add tests for the failed-turn recovery's timing, races and the marks it keeps, no code change
- Split the failed-turn recovery into small functions over a state object, behaviour unchanged
- The first GitHub connect is one trip to GitHub's install page when no installation is linked yet, instead of an authorize page and then an install page
- A narrow pane header keeps Close reachable and the status bar stays on one line at high chrome zoom; icon-only Settings tabs wrap instead of overlapping
- Agent panes: a pane's tab strip lists only its own tabs; an agent open in another pane is no longer drawn as a tab of this one
- task dev: ports are claimed so two runs cannot share a Vite, and the window waits for its own dev server
- srv: split the object store's run_object_schema into named steps
- Add tests for the drone canvas gestures ahead of splitting it
- AgentMux installs Aider and Kimi itself: a pinned uv, a private Python and hash-checked packages, so the agent pane offers Install instead of asking you to run a script
- srv: split the reactive handler's deliver_audited into named steps
- Shortcuts pane: zoom like the other panes (Ctrl+scroll, Ctrl/Cmd +/-/0), and the filter and hint bar no longer sit over the tiles in short or narrow panes
- Split the drone canvas into small functions over a state object
- srv: split the shared and identity stores' schema functions into named steps
- srv: split the persistent controller's run_stdout_reader into named steps
- Add tests for the My agents row panels ahead of splitting them
- Split the My agents row panels into small functions over a state object
- srv: restore comments that earlier splits of the shell start and the jekt forward left behind
- A renderer recycle that can't save a pane's state now says which pane and why, and a pane with nothing of its own to save no longer blocks it
- Kanban: KanbanSection is split into a state object and view parts (359 -> 53 lines), with its behaviour pinned by tests
- OAuth connect panel: OAuthConnectPanel is split into a state object and view parts (392 -> 54 lines), with its behaviour pinned by tests
- Maintenance section: MaintenanceSection is split into a state object and view parts (356 -> 30 lines), with its behaviour pinned by tests
- srv: split the ACP controller's spawn_process into named steps
- Attachment tray: AttachmentTray is split into a state object and view parts (361 -> 46 lines), with its behaviour pinned by tests
- AgentMux installs Grok Build itself: a pinned release, downloaded and hash-checked, in AgentMux's own folder
- Split the History Typed pane into a state object and view parts, with its markup and calls pinned by tests; no change in behaviour
- Add tests for the Outdated agent ids card ahead of splitting it
- srv: split the persistent controller's process waiter into named steps
- AgentMux installs Antigravity and Muse Code itself: pinned releases, downloaded and hash-checked, in AgentMux's own folder
- Split the image viewer into a state object and view parts, with its markup and calls pinned by tests; no change in behaviour
- srv: split the identity spawn gate (inject_identity_env_with_broker) into named steps
- Split the host popover panel into a state object and view parts, with its markup and calls pinned by tests; no change in behaviour
- Split the Outdated agent ids card into small functions over a state object
- srv: split the bundle importer's parse_bundle_import_with_budget into named steps
- Split the browser pane's driven-by strip into a state object and view parts, with its markup and calls pinned by tests; no change in behaviour
- Split the agent identity links panel into a state object and view parts, with its markup and calls pinned by tests; no change in behaviour
- Memory > Skills: an App skill badge, an All | App skills filter, and an App skill detail (routes, files, tests, reference crops and their drift)

## 0.60.17 — 2026-11-05

- The Swarm's Broadcast and Supervise are two sections that open on their own, the list is one list with a labelled part per host, and the sections and the list scroll as one container with a single scrollbar
- AgentMux now checks for a newer release by itself (a minute after start, then every few hours), downloads and verifies it in the background, and the status bar offers Restart to update. Nothing installs until you restart. Turn it off with update:auto: false, or keep the check and skip the download with update:autodownload: false.
- An agent's Vault requests no longer open window-wide prompts: the Vault pane lists every pending request with its countdown, a parked agent's My agents row and the status bar show what it waits on, and you can deny all of one agent's requests at once
- Every agent's Browser open now defaults to a profile of its own, named after it and kept between panes, restarts and upgrades, so its sign-ins stay; Settings → Browser lists agents' profiles apart from yours
- Jobs: the list test no longer fails when it starts within a second of local midnight
- Agents no longer have a bundle of their own: a bundle holds only what agents share, and any existing one moves into the agent's Bundles list
- The Files pane's name-conflict question and the attachment preview now appear over their own pane instead of the whole window.
- Settings > Agents > Outdated agent ids reads the plan again when it comes back into view, and an agent can run the agent id update with Agents migrate_ids
- Tooltips, the hover labels on titled buttons, the tab colour panel and the editor tree's context menu now scale with chrome zoom.
- Host log: a line every five minutes for each renderer (app windows and browser panes) with its role, origin and private memory
- Add characterisation tests for the Kanban task drawer
- Toasts and dialogs follow chrome zoom: the toast stack and every window, tab and pane dialog scale with the title bar and status bar, and stay in the window at any zoom.
- fix(store): after a Microsoft Store update Windows opens the launcher again (the tray, srv and the host come back together), not the host alone; a Store install that completed keeps its note for the next start
- The Audit can list agents' tool calls, turn ends and thoughts (asked for by kind), indexed from the transcript as it is written
- The app-wide right-click menu and its submenus follow chrome zoom: each level is an unzoomed shell around a zoomed body, and submenus are no longer nested in the row that opens them.
- Store update: a Store that never answers the update check or listing is told as that after 60 s, and an install that falls back to the Store page says so in the update panel
- The AgentMux Cloud sign-in screens read their text from the translation dictionary (no change in English); groundwork for translating them
- A browser pane's title given by an agent now goes when the pane moves to another site, so the page's own title shows
- Google call: an agent whose client never lists a just-granted Calendar, Drive or Gmail tool can use it through the Google tool
- Memory > Skills shows the skills as cards, and the Bundles tab no longer has a standing blue accent
- Google: an agent can read Google status and turn a Google service on or off on another machine over remote operations (google.status, google.grant)
- Memory > Bundles shows bundles as cards, and an open bundle shows its Instructions and Skills as cards by category
- Split the Kanban task drawer into a state object and one component per part
- An agent's Browser pane now opens below the agent, and closing a browser pane gives its user 10 seconds to keep it instead of 30
- A check that stops new untranslatable text appearing in screens that have started to use the translation dictionary; no change to the app
- Agents can update, set the Bundles list of, and hide or show the picker templates of, agents with the Agents tool
- Update solid-js to 1.9.18, which brings seroval 1.6.12 (fixes two seroval advisories), and the zod patch release
- The new four-block logo replaces the old brain everywhere it still showed: the README opens with it (alpha warning right below), the launcher splash image is logo.png, Mux Code's provider logo is the mark, and the unused brain artwork is deleted
- Cover the agent failure hook's seed, countdown, Take over, copy and verdict paths with tests
- Split useAgentFailure into a state object and one function per concern
- Cover the agent controller status hook's launch, login, bind and recheck paths with tests
- Split useAgentControllerStatus into a context object and one function per concern
- Add characterisation tests for the turn-lifecycle hook (finalizeTurn, grace and stop-fallback timers, watchdog)
- Split useTurnLifecycle into a state object and small functions, behaviour unchanged
- Internal: srv's store opening at startup (open_stores_and_migrate) split into named steps (no behaviour change)
- The Vault can hold several Vaults on one computer: each entry belongs to one, and the person decides which agents may use each (agents see only the entries of Vaults open to them)
- Audit: each row says which computer, channel and version wrote it and how it travelled; a sent message is logged at hand-off and joined to its delivery by message id
- Internal: srv's background startup (spawn_background_subsystems) split into named steps (no behaviour change)
- Fix the native memory mirror failing on an existing install: a store made before last_seen_mtime_ms gets the column
- Internal: the persistent agent controller's spawn_process split into named steps (no behaviour change)
- Add characterisation tests for the new-agent create form (payload, busy state, keys, runtime handed in, model follow)
- The Vault's "Got it" button now stands out in the highlight colour
- Split the new-agent create form into hooks and small field components, behaviour unchanged
- A new Antigravity agent no longer leaves the pane black with the logo: the create panel stopped remounting while it checked the sign-in, and the version and sign-in checks no longer start the CLI's own update

## 0.60.16 — 2026-11-05

- feat(browser-pane): Windows can host browser panes as CEF Views overlays in the window's own compositor (AGENTMUX_PANE_BACKEND=views), opt-in
- Split the Editor view into a CodeMirror session, a language server session, command and key handlers, zoom and resize handles and tree-menu state, with the view pinned by ordered-log tests
- Delete, stop and update confirmations in the Swarm, Settings, Accounts and MCP panes now cover only their own pane instead of the whole window or tab.
- refactor(agent): split AgentShellSubblock into a state object and small named functions, same behaviour
- Fix the Editor losing the first character typed into a file: the first edit no longer rebuilds the view from disk
- Dragging a window tab out of its strip on Windows now shows the window you are about to create following the cursor, and it opens where you let go
- An agent's gh command that sends text to GitHub (a pull request, issue or comment body, release notes, an API field) is refused when the text holds a credential, naming where and what kind and never the text
- Split the agent pane's ToolBlock row into state hooks and view parts, with no change to how a tool row looks or behaves
- Settings > Accounts lists the AgentMux GitHub App installations a connected GitHub account is linked to, and lets you install the App on repositories, check for new installations, and unlink one
- fix(agent): a freshly opened agent pane too short to scroll now loads older history until it can scroll, instead of waiting for a scroll nobody can make
- Split the instance panel's About rows, workspace heading, floating panes, footer and window rows into their own parts, and drop its unused double-click delay request
- Split the browser nav bar into address, bookmarks and shortcut hooks and parts, with a behavior test pinning the address bar, suggestions, shortcuts and bookmarks
- Split the pane leaf into state hooks and a members renderer, with a test pinning its mount watch, dormant and minimized flags, and per-tab ViewModel slots
- test(markdown): pin Markdown's input, TOC, tables, diagrams, frozen prefix, open tail and render-error path before the split
- Split Markdown's 599-line component and its 116-line render memo into a state object and named functions; behaviour unchanged
- Split the window tab strip into list, select and close hooks and parts, with a test pinning the optimistic select and close, the confirm modal and the pinned-tab migration
- Characterise the widget bar (ActionWidgets): pinned slots, More dropdown, group flyouts, item menus and measuring mirrors, before its split
- Split the tool overlay log into branch, scroll-follow and height-FLIP hooks, with a test pinning its open-stream, node-swap and no-ResizeObserver corners
- Split ActionWidgets' 579-line component into a state object and named functions; behaviour unchanged
- agent pane: AgentPresentationView is split into hook groups and a layout, behaviour unchanged
- A limited, agent-owned browser pane keeps its site limit and its owner when the AgentMux server restarts
- Closing a pane that has busy agents, or a browser page that would ask to leave, now asks inside its tab instead of over the whole window.
- Claude agents no longer load the claude.ai account's connectors (Gmail, Calendar, Drive, Docs) by default, since AgentMux has its own Google tools; the new setting agent:claudeaiconnectors turns them back on
- Dragging a pane out of its window on Windows now shows the pane following the cursor, and it opens where you let go
- Agent pane: a message queued while the agent is mid-turn now shows its image attachments in the queue
- Connecting Google shows no client fields: AgentMux's own client is used, services Google hasn't approved yet show Coming soon, and the server refuses them for agents too
- The Linux build runs on older distributions again: the bundled browser engine is rebuilt against a glibc 2.31 floor (Ubuntu 22.04, Debian 12 and Fedora 41 and up), and the build checks the downloaded runtime against its pinned hash
- Characterise the Toolchain pane (ToolchainView): row probes, shared capability rows, latest-version cache, Refresh, install panel, filter, widgets and ports, environment, before its split
- Settings panels for hidden agents, pinned senders, agent site grants, paired devices and browser profiles update when the data changes, without reopening
- Internal: reactive::deliver's forwarding tiers moved into their own module (no behaviour change)
- Settings › Appearance gets a Language picker (shown once a translation ships) and the page language follows it; dates and relative times use the chosen language's format
- A Microsoft Store install asks the Store itself before offering an update and says plainly when the Store doesn't have it yet; explanatory lines in the Maintenance panel wrap instead of ending in an ellipsis; the 'other machines can't see this one' LAN warning clears once a peer has reached this machine; LAN peers say how they are installed and when they run no agents; an unconfirmed cloud-relay message is reported to its sender after 30 minutes
- Files pane: FilesView is split into hook groups, rows and a layout, behaviour unchanged
- The drone list updates when a drone is saved elsewhere, and the Vault's Kept by AgentMux tab reads again each time it is shown
- Delete, discard and remove confirmations in the Editor, Files, Bundles, Global Memory and Personal Memory panes now appear inside their own pane instead of freezing the whole window with a native dialog.
- Agent history: AgentHistoryView is split into a reader state and hook groups, behaviour unchanged
- A srv that does not use the shared folder keeps its audit rows in its own file, and the Audit lists them
- An agent's request to install a widget now appears as a card in that agent's own pane instead of a prompt in every window.
- Split ToolchainView into a state object and named functions, with no change in behaviour
- Split AgentRuntimeDropup into a state object, hook groups and view parts (527 lines to under 100), covered by recorded behavior snapshots
- Split AgentQuestionPanel into a state object, hook groups and view parts (427-line function to under 100), covered by recorded behavior snapshots
- Split AgentDecisionPanel into a state object, hook groups and view parts (364-line function to under 100), with a behavior test it did not have
- Files pane: the filter button is a coloured toggle that also hides the box on an outside click (a filter with text stays applied and says so), and list columns resize by dragging their dividers (#23839)
- Split PeekOverlay into a state object, hook groups and helpers (366-line function to under 100), covered by recorded behavior snapshots
- A block the layout already holds is never placed a second time (opening it shows its pane), and a stored layout that holds one block twice shows it once (#23913)
- A Microsoft Store update now reopens AgentMux after the Store closes it to install, says first that it will close, and says afterwards whether it updated or stayed on the old version
- Add tests for the pane frame's header, colours, stats badge, drag preview, connection bar and modal
- Dragging a pane over the layout keeps the drop ghost steady at pane borders and diagonals instead of flickering between candidates
- Split the pane frame component into a state object and named functions, with no change in behaviour
- The menu button in the title bar is now the AgentMux logo, in the theme's primary colour and sharp at every chrome zoom, instead of the three-bar hamburger icon; "hamburger" is now "AgentMux logo menu" across the code and scripts.
- Add tests for which provider, container choice, names, runtime and catch-up request an agent launch decides
- Split AgentViewModel.launchAgentDefinition into three stages, with no change in behaviour
- Split BundleManagerBody into an actions group and list, detail and form parts (414-line function to under 100), covered by recorded behavior snapshots
- Internal: srv's startup sequence (app_main) split into named bootstrap steps (no behaviour change)
- Stopping an agent removes every registration file filed for it, and a registration whose process id another program reused no longer counts as running
- Stop pane and Stop agents return at once with the pending close; the 30 s keep-running window runs in AgentMux, which sends one note only if the user keeps it or the close fails
- Add tests for which block a document row draws for each kind of node and what it hands the block
- Split McpManager into a state object, an actions group and view parts, pinned by a behavior test; no visible change.
- Split DocumentNodeBody into a state object and message and inline row render functions
- Split the bundle import preview panel into a state object, actions and view parts, pinned by a behavior test; no visible change.
- Split the Working row into a state object, hook groups and view parts, pinned by a behavior test; no visible change.
- Add tests for the JS context menu: row kinds, close and focus paths, placement and submenu hover wiring
- Split AgentCreatePanel into a state object, hook groups and view parts, pinned by a behavior test; no visible change.
- Split showJsContextMenu into a state object and functions for dismissal, row rendering, submenu wiring, placement and live update
- Split ClaudeLoginPanel into a state object, a session runner and view parts, pinned by a behavior test; no visible change.
- Add tests for the Whisper voice engine: availability, microphone refusals, both capture modes, silence cuts, posting and stopping
- Split createWhisperVoiceSession into a state object and functions for posting, silence cuts, both capture modes, starting and stopping
- The logo menu, the More menu, a widget's flyout and the title bar's right-click menu now scale with chrome zoom, like the buttons that open them.
- Split the Editor's PdfViewer into a state object, load, actions, effects and view parts, with a behavior test pinning it (no change to what it does)
- Characterisation tests for the Settings Recording section: engine rows, model picker, path checks, microphone picker and the mic test
- Split RecordingSection into a mic-test state object, a device list and row components; no behaviour change
- A Select given its options as children now shows its saved value from the first render, so Settings > Recording's Engine, Model and Input device no longer open on their first option.
- Characterisation tests for the Jobs editor: loading, template list and approval, busy and failure states of Save and Dry run
- Split JobEditor into a state object, handlers and components for the template list, form and actions; no behaviour change
- Characterisation tests for Memory, Skills: list, details, edit form, import and check for changes, matrix and who gets a skill
- Split SkillManager into a state object, module functions and one component per part; no behaviour change

## 0.60.15 — 2026-11-04

- Browser wait takes until_state (load or idle) and settles the page when given nothing; snapshot: true after an action reads the settled page; click, fill, select and check say where the page is now
- feat(swarm): an agent sets its own one-line status with Presence status; the Swarm row and work.goal show it first, a task claim writes the task's title, an old line shows muted with its age
- An agent stopped to make room for another's start now tells its leader, and My Agents and the Swarm show a stopped agent that cannot start as "can't start" with the reason
- Move the background-task outcome tracker into agent-model so the store no longer imports from the agent view (#21064)
- Move the agent instance handlers out of inline closures into named functions with direct tests
- srv: a shell pane's exit watcher is its own task type in its own file, out of the 1,265-line ShellController::start (no behaviour change)
- srv: a shell pane's PTY reader and input task are their own functions, out of ShellController::start (no behaviour change)
- refactor(srv): the updater modules are grouped in backend/update
- The MCP server card, Swarm fleet toolbar, Supervisor chip and browser Home right-click menus use the kit Menu (ui ratchet, task #85)
- Shutting an agent down and replacing a pane with Shortcuts now ask inside that pane only, not over the whole window; a test keeps new window-wide dialogs from creeping back
- A document tab can only be dropped on another Editor's tab bar and never makes a new pane, and dragging an image in the viewer does nothing
- New app icon: flat and hard-edged (square tile, four square blocks, no gradients) in a dark and a light version, redrawn at every size from SVG sources
- A widget-bar, More-menu, palette or shortcut click on a single-pane view focuses it only on the current tab; with it on another tab it opens a new pane here and never switches tabs
- Move the Drone handlers out of inline closures into named functions with direct tests
- Scroll-follow: a scroll event left by the follower's own write no longer re-attaches a pane right after a wheel-up; adds the live follow-soak harness
- The app's own marks now match the new icon: the startup splash (pre-splash and the native launcher splash), the loading spinner, the empty-pane logo and the empty tab show the four blocks instead of the old brain
- One audience tag for srv routes, catalog MCP servers and Operator Config entries; the container route table is generated from it and refuses exactly what it did before
- refactor(srv): the widget modules are grouped in backend/widget
- srv: how a shell pane's command and environment are built is its own set of functions, out of ShellController::start (no behaviour change)
- The Codex review check says when Codex answered a request with "Something went wrong" and, if muxreview has stopped asking, how to ask again
- Dates and relative times follow your language and regional format: the update check, the input-history search, notifications, history storage and LAN peers no longer show fixed English wording or a US date order
- Move the Files pane fs handlers out of inline closures into named functions with direct tests
- The browser Bookmarks and Profile menus use the kit Menu, which now takes element icons, a trailing mark, a second label line, in-pane placement and scrolls when taller than the window (ui ratchet, task #85)
- Move the MuxBus sign-in and status handlers out of inline closures into named functions with direct tests
- Move the scroll-follow controller, wiring and binding to frontend/app/scroll so the install log view no longer imports from the agent view (#21064)
- An agent's browser pane opens above the agent, splitting its space in half, unless the agent says where
- Move the Memory bundle handlers out of inline closures into named functions with direct tests
- srv: what a shell pane does right after its process starts (recording it, registering it with jekt, seeding its directory) is its own set of functions, out of ShellController::start (no behaviour change)
- Move the shell stop, status and exec handlers out of inline closures into named functions with direct tests
- Fix main: the new /api/v1/agent/status route gets its audience
- The three window-chrome menus left outside the kit's Menu are allowlisted with a reason each, and the menus rule is a hard zero everywhere else (ui ratchet, task #85)
- The Swarm status, remote and fleet badges use the kit Tag (ui ratchet, task #85)
- An agent's request to use a Vault entry, or to add one, is asked as a card in that agent's own pane (with its countdown) instead of a window-wide prompt
- Connectors: an account shows the moment it connects, is reconnected, loses its sign-in or gets an agent grant, whoever started it (an agent's Google connect included)
- The memory history, bundle, context delivery, agent list, window and question-panel badges use the kit Tag (ui ratchet, task #85)
- Connectors: adding an account (any provider) and signing in to AgentMux open in the same caret-topped section under their tile or card, not in a dialog over the pane
- A new agent no longer gets an empty bundle of its own, and a one-time cleanup removes the empty "— ABF" bundles nothing points at; how often bundles are exported and imported is now counted
- refactor(srv): the container modules are grouped in backend/container
- The attachment number, shell-lock, account agent and ambient narration badges use the kit Tag; the rest are marked as not tags (ui ratchet, task #85)
- The follow-soak harness no longer reports a pane as stuck when its wheel rested on a tool's own scroll box
- The UI primitives check treats hand-drawn tags as a hard zero: a new badge, chip or pill rule must use Tag or carry a tag: fixed reason
- Swarm: the Broadcast dock is split into smaller parts (the auto-growing box, the clock and the recent list); no change on screen
- Name the native-memory handlers (agent:memory list, read, write, adoption, claims, history, diff, revert) and test them directly (finding 5)
- Agents: a Google grant adds the Calendar, Drive or Gmail tool to the agent's tools at once, because the MCP server now tells the client the tool list changed (it never did, so clients kept the list they had at connect)
- Agent pane: useAgentStream hands its memory re-injection setup, tool-output noting and shared-zone poll to their own files; no behaviour change
- Agent pane: the composer's paste, voice, focus and placeholder wiring move out of AgentFooter into hooks; no behaviour change
- srv: the checks and plans a shell pane makes before its PTY opens (connection available, mock connection, close on exit, memory gate, WSL and SSH) are their own functions, out of ShellController::start (no behaviour change)
- Status bar: the instance panel's open-window row, opacity slider, closed-window list and floating-pane naming move out of InstancePanel; no change on screen
- Dragging a pane or a pane tab shows exactly where every pane will sit after the drop: the ghost is the moved pane's real new rect and a dashed outline marks every other pane's
- Editor: the file tree's right-click menu, the empty state and the language server's path and status helpers move out of EditorViewComponent; no change on screen
- Windows: a pane tab torn off into a floating pane opens in front with focus instead of behind the window it came from
- Gemini agents now get AgentMux's own MCP server and the catalog servers, as a per-agent settings file
- Redock puts a floating pane back where it was torn from when that place can still be found (beside its old neighbour, or as a tab of its pane); otherwise it goes to the main window's active tab as before
- Dragging a pane tab over another pane's tab bar shows a dashed ghost tab where it will land (#21881)
- Split the Files pane's toolbar, Places and footer out of FilesView (no visible change)
- Split the browser pane's attention banner and popup notes out of BrowserViewInner (no visible change)
- The window recycle runs saves that the agent view registers, instead of importing the agent view's modules
- Split the History reader's header text, transcript cursor and shared-zone poll out of AgentHistoryView (no visible change)
- Agent pane: a "↓ New activity" pill appears over the transcript when you have scrolled up and new content has arrived below; clicking it follows the bottom again
- Split the Editor's Markdown toolbar and preview, error panel, language-server banner and status chip out of EditorViewComponent (no visible change)
- Add createDomainStore, a shared live store for view data, and a ratchet that stops views fetching once on mount and listening to nothing
- srv: opening and wiring a shell pane's PTY (running status, open, spawn, reader and writer, output flusher) is its own set of functions, out of ShellController::start (no behaviour change)
- Split the Files pane's right-click menus and agent mention/attach code out of FilesView (no visible change)
- Groundwork for translating AgentMux: a language setting (app:locale, default: follow the system), the translation runtime with English fallback per string, and checks for translated dictionaries; no language ships yet
- Long-running work shows its own animation by kind: building, testing, sending, receiving, installing, searching, deploying, delegated work, compacting, waiting and held each get a 3-cell ASCII animation in the activity list, the Working row and the Swarm chip; the rotating slash stays the sign of the agent's turn
- Add tests for the composer strip's measured row layout
- install.sh: one command installs AgentMux on Linux and macOS (apt/dnf/zypper repository, Homebrew once the cask exists, or a signed-manifest-checked download); shipped as a release asset
- Split the agent pane's transcript, view popover, composer region and launch/sign-in wiring out of AgentPresentationView (no visible change)
- Split the composer strip into slot builders and layout functions
- Google: an agent can disconnect a Google account (Google revokes first, same code as the window's delete), the windows show a notice when an agent grants, ungrants or disconnects, and a Google call that finishes after its grant was turned off or its account disconnected returns no content
- Split the HTTP route table builder into named route groups and test what each router serves (finding 5)
- Swarm: an agent's row is split into its card header, its lines and its click handling, with its markup pinned by snapshots
- Pane frame: the connection upkeep and the body right-click menu move out of the frame component, with its markup and wiring pinned by tests
- Pane tab strip: the cross-pane drop zone, the width animation and the wheel/touch input move out of the strip component, with its markup pinned by snapshots
- The Linux .deb and .rpm now declare the system libraries and the glibc version the app needs, so a minimal system installs what is missing or refuses the install with a reason
- An agent can retake a browser pane the person took over once they press Give back in its header, and Browser handoff_status says what became of a hand-off whose call it lost
- Move the WebSocket connection's command registration into named handlers and small register groups (finding 5)
- Pin the agent pane's command hook (slash-command context, picker, /btw, send paths, held flush, recall, stop, !commands) with characterisation tests before it is split
- Split the agent pane's command hook (useAgentCommands, 910 lines) into named state, refresh, send, delivery and held-flush functions, same behaviour
- Split agent.open into named steps (pick, admit, CLI, args, env, meta, block, controller) and test them directly (finding 5)
- LAN: a second instance on one host announces its own mDNS host name, the dev proxy takes a free port when 8090 is held, and a missing watch folder is no longer a warning
- Pane tab strip: a tab pill's drag, click, flash and progress handling move out of the strip file into pane-tab-pill, with the pills' markup pinned by snapshots
- Split the agent turn into named steps (spawn base, env gate, attachments, controller dispatch, reactive registration) and test them directly (finding 5)
- Agent pane: the activity dock row shows the whole summary up to the stats on its right (elapsed time, counts), and no longer shows a shell's or tool's last output line
- Agent transcript: the error, compaction, memory, day, session, resume and CLI-notice rows move out of DocumentRow into their own components, with their markup pinned by snapshots
- Split the pane chrome shell into focused hooks (strip reveal, locate flash, tab descriptions, colors, header tail, rename, handlers, drops); no change to what the pane header does or looks like
- Split the agent launch into its steps (content, folder, environment, color, block meta, instance row, account link); no change to how an agent launches
- Split the agent stream's line pipeline out of useAgentStream (frame intercepts, usage, session end, tool events); no change to how the stream is read
- Windows: the window and taskbar icon now follow the Windows theme (dark icon in dark mode, light icon in light mode) and switch live when the theme changes
- Tear-off fixes: a torn-off window tab comes to the front, floaters stay inside the monitor's work area, and Escape during a pane drag is honoured
- Split the agent composer into its state, actions and key handlers; no change to what the composer does
- Text in the status colours and the dark editor palette now pass AA contrast on every theme, with a test that keeps stylesheets on the status text tokens
- Pin the agent pane's history loader (usual open, v1 and v2 snapshots, first screen, background fill, scroll-up pages) with characterisation tests before it is split
- Split the browser pane view: its sleep and wake logic and its loading overlay move into hooks, with the view pinned by ordered-log tests
- Split the agent pane's history loader (useHistoryPagination, 678 lines) into state, older-page, first-screen, fill, snapshot and usual-open functions, same behaviour
- Split the browser pane model's constructor into projections, memos and event subscriptions, with its subscriptions and derived atoms pinned by ordered-log tests
- The camera and microphone permission prompt, and the question before stopping a capture, now cover only the browser pane they are about instead of the whole window.
- Pin NativeMemoryManager's out-of-order replies, event refetches, agent switching, debounce cleanup and create-row props with tests before it is split
- Split the Memory pane's Personal section (NativeMemoryManager, 648 lines) into state, subscription, refetch and view functions, same behaviour
- Pin AgentShellSubblock's terminal options, live font and scroll updates, overlay fade, agent-lock expiry, exit handling and overtaken attaches with tests before it is split

## 0.60.14 — 2026-11-03

- A settings.json key with a wrong-typed or out-of-range value now uses its default and is reported with its line, and every other key still applies
- Identity accounts and Identity switch read each login's sign-in from its credentials file at the time, so a login whose credentials were emptied is no longer shown as valid and no agent is moved onto it
- On a sign-up form, the browser pane's key button offers a strong password: AgentMux makes it, keeps it in the Vault before the site sees it, and fills both password fields
- Closing a browser pane whose page is hibernated no longer waits 10 seconds: the leave-site check answers at once for a hibernated page and gives up on a slow one after a second
- Frontend: the pane tab registry, split-block-def and shortcuts-from move down into the store layer, so store no longer imports block or view for them (inverted imports 23 to 18)
- Split the pane, tab and window tool's 592-line call into one function per tool, with tests pinning each tool's request and reply
- Reducers with a handler map (document, browser pane, editor pane) now share one lookup: an unknown command type logs once and leaves the state unchanged
- Split the Tasks tool's 514-line call into one function per tool, with tests pinning each tool's request and reply
- Split the launch-phase reducer's update into one function per command behind a handler map
- Split the drone-run reducer's update into one function per command behind a handler map
- Split the agent-pane-layout reducer's update into one function per command behind a handler map
- srv: worker_of and three shared constants moved from server/ to backend/, so backend code no longer names server/ for them
- Split keymodel's registerGlobalKeys into one function per shortcut group
- Split createPaneReadiness: the warn and reveal deadline timers move to their own helper
- srv: the backend's memory modules are grouped in backend/memory/ (adopt, delivery, fit, fleet, native_drift, reconcile, record and the rest)
- Move the notify.* and block.revealed handlers out of inline closures into named handlers with tests
- A merge-queue run whose test step stalls fails after 15 minutes instead of 40, so the PR can be queued again sooner
- Frontend: the store runs the browser sleep, wake and redock commands and counts terminals through a small view-actions registry, and the Connectors and Memory pane helpers move into the store, so store no longer imports a view for them (inverted imports 18 to 14)
- Move the blockfile line_count, read_state and write_state handlers out of inline closures into named handlers with tests
- Split the fleet tool's 404-line call into one function per tool and break the broadcast into named steps, with tests pinning each tool's request and reply
- Split the PtyShell tool's 283-line call into one function per tool, with tests pinning each tool's request and reply
- Split the Global Memory tool's 263-line call into one function per tool, with tests pinning each tool's request and reply
- Split the UI tool's 250-line call into one function per tool, with tests pinning each srv-backed tool's request and reply
- Move the install.start, install.check, resolve.prereqs and install.cancel handlers out of inline closures into named handlers with tests
- More shared agent code moved out of the agent view (perf probe, seat formatting, embedded highlight, resize contract); no behaviour change
- Frontend: the layout, focus and drag modules are out of every import cycle (the layout model is built through a factory app-init hands to layoutModelHooks, TileLayout is imported by its one user instead of the layout barrel, and the block component model map sits in its own module)
- srv (Windows): the crash monitor gives up when no srv connects, each srv has its own monitor socket, and srv stops a monitor it cannot reach
- Split the Shell tool's 226-line call into one function per tool, with tests pinning each tool's request and reply
- Add characterisation tests for the floating pane workspace (header drag, edge resize, redock, auto-close)
- Split FloatingPaneWorkspace's drag, edge-resize and redock handling into named functions over an explicit drag state
- mcp: the Schedule tool's cron calls are one function per tool, with tests that pin what each sends and says
- mcp: the personal Memory tools are one function per tool, with tests that pin what each sends and says
- Add characterisation tests for createTileLayout (layout, overlay hold, tile drag, drag preview)
- mcp: the request loop is split into a writer, a session and a call runner, with tests for the replies it gives
- check-import-ratchets --update writes an empty baseline with no blank line at the end, which the pre-commit whitespace check rejected
- Split createTileLayout: the tile layout, tile and resize handles become module-level functions and hooks with the same reactive order
- Move the widgets.* handlers out of inline closures into named handlers with tests
- mcp: the reply to a sent message is built by one function per outcome, with tests for the order the answer is read in
- mcp: the Loop tools are one function per tool, with tests that pin what each says and leaves running
- test(srv): the boot-budget test takes the best of five boots with a wider limit on a shared CI runner
- Move the identity account upsert, validate and unlink handlers out of inline closures into named steps with tests
- mcp: the history tools are one function per tool, with tests that pin what each sends and says
- Move the agent template hide, unhide, list-hidden and fork handlers out of inline closures into named handlers with tests
- mcp: the Presence, quota, bulletin and channel tools are one function per tool, with tests that pin what each sends and says
- mcp: the process start-up is split into functions for the block it scopes to, its token header, its pulse and its tool runner, with an end-to-end test of the binary
- Closing the default agent pane no longer leaves an empty spot in the layout now and then: srv removes the pane from its stored layout before it tells the window to
- mcp: the widget tools are one function per tool, with tests that pin what each sends and says
- Styles: the 34 raw z-index numbers that only order a component's own children are named --z-* tokens in theme.scss (--z-over-content, --z-drone-controls and so on), so only xterm's own numbers stay on the z-index allowlist; no layer changes its number
- mcp: the Identity account tools are one function per tool, with tests that pin what each sends and says, here and on another machine
- mcp: Terminal run checks its arguments and starts a background job in functions of their own, with tests for both
- mcp: CaptureWindow's choice of window, its capture and its save are separate functions, with tests of who can be picked and what a miss reveals
- Styles: 17 raw px font sizes become named --text-* and --glyph-* tokens in theme.scss (--text-item-name, --glyph-mark, --glyph-card and so on), leaving only one-off artwork sizes on the font-size allowlist; no size changes
- common: ensure_history_link is split into its checks, its clean-up of what is in the way and its link creation, with a test for a link that points elsewhere
- refactor(srv): the identity part of an agent's spawn environment lives in backend/spawn_env, below the server
- Move the connection list, disconnect, sessions and remote settings handlers out of inline closures into named handlers with tests
- Add characterisation tests for the Add/Edit account form
- Split the Add/Edit account form into named functions and components
- Repointing a stale history link on Windows no longer fails with 'already exists': the empty directory a dropped junction leaves behind is removed
- Styles: the reduced-motion 1 ms and 240 ms times are the unscaled --motion-reduced-neutral and --motion-reduced-nudge tokens, so only Font Awesome's 0s delays remain on the raw-duration allowlist; no timing changes
- Move the subprocess spawn, agent input and agent stop handlers out of inline closures into named handlers with tests
- refactor(srv): the persistent-CLI spawn environment builder lives in backend/spawn_env, below the server
- The agent pane's reducer ignores a command type it does not know instead of failing (warns once per type)
- Pane header and search-bar icon buttons are drawn by the kit's new chrome button variant instead of the older widget IconButton and ToggleIconButton, which are removed along with the unused long-click hook; the look is unchanged
- Every setting in the settings schema now names its section, and the settings the code reads but the schema lacked (agents, Kanban, messaging bridges) are listed with their defaults
- Add tests for the agent document list's scroll handling
- Split the agent document list into named hooks and components
- refactor(srv): the provider-CLI command factory lives in backend/pane_env, below the server
- Swarm, Tower, Drone jobs and Toolchain use the shared empty-state and notice components, so "nothing here" and warnings look the same in every pane
- Hover labels in the agent pane use the shared near-instant tooltip through a new layout-neutral tip() attribute instead of native title=, 41 fewer (ui ratchet, task #85)
- refactor(srv): the memory delivery's shared state lives in backend/memory, below the server
- Hover labels in Swarm and Tower use the shared near-instant tooltip through tip() instead of native title=, 46 fewer (ui ratchet, task #85)
- Hover labels in Memory, Files, Kanban, Browser, Editor and Warden jobs use the shared near-instant tooltip through tip() instead of native title=, 46 fewer (ui ratchet, task #85)
- The remaining hover labels (status bar, panes, notifications, settings, history and others) use the shared near-instant tooltip through tip(), and native title= is now a hard zero outside the window-chrome and form controls on the allowlist (ui ratchet, task #85)
- The three build workflows install zig and cargo-zigbuild through one composite action, so their two versions are written once
- refactor(srv): the account availability event and the episode-cover hook live in backend, below the server
- refactor(srv): deleting a block clears its browser state through a hook the server installs, so wcore stays below the server
- refactor(srv): the upgrade-request answers take the broker and store they use, not the server's AppState
- A message to a stopped agent whose start a limit would refuse is held with that reason, not reported as starting, and a start no longer stops an idle agent when that cannot free enough memory
- The status bar windows panel keeps a window's row when it is closed from another window: it greys in place instead of disappearing and coming back
- The settings.json a new install starts from is now generated from the settings schema: every setting, grouped, with its description and default commented out
- The identity and accounts forms use the kit's text input (variant="plain" added for fields that keep their own look), 16 fewer hand-written text fields (ui ratchet, task #85)
- A second AgentMux of a different version no longer writes your shared agents, accounts and history while another is using them; it starts without them and says so, and one that is older than your data tells you to update
- refactor(srv): the config-id drift counter and the folded-slug lookup live in backend/agent_resolve
- The agent pane's text fields use the kit's plain text input and the prompt composer is marked as its own surface, 8 fewer hand-written text fields; a caller's own aria props win on the kit inputs (ui ratchet, task #85)
- The Swarm lists an agent that runs with no pane in a Running with no pane group when its live list has no row for it, so no created agent is missing from the list
- The agent tool and dock logic (tool descriptors, dock adapter, roll-off and unload planning, streaming buffer) moves from the agent view to agent-model, so the document store no longer imports a view; no behaviour change
- Move the agent input history and draft handlers out of inline closures into named handlers with tests
- Clicking an agent whose pane is in a workspace no window has open now opens a window on that workspace and shows it, instead of saying it is no longer open
- Bundle, skill, kanban, MCP, vault and warden-jobs text fields use the kit TextInput/TextArea (UI ratchet)
- refactor(srv): backend no longer names the server: the last event types and the snapshot placeholder move below it
- Groundwork for asking inside a pane: requests an agent raises can be shown as cards in its own pane or as a modal that covers only that pane, never the whole window
- A CI check now fails when new code reaches the account-wide shared folder without being declared in docs/shared-paths.json, and the isolation report is committed
- A window no longer shows a pane it deleted when srv sends a stored layout row older than the delete
- Browser: an agent can fill a password, taxpayer ID, card or bank field with a value it was given, in a pane limited to sites; the pane's Log records the kind of field, never the value
- A srv that has given the shared folder up to an earlier srv of another version no longer writes bookmarks, browser profiles, layouts or task media there either
- google: an agent connects a Google account itself (Google connect, connect_status, cancel): the consent page opens in a Browser pane it drives, and the person only signs in
- migrate (applying or --prepare) takes the same shared-folder claim as a srv, so a build of another version does not change the shared stores while an earlier one is running
- Drone, browser sign-in, PDF password, address bar, files and editor inline text fields use the kit TextInput or are marked as raw inline editors (UI ratchet)
- refactor(srv): the LAN modules are grouped in backend/lan
- The text-field gate wants a reason and an accessible name on a raw field; block, tab, palette, window, SSH, swarm and modal text fields use the kit TextInput or are marked raw (UI ratchet)
- An agent's use of an API key, sign-in or note goes ahead on its own when nobody answers in 30 seconds (once, never "Always"), and an ID or card entry waits for a yes; the agent and the Vault's Activity say who decided
- Move the bundle import handler out of an inline closure into named functions with direct tests
- A dialog about one pane (Sign in with another account, the Connectors Claude sign-in) now covers only that pane, not the whole window or tab; every kind of pane can host one
- The kit Menu draws checkbox and radio rows and aligns icons, and openMenuAt opens it at the pointer; the account, install-log and window-row right-click menus use it (UI ratchet)
- Move the agent.send handler out of an inline closure into named functions with direct tests
- The kit Menu opens submenus and draws swatches and sublabels; the pane and widget-bar right-click menus use it, and the unused MenuButton is gone (UI ratchet)
- refactor(srv): the Tower modules are grouped in backend/tower

## 0.60.13 — 2026-11-03

- Internal: the helper programs an agent's hooks and MCP config run are listed in tools.lock.json, checked against the container image and found by one native lookup
- Agents can sign in with a sign-in the person saved in the Vault (Browser signin): the person allows it once or always for that agent on that site, and under Always the pane shows a 5-second notice with Stop
- Release builds get the credential for AgentMux's built-in Google sign-in from the CI broker, not from a stored repository secret
- Browser snapshot takes max_text to read a long text in full, and scope or find reach a paragraph by the text it holds
- Browser snapshot and find leave out text the page hides with CSS (opacity 0, zero size, off the page); include_hidden lists it
- An agent's approved Vault fill now sets the value on the approved field itself, so a page can't redirect it to another field by moving the focus
- Fix the macOS-only failures in the nightly: a container widget install under a symlinked workspace path (macOS /var, /tmp), a timing-sensitive stall-watch test, and the 90-minute macOS leg cut-off
- LAN: a peer found at an IPv6 address can be reached (its address is bracketed in the URL), and a link-local IPv6 resolution no longer replaces a known IPv4 address
- A test holds an ordinary srv boot to the 300 ms startup budget
- Panes paint the theme surface instead of the darker frame colour: tabbed panes (Settings, Connectors, Memory, Vault and the other section panes), Warden, Help, the Browser and Remotes bodies, and the image viewer's dark background
- Video and audio in the Editor get loop, playback speed and a frame step (L, < >, , .)
- Import ratchet: the frontend store may not import from block (6 existing imports held, no new ones)
- A limited agent's reset time now reaches other machines over the LAN, so Agents list shows when a peer's agent is back
- Container and host agents' turn launch, env, srv address and mount mapping now sit behind one RuntimeAdapter trait, and the scattered is-container checks ask it (no behaviour change)
- Browser set_files works for a file input or an upload button inside an iframe, from this site or another
- The Activity Dock shows a process or subagent row as its first five words, with the whole text as the tooltip
- Agents list no longer says an agent's pane is shown when its workspace is open in no window: it says not_in_window
- A browser pane that woke with a stale site list no longer goes round stopping and loading the same address for 30 s (CPU and focus loop); the host stops reporting after three loads in 10 s
- Move five srv-only modules (install presence, WAN key revocation, transcript request, remote op, work store) out of agentmux-common into srv, so a change to them no longer rebuilds the host, launcher and mcp
- Test: a waiting pre-warmed window runs no CSS or SMIL animation (guards the idle CPU floor)
- srv: the restart resume logs how many parked agents it starts and names the one a start is stuck on
- Animations: choosing Off now stops the activity flash and the pressed segment's own fade, and the preset row wraps in a narrow Settings pane
- Every toast has a Copy details button that copies its full message plus the build, time, window, tab, pane and agent it concerns, and any error detail the caller passed
- Pane menus: Split Right sits above Split Down, a pane tab pill's menu is the normal pane header menu (no Open in Its Own Pane), and the header menu has no greyed Copy
- Generate the host command catalog of the IPC docs page from route_command, with a check that fails when they differ
- Frontend: store/global.ts no longer imports upward (block actions, block registry, tab actions, modals, update/connectivity/sign-in events), taking 31 files out of import cycles
- Seven more CI check scripts have tests: the time-helper, workdir-write, docs-dir-map, RPC codegen, untyped-RPC, doc-link and docs-lifecycle gates
- srv: the native-memory folder helpers moved from server/ to backend/memory/, so backend/ code no longer names server/
- Fifteen more CI shell check scripts have tests, so every check-* gate is now tested
- Split agentmux-common's data_paths.rs into dir links, isolation switches and tests; no behaviour change
- Split agentmux-common's ipc.rs into command, event, types and tests; the public ipc paths are unchanged
- Fix the container-comparison guard test failing on the moved presence module
- The three build workflows resolve the CEF runtime tag through one composite action, not three copies of the same step
- Frontend: the tab RPC client loads the layout model on demand, taking 13 more files out of import cycles
- The agent pane's shared types and launch state live in frontend/app/agent-model instead of the agent view, and types.ts is split by concept; no behaviour change
- Frontend: six small import cycles broken (ConfirmModal, mos/services, connection colours, layout node constant, term types, command palette), 19 more files out of cycles
- Codex agents get AgentMux's own MCP server and the catalog servers on every turn, the same ones Claude agents get
- A host agent's turn start is split into named phases (lease, readers, process waiter, queue drain), with tests that pin what a turn does
- The IPC catalog generator names the first real call of an arm, skipping tracing and precondition helpers, and the Vault commands get a banner of their own in route_command
- Frontend: the host API accessor and host capabilities move into util, and cef-api moves under app/host, so util no longer imports from app (10 inverted imports gone)
- The agent pane's state reducer is one function per command behind a dispatch map instead of one 1,700-line function (no behaviour change)
- Split the agent document reducer's 657-line update() into one function per command behind a dispatch map, no behaviour change
- The persistent agent CLI start is split into named phases (first-spawn history, resume args and claim, process install, fresh-start disclosure, muxbus registration, stdin writer), with tests that pin what a start does
- The agent document reducer ignores a command type it does not know, logging it once, instead of throwing
- One frontend helper answers whether an agent runs in a container (mirroring srv's RuntimeKind), replacing about 30 hand-written checks, with a test that fails on a new one
- Frontend: modal panels register themselves instead of element importing views, and the editor-open and open-kanban-task actions move to app/util (11 inverted imports gone)
- Move the layout.otherBuilds and layout.restoreOtherBuild handlers out of inline closures into named handlers with tests
- Split registerDefaultCommands (533 lines) into one function per command group, no behaviour change
- Split buildCefApi (450 lines) into one builder per group of host calls, no behaviour change
- Split the browser pane state reducer's 445-line update() into one function per command behind a dispatch map, no behaviour change
- Split the layout engine's 277-line updateTreeHelper into a leaf step and three phases, no behaviour change
- The merge queue's Rust leg builds the test targets and runs the tests that read the source tree, so two PRs that only clash in such a test (#6193 and #6196) are caught before they land
- Split the editor pane state reducer's 255-line update() into one function per command behind a dispatch map, no behaviour change
- srv: update_object_meta moved from server/ to backend/wcore/, so blockcontroller and session code no longer name server/
- Move the session:* handlers out of inline closures into named handlers with tests
- Move the agent skill create, update, delete and list handlers out of inline closures into named handlers with tests
- Split the Browser tool's 595-line call into one function per tool, with tests pinning each tool's request and reply

## 0.60.12 — 2026-11-01

- Pause all agent browsing records who paused it, an agent can pause it, and an agent can lift it only by asking as the sensitive operation resume_agent_browsing, which the person can veto
- Internal: a test harness renders one agent through agent.open and the window's Launch, native and container, and fails on any difference not in a committed allowlist
- Internal: the variables srv sets on an agent's turn are placed in one table (everywhere, host-only, or rewritten for a container) instead of a container denylist
- Browser panes show a key button when the page has a sign-in form the Vault holds sign-ins for in the tab's profile: pick "Sign in as …" from its menu and the user name and password are typed into the page
- Internal: the window's Launch has srv render an agent's files from its definition, as agent.open does; the TypeScript builder is deleted
- The agent pane's spinners, pulses, cursors and fades follow the Animations setting: their raw times are on motion tokens, and every loop stops under Off
- The status bar spinner, browser loading fades, the found-setting highlight and the Swarm accent flash follow the Animations setting
- The motion guard counts literal times in seconds as well as milliseconds, so a raw 1.5s can no longer slip past the Animations setting
- AgentMux starts each agent's AgentMux MCP server through the shell prefix once per build and agentmux-mcp doctor reports whether it answered (launch self-test)
- Cloud job watchdog: a cloud job's slot with no report becomes a missed run and a run that stops reporting becomes lost; both open one incident for the job's owner, like any failing job
- Swarm: clicking a running agent that has no pane (or a stopped agent's row) opens its pane in the active tab
- Saving a setting edits settings.json where the change is: your comments and layout stay, and new settings reach an old file in their section
- CI now stops new imports from srv's backend into server, new frontend import cycles, and new imports from a lower frontend layer into a higher one
- The network panel names the channel next to the host when one machine runs more than one instance
- An agent whose AgentMux tools will not connect now gets its .mcp.json entry rewritten (then pointed at the shipped agentmux-mcp) and a reconnect, before the shell prefix is switched off
- Opening an agent, Editor document or browser profile tab that another window already shows now goes there and confirms its window came forward; when the system keeps it behind, a notice says where it is, with Go there and, for panes that can move, Show here
- Every size in the app is written the same way: one shared formatter in place of seven that disagreed (2.5 GB, 2.3 GB or 2384.2 MB), and the toolchain disk panel now counts in 1024s like the rest.
- ci now stops functions over 100 lines from growing, and new ones from passing it (function-size ratchet)
- Turning on auto-approve in a browser pane no longer times out on large pages: AgentMux reads the page's address from the browser's history instead of running the agent's eval, which scans the whole page first
- An agent that opens Settings, Vault, Kanban or another management pane again gets the pane its window already has, not a second one (pass new: true to open another)
- Google: AgentMux's own Google client id is built in, with its secret supplied by the build; a build without it says Google sign-in isn't available
- When an agent opens a pane, the window you are in now shows a quiet notice with a Show button instead of the pane taking your tab or focus
- A test now fails when new code opens a pane or looks one up without going through the show-or-open path
- The Swarm row of an agent whose AgentMux tools are not connected says so: Repairing tools, or Tools down
- Swarm: the broadcast box starts at one line and grows with its text, and Select all is a small Select all / Select none toggle under the filter, beside Group by
- google: an agent can grant itself or another agent Google services (Google tool: status, grant, ungrant), and may hold several Google accounts
- One shared 16-colour palette, evenly spaced by human perception, for agent and browser-profile colours; old colours draw in the nearest slot, new agents take the least-used colour
- The developer container image includes the AWS CDK command-line tool, so a deploy diff in a container agent runs a real diff
- Tower shows CPU as a percent of the whole machine only; the % of machine / % of a core switch is gone
- A pane tab names itself from its saved state, so a restored Settings tab says Paired devices (and Vault, Swarm, Connectors, Memory, Files, Tower and Identity name their section or folder) before it is clicked
- Version panel: renaming a window or the workspace no longer shifts the row; the input fits the name's own cell on every platform
- ci now checks that the paths, names and tables in the living docs match the code, and flags line-number citations (docs reference check)
- App health now counts agents by their real state (working, idle, limited...) instead of listing them all as unknown
- Window tabs, pane colours, widget colours and browser profiles all pick from the one shared 16-colour palette; existing colours move to the nearest of the 16
- Saving settings.json with a mistake in it now shows the error in Settings and the status bar at once and keeps the last good values; saving it right again clears it
- Jobs: the cloud reporters can be listed, pinned and forgotten over RPC (jobs.reporters.list, add, forget), the operator's own client or the host only
- A container agent's Shell button now opens a shell inside its container instead of a shell on your computer
- Pane tab strip: selecting a tab in an overflowing strip scrolls only as far as it takes to bring it fully into view (never to the left edge), with a quick animation that follows the Animations setting
- Text typed for a parked agent that is out of quota until a known reset, or signed out, now stays held until it can work instead of being sent and failing
- A settings.json that does not parse no longer drops your settings at startup: AgentMux runs on the last settings that worked
- An agent that a restart leaves stopped can now be traced: every stop of an agent's desired state logs the code that decided it, the startup backstop logs why it leaves an agent alone, and the restart resume always logs once
- Jobs: approved cloud jobs are listed in jobs.list with their reporter, schedule and runs, with the cloud events dropped since start-up; agents may pin and forget a cloud reporter (recorded as the caller)
- A message to an agent that is between turns waits while its model API is offline, and is delivered when the API answers (availability D2)
- Jobs tab shows approved cloud jobs with their reporter, Run now page and dropped-event count, and a Cloud reporters panel to pin or forget a reporter
- The availability view and the agent list say whether an agent has a pane, whether it is wanted running, and whether its model API answers
- A shared history database found damaged by the background compression pass is reported once and rebuilt at the next start, instead of only logging a line a minute
- Version panel: every window keeps one slot for good, kept by the backend and saved with the workspace, so every window's panel lists the same order and it survives a restart and an upgrade; a new window goes last, only a deleted one leaves
- ci: the macOS signing and Linux repo publish workflows can pick their values out of a larger secret through repository variables (unchanged while the variables are empty)
- A container or per-turn agent whose turn ends cleanly is completed, not 'stopped: its process exited'; an agent recorded as stopped that takes a message and runs a turn is wanted running again, so its pane stops showing the Stopped banner
- The New agent card skips the host CLI install when Container is the runtime, and offers a container when the CLI is missing
- Agents can close a browser pane they opened with Browser close, and the open result says how
- Agents rename: an agent gives an agent a new name (on this machine or another), the same change the window's rename makes; its id and slug stay and the old name keeps reaching it
- An agent that is running but missing from a long-open Swarm pane now comes back: the Swarm reads again a listed agent's block its window had stored as not found
- The shared colour picker lays its swatches out in two even rows with the none swatch, and the chosen colour no longer gets a blue frame
- A link you click in a browser pane an agent limited to some sites now opens a pane of your own, so a sign-in chain (Microsoft's, from an email) is no longer stopped hop by hop; a pane whose first page was stopped shows why, with Reload and Open in system browser, not a grey pane
- Dragging a pane tab's pill onto another window tab now moves that tab, and dragging a whole pane onto one moves it with all its pane tabs, both through one shared move
- Browser snapshot takes max_text to read a long text in full, and scope or find reach a paragraph by the text it holds

## 0.60.11 — 2026-11-01

- Internal: a test harness renders one agent through agent.open and the window's Launch, native and container, and fails on any difference not in a committed allowlist
- revealOrOpen: one entry point to show or open a pane in the window you acted in, with a typed outcome (#13664 step 3)
- An agent has one pane: opening an agent reuses its pane in any tab (running or not, whatever the always-available setting), an agent's open with no tab goes to its own tab, a layout import never makes a second pane, and duplicate panes an older layout left are closed at startup with Go there and Move here
- ACP agents and the Codex App Server: a message srv delivers is stored in the transcript with where it came from, signed
- Agent pane: every button is the kit's Button or IconButton, and the button rule is a hard zero there too; the attachment tiles' hover, error and overflow styles now match
- agent: a message that is not the human's own words shows in one container, labelled from the origin srv signed (a jekt, a notice, a schedule, a task, the Supervisor, AgentMux's notes), and only the human's turn has the inverted style; records with no verified origin show as an Earlier message
- Internal: one agent status and one decision function for everything that reaches an agent (availability spec, step 1; no behaviour change)
- Browser panes: a hidden page sleeps unless its title or icon really changed (not on a repeat or a load), a beforeunload listener that wouldn't prompt no longer keeps it awake, an agent's pane sleeps after 30 minutes without an action, and the reason a pane stays awake is logged once
- My agents: clicking a tile opens one panel under it with the open, switch and fork choices and the agent's actions together, and the pane scrolls so the panel is fully in view
- Every search field now shows its magnifier in the same square cell, so the icon has equal padding on all four sides
- A damaged frame table in the shared history database is now reported once as an incident, instead of a warning in the log every five minutes
- Claude agents move a Bash call to the background after 30 seconds (BASH_DEFAULT_TIMEOUT_MS at launch), and the startup notes tell the agent to end its turn and write a short Bash description for the dock
- App disk with host reports what AgentMux filled on another machine's disk: free space, largest build folders, older versions (app.disk.report)
- agent: a jekt now shows in the same container as every other message that is not the human's own words, a queued message is styled with the human's turn, a long note folds again, and a dev build no longer takes the computer's one keychain item for the origin key
- A shared history database that SQLite reports as damaged is rebuilt from the pages that can still be read the next time AgentMux starts alone; the damaged file is kept beside it
- An agent can ask another machine to clear its idle build folders (App disk with clean): filed there as a sensitive request that its super agent decides and the person can veto (app.disk.cleanup)
- The agent pane's activity dock shows a running tool call as a rotating slash beside the short phrase the agent gave it, and says in the conversation when a call moves to the background and when it finishes
- A git command with no timeout of its own gets five minutes, so the 30-second background default does not stop a push, clone or slow commit hook
- Internal: a holder's task lease is decided by the shared agent-status decision function (availability spec step 2, no behaviour change)
- Linux: each release now builds and publishes a signed apt and dnf repository for the .deb and .rpm, ready for packages.agentmux.ai (it does nothing until the repository is set up)
- A Bash call with a long timeout of its own now goes to the background at 30 seconds too, and commands the CLI would stop at the limit (git, substitutions, brace expansion) get five minutes
- Animations setting (in the settings file for now; its Settings page comes next): Off, Quick, Smooth, Slow or your own numbers, and every animation that uses the motion tokens follows it.
- A browser pane notices when you sign in to a site and offers to save the sign-in to the Vault, in that tab's browser profile; Chromium's own password manager stays off
- My agents list: split into data, panel state, panel view and tile modules; no change in behaviour
- A message with no signed origin is never taken as the person's: input history keeps only records srv signed as the person's, and the start-up document and opening update are sent as AgentMux's words by a field, not recognised by their text.
- The Memory pane has a switch on each Global Memory entry: send it to every machine on the LAN, or keep it on this one.
- Browser banners: a failed call to AgentMux says plainly what failed instead of showing the system's connection error, and turning auto-approve on or off and pausing are retried
- Agent picker: split into install, prereq, launch, readiness, sort and template modules; no change in behaviour
- Panes have a scope (window or app): per window by default, app wide for agent sessions, Editor documents and browser tabs on a named profile (#13664 step 4)
- Settings has an Animations page: choose Off, Quick, Smooth, Slow or Follow system, set your own numbers, and preview the result; the command palette has Animations: Off, Quick, Smooth and Slow.
- Toasts are announced to screen readers without taking focus; a toast with an action stays until acted on and any other lasts at least six seconds (#13664 step 8)
- A login that expires no longer stops its agents: they move by themselves to a valid login of the same account (else another signed-in account), the one that was mid-turn is told to check git status and its PR and carry on, and you are told once which login needs signing in again, with a Sign in again button in the Swarm's account strip.
- Internal: the variables srv sets on an agent's turn are placed in one table (everywhere, host-only, or rewritten for a container) instead of a container denylist
- An agent's pane or agent open over MuxAPI never takes the person's tab, focus or caret (#13664 step 6)
- Guard: no handler asks for the first workspace's tab except pane.open's tab choice (#13664)
- Menus fade in when they open and fade out when they close (animation policy applies)
- After an upgrade or restart, agents that were running come back within seconds instead of a minute or more, and an agent an account move started is no longer left out
- A machine found at two addresses (IPv4 and link-local) is listed once, so naming it in a remote operation no longer says it fits more than one instance.
- My agents: a resize that moves a row's panel to another row no longer drops unsaved Seat or Environment edits
- Spinners, pulses and fades in the shared components follow the Animations setting: their raw times are on motion tokens, and the loops have named periods
- Version panel: a closed window keeps its row and reads "Wizzy · 4 agents running"; rows no longer move when a window closes or reopens, and the list updates while the panel is open
- Replaying held messages asks the shared availability decision, not two separate checks (availability step 2b)
- The agent pane shows AgentMux's own setup prompts (the start-up document and the opening update) as one muted, collapsed line that opens on a click, never as the person's turn
- Fix the Menu test mock so it provides scaledMs (main's vitest was red)
- A bulletin or the fleet mode notice goes to an agent only when the shared availability decision says it can take a note (availability step 2c)
- Toasts slide in when they appear and fade out where they were when they close
- Releasing a dragged pane back over itself now tears it off into a floating window (before it did nothing)
- Internal: the Menu test mocks the motion module's scaledMs, which main's tests needed after the Animations setting landed.
- A setting (Settings > Advanced > Agent panes, agent:previewskidnotches) sets how many wheel notches a tool preview absorbs at its edge before scrolling the pane; the default is now 2 (was 3), and 0 turns the skid off
- The Animations setting also reaches the pane locate flash, the tab landing bounce and the inline fades of the image, audio and video viewers and tiles.
- Top bar: every widget goes into … before any window tab shrinks; tabs keep their natural width until then (#16403)
- Open raw settings.json (the Settings button, Fix in editor and the palette) now opens in AgentMux's Editor with the file tree collapsed, reusing an Editor pane you already have open. Settings and the widget bar's right-click menu can also open widgets.json; the system editor is still in the palette.
- The AWS credential broker's mint program keeps its PATH on Windows hosts, where the variable is named Path, so the CLI it runs can find node
- A turn that ends on an expired login marks the agent signed out whatever the CLI's wording, so later messages are held for sign-in instead of starting turns that fail
- A settings.json with a mistake in it is no longer replaced by the template; settings are saved atomically and keep the file's byte-order mark and line ends
- Agents update_container takes a container_image (the developer or the base image): it is stored on the agent's definition and its open pane and the container is removed, so a recreate starts from it; it works on a stopped agent
- Quota mode also holds a routine Message send to an agent with no turn in flight (held_reason quota), until the agent is next active or the mode is off; urgent and #N messages are never held
- Agents delete: an agent can delete a stopped agent with no pane that it created (or a worker it spawned), never itself and never one someone else made
- Identity switch accepts an agent's display name ("Camper-2") as well as its agent_id
- A message starts a stopped agent through the shared availability decision (availability step 2d)
- An auth error from a failed turn is muted and loses its Login Again button once a sign-in has succeeded, instead of reading as the latest word
- A test fails when a file outside a short list reads an agent's state itself, so delivery paths keep asking the shared availability decision (availability step 2e)
- agentmux-mcp doctor says whether the agent's MCP server ever contacted AgentMux (the hello stamp)
- Cloud job manifests: a template of kind cloud names its owner, reporter, expected schedule and run limit; approving one pins its reporter and makes its job known to the Jobs ledger
- A local file link in an agent pane opens in the Editor again, not in Files as "This is a file, not a folder"

## 0.60.10 — 2026-10-31

- The Audit pane reads audit.query: filter by agent, kind, time and text, page back through the whole record, see what each entry cost, and open the sender's or receiver's history at the exact message or reveal their pane
- srv: the origin recorded beside each transcript message is now signed, and the pane, phone feed and transcript readers show it only when the signature checks out
- Message quota_mode sets the fleet's quota mode with one bulletin; while tight, an unnamed Tasks claim takes only the claimer's own work and tasks at or above a priority
- An account can be added on another machine for Codex as well as Claude: the person gets a link and a one-time code to enter, shown as a notice on the machine they are using
- A guard test fails a raw pane or agent open that names neither a tab nor a pane of its own window to anchor to, so a click can't open its pane in another window
- Upgrade & restart keeps waiting for agents to finish their turn instead of giving up after 10 minutes with a stale 'still working' message, and no longer waits for an agent whose process has ended
- Browser sign-ins belong to a browser profile and live in the Vault: HTTP sign-ins move in from the keychain, and deleting a profile offers to move its saved sign-ins to Personal
- A browser tab under a named profile or Incognito keeps the site's icon, with a small coloured dot at its bottom-right, instead of replacing the icon with a profile glyph
- A Files pane on an agent's workspace folder can preview files and open them in the Editor; the pane's requests are bound to it
- Input held while the model API was out is now sent for an agent no pane shows (a parked agent), once its API answers
- focus_window restores a minimized window, brings an off-screen one onto a display and answers { found, raised, restored, moved, foreground } instead of null
- pane.open takes origin_tab_id, the tab a window acted in, and a window that names no tab is refused instead of opening in the first workspace (#13664 step 2)
- Pane open editor picks the Editor pane on screen nearest the agent, and takes an optional target_id to name the Editor to use
- A message held for an agent that was stopped is sent as the agent starts, and a Swarm row shows how many messages are held for its agent.
- Agent pane buttons (decision prompt, session notices and stats, runtime picker, activity rows, My Agents, pane rows and others) use the shared line-style buttons
- A turn's trigger, and whether a Swarm broadcast started it, now come from where srv recorded the message came from, not from reading its text.
- A fork's copy of its parent's history keeps the human's own earlier messages as theirs: the copied messages are signed again for the fork.
- Filling an agent's input history from its past conversations uses the origin AgentMux recorded for each message, when it has one, instead of guessing from the text.
- Gemini: a message srv delivered is stored with where it came from when the CLI echoes it, signed; an echo srv did not deliver stays untyped
- A container agent now gets the running summary that a compaction re-delivers (a finished turn updates it, as for a host agent)
- Agents spawn takes runtime, container_image, memory_mb and cpus, and a new Agents create makes a named agent from a template, so an agent can start a container agent without the operator
- fix(container): a container agent can Agents compact (Claude), its PreCompact hook now shows "Compacting…" in the pane, and the memory card is written at the compaction boundary instead of 30 s late
- Selecting a pane now scrolls its selected pane tab or document tab flush left, the way selecting the tab does
- Links in the agent pane open inside AgentMux: a local file path (C:/…, /…, ~/…, file:) opens in the Editor, a folder in Files, and agentmux://task/<n> opens that card on the Kanban
- Ctrl+click (Cmd+click on macOS) on a link, a widget, a palette entry or a file opens the pane it opens as a floating window
- Closing a window no longer stops its agents: they keep running without it, and reopening the window puts them back in their tabs
- PDF zoom steps 25% per notch and goes up to 1500%; the mouse wheel moves tab strips 10 px per notch; a plain drag on a pane border moves only that border and Shift+drag resizes the group
- A text selection made by dragging in an input keeps extending while the button is held, wherever the pointer goes: one guard for every field, and CI refuses new hand-written text fields
- UI ratchet: raw z-index values and off-token corner radii are a hard zero outside the agent pane, with a reasoned allowlist
- UI ratchet: raw durations in transitions and animations are a hard zero outside the agent pane, with a reasoned allowlist
- UI ratchet: raw px and rem font sizes are a hard zero outside the agent pane, with a reasoned allowlist
- Shut down is now its own act: /shutdown (with /quit and /exit as aliases), a Shut down item on every running agent in My agents and in the agent pane's right-click menu. It asks first only when the agent is mid-turn, holds a claimed task or has a cron, and a shut-down agent stays in My agents with its conversation.
- Container agents can get AWS credentials per use: the host shares grants in a policy file, srv mints and audits them, and the container's AWS config asks agentmux-bashwrap aws-credentials
- UI ratchet: a native title= on a control is a hard zero outside the agent pane, with a reasoned allowlist
- UI ratchet: hand-written focus rings are a hard zero outside the agent pane; the CPU core squares use the shared ring
- UI ratchet: colour literals in scripts are a hard zero outside the agent pane, with a reasoned allowlist of palettes, brand marks and fallbacks
- The note after a window or pane close now says "Closing keeps it running. Shut down ends it." instead of calling a close a stop.
- The developer container image has the AWS CLI, so a container agent can use the AWS credentials AgentMux brokers
- The Swarm shows a No pane tag on the row of an agent that runs with no pane, the same tag My Agents shows.
- Agents can ask another machine to upgrade itself (App upgrade with host): filed there as a sensitive request, so its super agent decides and the person at that machine can veto the countdown
- UI ratchet: the agent pane is under the same hard-zero rules (z-index, durations, font sizes, colours, titles on controls) with reasoned allowlists; adds docs/architecture/AGENT_PANE.md
- Container agents with AWS grants get the host's deploy and secrets CLIs, read-only, on their PATH; no registry token enters a container
- One anchored menu in the kit, opening upward: the agent pane's row actions, already-open choice and template right-click use it, and a check counts the other menu systems
- writeagentconfig refuses a connection that is neither the AgentMux window nor an agent writing its own workspace, so an agent can't rewrite another agent's config by using the instance key without registering
- macOS: clicking a window of the app that sits behind another window or app now makes it the key window and brings the app forward, so the keyboard follows the click
- Jobs: cloud jobs can report their runs in over MuxBus. A signed run event from a reporter you pinned is written to the run ledger; anything else is dropped and counted
- macOS: a click or scroll on a window that has a browser pane goes to the page view under the pointer, found with a hit test each time, and to AppKit when there is none

## 0.60.9 — 2026-10-31

- Agents can run commands in a web terminal (Cloud Shell and similar) in the browser pane: an Auto-approve grant can now carry the terminal power, and a new terminal action types into the terminal and reads its output
- An agent can file a task on another machine's board and read it with the Tasks tool's host argument
- Global Memory entries scoped to the fleet are sent to the other machines on the LAN and kept in step, last write wins, with catch-up for a machine that was offline
- Browser capture can now save a file a page offers once, such as a GitHub App's private key, straight into the Vault without writing it to disk; secrets split across highlighted text are hidden from agents too
- Browser snapshot waits briefly for iframes still loading, so a step loading inside a frame isn't read as empty
- CI: the ubuntu test leg no longer gets shut down mid-build: it builds the srv unit test binary before the srv binary so two 8 GB compiles never overlap, has 12 GB more swap, and logs memory and disk every five seconds
- A bulletin now reaches running agents at their next turn without waking them, and Tasks claim carries the ones an agent has not seen
- The composer strip is split into smaller modules (row layout, context bandwidth, stats zone), and its Shell, Compact and account buttons come from the UI kit, with no change in behavior
- The container agent image has a developer variant (agent-base:<version>-developer): Rust, a C toolchain, go-task, cargo-nextest and a headless display, published for amd64 and arm64 after each release
- A container agent can run the developer image: setting its container image to agent-base:developer gives it this release's developer image, which follows each release (and is pinned and updated like the standard one)
- A container agent's pane keeps its account menu, so its account can be switched; an agent that hits its usage limit now moves itself to an account with quota (agent:accountfailover), and an account can be marked never to fail over to
- Internal: the agent pane's view is split into hooks (pane registration, shell drawer lifecycle, failure row wiring, startup, turn-end sweep) and send-with-state moves into the commands hook; no behaviour change
- The Files pane has one name everywhere: widget label, pane title, command palette, layout summaries, macOS privacy prompts, settings text, code and docs
- The browser pane's New profile dialog locks only its own pane, and a pane-scoped dialog with no pane to host it is flagged in the DOM and logged as an error in dev
- A container agent can set seats and edit agent environments (its own, or another agent's), under the same rules a host agent has, and a container agent's environment can be edited
- Agents can read another machine's AgentMux srv or host log and ask it to reclaim its pane-history store (App logs and history_reclaim with host), on the remote-operations transport
- An agent can start, stop, set the seat of and edit the environment of agents on another proven machine (remote operations agents.start, agents.stop, agents.set_seat, agents.env_get and agents.env_set), under the rules a local call meets
- Two Editor panes that end up as tabs of one pane merge into one: the arriving Editor's document tabs join the destination's with their unsaved text; Alt on a drop keeps them separate; the pane-tab menu gets Merge document tabs; the + picker adds a document tab to an existing Editor
- Settings lists the sites you have given an agent standing powers on, with Revoke and console presets, and an agent's auto-approve request has an Always button
- A container's cache directories (the developer image's cargo home and build output) are kept in per-agent volumes, so they survive an image update, and deleting a container agent removes its container and every volume made for it
- The Shortcuts pane has a visible filter bar with the focus as soon as the pane opens, and clearer key hints
- The release workflow grants issues: write and the Linux upgrade check no longer asks for it, so a release starts again; a test fails any called workflow that asks for more than its caller grants
- Agents can list and switch another machine's accounts (Identity with host): the other machine must have approved the install, and a switch or listing from a peer it only first-saw is refused with a message that says to approve it
- An agent can open an agent on another machine (Agents open with host): it opens in a tab of its own there, named for the caller, without taking focus
- The new-agent form offers a container image choice (Standard or Developer) for a container agent; the developer image can build software (Rust, a C toolchain, go-task and a headless display)
- A container or host agent whose compaction fails on the plan's weekly limit is now treated as out of quota, not as a full context window, so it fails over to an account with quota
- A container agent's build cache (the developer image's cargo registry and build output) shows its size in the Container limits panel and can be cleared there, or with Agents container_caches
- srv pins glibc's mmap threshold at 64 KB on Linux, so its memory stays flat over a long session with many agents (12 agents, 60 rounds: 58.0 MB instead of 109.6 MB)
- A rerun of an older release no longer fails its developer-image jobs: they skip when that release has no developer Dockerfile
- Settings, status bar and the command palette can pause all agent browsing: while it is on every browser pane an agent drives refuses its calls, and it stays on after a restart
- Rust is pinned: rust-toolchain.toml names the one version, every workflow installs it instead of floating on stable, and a CI check keeps the workflows and the developer image on the same one
- A container agent's pane says once when its build caches hold 20 GiB or more, with a button to the agent's container settings
- Reopening a container agent's pane no longer reports its controller as persistent: agent.open says subprocess, as it does when it makes the pane
- Binding or switching an account on an agent no longer reports a timeout when the switch takes longer than 5 s; the call waits for the switch itself
- A verified message with files from another machine to an agent that can't work (signed out or out of quota) is held with its files for up to 24 h and delivered with them, instead of being refused
- Agent panes, tool previews and install logs always use the one follow controller: the agent:followcontroller setting and the old follow code are removed
- A container agent can open a folder of its workspace in a Files pane: it lists and navigates only, confined to that folder by srv, with no previews, open, terminal, reveal, places or changes
- A container agent's pane keeps one Container ready / Ready row pair per quiet stretch instead of one per reopen
- Agents can set where a Global Memory entry goes with the Memory tool's new reach action (fleet or this machine only); list and read show each entry's reach, and the fleet listing needs a trusted machine
- chore(srv): silence the checkpointer runs counter dead-code warning outside tests
- Internal: the agent pane transcript's scroll position is written in one place, and a CI check fails on any other writer
- The memory lab starts the app from an absolute path, so a relative --portable no longer crashes the window, and a launch that fails says why
- Zooming the Editor or the Terminal with Ctrl+wheel or the keyboard keeps the text under the pointer where it is
- The command palette lists your agents, found by name, seat or state; choosing one brings its pane forward or opens it
- A container agent's composer shows its account chip even before an account is linked, and the "credentials revoked" row clears once the agent restarts
- CI: the Linux test job frees unused preinstalled toolchains when the runner is short on disk, and sizes or places its extra swapfile so it no longer fills the disk
- An agent can sign an account in on another machine: Identity signin with a host starts the provider's login there and hands back the link for the person, and the credentials stay on that machine
- What's new in the status panel opens the release's page on GitHub (the releases list when the version is unknown), and shows even when the release has no notes
- A test pins that the UI shortcut routes refuse a target pane the caller does not drive
- Clicking a pane tab pill in a floating window switches tabs again
- An Editor opened on a file starts with its file tree collapsed, from every way of opening one (a PDF, an image, code or Markdown); an Editor with no file keeps the tree
- Browser set_files works on a button or label that opens a file chooser (a hidden input, or one the page makes on click), and a snapshot lists hidden file inputs as file input (hidden)
- Zooming a PDF in the Editor zooms the pages (re-drawn sharp, the point under the pointer held, saved with the pane) while the Editor's tabs, toolbar and file tree follow the app's chrome zoom
- Browser pane: a page with no favicon, or one that fails to load (a 404, a broken site), shows a generic globe in the tab and pane header instead of a blank; the loading mark in the corner loses its ring, shadow and disc
- Agent pane: choose what it shows. Full, Standard and Replies presets plus a switch each for thinking, tool calls, jekts, AgentMux notes and setup rows (the agent:view setting; Alt+V cycles, and the palette has Agent view commands). Hidden rows collapse into one line you can open. Default stays Full.
- Manage profiles… in the browser's profile menu, the outdated-ids notice and Open in Floating Pane open Settings or the pane in the window you clicked in, once; they could open it in another window, out of view, and add a copy per click
- The sign-in link for an account being added on another machine also appears as a notice with an Open button on the machine the person is using
- Fix a flaky unhandled error in the Editor tree default test when a file load finished after its pane was disposed
- Ctrl+wheel zoom in a browser pane is Chrome's per-site page zoom, applied when the page commits, so a zoomed site no longer flashes at 100% on every navigation; it is kept per profile and survives a restart
- The agent pane has a View popover: pick Full, Standard or Replies, set each kind of row, follow or set the default. Open it from the chip beside Shell, the pane's right-click menu or the palette.
- A container agent keeps Playwright's browsers, npm's cache and pip's cache across a container recreate, in per-agent volumes shown in the cache sizes
- A container agent can upload files into a browser pane with Browser set_files, from its own /workspace
- A container agent's hostname is its machine's name, so its PR titles and commits say which machine it is on, and the image has ripgrep
- A container agent whose machine's gh-agent is slow is told GitHub's token took too long and to try again, not that GitHub isn't connected
- Browser profiles work when the data folder is written with mixed or non-canonical separators (a dev build's was): the profile now keeps its cookies and zoom instead of silently running in a throwaway one
- A container agent's hostname is its machine's name in the fleet's form (lower case, no domain), the same one its commit trailers carry

## 0.60.8 — 2026-10-30

- The Vault reminds you before a key, token or login expires: logins and notes take an expiry date too, you are notified 14 days, 3 days and on the day, and a task to rotate it goes to the agent that made it
- Skills: an Agents and skills grid shows how each agent gets each skill and lets you bind, unbind, or opt one agent out of a skill that reaches every agent
- AgentMux's own model-call outcomes move from Warden into the token popover, with a dot on the token indicator when one is failing
- Warden is split: Vault, History and Audit are panes of their own; Jobs stays in Warden until it moves to Drone; Host went to the Swarm, LAN to the network pill and Ambient to the token pill; old Warden links, saved panes and layout files are redirected
- build(dev): task dev builds srv and the host without full LTO (no LTO, 16 codegen units, opt-level 1, incremental), so a dev build is fast and light on the machine; package and release builds are unchanged
- A task filed for an agent at its usage limit or signed out says so in the answer and that the task waits; a state change that can free a held message wakes its replay at once
- When srv drops events for a window that has fallen behind, it now says so and the window re-fetches the objects it shows; the drop warning is rate-limited and names the lane
- Agents can search and read the Gmail of a Google account you connect with your own client: choose which agents may, and what they did is logged
- Agents you allow to write can draft Gmail, label threads and, only after you approve each one in a window, send mail or move a thread to the trash
- My Agents "already open" prompt says Fork… (as the no-pane prompt does), its close button moves to the top right, and a click outside or Escape dismisses it
- fix(agent): Back to My Agents and Start a new session stop the agent's CLI and clear what the pane kept of it, so the next agent in the pane is not a container agent's leftovers
- Agent opens no longer spawn the CLI's --version every time: the version is asked of each CLI file once, shared by agents opening together, and a timed-out probe is not repeated for 2 s
- The landing bounce of a dropped tab or a new activity row now runs on the shared motion primitives; same spring, 280 ms instead of 300 ms
- feat(agent): a container agent whose container runs an older agent image is moved to the current one when it is idle, with a note in the pane (workspace and memory kept); the old-image row names the AgentMux that is running
- A second claim on an agent from the same AgentMux no longer stops the pane's running process, and its refusal names the other pane instead of another instance
- Hovers are near-instant: tooltips show after a 40 ms rest (at once when moving along a row of them) instead of 300 ms, and go with a short fade
- audit.query can also answer the totals of everything its filter matches, kept and carried on between asks
- Switching to a window tab that is already warm puts the caret in that tab's selected pane in the same task as the swap, so keys typed right after the click land in the tab on screen
- Native title= hover labels now show the shared near-instant tooltip instead of the browser's slow one; a check keeps new ones from landing
- The Codex review gate passes a PR that changes no code (release version lines, docs, assets) when muxreview skips Codex for it and the gate's own check of the files agrees
- Adds the free-and-local access data behind the agent picker's upcoming Free and Local tags: each claim has its source page and the day it was read, and a Free claim that goes 90 days unchecked turns neutral
- The Shortcuts pane shows the faded AgentMux brain behind its tiles, like an empty Editor, in place of the old logo
- The browser pane's toolbar uses outline icons for Home and Bookmarks, and Reload becomes a Stop button while the page is loading
- Minimizing a pane in a row merges it into a chip stacked over the same pane, not only into a chip next to it
- A container agent whose working folder is a ~/... path (the default) has it expanded before Docker mounts it, so an isolated instance no longer fails with 'mount path must be absolute'
- A channel that has its own MuxBus sign-in reconnects at launch on macOS too, so an in-app upgrade no longer comes back signed out
- New-agent panel: for a provider with a free sign-in (Antigravity, Copilot, Grok, OpenCode, Kilo, Cline), a guide with the sign-up link, the next steps, the limits and when they were checked, hidden once you have an account for it or Antigravity's own check says you are signed in (Grok, OpenCode, Kilo and Cline have no sign-in check, so it stays for them)
- UI kit: Tag, TagList and FilterChip, a tag primitive with a contrast test over every theme, and a ratchet on hand-drawn tags
- The agent pane's failure row follows the agent's live state: a sign-in or usage-limit failure clears when srv says the agent can work again, a rate limit never offers account actions, and a transient failure whose retries are spent becomes a muted note
- fix(agent): while an agent pane follows, the latest message stays tight against the bottom edge: no blank room after a tool collapses or a panel leaves, and no gap after the pane is made shorter then taller
- An agent that stops another agent in bulk, or kills processes on another agent's block, now waits for the person's override window (or is pointed at Agents stop)
- A tab pill dragged over another pane's body is placed as a pane of its own with the pane-drag ghost, the header drop highlight becomes edge glows in the pane's colour that every header can show, and a pane with two or more tabs can place one of its own tabs
- Agents can keep a value a command prints, such as a new API key, straight in the Vault with Terminal run's capture, and the Vault keeps an entry's earlier values for 7 days so the person can put one back
- The agent pane's catch-up glide and hold-release ease go through the shared motion primitive, so they follow the motion setting and the standard timings
- Message: reply none marks a message that needs no answer, and srv refuses a reply to it or a bare 'got it' sent to an agent that just wrote
- Mouse side buttons are ignored while a context menu is open
- New-agent cards: Free and Local tags with a tooltip that says what is free and when it was checked, and Free, Local and Installed filter chips above the cards
- Back and Forward follow a pane that was moved to another tab
- Zoom keeps the text under the pointer in place in the agent pane (Ctrl+wheel, and Ctrl +/- from the pointer or the pane's centre), and a zoom shows at once instead of after a backend round trip
- A signed LAN message, or one from an approved install of the same account, to an agent that is signed out or out of quota is held for 24 hours, as a local one is, and delivered with its original tier and proof
- Agents message_stats counts the messages each agent received per day (turns started, joined, held, refused replies, sent), and the audit records which turn a delivery started
- UI kit: --duration-pulse token for the 1.2 s status pulses (no visual change)
- Pane parts for the UI kit: Notice, EmptyState, SectionHeader and PaneBody, now used by Remotes, MCP servers, Accounts and Toolchain
- UI kit: focus-ring-inset mixin for the inset focus rings on Files and recent-session rows (no visual change)
- Agents can run typed operations on another proven machine: a signed request that the other AgentMux carries out itself, with app.version and app.health first, a per-machine off switch (network:remote_ops) and an audit row on both machines
- Turns the CLI writes itself (background task and Monitor notices, system reminders, hook output) and AgentMux's own notices now show as notes instead of in your message style
- A pane's transcript can be archived or restored only by the agent running on it or the AgentMux window
- The history size in the status bar now counts the data the pane history actually holds, not the free space inside its file; the free space shows on its own line, outside the total
- Container agents now have CPU and memory limits (half of Docker's memory and all but a quarter of its cores by default), set per agent, in Settings or with Agents set_container_limits, applied to running containers without restarting them; a process killed for going over its memory limit now says so in the pane
- Global Memory entries get a fleet or this-machine scope and a last-write-wins merge, the groundwork for one Global Memory across machines
- srv: each message in an agent's transcript now records where it came from (amx.origin) and which AgentMux notes went with it (amx.notes); nothing reads it yet
- Minimizing a pane next to an expanded pane puts its tabs into that pane as background tabs; Shift+click Minimize or 'Minimize to Header' keeps the header chip; a pane tab's menu gets 'Open in Its Own Pane'
- A secret a web page shows once, such as a new client secret, is hidden from the agent's snapshots and screenshots, and Browser capture saves it straight into the Vault
- A container agent on macOS can sign in with a Keychain-backed Claude account: its login is staged for the container and a token the container refreshes is written back to the Keychain
- UI kit: the browser nav bar's back, forward, reload and bookmarks buttons come from the kit
- UI kit: the editor's file-tree toolbar, show-tree toggle and LSP copy button come from the kit
- UI kit: the pane error screen's buttons and the copy-error buttons come from the kit
- UI kit: the instance panel's copy buttons and the token breakdown's Reset counter come from the kit
- An agent can no longer have writeagentconfig write another agent's config or files outside its own workspace (#3280)
- UI kit: the Drone zoom buttons, Swarm's Clear completed and Stop, New skill and Add your first account come from the kit
- UI kit: Button gets row and link variants; the details toggle, data-dir link, bundle import, open-file and back buttons use them
- UI kit: the tab context menu's Rename and Close menu buttons and the colour palette's Clear button come from the kit
- A download in a browser pane shows a strip under the address bar with its progress, a Cancel button while it runs and Show in folder when it is saved
- An inline empty state lays its icon, words and buttons out in a row, so Loading… shows its spinner beside the text
- The Linux package upgrade path has a repeatable container test matrix, and the launcher accepts an approved token in the upgrade request
- UI kit: the memory panels' toggles, the copyable error message button, the capture indicator's Stop and the diag panel's clear button come from the kit
- UI kit: the token breakdown rows, the sign-in chip, the account connect-method rows and the table copy button come from the kit
- UI kit: the Files pane's place rows, breadcrumbs and Remote gear come from the kit
- UI kit: the skill list's rows and the Drone node chips come from the kit
- UI kit: the over-size media card and the remote-image chip in chat come from the kit
- UI kit: the Files pane's sortable column headers come from the kit
- A pane tab keeps its name when you click it: a tab's last real name and favicon are kept in its meta, so a tab that was not active since the pane opened shows the same name before and after the click
- UI ratchet: hand-rolled buttons are a hard zero outside the agent pane, with a short allowlist of reasons
- A link that opens a new tab in a browser pane opens as a pane tab in the same pane instead of a new pane beside it
- The history size in the status bar no longer counts the old per-version copies of the pane history; they stay listed in the panel, marked as not in the total
- Agents see every signed-in account with a stable id and its quota (Identity accounts, scope machine), and switch an agent by that id, by an email with quota, to any account with quota, or all limited agents at once
- A flaky LAN peer row test no longer fails when a second passes while it runs
- The launcher logs when a Windows toast went to the Action Center without a banner (screen saver, locked PC, full-screen app, Do Not Disturb), so a missing toast has a visible reason
- Browser fill types a field key by key when inserted text doesn't take (masked inputs), and reports how it filled
- Browser select works on custom comboboxes whose options render in a portal, and falls back to typing and taking the first match
- A CI job upgrades the previous release's .deb and .rpm to each new release on five distros, and the harness covers Debian 13 and openSUSE
- Browser snapshot shows [N options] for a long closed dropdown, and a click on an element the page removed says the page changed
- Agents list and the Swarm carry each agent's account (its stable account id) for agents on other machines on the network
- Browser snapshot scope works on a reference inside an iframe (references like f1e12.e1)
- Browser panes limited to allowed sites no longer act on iframes from other sites: their contents show with no references
- A container agent on macOS whose Claude account has no login in the Keychain stops before the image download with a plain message saying how to sign in
- Agents can rotate a Vault secret: the Vault makes a new value, a command sets it at the service and another checks it, and the entry only takes the new value if both succeed
- Message bulletin and read_bulletin: a short post for the agents of this AgentMux that is read at their next turn, shown once, and never wakes anyone
- Agent panes keep one way of following the bottom: the old pin, glide and shrink-hold scroll code and the agent:onewayflow setting are removed (the one-way flow was already on by default)
- A container agent on macOS writes a refreshed Claude login back to the Keychain even when the entry holds many MCP tokens, with no size limit
- Agent pane cleanup: the My agents list's text and sort helpers and the picker's definition-lookup hooks move to their own files; the list's retry and row-menu buttons use the kit Button
- Task dev and the CEF runtime resolver read CARGO_TARGET_DIR, so a build can keep its output outside the checkout (the container developer image)
- The agent pane's failure row now follows one written rule for which source wins, and a stored failure that arrives late can no longer end a turn that is running
- The agent pane's footer is split into smaller modules (the working row, its text formatters), and the working row's Cancel button comes from the UI kit, with no change in behavior
- A container agent that leads can start workers: each is a container agent with the leader's image and its own container and workspace, asked for and counted like a host leader's

## 0.60.7 — 2026-10-29

- Agents can read the Google Drive files you pick for them: a Drive tool (search, details, text of Docs, Sheets, Slides and text files) on the non-sensitive drive.file permission, a Drive switch on a Google account, and Give agents files from Drive, which opens Google's file picker
- A seat's lead can be an agent on another machine: set_seat takes Name@host from the LAN list, and Agents list and the Swarm show it as AgentY@narko
- A container agent can install a widget it built under /workspace (each file is checked as it is copied), and its file watchers poll on Docker Desktop shares
- An agent's editor open goes into the Editor pane the tab already has even with collapse_tree, and reuses one that is minimized or behind another tab of its pane
- Settings search results show where each setting lives (Sounds › Tool-call tones › Volume), so settings with the same name can be told apart, and the path is searched too.
- Open history on an agent no longer opens a second, live pane: the history reader is no longer taken for the agent's own pane
- Minimized panes count as hidden, so a row of minimized agent panes no longer does the work of visible ones
- Starting an agent that has two blocks resumes the one that holds its conversation, not one that was refused for it being open in another pane
- Minimizing a pane next to a minimized pane of the same split merges its tabs into that pane, with a landing animation
- Kanban columns collapse to a thin strip: a control in each column's header folds it to a strip with the column's name written down it and its count, held tasks and oldest age; click the strip to open it again; the choice is kept per Swarm pane
- The Swarm's Broadcast composer sits above the agent list, and the Supervisor and Broadcast controls share one theme-aware compartment apart from the list
- A parked leader's workers open in the tab the leader was parked from (or where its workers already are), not in the tab the user is looking at
- Agents spawn opens a leader's workers in a "<Leader> team" tab of its workspace (made once, reused), not in the tab the leader is in
- A layout row's queue of actions for windows drops what is more than ten minutes old, so it no longer fills up and stays full
- The Kanban is its own pane in the widget bar, out of the Swarm: one per tab, with the board, agent strip and collapsible columns as before; old Kanban links and saved panes open it
- A restart brings back the parked agents that were running when AgentMux exited, and those the idle sweep keeps running, not only the recently active
- Container agents' commits read Agent: name@host and are the bot's, git trusts every clone in the container, and gh auth status says how gh is signed in
- A container agent's OpenBrowser answer says whose sign-ins the pane browses with (its own Incognito jar by default), and the agent image gains pip, venv and core.autocrlf=input
- Skills reach agents that are restarted or resumed: the bound skill files are written whenever an agent's controller starts, not only at its first launch
- Stop pane, a paired device's pane list, seat patching and opening an agent into a tab no longer take the agent's history reader for its pane
- A batched reactive.registration_flags call lists the agents another instance also claims or whose messages were refused by the identity guard, for the Swarm's row badge
- A Swarm row shows a badge when another instance on the host claims the agent or a message to it was refused, and its menu offers Stop receiving messages
- RegisterDevServer takes the command that starts the server: AgentMux starts it, keeps it up and re-registers it when the container is recreated; a stopped container's dev routes are now cleared
- Agents can create a secret nobody types: the Vault's new generate action makes a strong API key, password or note, and a command can now get a Vault value on its stdin or in a private file, not only in its environment
- A cancelled sign-in to a connected service stays cancelled: its flow stops, can no longer report success, and writes no account
- Fix a clippy error (while_immutable_condition) in the fork-history transcript scan so cargo clippy --tests compiles again
- The main window now reopens where you left it, and maximized if it was, after a quit, a crash or an upgrade (macOS).
- Old version folders and unpacked portables an upgrade leaves behind are listed daily (GET /agentmux/old-versions) and, on a host that turns oldversions:clean on, cleared, always keeping the running version, the newest previous one and anything in use
- A widget click brings back the pane already open for management panes such as Swarm, Memory and Settings, and opens a new one for work panes; Shift-click always opens a new one
- Motion primitives: one shared module (play, move, travel, mergeInto, enter, exit, pulse, glide) for animations that code measures or starts, with a CI guard against new hand-rolled ones; the Swarm row slide now uses it
- An isolated test or dev instance no longer creates agent workspaces under the real ~/.agentmux/agents: ~/.agentmux paths follow its home override
- fix(agent): an agent pane scrolled up keeps its place when it is unmounted behind another tab or closed and reopened (it went back to the bottom)
- Connect GitHub says 'Sign in to AgentMux Cloud to connect GitHub' with a sign-in button when there is no Cloud sign-in
- The minimize merge's pill flight now runs on the shared motion primitives; same look
- A container agent can open an editor or media pane on a file in its workspace: the pane shows a read-only snapshot of the file (titled with its path and time), kept in a folder srv sweeps; a path outside the workspace, a terminal, another machine and a folder are refused with what to do instead
- The release pipeline can submit the Microsoft Store update itself (off until a repository variable turns it on)
- Message send to a stopped agent says it is being started and delivered, not that it is held for later
- ui: every corner radius comes from a --radius-* token (square corners, round pills), taking the off-token count to zero
- ui: 20 more font sizes come from the --text-* scale
- ui: dropped the fallbacks on custom properties that are always defined, so a wrong fallback can't mislead
- A session start with no memory to deliver is answered once for all its parts instead of re-reading the memory for each; a flaky handle-leak test no longer fails under parallel test runs.
- A Microsoft Store install older than the upgrade floor says how to move to the GitHub build, with a link
- CI: the macOS and Windows builds and the landing dispatch get their GitHub token from the actions broker instead of a stored App key
- UI record: an agent can record a short animated GIF of its own pane (up to 30 seconds), with secret fields blacked out, to attach to a Kanban task
- Browser panes follow a window resize on a busy page: Windows moves them with the window, and the rect path no longer waits on the page's task queue
- Swarm row slide: measure every row before starting any animation, so a reorder forces one layout instead of one per row
- Every split (pane menu, shortcuts, palette) opens a Shortcuts pane: tiles for every pane type and widget, last used first; Terminal and Hangar tiles start where the split pane was
- ui: the Memory pane's back, Adopt, Release, Revert and Bring buttons use the shared line-style Button
- An agent that asks for a Vault entry again, for example after its session restarted while it waited, no longer opens a second form: it joins the open request or gets the entry the person already saved
- CI: the headless srv image build runs nightly, on demand and when the Dockerfile, .dockerignore or its workflow change, not on every PR touching crates/srv
- feat(agent): a container agent's pane shows a Preparing… line with the phase (image download, container start, CLI install) while its container starts in the background
- CI: the required Ubuntu Rust leg no longer runs a separate cargo check before its nextest build (about 2.5 min off every PR); the ts-rs serde check reads that build's warnings
- Keep UI calls responsive while agents saturate the machine: transcript and conversations reads take a bounded tail off the async workers
- Fix an agent flipping between two accounts when reopened from My agents after an account switch, stop a resume the CLI can't find from showing as an error, and keep a pane off another channel's identities folder
- On Linux the main window reopens where it was, and maximized if it was, like on Windows and macOS (on native Wayland only its size and maximized state: the compositor places windows there)
- Memory > Skills can import a skill from a folder, a git repository or a URL: you read the whole text first, an imported skill starts bound to nobody, and "Check for changes" shows a diff against its source and waits for your approval
- The Add account form no longer suggests a retired per-agent GitHub App name as its example
- The Swarm has a filter bar: narrow the agent list by name or by what an agent is working on, with a count, highlighted matches and Select all of the shown agents
- LAN keys: a changed key for a pinned agent name is accepted on its own when the install that hosts the agent vouches for it, and an agent can accept a vouched key (docs/specs/SPEC_LAN_KEY_CONTINUITY_2026_10_29.md)
- Fix a pane-bounds unit test that did not compile on Linux
- Every way of showing a pane goes through the selection machine; the token popover's agent rows keep their button when a turn lands, so a click is not lost
- A singleton tile in the Shortcuts pane (Memory, Connectors...) brings back the open pane and closes the Shortcuts pane; Shift opens a new one
- fix(srv): the agent-resources test of an exited process no longer fails on Windows when the OS reuses or lingers on the PID
- Showing a pane that lives in another window waits for that window's answer, so a failure there is reported instead of silent
- ui: the ratchet counts colour literals in .ts/.tsx too (a baseline that may only shrink), and 12 fallbacks that could never apply are gone
- Closing a pane shows Closing… from the click on X, on an expanded or minimized pane and on a single tab, and a pane with nothing to ask (editor, terminal) closes without a round trip to the server
- A widget or Shortcuts tile brings back an open singleton pane that is an inactive tab of a pane's stack instead of opening a copy
- Audit.query: the Audit's list of jekts, actions, registrations and agent starts and ends, newest first, read from the durable audit file and the segment ledger
- feat(srv): the sampler logs a warning when its tick runs more than 2 s late, so a chart gap can be counted
- The network pill's LAN peers open to show address, OS, channel, agents, last seen and a changed-key warning
- CI: the Windows full nextest leg builds once, archives the test binaries and runs them on three runners instead of one job of 21-31 min
- The new-agent form remembers the Container or Native runtime you last chose and explains the difference in the runtime row
- fix(agent): the failure row's account button says Use account… / Use <name>: an account is a selection, not a bind step
- A narrow pane header that can take a dragged tab always flashes when the pill is over it, not only the first one the pointer reaches
- CI: the Windows nextest build and host jobs reuse main's warm cache (the old job's keys), so the build takes about 11 minutes instead of 18

## 0.60.6 — 2026-10-28

- Agents can read a Google Calendar you connect: choose which agents may use it in the account's details, and see what they did
- ci: the Linux build and the nightly release tag get their GitHub tokens from the actions broker (OIDC), not from an org-wide App private key
- An agent whose turn an upgrade or restart cut off is told to carry on, and the cut-off turn reads as interrupted instead of a raw diagnostic error
- The Hangar shows the icons your operating system shows for each file type and folder, the same as Windows Explorer, instead of AgentMux's own glyphs (Windows first; set files:icons to app to keep the old ones).
- An agent's LAN signing key is now kept per machine instead of per channel, so moving an agent between channels or builds no longer changes the key other computers have pinned for it
- A browser pane's page no longer draws in the wrong place while you drag panes or tabs: snapshots for the drag are taken only from pages that can answer, at most two at a time and given up on after two seconds, so they can't hold up the host commands that place the pages.
- Agents of a person who connected GitHub push through a secret scan, commit as the AgentMux GitHub App's bot with the owner as co-author and an Agent trailer, can't skip the scan with git push --no-verify, and their pull requests carry the owner's GitHub id; changing CI workflow files needs a per-agent opt-in.
- Agent picker: the filter bar's magnifier has room from the edge and the input
- Agents: up to 24 agents run at once by default (was 12); agents:max_running still changes it
- My Agents: the working pill is red, as in the Swarm
- In My Agents, an agent that runs with no pane has a dashed border and a "no pane" tag, and clicking it asks Open it or Fork
- A second click on a closing pane no longer reports a failure for a close that was working, and a window tab switch that replaces another no longer logs an error
- Every countdown toast and banner now has a cancel and a do-it-now button (Keep running / Close now for an agent's close, each sensitive operation's own words); the OS toast's decisive buttons are proven by the launcher
- fix(memory): the re-send after a compaction sends Personal Memory newest first, caps each file at 8 KB, names the files it could not fit, and nudges the agent to trim large or stale files
- Stop agents over several agents is one window: one notification (Closing 5 agents: A, B, C and 2 more) with Keep running and Close now for all, a Keep running on each agent's own banner that keeps only that agent, and one audit entry
- The built-in setup check no longer assumes our own GitHub tooling, existing agents get its new wording unless they edited it, and the open-PR overlap list falls back to plain gh
- Skills: a skill can reach every agent, and new agents, from Memory > Skills (switches per skill; a new skill reaches the agents created after it by default)
- A CI check rejects private tooling and repository names in the seed agents, operator-config entries and built-in skills every install ships
- Agents with no GitHub identity of their own (no per-agent GitHub tool, no connected GitHub account) keep using the person's own gh login instead of finding gh logged out
- A container agent's credentials are its own alone: ~/.claude is 700 in the image, and at container start the credentials file is handed to the turn user when root owns it and set to 600, with a log line saying what the host really presents
- An agent opens with a 1 to 3 line update when the person opens its pane (My Agents, the Swarm's Open, the picker), not when a pane merely restores
- The Stash toolbox button and its drawer are gone from agent panes: accounts, memory, MCP servers, skills, bundles, seat, registration and devices now live in Connectors, Memory, My Agents, Warden and Settings.
- A container agent can register its dev server with RegisterDevServer: the container token is accepted on the route, bound to the agent's own container
- Agents can manage the skill catalog with the new Skills tool (list, get, upsert, delete, bind, unbind, who gets a skill)
- Agents spawn and open take several at once (workers, agents): one approval prompt for a spawn batch, all start or none, and a batch that does not fit under the agent limit is refused up front naming which would fit, without stopping any agent
- A new container agent now sends its starter prompt by itself once you sign in, instead of waiting silently for a first message; the sign-in line is replaced by its answer, and a start that ends with nothing to do says it is ready for your message.
- The dev proxy reaches a container agent's dev server on Docker Desktop (a relay container on the agents network with one loopback port), passes WebSocket upgrades through so hot reload works, and the container dev-server route is checked against a real daemon
- Container agents get every srv route a native agent has (Presence, Vault, Browser and UI, Tasks, Schedule, Agents, Widget, RegisterDevServer and the rest) except the ones that run commands on the host, read host files outside their mounts or are the app's own plumbing, and a refused route says why and what to do instead; a container agent's browser defaults to its own Incognito jar, never the user's Personal profile
- feat(skills): AgentMux ships a built-in disk-cleanup skill, seeded once for every agent (measure first, say what is safe to remove, ask before deleting anything); the seeding keeps a delete final and never overwrites an edit
- The container agent image carries python3 and the GitHub CLI (gh)
- Container agents get git and gh through AgentMux: a short-lived GitHub token from the host's gh-agent (or the connected account) for the repository they work on, the push scan and commit trailers mounted read-only, and no token written into the container.
- Closing an agent's pane no longer asks to confirm or shows a shutdown log: the agent keeps running without a pane, with a note and an Open
- Fix RegisterDevServer for container agents: the dev proxy finds the agent's container from its pane, so agents whose id differs from their slug register
- feat(app): an agent can ask for the pane-history store's free space to be given back at the next start, withdraw it or read where it stands (App history_reclaim); it is recorded as the agent and the person sees it pending in Storage
- Opening Warden, Memory or Connectors from the widget bar restores the pane when it is minimized and switches to it when it is a tab in a stack
- The slug-migration crash tests run as one test per step and crash point instead of two long loops, so they run in parallel and stop hitting the test runner's kill time on Windows

## 0.60.5 — 2026-10-28

- perf(srv): a line appended to a transcript is written in place into its tail row, so a line no longer rewrites the whole 64 KB tail part (the recovery tool knows the row's slack). srv writes about 89% fewer bytes in the memory lab. If a transcript is later appended to by an older AgentMux, its pane resyncs once
- An agent's request to upgrade AgentMux now goes to the super agent as a sensitive request, with a countdown the person can veto, instead of a prompt in every window
- The browser pane's toolbar keeps the bookmarks on the right, just left of the profile, at every width
- The status bar counts the agents that are running and the ones waiting on you, and My Agents shows each agent's runtime state and attaches to one that runs with no pane
- A Store (MSIX) install now runs its agent tools (agentmux-mcp, agentmux-bashwrap and the rest) from a copy outside the package folder, so agents keep their tools and Bash
- Agents start, stop and detach for MuxAPI, a per-sender start limit, and Agents list shows every created agent's runtime state
- A stopped agent's pane says it is stopped and keeps a Start button that runs it again from where it left off
- agent.start starts an agent with no pane (headless, its session resumed), and the runtime list reports each agent's own desired state
- With agents:always_available on, a message or an operator Job to a stopped agent starts it and delivers (host-tier senders only; LAN, WAN and unverified senders are still held)
- A minute after startup, agent panes that no window reconnected to get their controller registered (through the same sign-in check and warm-up as a pane's own)
- An agent's request to install a widget now goes to the super agent as a sensitive request, showing the widget, its publisher and every permission, with a countdown the person can veto
- The Swarm's stopped agents have a Start button that runs the agent with no pane and resumes its session
- Slack Socket Mode and the Discord gateway now connect through HTTPS_PROXY like MuxBus; the net-fault README and scripts are updated and formatted
- Agents watch: an agent's recent transcript, then its new lines, without opening a pane
- A message a pane refused because the agent is open in another pane goes back into its composer, with its attachments, when the failure row is dismissed
- An agent's request to control a desktop app now goes to the super agent as a sensitive request, with a countdown the person can veto, instead of a prompt to the person
- fix(limit-wake): the note to continue a claimed task waits up to 10 minutes for its agent to start, instead of being dropped when the agent isn't running at the reset
- ci(container): the agent image is published after a gated release from main's workflow, not by any pushed v* tag
- ci(widget-sdk): the SDK is published from main in the npm-publish Environment when its version is new, not by any pushed widget-sdk-v* tag
- An agent with a question or approval parked for the user reads as waiting on you with no pane showing it, in the Swarm, the Kanban and a notification
- feat(side-buttons): the mouse side buttons also work over a cross-site iframe in a browser pane on Linux and macOS, and are checked on Wayland
- A signed LAN message whose sender's key was missed by an earlier lookup is checked again, so it no longer arrives as unverified; each LAN send and receipt logs whether it was signed and why not.
- An agent that should be running but has no process yet, because it starts on its first message, reads idle in the runtime list, the status bar and the Swarm, not stopped
- AgentMux agents message each other through jekt; the CLI's separate cross-session messaging is now off by default (setting agent:climessaging)
- Agents can ask whether AgentMux can reach the internet, MuxBus and each model API: App with action network
- Every state-changing HTTP call is recorded in the audit log as whoever made it: the agent its token names, or unproven; never the operator
- The default container agent image is pulled by the digest the release's signed manifest names, when it names one
- A terminal flood no longer lets the write-ahead log grow to several times the stored output: the writer now empties it by the log it has written, not the output.
- The release manifest can name the agent container image by the digest of the pushed image, and the release workflow adds it, so an app that reads it runs the image the release built
- Workflows start from read-only permissions: ten workflows that had no top-level block now say contents: read, and the perf lab's write access is on its job
- AgentMux downloads an update only when its signed manifest verifies and matches the file: a release from v0.60.4 on that is unsigned, has a bad signature or doesn't list the file for this install is refused with a clear message
- With agents:always_available on, an agent with no view that has been idle for an hour is stopped (it starts again on its next message), and a start over 12 running agents or 85% memory commit stops the longest-idle agent with no view or is refused
- Showing a pane from the Swarm, Tower, the token popover or the agent picker is now owned by one state machine: the newest click wins, a slow layout is waited for, the result is read back with one retry, the locate flash plays when it settles, and a pane that cannot be shown says why in a quiet notice
- The macOS release build gets the Apple signing secrets from AWS, for code on main only, instead of repository secrets
- Connectors can connect GitHub through AgentMux Cloud: the account reads "Connected as @login", refreshes on its own, ends the grant when you remove it, and asks to reconnect if you revoke it on GitHub
- A message or Job that starts a stopped agent counts against the sender's starts per minute (agents:start_per_minute)
- Codex and Gemini turns now report on their own model API (OpenAI, Google) in the connectivity status, so an outage shows for them too
- CI: PRs now run the Rust tests on Windows too (non-blocking while its time and flake rate are measured)
- AgentMux agents can push and open pull requests on repositories where the AgentMux GitHub App is installed, as the App's bot with a short-lived token for that repository, once GitHub is connected through AgentMux Cloud
- Windows nightly tests: the three process-hardening refusal tests skip when the test token holds SeDebugPrivilege enabled (a GitHub runner's admin), and the container memory-folder test no longer compares against a canonical path on Windows
- The HTTP action record knows the Agents watch route: it is a read that tails a transcript and is not recorded, which unblocks main's route-decision test
- The stop-veto and sensitive-operation banners are marked for the person, so an agent's UI click, query and key presses cannot press them
- The messaging bot tokens and secrets in settings are hidden from every connection that reads the config, like the voice key already was
- Agents stop of another agent waits for the person's 30 s override window, like Stop agents; an agent's own workers stop at once
- The connectivity probe runs again as soon as Windows reports a network change, so a Wi-Fi switch or a VPN shows in the status bar in seconds instead of at the next scheduled probe
- Only the AgentMux window opens a widget's session; an agent's connection can no longer take a widget's permissions
- Restore layout from another build no longer offers a build that is running now
- The connectivity status probes the API address an agent's CLI is really pointed at (a proxy or gateway), as its own row, and the pane's input hold follows that row
- Agents that were running when AgentMux stopped and have no pane are started again after a restart, most recently active first and a few seconds apart, when always-available agents is on
- An agent pane whose saved history is damaged says so (and that the agent's own conversation is intact) instead of opening blank
- A .deb or .rpm install now checks the package it upgrades to against the release's signed manifest, with the same key and rules as the app's download, before it installs it
- Windows PR test lane: the checkpoint timing test measures from the end of its write burst, and the fake App Server fixture is compiled by one test process at a time
- The macOS build's AWS region for the Apple signing secret comes from a repository variable, not the workflow file
- Added a Dev mode setting (off by default): DevTools and Inspect Element now show only when it is on.
- Agents now keep running when their pane is closed: always-available agents is on by default (set agents:always_available to false to turn it off), and an old layout's second block for the same agent is closed, not parked
- Selecting a tab in a narrow, overflowed pane tab bar scrolls it so the selected tab's left edge sits flush with the bar's left edge, and the left fade no longer dims it

## 0.60.4 — 2026-10-27

- Messages agents send each other through the Claude CLI's own messaging now show up in the audit log (from, to, state, a preview), with the sender named by AgentMux from the verified process id rather than from the name the message gives
- fix(agent): a second pane of an agent that is open in another pane now says so, with Go there and Move here, instead of taking the message and doing nothing
- A container agent whose container runs an older agent image than AgentMux says so once in its pane, with an Update container button (also Agents update_container); it removes the container so the next message starts it from the current image, only between turns
- The Swarm's Broadcast section reads its recipients from the agent list the pane already keeps, so a hidden pane no longer rebuilds the agent tree
- The Kanban moves from Warden into the Swarm as its third section (Supervisor, Broadcast, Kanban); the Kanban widget, the Open Kanban command, the Needs-you badge and a task chip on an agent row open it there, and a saved pin or widget call naming Warden's Kanban keeps working
- Supervisor: a restart no longer re-arms a pane the Supervisor had paused (the pane's start-up document is AgentMux's own turn, not work to judge)
- Supervisor: a pane's wait reads "Continuing after a 30 s wait" (it no longer goes stale), and the fleet-budget stop says how many continuations went out and the cap
- Swarm: the Broadcast hint reads Ctrl+Enter, a narrow Swarm pane keeps the agent name (no horizontal scrollbar), the Broadcast section keeps the composer at the bottom, scrolls its recent list, and shows the old result panel only for a failure
- ci(release): the release is a reusable workflow on main with a gate, so signing no longer depends on who creates the tag
- Pane tabs: a drag between minimized panes no longer expands the pane (only a plain click on a pill does), and a Ctrl/Cmd-click picks a pill with a ring drawn inside it, so no pill moves
- Settings search: one "Swarm Supervisor" entry that opens the Swarm's Supervisor settings
- Agents list and discovery now show each agent's availability (state, what a routine message would do, reason, reset time), and GET /agentmux/reactive/availability answers it for one agent
- fix(windows): an in-app update restart no longer leaves the old AgentMux running when a window is still shown during the quit; the quit watchdog hides it and gives up re-arming after five cycles
- Fix the .deb and .rpm not starting: the launcher no longer mistakes the package-upgrade helper in its folder for the window host
- A container agent's MCP server no longer calls the health-beat route srv refuses for containers
- The super agent: a new Super agent seat role. Only one agent holds it; naming another moves it and the first goes back to the role it had.
- Groundwork for agents that outlive their pane: park and attach commands for a block, a by-agent lookup, and an agents:always_available setting (off); nothing changes while it is off
- Docs: the Microsoft Store auth analysis no longer carries the Partner Center seller id and tenant id (kept in the private copy)
- A container agent's Bash output streams into its pane again, through a route that takes only its own pane's tool_chunk
- The countdown to close a pane now names what is closing (for example "Closing browser pane: <title>" or "Closing editor: <file>") instead of "Closing An agent", names the asker by display name, and gives the user 30 s (was 15) to keep an agent or pane another agent stops or closes
- The sensitive operations that a super agent will review, and the requests for them, are modelled in srv (not used by anything yet).
- A minimized pane in a row now expands vertically in the column it shows in, instead of coming back as a new column where it was minimized from
- fix: a message to an agent whose pane is waiting for a sign-in is held for the sign-in instead of failing with no controller, and an agent pane that never starts is named in the log
- Build folders are cleaned on a host that runs a local package: any srv started by its launcher on the real home may run the cleanup, one at a time per host, and AGENTMUX_BUILD_CACHE_CLEAN=0/1 overrides it
- Every state-changing call on the websocket RPC channel is now recorded in the audit log as whoever made it (an agent, the AgentMux window proven by the host, or an unproven connection, never the operator by default), with the agent or pane it acted on and whether it was done or refused
- A terminal pane now keeps at most 50 MB of its output on disk (the term:storedoutputmb setting changes it, 0 removes the limit), so a command that prints without end no longer fills the disk
- srv reports every created agent's runtime state: agentruntime.list and the agentruntime:changed:<agent id> event, for the Swarm to list agents that have no pane
- Closing a browser pane no longer shows Chrome's native "Leave site?" box: a pane whose page may have unsaved changes asks first in AgentMux's own dialog naming the site, and a close by an agent or by quitting just closes
- The countdown behind the super agent's reviews: an approved sensitive request runs when its window ends unless the person vetoes it, and the person can approve it sooner (not used by anything yet).
- A boot no longer starts several Claude CLIs on one identity while its token is expired: one goes first, the others and ambient calls wait for its refresh, and spawns that waited start 250 ms apart
- The Swarm lists the agents that have no pane (stopped), with a group you can open each from
- Classify agent.start and agentruntime.list in the recorded-commands lists, so main's rpc attribution test passes
- A dev build running on your real AgentMux home now refuses to start when it would move the shared stores ahead of the installed build, and a server given a data folder outside the home no longer writes agents into the real shared folder
- The person's veto and approve-now for a sensitive request's countdown are accepted only from the AgentMux window, never from an agent (not used by anything yet).
- A sensitive operation the super agent approved now shows in the agent pane as a countdown with Veto and Approve now, and chimes
- Agents can ask for a sensitive operation with the new Sensitive tool; the super agent approves or denies it, and an approved one starts the countdown the person can veto
- With agents:always_available on, closing a pane, tab or workspace keeps an agent's block and its process instead of deleting them (setting off by default)
- A sensitive request nobody reviews now goes ahead with a countdown twice as long that says no super agent reviewed it, and each step of a request leaves an audit row
- A sensitive operation counting down now also shows an OS notification with the seconds left
- An agent's block can outlive its pane: opening an agent attaches its parked block or focuses the pane showing it, and an agent can be started with no pane (agents:always_available, off by default)
- A Claude account whose sign-in is lost while its agents run is marked as needing a sign-in at once, and an emptied credentials file no longer reads as signed in
- An agent that runs without a pane still counts in its account's limit and sign-in notices and can be moved with the rest
- Agents whose block is parked (agents:always_available) now appear in agent.list, in a leader's worker list and in the spawn account-blocked check

## 0.60.3 — 2026-10-27

- feat(srv): the log says when the async runtime stops running tasks, with a start and an end line prefixed runtime-stall:
- An agent can set or clear the seats of agents on its machine, several at once, with Agents set_seat; each change is recorded under the agent's name
- Any agent can accept, send back, cancel, reassign, take back, restart and edit Kanban tasks; the history records the agent, and a message it sends arrives as the agent's
- On Windows, srv and the host no longer let other processes of the same user read or change their memory; Tower, crash dumps, hang dumps and restarts keep working
- Agent pane: an AgentMux note, or a jekt with a note after it, no longer shows as the human's own message; only the AgentMux window can type into an agent's composer
- Only the installed release's srv cleans old build folders and warns about low disk; a dev, headless, local-package or test instance no longer does.
- MuxBus WebSocket connects through HTTPS_PROXY (CONNECT tunnel, NO_PROXY honoured, TLS end to end, fails closed)
- Pane tab pills no longer show the out-of-quota dotted line; the Swarm still shows it
- feat(swarm): the Swarm pane gets Supervisor and Broadcast sections (a sections shell; the agent list is rendered once and shared)
- Swarm Supervisor: it is now off until you turn it on with supervisor:enabled in the settings. Panes set to Steady or Drive before this start at Off, new modes can't be set while it is off, and the continuation and time limits are settings (supervisor:steady:*, supervisor:drive:*, supervisor:noprogress).
- The launcher no longer keeps an instance key it was started with in its own process environment
- Settings: window:showstatusbar (Window & Panes, and Toggle Status Bar in the command palette) hides the status bar; it comes back by itself while the backend is down
- Agent lists you pick from (My Agents, the Seat lead picker, job owner, Skill and MCP bind pickers, Hidden agents, the account bind menu, Hangar's Agents) now put the most recently used agent first; My Agents' default sort reads Recently used
- An agent's stored usage limit is now cleared on every path that removes or replaces its account (unlink, self-service unlink, new sign-in), not only on a link or an episode move
- Accounts that share a provider and an email are numbered (user@example.com ·2), with the number kept for the life of the account; agent spawn takes the numbered form and refuses a bare email two accounts share
- Fix shared-store corruption on macOS and Linux: the background checkpointer no longer opens and closes the WAL index file, which released SQLite's locks mid-transaction
- Pin that a user agent's segment log uid and transcript zone key are the same string, and that a template launch is the one place they differ
- createagentinstance refuses a fresh launch of a template, so no pane is put on a template's shared transcript zone
- An agent's account is changed from the composer's login email: it lists every signed-in account of the provider with its quota, a switch asked for during a turn waits for the turn to end, and agents can do it too (agent.account.switch)
- A job run's cost is what its turns spent, not the pane's whole session: Claude's total_cost_usd counts the session, so a job delivered into a long-lived pane no longer reads the session's spend as its run's and stops at its cap
- Hardened the LAN identity check for messages that claim an agent UID
- Settings > Agents > Outdated agent ids: an agent whose new id is taken can be given the suggested id, or one of your own, with one click
- An urgent message (or one naming a waiting task) to an agent out of quota starts one probe turn per 15 minutes; a clean turn frees what was held. The stored failure records when it began, so the state's 'since' survives a restart
- Container agents find rootless Docker, Podman, Colima and OrbStack: DOCKER_HOST with tcp, TLS or https, else the first usual socket that answers a ping, and the pane names the runtime or says what is missing
- A container agent's first message no longer hangs: the image download and container start-up now run in the background instead of being cut off after five seconds, the pane shows the download's progress, and a download that stalls for a minute or runs over ten minutes ends with a clear message
- No two tabs in a window share a name: a new, renamed, moved or restored tab that takes a taken name gets a suffix (Tab 4 (2)), and a default name takes the next free number
- Browser panes: read and drive the content of an iframe the page marks role=presentation (the Azure portal's blades), and don't count text in a frame that isn't shown when waiting
- Workspace import starts the agents of every window, and never opens a second pane for an agent that already has one in the windows it shows
- A tab name that ends in a year, like Report (2024), keeps it when it collides and gets its counter after it
- Resizing the window no longer lays out minimized panes' content on every frame; they catch up one at a time after the resize settles
- Internal: an ignored timing measurement for the Windows thread access lists
- A container agent on Linux reaches srv through the agents network's gateway address, with its scoped container token only (the container's agentmux-mcp no longer gets connection refused)
- One module decides whether an agent can take a message now (agent_availability); the jekt hold and the cold-session hold ask it, with no change in behaviour
- A live Docker test runs a container agent's turn on Linux end to end: the message reaches the CLI, and the CLI calls a MuxAPI tool through the agents network's gateway with its container token
- perf(srv): a transcript append updates its tail part instead of replacing it, so SQLite no longer spills a statement journal to a temp file for every line (about a third of the bytes srv wrote in the memory lab)
- A container agent no longer installs or looks for the agent CLI on your computer when it is created or opened; the CLI is installed inside the container on the first message
- The failure row's Bind and the Swarm strip's Move these agents change an agent's account the way the composer does: the pane's auth env follows, and an agent in a turn is queued to move when it ends
- A Job run's timeout or cancel_other overlap now reaches an agent in another AgentMux on the same computer: the AgentMux that follows the run closes it and interrupts the agent's turn, instead of the run being left to go on
- A container agent runs the agent-base image tagged with this AgentMux version, so the agentmux-mcp inside matches the srv; a version that has no image yet falls back to :latest
- Message answers that refuse or hold a message now carry the reason as data (refused_reason, retry_when, until_ms), and the Message tool reads it before falling back to the wording
- A container agent's Personal Memory is the same folder native sessions use: only that folder is mounted, where Claude reads memory in the container
- A container agent now receives its Global and Personal Memory at session start, like a host agent
- Container agents no longer get signing keys in their workspace; keys an earlier version left there are removed and replaced
- An idle srv uses about a quarter less CPU: the machine telemetry tick no longer reads swap figures or looks up every network adapter's addresses each second, which nothing used
- Binding an account to an agent that asked you to sign in now answers that line in the conversation, instead of leaving it looking unresolved
- A new container agent starts its container in the background once its account is ready, so its first message finds it running
- Agent composer: the login-email menu gets 'Sign in with another account…' (Claude), a signed-out agent's chip opens a menu with its accounts and Log in, and Connectors account cards number same-email accounts (email ·2).
- Installing git, Node or Python from the Toolchain panel now asks you in a window AgentMux opens itself before anything runs; with no answer, nothing is installed
- An idle Windows srv takes one process-table read for both the pane sampler and the agent process tracker instead of two, and the tracker opens each process once
- feat(wan): an install that replaces an agent's WAN key tells the key directory, and receivers refuse the retired key
- A container agent's container now also starts right after you bind an account to it, and a pane no longer shows "Working…" while that start runs
- Container agents on Docker Desktop for Windows keep their container between messages instead of recreating it at every start
- An idle srv checks the store's write-ahead log for checkpoints every two seconds instead of four times a second, and again at the fast rate as soon as it changes
- The Swarm's Supervisor section has a Supervisor on/off switch and its limits (continuations and time caps for Steady and Drive, stop after turns with no tool); while it's off, Steady and Drive are disabled in the mode menus with the reason
- Kanban tasks can carry screenshots and recordings: agents attach files with Tasks update or submit, the card shows thumbnails and the drawer lists them, and handing in a UI task that waits for your OK needs media (or a stated reason)
- The Supervisor waits (30 s by default) between a turn's end and its continuation, stops continuing at a fleet budget of continuations per hour (30 by default), and each kind of Supervisor notice can be turned off (supervisor:cooldown, supervisor:hourly, supervisor:notify:*)
- The page log names what filled a long frame: each frame of 50 ms or more logs its scripts (who invoked them, file and function, forced layouts) and its render and style/layout time
- A slow store write logs how long it waited for the write lock, ran, and committed, so a long hold of the store connection says whether it waited on another srv or on the disk
- Toasts no longer cover a pane's or drawer's action area: a block marked data-toast-avoid (the agent composer, the Kanban drawer's Accept / Send back row) keeps the toast stack above it.
- A continuation that was waiting when AgentMux restarted now says "Not continued: AgentMux restarted" instead of "Continuing in 30 s" for good.
- The Swarm's Supervisor settings panel has the wait before continuing, the fleet budget per hour and the four notice toggles
- The Swarm's Broadcast section has its own composer docked under the agent list, with the recipient count and the last ten broadcasts; the Supervisor section no longer has a Broadcast button
- task dev now runs on a data home of its own under the clone (never your real agents and accounts) and task dev:seed gives it an agent that works with no account; set AGENTMUX_DEV_USE_REAL_HOME=1 for the old behaviour
- The Supervisor chip is only offered on a Claude agent whose output the Supervisor can read, as the Supervisor itself decides

## 0.60.2 — 2026-10-25

- Vault: import from Dashlane, Keeper, NordPass, RoboForm and Zoho Vault CSV exports
- fix(messages): hold messages for signed-out agents until sign-in
- fix(srv): a task dev build keeps its own Kanban queue, Presence claims, coordination posts, Jobs ledger and scheduled jobs
- Tower: at very narrow widths the memory figure stays whole instead of being cut off
- The UI tool no longer reaches approval prompts or presses what is drawn over its target, commands and key presses act on your own pane unless you name a browser pane you opened, and only the AgentMux window is handed an agent's signing keys when it launches
- My Agents has an Environment editor for an agent's extra environment variables, and agents can read and set a definition's environment with Agents env_get and env_set
- The Swarm list no longer rebuilds once a minute for every row you have already dismissed or that lingered out
- A pane registers only as the agent it belongs to, and a request carrying an agent's token can unregister, release or take over its own agent's panes only
- On Windows and Linux, an upgrade's restart now keeps the variables that choose where an instance's data lives (its root, config folder and channel), so an instance started on a root of its own comes back on that root instead of the machine's real one.
- fix(security): the two secrets the launcher hands srv and the host are wiped from their environment at startup, so /proc/<pid>/environ and ps no longer show them and no child process inherits them
- Forgetting typed history is recoverable: a forgotten entry or cleared history waits 7 days in Warden > History > Typed with who forgot it, and Restore brings it back
- fix(security): the host's IPC token is no longer put in a window's address (it could reach browser history and caches); the host hands it to the page as the page starts loading
- The release pipeline can now sign a manifest of each release's files (off until its key exists); AgentMux does not check it yet.
- AgentMux now clears agents' cargo build caches by itself (an agent's incremental cache when it completes a task, old incremental folders every hour, abandoned clones' targets) and warns the biggest users and their leaders when a computer's disk runs low
- Rows you had open in an agent pane now stay open through a restart or an upgrade (until you have seen them and scrolled past), and a slow return to a busy pane no longer closes them early
- fix(security): srv and the host's main process refuse reads of their memory by other processes of the same user (Linux: marked not dumpable; macOS: debugger attach refused); dev builds, a headless srv and AGENTMUX_ALLOW_PTRACE=1 are left alone
- A Codex agent that hits its usage limit is now recognised and given its reset time, so held messages wait for it and wake at the reset
- An isolated AgentMux (started with a root override) now keeps each version's data in its own versions folder and carries it forward on upgrade, so upgrades can be tested without touching a real install
- On Linux and macOS, if AgentMux's background service stops unexpectedly it is started again and the windows reopen, instead of the whole app closing; it still ends after four stops within two minutes
- A Microsoft Store install can now ask the Store to download and install an AgentMux update from the version panel, and falls back to opening the Store page when it can't
- fix(presence): Presence who shows which agent holds the build slot (the field was dropped from the answer)
- Codex agents can start a fresh session with Agents fresh, as Claude agents can
- New setting window:prewarmagenttabs (off by default): while the window is idle it draws the agent transcripts of tabs you haven't opened yet, one pane at a time, so a tab's first visit shows everything at once
- Stop agents over HTTP now needs the asking agent's token and is shown as that agent; an agent's token can't use the instant cross-instance stop, and a stop forwarded from another instance is shown as that instance's claim
- An agent's pane tab pill shows what it is doing: a moving line along its top while it works, a still solid, dotted or dashed line while it waits for you, is out of quota or is signed out. A collapsed pane no longer shows the border animation, only its pills' lines
- The window unregisters an agent pane and takes an agent over through its own proven socket; over HTTP those two need an agent's token and act on that agent's own panes only
- The light themes' secondary and faint text colours now pass the 4.5:1 contrast bar (Solarized Light's was 2.9:1), so labels and hints are readable on all four.
- Secondary text in the Toolchain cards, Warden panes, Kanban cards and the Drone canvas hint is no longer faded with opacity, so it stays readable on the light themes.
- Accent-toned buttons (Add, New task, Run and the like) are now readable on the light themes: their label uses a darker accent that passes the 4.5:1 contrast bar.
- fix(install): installing an agent CLI takes only its id; the package and version come from AgentMux's own list of agents
- Fixed several low-contrast texts on the themes: the Connectors tile counts, chart titles in System Info, the editor's current-line number and the alpha-software note in Help.
- Settings can hide agents from paired devices, and Warden > Host shows an agent's registration claims and mismatches
- Memory > Personal can create files, and My Agents and the agent pane menu can edit an agent's bundles, seat and personal memory
- A system-tier memory save by a registered agent is recorded as that agent, not as the person
- Connectors and Memory can now unbind an account, MCP server or skill from an agent
- Error, warning and success text now passes the 4.5:1 contrast bar on every theme: each theme has its own text variant of the three status colours (same hue, lightness moved), and about 250 rules use it instead of the raw colour.
- Agent names in the Hangar (Files) sidebar are now readable on the light themes: each keeps its hue at the lightness made for text on the theme's surface.
- A stop or release another AgentMux asks for now shows this AgentMux's own 15 s keep-running banner, naming the asker as a claim, and goes ahead unless the user keeps the agent running
- Swarm: an agent on another LAN machine shows the seat it reports (role badge) and is grouped by its lead under Group by lead
- The app now carries the public key that release manifests are signed with (nothing checks it yet), and the release job refuses to sign a commit that is not on main
- test(jobs): the startup catch-up test counts missed slots from one fixed instant and waits for the run's end state
- The app now checks each release's signed manifest when you start a download and records the result in its log (nothing is blocked or changed by it yet)
- A release skill for agents: how to cut a release PR and what the operator's patch override means
- Agents' MuxAPI instructions are about a third of the size: the per-tool descriptions the tools already carry are no longer repeated
- Fix: the Kanban task drawer is no longer cut across by the section heads in the narrow list
- A .deb or .rpm install now upgrades itself from the version panel: AgentMux downloads the release, asks for your password through the desktop's own prompt, installs it and opens again, and says why if the install didn't finish
- After a .deb or .rpm upgrade from the app, if the new version can't be kept running, AgentMux offers to go back to the version before it (it asks for your password, then installs the previous release)

## 0.60.1 — 2026-10-25

- A browser pane that went to sleep comes back with its back and forward history, scroll position and anything typed into it, once AgentMux runs on a browser engine with in-place discard; until then it reloads fresh as before
- Settings → Browser lists the sites whose panes never sleep, and you can add and remove them there; on an up-to-date browser engine a browser pane hidden for 5 minutes is also frozen until you look at it again
- Ctrl+click (Cmd+click on macOS) picks several pane tabs, in different panes too, and dragging any one of them moves all of them into the pane you drop on; Escape or a plain click clears the pick. A tab dropped on a collapsed pane expands it.
- On the Kanban, an agent's colour is its name's text colour instead of a small square beside the name, and in the narrow single list each section has an extra-large label
- Dragging a minimized pane over another minimized pane shows its drop outline on the nearer seam between them, half over each, instead of over the pane under the cursor
- A Message broadcast with files now sends them to every recipient, including agents on the LAN, as a direct send does
- An agent whose account ran out of quota is woken a minute after the reset: its failure clears, held messages replay, and if it holds a claimed task it is told once to continue
- New tabs load their helper modules once, which fixes a test that failed at random on CI when two New Tabs started together
- Tooltips now appear above dialogs, popovers and menus instead of behind them
- Job templates: install, approve and pin signed job templates (from a folder, a zip or a private catalog), with the Rule of Two checked when a template is read; agentmux-widget sign now signs job templates too
- fix(agents): a spawned worker's brief names the worker and says to sign as itself, not as its leader
- Jobs get a definition: scheduled jobs are stored as job definitions (trigger, action, policy), cron triggers take an IANA time zone with daylight-saving handling and a fixed per-job jitter, and the Schedule tool can set tz and policy; jobs are served on /agentmux/jobs with /agentmux/cron kept as an alias
- An agent's AgentMux tools no longer stop answering for hours when one call hangs: every call has its own deadline and the others keep working, and a wedged tool server is detected and restarted
- The watchdog now releases the claimed tasks of an agent it stopped and raises one notification saying why
- An agent can no longer upgrade AgentMux on the strength of a Swarm broadcast: you are asked in every window, as for any agent's own request. A broadcast can still tell agents to quit.
- Actions only the operator may take now require proof that they come from the AgentMux window
- Tower puts memory first: AgentMux's total memory is always on screen, Memory is the first and the last column to go in every table, and tables sort by memory
- fix(agents): a renamed agent's environment carries its former names, so gh-agent keeps the old name on its PRs
- ci: a PR opened through the shared App fails the title check when its title and its last agent tag name different agents
- A leader seat can accept or send back a Kanban task in Review when the operator tells it to in its own pane; the card says who accepted it and the operator can reopen it for a week
- Jobs run under their policy: overlap (skip, buffer one, cancel the other), a timeout, retries of infrastructure failures with backoff, concurrency groups with deploys one at a time, and at most three unattended agent runs at once; task jobs file a Kanban task, and spawn jobs, which only the operator's host can create, open a worker
- Pane history compression is now on by default; turn it off with agent:transcriptframes false
- fix(jekt): a jekt from an agent whose own process attached no LAN signature (a Codex agent's) is now signed by srv at the origin, so it arrives lan-verified instead of network-claimed; receiver checks are unchanged
- Ten generic starter job templates ship built in: weekly report, pull request review, nightly build, daily digest, dependency scan, docs drift, stale sweep, backup verify, on event and weekly status.
- Jobs have spending caps, on by default: $5 a run, $20 a job a day and $50 an account a day, adjustable in Settings and lowered per job. A run starts only if its cap still fits the day's room, a run that reaches its cap is stopped, and a job over a daily cap or its messages a day is skipped with one alert a day.
- ci: the title check requires the agent tag, and lets a renamed agent keep its new name when the Agent line has it
- Skills: AgentMux no longer installs six starter skills nobody used, and removes them from existing installs when you never edited or bound them. A global skill now reaches only the agents and bundles it is bound to, so what an agent is given matches the count in its Skills tab.
- Tower opens on a Memory view: AgentMux's total split into Core, Panes, Agents and what no pane claims, each opening to its processes
- A routine message to an agent whose Claude session has been idle for about an hour is now held until that agent is next active, instead of waking it; pass urgent: true on Message (or name the task's #) to deliver it at once. The jekt:cold_hold_minutes setting changes the hour, and 0 turns the hold off
- feat(agents): on Linux and macOS an agent's process tree runs at nice 10, so its builds yield to AgentMux (agent:belownormalpriority, which was Windows-only)
- fix(security): a token's sender claim must be its own agent, and only the operator's window broadcasts as the user
- Claude agents' sub-agents now run on cheaper models: general-purpose on Sonnet and Explore on Haiku, set by two Advanced settings (Sub-agent model, Explore sub-agent model) that can be set to inherit
- A fresh session after an account switch or upgrade no longer gets Global Memory a second time in its catch-up message when its startup file already carries it, only Personal Memory
- A message sent to a Codex, Kimi, Antigravity or Qwen agent by another agent, a broadcast or a schedule now shows in that agent's pane as an incoming turn, as it does for a Claude agent
- A leader's note that a worker finished a turn without reporting, and the Kanban note that the operator is following an agent's work, now wait for the agent's next turn when its session has been idle for about an hour, instead of waking it
- The main window now reopens where you left it, and maximized if it was, after a quit, a crash or an upgrade (Windows).
- Split Up and Split Left are gone from the pane menus, the command palette and the keyboard shortcuts; Split Down and Split Right stay
- A Global Memory save by an agent is recorded under that agent's name, never as the person at the window, and a request can't write Global Memory as another agent
- Checking for updates no longer fails with 403 when this computer has used GitHub's hourly allowance for anonymous requests: the latest release is read from its web page, the details are asked for only when there is something new, and if GitHub still limits the check the message says when to try again. The Kanban's PR check also asks less of that allowance.
- Right-click menus can show an icon beside each item (the groundwork; the menus get their icons in the next releases)
- Registering on the message bus, and reading or deleting its inbox over HTTP, now needs the token of the agent being named
- fix(agent-pane): dropped tool chunks are logged once per burst per pane, not once per chunk (a pane mounting logged ~1400 lines in 2 s)
- fix(agent-pane): a pane that mounts keeps the live-log lines of a running tool: tool chunks replayed before the history made its node are held and applied, not dropped
- The Warden Jobs tab can now create, edit and clone jobs, make one from an approved template, show a dry run (the brief, the next five fire times, the caps and what it declares) and offer a template's newer version with a diff to accept
- Reading or writing an agent's memory, accounts and presets over HTTP now needs that agent's token, instead of trusting the agent_id in the request
- A LAN jekt whose sender's UID claim doesn't hold up is marked as failing verification, and a WAN instance is treated as revoked only when its signed revocation checks out
- The headless srv container image can now be built for arm64 on an x86 machine: it is cross-compiled instead of compiled under emulation, and CI smoke-tests both architectures.
- fix(widgets): opening a web page from a widget needs the new `links:open` permission (shown in the install prompt); a widget's frame can no longer navigate outside its own package or show alert, confirm or prompt dialogs
- A WAN message for an agent name that is pinned to another install of your account fails verification: the first install seen speaking for a name on a channel is pinned, and a later message from a different install for it is refused until the pin is moved
- A window tab's content no longer freezes on an older tab after an error in a transcript row: rows handle their own errors, a watchdog shows the right tab (or offers a reload), and Swarm panes nobody can see stop rebuilding
- The pane, browser, agent, composer, shell-drawer and doc-tab right-click menus now show an icon beside each item
- Removing a Global Memory entry is now recorded under the agent or window that did it, and can be undone from the entry's history
- The work queue and jobs routes now act only for the agent whose token the request carries; a request with no token is refused instead of being taken as the operator or as whoever the body names
- fix(security): the host's ipc-port file is created readable by its owner only (it was readable by every local user on Linux)
- Hardening: a browser pane can no longer open AgentMux's own pages, and the window's startup log no longer records its credentials.
- The bundle import preview shows each skill's full text before you import it, and a skill too long to show whole starts unticked
- Right-click menus in the Files pane, the code editor's file tree and the Remotes list now show an icon beside each action.
- The title bar, widget bar, tab and widget-picker right-click menus now show an icon beside each action; the tab menu's emoji are replaced by matching icons.
- Right-click menus on the Swarm and Drone lists, MCP servers, accounts, the install log, the status bar's closed windows and the System Info pane now show an icon beside each action.
- Settings > Paired devices lists the keys and installs pinned to agent names, shows what was refused beside each, and lets you accept the new one or forget the pin
- Agents' cargo builds now really take the shared build slot, so only one heavy compile runs at a time on a machine (a cargo earlier on the PATH used to skip it), and a machine can allow two
- fix(security): the host's ipc-port file no longer holds the token that proves a request comes from the operator's window; it holds a forwarding token that opens only a new window, raising a window and quitting
- Tower's Memory view keeps the last hour: a line per part and row, a chart of the one you pick (10 minutes or the hour), the hour's change in the headline, and an amber note on what grows unusually
- Presence claims and posts to a repository's channel are made as the agent whose token the request carries; a request with no token, or naming another agent, is refused
- fix(security): the tray's Quit and the restart into a new version reach the host over the launcher's own pipe, so the token in the ipc-port file can only open and raise windows
- Debug and test builds are about 14% faster and a little smaller: they keep file and line tables instead of full debug info (panic backtraces are unchanged)
- A sleeping browser pane's wake estimate now uses how long its site usually takes to load, when the pane has no load time of its own.
- Under memory pressure the biggest hidden browser pages now go to sleep first, and a sleeping pane's card says how much memory it freed.
- The Codex review check passes a head on Codex's usage-limit notice even when that head was asked for twice
- Memory → Global lists the entries that were removed, with who removed each and when, and a Restore puts one back
- History compression no longer fails when two AgentMux instances compress the same history store at once: a busy store ends the pass and the next one carries on, and each frame leaves the lock free for the other instance.
- An agent can write only its own transcript and session state over the WebSocket; other connections must be the AgentMux window

## 0.60.0 — 2026-10-24

- Scheduled cron jobs: a fire that reaches no agent is recorded as a miss (Swarm shows "missed N · agent not running") instead of counting as a fire, and an agent can pause or delete only its own jobs or ones aimed at it
- Browser panes: card, bank and ID numbers and one-time codes a page shows or a field holds are hidden from agents in snapshots, finds, read-backs and the Log
- Scheduled jobs keep a run history: every cron fire and Drone run is recorded with its outcome and cost, a fire to a stopped agent is recorded as missed instead of counted, and agents can see history, run a job now and report how a run went with the Schedule tool.
- A new Kanban task can start as a spec: Spec first (on by default) files a spec and a build that starts after it; when the spec is done the build's agent is told it can start, the build's card links the spec's document, and cancelling a spec cancels or holds its build.
- The notification for a shutdown you can stop now says what will happen ("Closing QTimer in 15 s"), has a Keep running button that cancels it, and counts down on Windows with a progress bar.
- The Swarm says why a quiet agent is quiet: an agent out of quota shows 'Out of quota · until Sun 7 PM' (the reset time) and one whose sign-in was refused shows 'Signed out', in place of an idle chip, with the same words on its status line; and an agent mid-turn on a long tool call shows 'Running <command> · 12 min' on its row.
- Agents can read how full their own context is (Agents context) and compact themselves when their turn ends (Agents compact, with what to keep). At the end of a turn with a large context, AgentMux suggests it once (Settings > Advanced > Suggest compacting).
- When agents on one account run out of quota or need a sign-in, the Kanban and Swarm show one strip for the account, with a move to another signed-in account; a weekly limit or sign-in problem raises one notification per account instead of one per agent, and a session limit raises none.
- feat(presence): Presence who shows which agent holds the build slot, since when, and what it runs
- The mouse side buttons (Back and Forward) walk the pane selection history over the app's own UI on Linux and macOS: the action ran on a mouse release that Chromium drops after a cancelled pointer press, so it never fired.
- On Linux and macOS, when AgentMux's background service is killed by a signal, the launcher log now names the signal (for example SIGKILL) instead of reporting "code 1".
- Swarm shows each agent's seat as a badge and can group agents by lead; a Kanban card's owner shows its seat on hover, and the board can show only the tasks of agents that report to the operator or to one lead
- On Linux and macOS, each agent CLI now runs in its own process group: closing an agent ends the MCP servers it started, a signal sent to an agent's group can no longer stop AgentMux's background service, and if that service dies the launcher still ends the agents it left running.
- feat(swarm): the Swarm row of the agent holding the build slot says so, with how long and what it runs
- Agents can start a fresh session at a task boundary (Agents fresh, with a handoff): they keep their pane, memory, workspace and tasks, the old session stays in their history, and the handoff is the new session's first message. When a turn finishes a task with a large context, AgentMux suggests it.
- Agents running directly on the computer are now called Native, and agents running in Docker are called Container, in the agent picker, create form, badges and Global Memory
- A task held by an agent that is out of quota or signed out now shows why in Needs you ("out of quota until Sun 7:00 PM", "needs sign-in"), and you can take the task back from its holder or give it to someone else from the task's drawer. A task nobody in particular owns is let go after the holder has been stuck for 30 minutes.
- Warden has a Jobs section: every scheduled job with its next run, last outcome, recent runs and spend; a job's runs on click; Run now, Pause, Resume and Delete; and Pause all, which skips every scheduled fire until the operator resumes them
- A scheduled run delivered to an agent in another channel is now followed by that channel's AgentMux, so its history shows how it ended, its cost, tokens and steps, instead of closing at once with the cost unknown.
- Scheduled jobs read the day of the week as standard cron does: 0 and 7 are Sunday, 1 is Monday, and 1-5 is Monday to Friday. A job saved with a numeric day of the week now fires on the day it names, one day later than before (it ran a day early), and an expression using 0 for Sunday is no longer refused
- A failing job now opens one Kanban task for its owner, tells its owning leader and you once, adds later failures to that task, and notes when the job recovers
- On Linux and macOS, the mouse side buttons over a browser pane now step the window's selection history (Ctrl steps the page's own history), as on Windows, instead of sending the page back.
- A message to an agent whose account is out of quota is now held and delivered when it can work again (answered "HELD for X (usage_limit, until …)"), instead of being lost in a turn that fails at once; where it can't be held it is refused with the reason, and a Swarm broadcast says so in its result.
- Signing in again to the same account, or a passing validate of it, now ends its agents' "signed out" state right away instead of waiting for their next turn
- fix(build-slot): an isolated AgentMux (AGENTMUX_HOME_OVERRIDE) no longer installs the shims into the real home
- ci(codex-gate): the pending Codex review status says how long Codex has not answered and to comment @muxreview codex re-review
- A tab dragged over another pane's tab bar now blinks twice as fast and twice as often (two 200 ms blinks, within the three-flashes-a-second limit, then holds), and clicking a tab on a collapsed pane expands that pane.

## 0.59.41 — 2026-10-24

- Settings › Agents finds forks with an outdated id again: agents made from a template were taken for forks whose parent is missing, so the update offered nothing (Loap #2, Loap #3 and Naki #2 get loap-2, loap-3 and naki-2)
- Settings › Agents no longer refuses to update agent ids because of a stale srv.lock: a lock whose process id now belongs to another program isn't taken for an older AgentMux running
- A Kanban task addressed to an agent by the form of its name agents sign with ("Loap-3" for "Loap #3"), or to an agent running in another AgentMux on the same computer, now reaches that agent; filing a task for a name no agent has is refused instead of creating a task nobody can take.
- A floating pane's resize edges are easier to grab: the band is 12 px on the sides and bottom (8 px before), the corners are larger squares, and the resize cursor shows even over a button in the band.
- A message sent to an agent by the form of its name agents sign with ("Loap-3" for "Loap #3") from another AgentMux on the same computer is now delivered there directly, instead of going through the cloud relay.
- The host log no longer fills with window drag regions: they were logged in full twice a second, 97% of the log (about 95 MB in four hours); now a count at debug level
- An agent that stops another agent now closes its tab, the same as closing it yourself: Stop agents ends the agent and removes only its tab, after the same 15-second window. Stop pane no longer closes a pane that holds an agent. The reason an agent gives for stopping another is cleaned before you see it, and left out of the notification.
- A new agent never gets a slug another agent already holds in any channel or version on this computer, and Settings lists agents that already share one with a proposed new id
- The Swarm lists working agents first, newest to start working on top, and the rest by most recent activity. It never moves under your pointer or while focus is in a row: a change waits until you let go, then rows slide into place.
- Agents can have a seat (role, lead and area), set by the operator; MuxAPI's Agents list and the LAN agent list show each agent's seat
- chore(build-slot): task, npm, npx and docker builds wait for the host build slot like cargo does
- When the person takes over a browser pane an agent opened, the agent's next refusal now says so and how long ago, instead of a generic message that also fits a restart, and AgentMux logs why the agent lost the pane.
- Warden ▸ History ▸ Storage can give back the disk space pane-history compression freed: one click, and the shared store is rewritten at the next start (about 12 GB on a store compressed to a quarter of its size); after that it gives freed space back by itself
- An agent whose account is out of quota or whose sign-in was refused now reports the state limited or signed_out (with when the limit resets, when the provider says) in Agents conversations and workers, and the Supervisor pauses it instead of asking its judge. The monthly spend limit is now recognized as a usage limit.
- Set an agent's seat (role, qualifier, lead, area) from its Stash drawer's new Seat tab or My Agents' "Seat…", import a roster of seats, and see each agent's seat on its My Agents tile and in its pane tab's tooltip.
- fix(agents): ACP and MSP agents get the tool dirs first on PATH, so the build-slot shims reach them
- The Kanban's columns follow a feature from request to shipped: Backlog, In Research, Spec'd, In progress, Needs you, Review (the PR in review), Merged and Released. A build shows its spec's state, a spec shows the build it unlocks, and AgentMux notices when a task's PR merges and when a release ships it.
- Window settings and the startup settings.json now use the same file srv reads: an AGENTMUX_HOME_OVERRIDE instance no longer reads the real home's settings, and on stable the file the app creates is the one that takes effect.
- A floating pane keeps its resize edge where its content has buttons at the window's edge, such as a floating Hangar's Places list; only the pane header's buttons win over the edge.
- Each Kanban column has its own colour, each card its agent's colour on its left edge, and in a narrow Warden the board is one list with one scrollbar, Needs you first, Merged and Released folded.
- feat(build-slot): the lock records each run's wait and hold, and 'build-slot.sh history' summarises them
- Claude agents now compact their context at 600K tokens instead of near a full 1M window, set by the new Settings > Advanced > Compact agents at (agent:compactat; 0 keeps Claude Code's own). AgentMux writes it into each Claude config it prepares and leaves a value a person set alone.
- On Linux, a floating pane opened while no pre-warmed window was ready now appears; before, it loaded but was never shown.

## 0.59.40 — 2026-10-23

- The Vault imports a password-protected Bitwarden export, asking for the password it was protected with
- Browser: a browser pane forgets the element references from before its page was closed, so a click or a Vault fill asked for before the pane went to sleep can't land on a different element of the reloaded page.
- Codex agents get the composer's Mode · Model · Effort panel and Compact. Effort lists each model's own levels from the account (low to ultra) and applies on the next turn. Mode is Codex's sandbox: Full access, Workspace write (not on Windows, where Codex can't yet write in a sandbox) or Read only. Compact shrinks the conversation through a short-lived Codex App Server.
- Warden > History > Storage says how compressed the shared pane history is, and what compression is waiting for
- Settings › Agents can update forks whose agent id an older build chained (loap-loap-2 becomes loap-2): it shows the plan first, stops running panes through the usual override, backs everything up, and can undo the update. The old id keeps receiving messages and review notices for 30 days. A one-time notice points there when such agents exist.
- A new Editor, Hangar, Tower or other lazily loaded pane no longer flashes black while it opens: the pane shows its surface while its code loads, and opens at once after the first
- The Message tool's description now says a message for a known agent that isn't running is held before the cloud relay is tried; old jekt design documents and code comments now point to the jekt protocol specification and no longer contradict the code
- A signed message between agents proves its sender for one delivery: delivering the same signed message again counts as a failed check, and the reply line of a received message now names the Message tool
- Every route that delivers a message between agents treats transcript requests the same way, and a message-bus sender's own copy of a message shows the trust its recipient sees.
- A jekt sent over the cloud relay carries the tier its sender declared (info, coord or sensitive), and the receiving computer shows it with that tier, as it does for a jekt sent on the same computer or network.
- In a new agent pane, the harnesses whose CLI is installed are listed first
- Renaming an agent updates its pane title even if one was set earlier, records a fork's old name like any other, and tells the running agent its new name
- Codex agent panes show how full their context is, read from Codex's own record of its last model call
- An upgrade comes back with the windows, tabs and panes it quit with: it no longer starts from the channel's pre-versioning data
- A turn that failed because the model API couldn't be reached is retried once by itself when the API is back, with its images and files, if no tool ran in it and you haven't typed in that pane since; otherwise it's offered with a Retry. Turn it off in Settings › Advanced (Retry after the API is back).
- A message addressed to the name an agent had before you renamed it still reaches that agent, and the old name stops being held as its current one
- The ☰ menu no longer lists Settings, Connectors, Memory and Toolchain (open them from the widget bar, the palette or Ctrl+,), and a fresh widget bar pins Agent, Swarm, Memory, Connectors, Hangar, Browser, Settings and Help; Kanban, Terminal, Editor, Messengers and Sysinfo move to its + menu
- Your windows now belong to a named workspace, Default Workspace, which AgentMux saves about a second after every change; its name heads the window list in the version panel, and double-click or F2 renames it.
- Closing a window keeps it in your workspace: the version panel lists it greyed with when it closed, a Reopen button that brings it back where it was with the same panes and agents, and Remove from workspace on a right-click; an open window's row has a delete button. Closed windows stay closed across restarts and upgrades, with no limit on how many are kept.
- Several workspaces: ☰ → Workspaces makes a new one, opens another (the open one closes, keeping its windows, and comes back as it was), renames, deletes, exports to a file and imports one, an older layout file included. Save layout, Open layout and Restore layout from another build leave the menu.
- Updated DOMPurify, which Mermaid diagrams use to sanitize their output, from 3.4.16 to 3.4.17, which hardens several sanitizer edge cases.
- The command palette can delete a workspace (Delete Workspace…), and with "Keep running in the tray" on, opening AgentMux again from the tray after closing its last window brings that window back with its panes instead of an empty default window.
- AgentMux now ships CEF 154 r4 on Windows, macOS and Linux. It lets a sleeping browser pane keep its page state, and makes freezing hidden panes safe.

## 0.59.39 — 2026-10-22

- A new Desktop tool lets an agent look at and control a native Windows app, such as Notepad: off until you turn it on in Settings (desktop:enabled), asks you before each app, shows Driving with a Stop button in the agent's pane, refuses browsers and password managers, and logs every action
- Browser panes out of sight for 30 minutes now hibernate to free their memory (often 100–200 MB each), and wake with a short 'Restoring…' note when you come back; panes in hidden tabs start asleep at launch. Panes an agent is using, playing or capturing media, with something typed into them, or on a local dev server stay awake. Settings → Browser turns it off or changes the delay.
- fix(release): a slow macOS build no longer hangs on a locked signing keychain, fails after 150 min instead of 6 hours, and a cancelled macOS build holds the release instead of publishing without macOS
- Warden has an Ambient section showing how AgentMux's own model calls (session titles, names, prompt suggestions, narration) are doing, one row per purpose; it replaces the Swarm's Stats panel
- An agent whose saved transcript lost its last block (after a store repair) opens with its history instead of an empty pane, and a history that can't be loaded now says so
- Dragging a minimized pane between two panes shows its drop outline on the seam between them, half over each, instead of over the pane it is placed against
- The Kanban's backlog reminder (the [AgentMux] note an idle agent gets about the tasks waiting in its backlog) is now off by default. Turn it on with "Remind idle agents of their backlog" in Settings › Advanced, or the Reminders switch in the Kanban's toolbar (setting kanban:reminders).
- Codex agents start again on a ChatGPT account. AgentMux offered only Codex models OpenAI has retired (gpt-5.5 and older), so every turn failed with "model is not supported when using Codex with a ChatGPT account". The model menu and /model now list the models your Codex account offers, and a new pane starts on the first of them; a pane left on a retired model moves to it. A working Codex sign-in also no longer shows as needing reconnection, and stays in the Bind and Switch to menus.
- The shared transcript store can hold compressed frames, including frames that store the streaming reply deltas once per block: every read and write path understands them. Nothing creates one yet; compression comes in a later release, off until you turn it on
- An agent now has one id everywhere: AgentMux reads it from the shared agent definition, a respawn takes it from there instead of an old saved launch environment, and deleting an agent removes its signing keys under every id it ever had.
- Agents can put Kanban tasks on hold and take them off hold themselves (Tasks hold and unhold), pause a task they are working on without using up an attempt, and claim one task by its number
- A renamed agent's old id still reaches it: messages, tasks, schedules and review notices sent to the old id are delivered, while nothing can sign as it or take it for a new agent.
- New setting agent:transcriptframes (off by default) compresses the finished parts of agent transcripts in the shared transcript store, about 6x smaller, with nothing a reader sees changing; it waits while an older AgentMux build that can't read compressed history is running
- Warden → History has a Typed view: pick an agent to see everything you typed to it, newest first, search it, and forget one entry or all of them (each asks twice)
- Agent pane: a tool that finishes, or a jekt that arrives, while you are away from the pane no longer comes back collapsed if it is on screen when you return
- Tower, Toolchain and Settings zoom with the shared pane zoom: Ctrl/Cmd + - 0, Ctrl+scroll, Ctrl+Shift+scroll and Reset zoom on all panes
- Drone zooms with the shared pane zoom: its bar, controls and run panel scale, the graph keeps its own zoom, and Ctrl+scroll over the canvas zooms the pane

## 0.59.38 — 2026-10-21

- Each window starts with a smaller frontend: Settings, Vault, Warden, Toolchain, Tower, Drone, Connectors, Memory, the Editor (with CodeMirror), Hangar, Browser and Swarm load with their first pane, about 140 ms less work per window start.
- Widgets: a pane a widget opens gets only the meta it may set (its own, a section, or a browser address); anything else is dropped
- The Vault says, in its own words, when macOS won't let this AgentMux build read the Vault key, instead of advising to save it again
- Agents can run a command with a Vault entry and get its output back, cleaned of the value (Terminal run with secrets, without background)
- Panes with sections (Warden, Vault, Connectors, Memory, Settings) now declare them; a widget-bar entry can name a section with "section", and Settings ▸ Widgets flags one the pane doesn't have
- Swarm shows how long ago each agent last produced output ("3m ago", "just now") beside its name, with the exact time on hover
- The Vault moved into Warden: it is Warden's Vault section, opened from the same Vault button; saved Vault panes, pins and layouts follow it there
- tests: the CLI-lookup test compares folders by their canonical path, so Windows' short temp path (C:\Users\RUNNER~1) no longer fails the nightly
- A pane's header menu can pin the section it shows to the widget bar, like Kanban: Warden's LAN, the Vault's Cards, Memory's Skills
- Code blocks in agent replies and markdown previews are coloured by shiki, like tool blocks: the same colours everywhere, with a light version in light themes. highlight.js is gone from every window's startup.
- Six small frontend libraries are gone (tailwind-merge, rxjs, debug, colord, sprintf-js, base64-js) and the drag preview's image library loads on first use: a smaller startup bundle and fewer packages to keep current.
- The Vault no longer re-reads its entries while it is hidden or closed, so an agent request can't make the OS ask for the Vault key
- docs(analysis): the 2026-10-20 dead-code and tree-shaking audit, and the RCA of a slow manual compaction after a model switch
- Kanban: Backlog cards no longer draw over each other when the Backlog is longer than its column; it scrolls instead.
- Tower has a Panes view: each window, its tabs and panes with what they cost. Agents and terminals show their processes, browser panes every renderer their page runs in (cross-site frames included, a shared one counted once), sleeping panes say so, and the window's own renderer carries the panes drawn in it.
- The last OverlayScrollbars use (a question dialog's text) now scrolls with a native scrollbar like everything else, and the library is gone from every window's startup (about 42 KB).
- The Vault's KeePass import tells a wrong password from a layout it can't read, and keeps a Bitwarden CSV secure note
- Agent History's header now says when the rows on screen were received (for example "Oct 14, 3:39 PM – Oct 15, 9:58 PM") next to the transcript line numbers
- Warden shows only the selected section again; every section was drawn at once, one under another, until a Connectors or Memory pane had been opened
- The Vault opens a KeePass database that needs a key file (alone or with its password), chosen in AgentMux's own file window
- Fixed: under AGENTMUX_HOME_OVERRIDE (the memory lab, tests), a fresh install never started because the launcher's data-update step migrated a different folder than srv opens; srv's own log under an override also went to the real home.
- The Vault exports to a KeePass database (.kdbx) you can open in KeePassXC, KeePassDX or Strongbox, as well as its own .vault file
- Browser panes on a tab you aren't looking at are now marked hidden to the page, so they stop animating and their timers slow down like a background Chrome tab (needs the next CEF build)
- Vault: Reveal and Copy now work on macOS, confirmed with Touch ID or your Mac's password, and a copied secret is kept out of clipboard history apps. On Linux they stay off, with a clear reason.
- Warden loads each section the first time you open it, and Host, LAN and Audit refresh only while shown, so opening Kanban or the Vault no longer starts every section's polling
- The widget-bar Kanban button shows how many tasks need you, the same count as the Warden tab title
- Vault: export everything as an unencrypted CSV (Bitwarden's layout, which most managers import) or JSON, for taking your secrets to another manager. You choose where it is saved, type a word to confirm, and Windows Hello or Touch ID confirms it is you; AgentMux can import the JSON back.
- A Google account connected with your own OAuth client now stays connected: AgentMux asks Google for offline access and refreshes the token itself (marking the account as needing a reconnect when Google drops the grant), records the account's email and the permissions Google granted, can add permissions to an account already connected, revokes the grant at Google when you remove the account, and remembers your OAuth client so you enter it once. An OAuth-connected GitHub account now gives agents its token instead of the stored JSON.
- Vault: every import reader is now tested against thousands of deliberately damaged files in each run, to make sure a crafted export can't crash or hang AgentMux.
- Vault: the Kept by AgentMux section now lists the sign-ins browser panes save for sites that ask for a user name and password (site and masked user name, never the password).
- Connecting Google in Connectors → Accounts reuses your saved OAuth client (or asks for it once, with the Google Cloud steps), and the account's card shows its email, which client it uses, Connected / Reconnect needed / Blocked by your organization, which permissions weren't granted, and a Reconnect button; removing it signs out of Google first and, if that fails, offers Try again or Remove anyway.

## 0.59.37 — 2026-10-21

- The mouse side buttons walk back and forward through the panes you selected, across tabs, with the caret following; Ctrl plus a side button is page back and forward over a browser pane
- Panes' status colours (warnings, errors, success dots, banners in Identity, Drone, Warden, Browser, Bundle import, Agent and others) now come from the theme, so they read on the light themes too.
- Agents can fill a web form field from a Vault entry by name (an SSN, a card number, an API key): you're asked the first time on each site, 'Always on this site' is remembered per entry, and the agent never sees the value; passwords are never filled
- Agents can ask you to type a value that isn't in the Vault into a web form field (Browser request_value): you type it in AgentMux's own prompt, the agent never sees it, and you can choose to keep it in the Vault
- Restore on a maximized pane that had been minimized now shows it expanded in its place, instead of putting it back as a minimized chip; Minimize still minimizes it
- The Vault imports from LastPass, 1Password, Bitwarden, the browsers' password exports (Chrome, Edge, Brave, Firefox, Safari, Apple Passwords), .env files and any CSV, with a preview first, and offers to delete the plaintext file afterwards
- Cloud messages (review and CI notices, messages from other installs) reach every running agent again after a MuxBus sign-in, including forked agents whose pane is known by both its name and its stored id
- The status bar says Offline when AgentMux can't reach the Anthropic API or MuxBus, naming each service and since when, and clears it by itself when they answer again.
- A new version's first start shows its data steps on the splash (copying from the previous version, snapshot, backup), copies objects.db once instead of three times, and agentmux-srv migrate --prepare runs the whole upgrade step
- Developer tooling: scripts/net-fault, a local proxy that makes the network refuse, blackhole, fail DNS or flap on command, with a checklist for testing how AgentMux behaves offline
- Migrations no longer run inside srv's startup: when a new version's data needs updating, the launcher runs it as one step ("Updating data") on the splash, then starts srv; a normal start skips the copy, snapshot and migration lock entirely
- A pane whose turn ends with "Unable to connect to API (ConnectionRefused)" now reports a network error and offers Retry, instead of an unknown failure.
- The Swarm shows the Kanban task each agent is on and opens it there; Codex's plans show as the agent's checklist, like Claude's
- A Microsoft Store install's version panel now says "Update in the Store" and opens AgentMux's Store page, instead of sending you to the GitHub release page, and notes that the Store may not have the new version yet
- Closing the only pane that shows content, when the rest are minimized, now restores the nearest minimized pane instead of leaving the tab with only header chips
- A minimized pane can now be dragged and dropped like any pane: it stays minimized where it lands, swaps with a pane it is dropped on, and is dragged as itself instead of as a full-size picture of the pane
- AgentMux's backend starts about 120 ms faster on machines with many channels: the check for older per-channel account data no longer compares every pair of channel files
- Answering No to the restart question puts the version panel back to "ready" at once, so the upgrade can be started again, instead of showing "Restarting" for three minutes
- feat(update): macOS installs download, verify and install a newer release themselves (Upgrade & restart replaces AgentMux.app from the release's .dmg)
- The Kanban closes a task in Review when its PR merges, and links a task to the PR its agent opened without being told; turn the closing off with kanban:closeonmerge.
- Dragging a minimized pane shows a drop highlight the size of the minimized pane, and moving one minimized pane out of a column of two no longer opens the other one
- The main window appears about 1.7 s sooner at startup: it is shown cloaked while its first frame paints instead of hidden, which Chromium throttled.
- Kanban tasks can start after others: a task waiting on an unfinished one stays in the Backlog until it's done (set it in New task, the task's drawer, or Tasks enqueue's after).
- The Kanban can show one lane per repository (the Lanes switch), and Review's count turns amber past an optional limit set with kanban:reviewlimit.
- Widgets can read the Kanban with the new tasks:read permission: am.tasks.list() gives each task's number, title, state, agent, repository, PR and checklist progress.
- srv's boot timing line shows each store open, and srv no longer reopens every store at startup to count pending migrations when the launcher has already checked.
- The version panel no longer shows a Migrations row or a Run migrations button, and the backend status no longer shows pending migrations: AgentMux updates its data before it starts.
- The Vault imports a KeePass database (.kdbx) with its master password, from KeePass, KeePassXC, KeePassDX and others
- Agents can run a background command with a Vault entry in its environment (Terminal run with secrets): you approve the command first, and the output is cleaned of the value
- Each window starts with a 6.6% smaller frontend bundle: the background-image parser, Sysinfo's chart library, the pairing QR code and the source-map reader load when first used.
- fix(panes): a tab dragged over another pane's tab bar flashes once and then keeps the bar in the negative until the drag ends, instead of settling back to normal
- Updated the frontend build tool Vite to 6.4.5, which includes fixes to its dev server's file access checks.
- Warden's Audit section shows what agents did with your Vault secrets and where each may use one without asking, with a way to stop it
- fix(macos): packaging fails unless srv is signed as ai.agentmux.srv by the signing team, so a release can't make every keychain item ask again
- fix(agents): the build slot no longer cancels a wait started by cmd.exe, PowerShell or task.exe, which made a cargo that had to wait for the slot exit 129 without running
- fix(macos): AgentMux no longer shows the keychain's consent dialog on its own; a MuxBus sign-in saved by v0.59.15 or older asks you to sign in again instead, and saving replaces old entries so later upgrades never ask
- The Vault imports a 1Password export (.1pux), with logins, cards, bank accounts, ID numbers, API credentials and notes
- When the model API can't be reached, what you type into an agent pane is held, with Send now and Cancel, and sent by itself once the API answers again

## 0.59.36 — 2026-10-20

- Agent History can open an agent's archived conversations, jump to any session or date and page forward from there, and shows how many sessions the conversation holds
- Agents in browser panes can fill address, city, ZIP and email fields that a site marks autocomplete=new-password to stop autofill, and can tick checkboxes a site hides behind a styled label; a field AgentMux still won't let an agent fill says why
- The nightly performance check opens a perf-regression issue when a change is confirmed by an extra A/B pair, comments on later flagged nights and closes it when a night is clean
- The nightly performance check keeps a history of every night's medians on a perf-data branch, draws the last 30 nights as charts in its summary and reports a slow drift once
- A new Vault pane keeps your secrets (ID numbers, cards and bank accounts, API keys, logins and notes) encrypted on this computer; agents can list entries by name and ask you for a new one, but never see a value
- An agent pane's background history fill no longer holds the tool results it would unload in the next pass: they arrive unloaded.
- Agent History reads a whole conversation: older pages keep loading as you scroll up (or with Show older), a short page fills the pane, and hover panels no longer get stuck on screen
- An idle srv uses about 90% less CPU: it no longer reads the process table when no pane is open, and its presence publisher no longer spins while publishing is off
- SQLite is upgraded from 3.45.0 to 3.51.3, which fixes a bug that could silently corrupt a database file shared by several AgentMux instances (the shared transcript store)
- An update that can't be moved into place beside the running AgentMux is retried for a few seconds, and otherwise unpacks into the channel's own updates folder instead of inside the old version's data
- Swarm and the reveal path now keep a short trace of selections, list rebuilds and clicks that never arrive, to find why a click on an agent sometimes does nothing
- Show folder in the update panel and the widgets settings opens the folder again, and says why when it can't.
- Agent History opens a conversation even when a piece of its stored transcript is damaged: the damaged 64 KB reads as blank instead of failing the whole read
- The Toolchain pane now follows the theme: it paints the theme's surface, its status pills use the theme's success and warning washes with readable text on every theme, greys and faded text became theme tokens, and text sizes and spacing come from the shared scales. Its copy-details and install buttons use the shared buttons.
- fix(tearoff): dragging a pane with several tabs out of the window tears off the whole pane, and redocking a floating pane puts all its tabs back
- A quit and relaunch (an upgrade's included) keeps each window's theme and opacity, and the log says how many windows came back.
- Removed the old agent launch dialog and the add-account and new-bundle dialogs it opened, which nothing in the app could open since the new-agent panel replaced them. When a provider sign-in can't open a terminal, the error now says to click Log in again instead of pointing at a Connect button that no longer exists.
- fix(srv): a corrupt zone in the shared transcript store is an incident, not a WARN: appends to it stop and its readers use the pane's own copy, the user and the agent are told once
- The Vault says up front what may ask you and when (the keychain on macOS, a locked keyring on Linux, nothing on Windows), and never asks for administrator rights
- Clicking an agent in Swarm no longer needs a second click when the list updates under the pointer: a mouse press selects the agent at once, rows are updated in place, and Enter or Space selects the focused row
- The shared transcript store is checkpointed only when frames are waiting in its write-ahead log, its log file is capped at 64 MB, and one instance trims it every half hour; an idle store no longer runs four checkpoints a second
- feat(agents): an agent's cargo waits for the host-wide build slot, so only one heavy build or test runs at a time
- A shared Pill component (neutral, ok, warn, error and accent tones) joins the UI kit, with its text readable on every theme; the Toolchain pane's status chips use it.
- fix(srv): the notice for a damaged transcript zone shows in every open window when it is recorded, not at the next window start
- The shared transcript store is stamped so that earlier AgentMux builds, which still carry the old SQLite, can no longer open it; they keep working from their own copy of each transcript
- fix(srv): resume, the agent's segment log, continuity state, archives and the snapshot mirror treat a corrupt shared transcript zone like the transcript path does: they stop using it and fall back to the channel's own copy
- Running a drone no longer fails with a foreign key error: drone runs are kept per version while drone definitions live in the shared store, and deleting a drone removes its runs
- An agent pane now says when Claude is retrying an API request it couldn't make (for example with the network down), counts down to the next attempt and offers Stop; a turn that ends with "connection refused" is treated as a network error you can retry.
- The backup taken before migrations no longer misses recent changes: it copies each database through SQLite instead of copying the file, and also covers identity-store.db
- After the app window restarts, the splash shows its startup steps again instead of an empty list
- Storage usage counts each channel's data again, History finds conversations from older per-channel accounts, and session archives go to ~/.agentmux/archives as documented
- sagas.db no longer grows forever: sagas that finished cleanly over 30 days ago are pruned after startup
- Losing the internet no longer makes AgentMux think its MuxBus sign-in needs renewing: it keeps retrying until the network is back, and Sign out asks before deleting the sign-in while MuxBus can't be reached.
- Internal: srv's ready, migrating and event lines are formatted and parsed in one place (agentmux-common's srv_stderr) instead of three
- docs(ci): the merge-queue and fast-gates spec is marked implemented, with the PR that shipped each phase
- The startup splash no longer freezes between steps: a row such as "Connecting the window" or "Loading the interface" counts up until the next step starts, and shows how long that took
- The Vault can show or copy an entry's value after Windows Hello confirms it's you; a copied value clears from the clipboard after 30 seconds and stays out of Windows' clipboard history
- Forking an older session of an agent now opens the fork with that conversation's history up to where the session ended, instead of an empty pane
- Editor: code is coloured for light themes too (its syntax colours follow the theme), its banners and status dots use theme colours, and a new CI check stops colour literals from growing in stylesheets.
- AgentMux's own informational notes to agents (MuxBus paused/resumed, upgraded, background work stopped, damaged transcript copy, overlap) no longer start a turn: they wait and go with the agent's next message, and a MuxBus pause that ends before then arrives as one note.
- Toolchain pane: tools are cards in groups with a status dot, like the MCP and Remotes panes, with a filter box, details that open under a card (path, install command, install it for me), a port field for external widgets, and a busy Refresh button.
- fix(srv): the memory record, the bundle sidecar and Global Memory's record treat a corrupt zone of the shared store as an incident and stop using it
- The Vault can export to a password-protected .vault file (an age file you can also open with the age tool) and import from one, with a preview, a choice for duplicates, and all-or-nothing writes
- When a build has no layout of its own to restore, it offers the layout another build (an older version or another local build) saved, and Layouts → Restore layout from another build… lists them.
- fix(srv): the Agent History list, its size indicator and the agent record leave a corrupt zone of the shared store out instead of failing for every agent
- Agents keep a Kanban of their work: the Tasks tool files the operator's requests in an agent's own backlog, gives tasks numbers, and lets an agent post progress, ask the operator, and hand work in for review; a finished task names the next one, and an idle agent is reminded of what is waiting
- Warden has a Kanban section, pinned on the widget bar: every task agents are on or have waiting, grouped by agent, with what needs you, what waits for your review, and a history per task; start, answer, accept or send back from there

## 0.59.35 — 2026-10-19

- The memory lab reports CPU seconds per process group and round time next to memory, compares several runs per side, and checks that a swapped srv comes from the portable's commit
- The memory lab always builds the current memtree and refuses one that reports no CPU time
- Linux: srv uses about 17% less CPU under agent load, because its process listings no longer read every thread of every process
- The memory lab waits up to 90 seconds for a page command (12 agents on a slower machine exceeded 10), records the slowest one, and says when the ws package is missing
- The memory lab on Linux no longer counts the agents' CLI processes as the app, and groups Chromium's GPU and helper processes like on Windows
- The memory lab names the command in a timeout failure and records every page command that took 5 seconds or more
- The memory lab records the longest hold of srv's transcript store connection per run and shows it in compare
- The memory lab records how many bytes srv and the other process groups wrote during the workload, and compares them
- srv: a stalled disk no longer freezes the rest of srv: store calls waiting for the transcript database connection no longer hold a worker thread
- Hidden pre-warmed windows no longer animate their loading splash, which kept the GPU process busy (about 6–15% of a CPU core) while the app sat idle
- The memory lab records the page's main-thread long tasks and every send's timing, to tell a busy window from a waiting srv
- The nightly memory soak runs after the nightly build has finished, so it measures that morning's build
- On Linux the lab counts the bytes srv passed to write calls (wchar), the same quantity as on Windows, instead of the bytes that reached the block layer
- The memory lab also records how many of the bytes written reached storage (Linux and macOS), next to the bytes passed to write calls
- The memory lab can run a background disk writer on the same volume while the agents work, to reproduce the store stalls an idle disk never shows
- The Maintenance panel no longer has a Vacuum row (its Run button did nothing, the saga log it cleaned is now in memory), and the "checked …" line beside Check for update wraps instead of being cut off.
- Browser pane: in a thin pane the nav bar puts Bookmarks next to Profile, with a line between its two rows. Its menus open from their button's side and stay inside the pane (leftward ones flush with the pane's right edge), the profile icon lines up with its name, and a browser pane can't be dragged narrower than 250px.
- A Low disk space warning now appears in the status bar's backend panel when the drive holding AgentMux's data runs low; on a nearly full drive AgentMux can pause for seconds at a time
- The memory lab splits each send into time before the page ran it, in the page and after, and records the page's timer lag
- Opening an agent can show its latest messages from one small read and let you send at once, loading the rest of the history in the background; it takes effect once the server supports it
- The memory lab records what the page's websocket receives, to tell an answer stuck behind other messages from a page that is not reading
- The memory lab passes --env NAME=value settings to the instance it starts and records what the instance was given
- The memory soak job can run the lab several times in a row with a chosen size and prints the spread between the runs
- The memory lab stamps when each send's answer reaches the page's code and how long the page spends handling websocket messages
- The performance lab can count how many agent panes each frame's stream flush covered; nothing changes in the app unless the lab turns it on
- srv: a new agent:open_tail command returns an agent transcript's newest lines and where they sit from one read that never takes the store's write lock; the pane starts using it in a follow-up
- An interleaved A/B helper for the memory lab runs two builds, srv binaries or settings alternately with the same flags and compares them
- The memory lab's comparison flags srv bytes written at +3%, CPU at +10% or +20%, can read its margins from a file and writes the measures a nightly history line needs
- The memory lab reports what fills the page's slow frames: script or rendering, which script forces layout, and the websocket handler's time by message size
- The nightly performance check compares the latest nightly build with the previous one on the memory lab and prints what moved and what was merged between them (report only)
- srv writes about 46% fewer bytes while agents run and uses about 30% less CPU: the receive-time record next to each transcript line is now written at most once a second, so a replayed line's fallback time can be up to a second early
- Agent panes no longer pile up rendered tool output while the window is minimized (or covered, where the platform reports it); the extra memory they held is released as it would be for a hidden tab
- The memory lab can measure how long opening an agent takes, from the request to the first screen, for ordinary and very long conversations (--open-agents, --heavy-turns)
- srv: the ambient digest (titles, summaries, next-prompt suggestions, supervisor and worker notes), the activity watcher, muxspect and the agent progress feed read a defined agent's transcript from the agent's own zone through the reader pool; no visible change yet
- A minimized window no longer accumulates tab-flash animations, which held hundreds of MB while the window stayed minimized
- The memory lab no longer loses an agent open whose block id is all digits
- The memory lab can give the instance an app setting (--setting NAME=value, and --a-setting/--b-setting in an A/B) and records it
- srv: a new setting, agent:transcriptsinglecopy (off by default), writes a defined agent's transcript to the agent's own zone only instead of also to the block's store, halving what is written to disk while agents run
- The agent open log line now says when the first-screen read returned and when the pane fell back to the usual open, and why
- Unloading tool results from an open pane no longer forces a layout for every open tool body: their heights are read together first (about 175 ms off opening an agent)
- The memory lab has a Web Worker probe (--ws-worker) that tells whether a slow answer waited in srv or in the page, and reports the page's slow frames while agents are opened
- The memory lab records the heavy turns' write volume (heavyIo) and can check that every agent's transcript is intact after the agents are reopened (--verify-transcripts)
- Pane pills in a hidden window tab no longer start an activity flash that nobody can see
- The Swarm no longer rebuilds its agent rows for a status or progress update that changed nothing
- Agent panes in a hidden window tab no longer keep scrolling themselves to the bottom frame by frame while nobody can see them

## 0.59.34 — 2026-10-18

- Browser: wait finds text inside iframes, an approved click says the user approved it and after how long, and date, time, month and week fields fill from a date like "October 15, 2026"
- Ctrl+R in an agent's composer searches what you typed to that agent, and can forget an entry or clear the history
- Swarm broadcasts you send are kept in each recipient agent's input history, and agent:inputhistory:max sets how many messages each agent keeps (0 keeps none)
- The nightly memory soak finds the extracted portable wherever the archive puts it
- An agent's input history starts full: the first time its composer opens, what you typed in its past conversations is added (only your own messages, never jekts or notes)
- Warden has a History section: every agent's kept history, forks under their parent and deleted agents included, its sessions, where history is stored and that it is kept forever; the status bar total opens it, and an agent's history opened from Warden or My Agents now shows its conversation
- The nightly memory soak installs the packages the lab's CDP client needs
- Browser pane: the agent strip (Auto-approve on, Driven by) reads as one line of text with its buttons together on the right; on a narrow pane the buttons move to their own row instead of squeezing the text into a tall column
- Windows: Check for update and Upgrade & restart work on Windows 10 again. The release is unpacked by AgentMux itself, not by Windows' tar, which can't read it. An install on v0.59.33 or older still needs this one upgrade done by hand (extract the .7z with 7-Zip, or run the setup.exe)
- A test of the remote host's durable pane stats accepts bash as the session shell on macOS, where /bin/sh is bash
- The memory lab can run a portable with its srv swapped for one under test, to measure an srv change without a full build
- A menu, tooltip or question panel left open in a hidden tab no longer cuts a grey hole through the browser panes of the tab you are looking at
- A failing nightly leg, macOS included, now opens a nightly-red issue naming the failing tests, and one failing test no longer stops the rest of the suite from running
- fix(zoom): Ctrl+scroll zooms every pane the same way (5% steps with the zoom indicator), Help joins the shared pane zoom, keeping a zoom it had saved, and a saved layout restores whether a Sysinfo pane shows its view buttons
- The agent picker and the Toolchain pane now agree on whether a harness's CLI is installed. Harnesses AgentMux doesn't install (Grok, Goose, Kimi and others) show "Click to install" when their CLI isn't found, and the Toolchain no longer reports a CLI you installed yourself as an npm harness's own copy
- A nightly job that runs out of time is reported in the nightly-red issue; GitHub marks it cancelled, which had been read as nothing to report
- feat(sysinfo): Sysinfo's text zooms with the pane (Ctrl+scroll, Ctrl/Cmd +/-), its rows contract when zoomed out, and charts are denser: titles on the plot, one time axis per column, one y axis per row of cores, aligned plots, and 2px gaps
- Starting a new agent no longer goes through dialogs: clicking a harness card opens a panel right under it, with the tools it needs, its install (which keeps going if you close the panel, with a notification when it's done) and the new agent's settings. The New Agent section also says that AgentMux manages its own agent CLIs, with links for the harnesses you install yourself

## 0.59.33 — 2026-10-18

- Browser panes: agents see a field's length limit and can't overflow it, are warned when a page changes what they typed, can open a review page's collapsed sections, see what a key press did, and never see a password, card or tax-ID field in a screenshot.
- Tower: every process shows what kind it is (agents, AgentMux, shells, builds, runtimes, browsers, VMs, editors, apps, system) with an icon and a colour from your theme; a breakdown of the machine by kind with chips that filter the list; group by type; the system folded away; CPU and memory drawn as bars that warn when heavy; and the pane now paints your theme's own background instead of near-black.
- The status bar shows how much agent history is kept on this machine, left of the token count, and a click opens where it is kept
- The memory attribution log counts only this AgentMux instance's own processes
- The title bar and status bar zoom now stays the same when a window reloads, instead of jumping back to 100%.
- A memory lab script measures a build's memory per process group under a repeatable 4- or 12-agent load, and compares two builds
- New command: Reload Window (Free Memory). It reloads the window to give back the memory a long session builds up, keeps each pane's draft, scroll position and layout, and refuses while a message, an upload or unsaved editor text would be lost.
- The Swarm shows the right provider icon for agents in another AgentMux on this machine even when that AgentMux is older, and a neutral mark instead of the AgentMux logo when no provider is known
- The memory lab can run the window recycle command mid-run and measure what it saves (before, then 5, 30 and 60 seconds after), and checks a draft and a scroll position survive it
- Storing a transcript line allocates half as much: the store no longer copies whole 64 KB parts on every append
- AgentMux now reloads a window by itself when it has been idle for 10 minutes and its page uses far more memory than after loading, keeping drafts, scroll positions and layout. Turn it off with window:autorecycle: false.
- Selecting an agent from Swarm (or any other reveal) now flashes its pane once, in the agent's colour, as soon as the pane is on screen, so it is easy to see which pane was selected.
- A closed terminal now releases its WebGL context straight away, so the GPU process gives its memory back
- The memory lab can hold a recycled window idle and sample it for minutes, with a control run that presses nothing, and records what the page holds after a recycle
- A nightly memory soak job measures the Windows portable with the memory lab and reports it, with no line set yet
- A subagent that changes folder in its Bash commands no longer moves where the main agent's next command runs: each subagent keeps its own working folder
- "New conversation" no longer drops the archived conversation from an agent's history: the archive is kept where search and the Agent History view read it, with its timestamps and running summary
- AgentMux no longer checks for updates on its own: it asks GitHub only when you click Check for update (always shown in the version panel's Maintenance, as Check again once a release is offered) or an agent asks, and a check pins the release that is then downloaded and installed
- A local build of AgentMux on Windows or Linux, and a release it upgraded to, stays signed in to MuxBus across restarts instead of needing a new sign-in every time
- A Bash command that prints nothing while it works (a build or test run with its output in a file) is no longer killed after 10 minutes of silence; only a command that is stuck, using no CPU and starting nothing, is killed.
- An agent with no account linked now says so when it can't start, instead of saying its bound account was deleted
- Windows and their workspaces keep their names when AgentMux quits and opens again, an upgrade's restart included
- Linux: srv's threads share two malloc arenas, which cuts its retained memory by about a quarter under load
- When AgentMux quits or upgrades it no longer silently stops what agents left running (a dev server, an AgentMux an agent started): the upgrade lists it in the version panel and its dialog, on Windows another AgentMux among it saves its windows first, as at a shutdown, so they all come back on its next start, and each agent is told afterwards what of its own was stopped
- Browser panes stay signed in to their sites after an upgrade: a new version starts with the previous version's browser profiles (cookies, site storage, named profiles)
- Fix: AgentMux builds on macOS and Linux again (the idle-window recycle used Windows-only calls).
- What you type to an agent is kept with the agent: ArrowUp recalls it and an unsent draft comes back after a restart, an upgrade or in a new pane
- An AgentMux too old for the newest release to upgrade in place now says which version to install first, instead of offering a download it can't use; releases name the oldest version they upgrade from

## 0.59.32 — 2026-10-17

- Quick Fork goes straight to the new conversation: the forked agent's pane opens with its parent's full history, an exact copy, with no black pane or My Agents screen in between
- Browser panes: the red Bypass button is now called Auto-approve (Turn on auto-approve, Stop auto-approve), and an agent asks with request_auto_approve.
- After AgentMux restarts its background service, the notice says how many running agents it stopped; each resumes when you open it
- An agent's question is auto-answered on time and a failed turn is retried on time even when its pane isn't visible, the rate-limit wait counts down, and the auto-answer note in the transcript states the real timeout.
- Closing one agent tab of a pane with several tabs removes it, instead of leaving a "(No View)" tab behind
- The agent watchdog's max-runtime and idle limits now work for every kind of agent, not only terminal ones (idle time counts only while a turn runs). A pending-shutdown warning now gets through a notification pause, and the session archiver runs its first sweep a minute after start instead of an hour.
- When a page in a browser pane an agent drives shows its own alert, confirm or "Leave site?" box, the pane no longer hangs: the confirm that follows the agent's own click under auto-approve is accepted for it, any other is shown to you in the pane, and the agent is told what happened.
- Browser panes: an approval shows a menu item's description apart from its name and says why it asks; a long link that merely mentions a word like "confirm", a download link and a file: link no longer ask for approval; Auto-approve ends after 15 minutes without a Browser call from its agent and the header says why it ended; Take over no longer leaves the Auto-approve strip showing; the upgrade note tells resumed agents to reload tool descriptions they loaded before.
- A browser pane an agent drives now keeps a log of what the agent did there (each click, fill, navigation, upload and approval, and how it went; never what it typed): open it from Log in the pane's header, and the agent can read it with Browser's log action. A new Pause button holds the agent's actions in that pane, and its auto-approve time, until you resume.
- Agents can find a page element by its role and name without reading the whole page, and can narrow a first snapshot to one part of a page by its name
- Every window has the same minimum size on Windows, Linux and macOS: 380 wide and 39 tall
- AgentMux keeps agent history forever: Claude keeps its session files for the most it allows (100 years) instead of 180 days, old archives are no longer deleted at 2 GB, and every jekt audit entry is kept in a file instead of the last 100 in memory
- Signing in from a browser pane an agent limited to some sites no longer leaves the pane blank: AgentMux asks whether to allow the sign-in site, even during a hand-off, and a navigation it stops always says why.
- Coordination-channel posts made in the same millisecond now read newest-first in the order they were written, which also fixes a test that failed about half the time

## 0.59.31 — 2026-10-17

- Agents never type into or read a Social Security number, ITIN or taxpayer ID field in a browser pane: it is handed to you to fill, like a password.
- A release page now also lists the changes of an earlier version that was never published, because its build failed
- Fixed the Browser tool's back and forward actions, which failed on every browser pane because they called a navigation command that doesn't exist.
- The Agents tool's description now says exactly what a spawned worker starts with (the leader's definition, Global Memory and the brief, but not its conversation) and how that differs from a fork
- AgentMux on Linux upgrades itself: a portable tarball or AppImage downloads the new release, asks before restarting, and comes back with your windows, agents and settings.
- Swarm: agents on other instances are rows of the same list as this one's, after them, with where they run beside their name; Select all includes them; the selection drops an agent that leaves the list, so the broadcast count matches what's checked and says why when fewer get the message
- Swarm: a broadcast reaches agents on other machines on the LAN, as a message signed by this AgentMux that the receiving AgentMux verifies (not as your own turn)
- A terminal or agent started from an AppImage no longer inherits the AppImage's own settings and library path, which could make programs there load AgentMux's libraries.
- Swarm: each agent on another instance shows its provider's icon before its name
- Agent panes: tool previews that were open stay open when you switch away and come back; they still collapse once you watch them scroll off the top.
- Agents can now read and fill forms inside iframes in a browser pane, including frames from other sites: the page snapshot shows each frame's fields with references like f1e3, and click, fill, select and check work on them.
- Browser panes label a frame nested inside another site's frame as cross-origin, and the Browser tool's description tells agents that iframe forms can now be read and filled.
- An agent that resumes after an upgrade is now told AgentMux was upgraded: the note was never delivered to the panes an upgrade restores.
- The window's grip moves right of the widgets, before the window controls (before the hamburger on macOS), with even spacing

## 0.59.30 — 2026-10-17

- Browser panes an agent drives get Bypass: a red button next to Take over (or the agent's one-time request) lets the agent act without asking on the current site for 15 minutes, 1 hour or 4 hours; payments still ask, and End bypass, Take over or the time limit stop it.
- Check for update in the version panel, and locally built portables can upgrade to a newer release, keeping their windows, agents and settings.
- The Windows installer builds again: pdf.js's licence files no longer ship as unopenable files, and their texts (with the WebAssembly decoders' licences) are in the third-party notices

## 0.59.29 — 2026-10-16

- macOS and Linux: keyboard focus between the app and browser panes is decided per window by the same input owner as on Windows, so a hidden or closed pane no longer keeps or regains the keyboard and one window no longer takes focus for another
- Switching to a tab whose agent pane got output while hidden shows the pane once, at its latest content, instead of scrolling through what arrived
- Agents can check which AgentMux they run in and whether a newer release is out, and ask to upgrade it: the upgrade starts only when your own message asked for it, and otherwise every window asks you first.
- After an upgrade, each agent that resumes gets a note saying AgentMux was upgraded and its session resumed.
- A quick fork of a running agent starts: it used to be refused as "already open in another pane" and sat unresponsive, because the parent was still running the conversation the fork starts from.
- AgentMux installed with setup.exe can now upgrade itself from the version panel: it downloads and checks the new installer, then runs it silently after you confirm and opens again.
- The editor now opens any file: images, video and audio show in the editor itself with zoom and playback, other binary files get an info card (open with the system's app, or as text anyway), and the separate Media pane is gone; saved Media panes reopen as editors.
- A quick fork now starts on its parent's account at once, instead of being refused for its first few seconds with "no credentials ... the bound account was deleted".
- PDFs open in the editor: pages render with selectable text, page and zoom controls, find, and an invert option for dark themes; large PDFs load page by page, and links open in a browser pane.
- Download, Upgrade & restart and Cancel in the version panel can only be clicked by you: agents can no longer trigger them directly.
- Agents can start a worker: Agents fork opens a fork of the agent on the model it names, in a pane next to its own, and sends it its task. The user is asked unless their own message asked for it; a worker can't start workers, and an agent has at most 3 open at once
- The desktop app's AgentMux Cloud sign-in offers Continue with Google, Continue with Apple or email, and says what each sign-in shares
- feat(sysinfo): the buttons sit flush in the pane's top-right corner, a Views button shows or hides the view and window buttons (hidden by default), and every chart runs flush to the pane's edges
- A worker an agent starts is now a new agent, not a fork: Agents fork is renamed Agents spawn, the worker no longer shows among its leader's forks, and it reports back through AgentMux's Message tool. It runs on its leader's account, or on another signed-in one when the leader's is out of quota or signed out. AgentMux also recognizes Claude's weekly and session limits as the plan's usage limit
- A page in a browser pane that closes itself (for example a sign-in's "close this window") now closes just that pane; before, it closed the whole AgentMux window and quit.
- Images in the editor zoom by clicking: each click zooms in a step about the pointer, five clicks reach the deepest zoom, and Ctrl+click (⌥+click on macOS) zooms back out
- A menu opened over a browser pane now keeps the keyboard, so Escape and the arrow keys work in it instead of reaching the page
- Files sent to an agent through the cloud relay are now unreadable to the relay: each file's key is sealed to the install that runs the receiving agent.
- The editor's file tree shows what each file is with coloured icons, marks the open file, and is fully keyboard driven: arrows move and preview, Enter opens, Ctrl+Shift+E switches between the tree and the editor
- In-app notices (an action that failed, a layout saved, an undo, what ran while you were away) now show in every build, not only development builds; closing one removes it, at most five show at once with the rest behind +N more, and a notice that stays until closed shows a pin
- Swarm Supervisor: set an agent to Steady or Drive in Swarm, and when it stops to check in, a judge reads its turn and keeps it working until it is done or needs you. Replaces the Warden auto-continue.
- An agent hears from the workers it starts: when one ends a turn without reporting, waits for an answer, fails or stops, its leader gets a note, and Agents workers lists them with their state and last report
- When a window's page crashes, runs out of memory or hangs, or AgentMux quits because its window closed, AgentMux now tells you afterwards what happened and what it kept, in a notice that stays until you close it
- After a restart or upgrade, every AgentMux window comes back with its tabs and panes, where it was, not just the last one you closed.
- A leader agent now hears when one of its workers is stuck on a question to you in the middle of a turn, not only when the turn ends
- Floating panes: Redock sits beside Maximize at full size, a maximized floater shows Restore, and dragging or double-clicking its header restores it
- A recovery notice now says in plain words why a window stopped, instead of Chromium's code (such as RESULT_CODE_KILLED)
- The status bar's backend panel lists what AgentMux recovered from recently, with a report to copy, and marks the uptime while a recovery notice is still open
- Linux: GNOME-style window buttons, placed by the desktop's button layout, with Restore while maximized
- After AgentMux restarts its window or background service, or gives up, the next window says what happened and what was kept, in a notice that stays until you close it

## 0.59.28 — 2026-10-15

- Loading older messages in an agent pane no longer drops them (only tool calls appeared), and collapsed messages stay collapsed after a reload
- Sysinfo opens on a simple CPU chart over 2 minutes. Every Sysinfo view now has one control row: a button per view, the time window, pause and a table view. The simple views sit tight to the pane's edges with their figures in the title, the right-click menu offers Simple and Advanced submenus, and the every-area view is called Everything. In a thin pane the controls break onto the next line one at a time
- OpenCode agents show how full their context is in the context meter
- Agents can send files with a message to another agent on the same AgentMux: SendMessage takes up to 10 file paths, and the receiving agent gets them listed like files its user attached, with chips on the message in its pane.
- macOS: typing into a pane no longer stops while a browser pane is open. Clicking back into the app after using a browser pane's page could give the keyboard back to the browser pane, so keys typed into the pane just clicked went nowhere.
- macOS: after clicking into a browser pane's page, the pointer over the rest of the app shows the right cursor again (the I-beam over a text box, the hand over a link) instead of staying an arrow.
- Windows: a terminal sign-in (Muse Code, OpenCode, Cline, Pi and others) shows its prompts again instead of a blank console
- A floating pane has a Redock button in its header that puts it back into the main window's active tab, with no drag; on native Linux Wayland, where a floater can no longer be dragged onto a window, it is the only way to redock
- An ACP agent that needs signing in (Grok Build, Cline, Pi) says to type /login
- Sending a message in an agent pane after a long turn no longer makes the conversation flicker
- Switching to a tab whose agent pane got output while hidden shows the latest content at once, without a fast scroll through it
- Reloading a window puts each agent pane back where it was scrolled
- Windows and Linux builds compile again (the macOS cursor fix declared the cursor handle with the macOS type)
- Remotes: Remove helper stops the helper's daemon on the host at once, instead of leaving it running for up to a minute, and an agent's "Always allow" for a host shows in its Remotes row without a Refresh
- Animations run whether or not the operating system's animation effects are off: the agent pane's busy ring marches again, along with drop indicators, status pulses, row entrances and panel opens. The Settings toggle that claimed to reduce motion, and did nothing, is gone.
- Agents can post to and read a coordination channel for each repository (PostToChannel, ReadChannel); WhoIsWorkingOn shows recent posts, and claims are posted there too
- Motion timings come from shared tokens: two colour fades that never animated (the dialog close button and the composer strip) now do, and repeated animations share one definition.
- Agents can send files to an agent in another AgentMux on the same computer or on the LAN. Over the LAN only a sender whose signature checks out can send files, and an older AgentMux is told it can't receive them rather than getting the message without its files.
- Styles that named colours, spacing or a shadow that didn't exist now use the real ones: the search box gets its shadow, Swarm rows and the copy-error button show their hover and highlight backgrounds, two error banners get their padding, and WebFetch results sit on the panel colour. Font sizes and colours elsewhere come from the shared scale, with no visible change.
- Claude agents now see an image or PDF another agent sends them right in the message, when the sender's identity checks out and the agent is running; otherwise it gets the file's path as before.
- Keyboard focus shows one consistent ring everywhere: a 2px accent outline. Shared style rules replace about 330 copies of the same few declarations, with no other visible change.
- A reloaded agent pane comes back exactly where it was scrolled, and a pane shown again is at its latest content on every frame
- Windows: one place per window now decides whether the app or a browser pane gets the keyboard, and checks that it did. Browser panes are raised back above the app when a window is activated, shown or restored. This targets typing and scrolling that stopped reaching a browser pane (or the app) until you switched tabs.
- The three approval windows, the status bar's readout popovers, the agent memory and primitive dialogs, and the memory manager's cards share their styles instead of carrying copies. No visible change.
- Tints, notice boxes and stacking layers come from one shared scale, and unused styles are removed. A few tinted backgrounds and borders shift slightly to the nearest step of the scale.
- Agents can send files to an agent reachable only through the cloud relay, up to 25 MB a file: each file is encrypted with its own key before it leaves the computer.
- Browser panes: in a narrow pane the toolbar now wraps to two rows, with the address bar on its own row below the buttons. The toolbar also follows the app's chrome zoom like the pane header, Ctrl+wheel over it zooms chrome, and the Go button is gone (Enter goes to the address).
- Windows: the log now records when the mouse wheel, a click or typing goes to a different window than the one it should, to help track down input that stops reaching a browser pane or the app
- AgentMux checks GitHub Releases for a newer version (a minute after start, then every 6 hours; Settings key app:updatecheck turns it off) and shows it in the status bar; the version panel's Maintenance section shows what's new and links to the download
- Sending files to an agent on another computer that runs an older AgentMux now says it's too old to receive them, rather than delivering the message without its files.
- An upgraded AgentMux starts with the previous version's data: windows, tabs, layouts and each agent pane's conversation come back after an upgrade instead of starting empty.
- Keyboard requests between the app and browser panes are numbered, so an older one can no longer undo a newer one; with a browser pane holding the keyboard, the app still knows you're in the window (menu commands and the caret following the selected pane keep working)
- In a pane with many pane tabs, or an Editor or Media pane with many document tabs, the selected tab now scrolls into view in its strip when you select it, click in the pane, or type in it, instead of staying hidden off to the side.
- The last tinted hovers, borders and stacking layers come from the shared scales. A few hover tints shift slightly to the nearest step.
- Close and dismiss buttons across dialogs, panels and panes use the app's shared icon button, so they look, hover and focus the same everywhere.
- Unused styles are removed from the frontend; nothing on screen changes.
- Memory: srv reports estimated tokens and lines for each memory file and Global Memory section, counted the same way everywhere
- Ending a durable SSH session (End session, Remove helper) also ends background jobs started in it, which have process groups of their own
- The Memory pane counts in tokens: every entry, agent and total shows its estimated tokens instead of bytes, with a Global summary per agent kind
- Remotes: every ssh alias for the same account on the same machine shows the same helper status, since they share one helper
- srv: memory:launchcost reports what an agent's next launch delivers into its context, part by part, in estimated tokens
- Memory: a Claude agent's MEMORY.md says when Claude Code won't load all of it (first 200 lines, up to 25 KB)
- On a Windows portable install, Download in the version panel now downloads the new AgentMux, checks it against the checksum GitHub lists, and unpacks it next to your current folder, with progress shown.
- The Memory pane shows what each agent starts with: a launch line and budget bar on its card, and a part-by-part breakdown in its memory view
- Agents get one Terminal tool in place of the eleven Shell, PtyShell and ConnList tools: run a command and get its exit code, type text and named keys (Enter works the same on Windows, macOS and Linux), read output as plain text from a cursor, and wait for a pattern, a prompt or quiet in the same call.
- Agents get one Browser tool in place of OpenBrowser and the sixteen Browser* tools, and one UI tool in place of UIScreenshot, UIQuery, UIClick, ListShortcuts, RunCommand, PressKeys, CaptureWindow and DiscoverWindows; a browser action that changes the page can wait for it and read it again in the same call.
- Memory history shows each version's tokens and change, and a file's size over time: growth over 7 and 30 days and a sparkline
- Agents get one Memory tool (personal and global scope), one Tasks tool for the shared queue, one Presence tool for who is working on what, and one Schedule tool for cron jobs and loops, in place of thirty-four tools.
- On a Windows portable, Upgrade & restart in the version panel restarts AgentMux into the version it downloaded, once agents finish their turn, after you confirm in a dialog.
- The Memory pane shows aggregates: the largest Global Memory entries' share and which startup files carry it, a fleet line for Personal Memory (total, median per agent, agents over twice it), an agent's median and p90 file size, and the launch's largest parts
- Agents get one Pane tool (where you are, layout, opening files, media and folders, tabs, windows, renaming), one Stop tool (ending your own session, other agents or a pane, kept apart so it can be confirmed), one Widget tool and one Identity tool, in place of nineteen tools
- Agents get one Agents tool (list who is reachable, see what they are doing, open them, search your own history, supervisor nudges) and one Message tool (send, broadcast, and post to or read a repository's coordination channel) in place of eleven tools; the MCP server now lists 14 tools, down from 95

## 0.59.27 — 2026-10-15

- A floating pane or window opened without a warm pool window no longer loses its logo for a moment during startup
- agentmux-bashwrap and agentmux-mcp are 1.2 MiB smaller each (about 30%): they only talk to the local AgentMux server over plain HTTP, so they no longer carry a TLS library
- OpenCode agents show each turn's token counts, with the cache split
- A floating pane opened without a warm pool window no longer shows a white frame before its content appears
- fix(panes): the + after a pane's tabs is centred at every zoom and display scaling
- Muse Code runs in an agent pane over its own protocol (MSP, muse serve): streamed replies, tool calls, approvals, token usage, and a clear sign-in message when signed out
- feat(panes): the busy ring marches inside the pane border in two colours, instead of teeth growing off it
- Sysinfo opens on CPU, and its every-area view is now called Advanced, the last button. A Sysinfo pane in a background tab or hidden window no longer samples or draws, so many open tabs no longer slow the app; shown again, it fills in what it missed
- Menus: a submenu stays open when the pointer leaves the menu, and closes when another row is hovered, as in a native menu. On macOS, hovering the … More button closes an open ☰ menu, so the two no longer overlap.
- Browser pane address bar: the suggestion list no longer flashes the page through it on every key; it keeps the previous suggestions on screen until the next ones arrive.
- Browser pane: PDFs open in Chromium's PDF viewer again instead of staying a blank pane.
- Reloading a window (the Reload button after an update, or automatic recovery) now frees the memory its old page held
- The launcher (agentmux.exe) is about 13% smaller, 3.99 MB down to 3.46 MB: it is built for size and no longer carries a raw copy of the splash logo.
- Message drafts, sent-message history (Up arrow) and attached files in an agent pane now survive a reload of the window; the history also survives switching pane tabs
- Collapsing, pinning or filtering rows in an agent pane, or opening its details, is now saved and restored like the rest of the pane
- Reloading a window no longer reloads the web pages in its browser panes; they keep their scroll position, form input and playing media
- Reloading a secondary window brings back the same window and workspace instead of an empty one
- Layout edits (split, move, resize, close, focus) reach the backend as single edits that the backend computes and stores, instead of the whole pane tree; if the window's layout ever differs from the stored one, the window shows the stored one.
- Panes the backend opens or moves (open pane, open agent, redock, tear-off) are placed by the backend itself, and the window no longer sends its whole pane tree after them or after a pane-tab change.
- Minimizing and restoring a pane is computed and stored by the backend as one edit, like every other layout change.
- Layout: windows no longer write a tab's whole layout; every change is an edit srv applies, so a stale window can't overwrite another's panes
- The launcher now writes any internal error (panic) it hits to its log with the thread and source line, so crashes that used to leave no trace can be diagnosed.

## 0.59.26 — 2026-10-14

- Opening and closing windows no longer leaves memory behind: a recycled window now replaces its page instead of keeping every previous one in the browser's back/forward cache
- Sysinfo opens on a new Overview: tiles with sparklines and low/high for CPU, memory, network and disk, a per-core heatmap, network and disk drawn in above / out below, a 1m/2m/5m/15m window kept per pane, pause, and a table view. CPU, Memory, Disk and Network buttons show one area alone in up to three charts that fit a small pane, such as the busiest core against the average, committed memory against its limit, and each volume's free space
- The dot for turns that finished while you were away now sits on that tab's own pill, so it stays visible after you switch to another tab in the pane, instead of beside the + for the active tab only.
- A tab added to a pane no longer disappears when the window saves its layout at the same moment; switching and closing pane tabs also reach the backend right away.
- Pi now shows its own three-colour logo instead of a plain letter
- AgentMux now logs, once and loudly, any tab block left in no pane and any broken stored pane layout, so a lost pane tab is noticed.
- After a reload, an agent's replies from separate turns with nothing between them (such as answers to two messages sent while it worked) no longer run together into one paragraph
- With agent:followcontroller on (the default in development builds), a running tool's preview and the install log follow their output by the same rules as the agent pane: only your own scroll up stops following, and scrolling back to the bottom starts it again
- After an account switch or a resume the CLI rejected, and after a manual /compact, the agent now catches up on its own: the Given to the agent card appears, the agent works through what it was given, then tells you in its own words where it is picking up and suggests next steps. It replaces the one-line pick-up note, which a reload lost.
- Copilot, OpenClaw and Pi agents are no longer launched with Claude's --dangerously-skip-permissions flag; ACP agents ask for permission inside the protocol
- fix(srv): a signal reaching srv's launcher watcher no longer quits the whole app; the Linux poll() and macOS kevent() waits retry on EINTR
- ACP agents (Copilot, OpenClaw, Pi and the new ACP harnesses) get AgentMux's MCP server and the agent's own MCP servers, so they have the AgentMux tools
- The Codex review gate retries GitHub's transient errors (5xx, rate limits, dropped connections), so one bad response no longer leaves a PR's required Codex review status stuck.
- Messages between agents on different computers of the same account are signed again: since 0.59.x every one went out unsigned (TRUST=network-claimed) because an agent signed with a different key than the one AgentMux checks and publishes
- Every 30 minutes, the Codex review gate re-checks open PRs whose status missed a Codex answer (a GitHub outage, a dropped webhook), so a stuck Codex review status clears on its own without spending a Codex review.
- Three new agent harnesses: Kilo Code CLI, Cline CLI and OpenCode, each launched over ACP from the New Agent cards
- Repo scripts decide whether they were run directly with one shared check, so check-new-spec-status.mjs now actually runs on Windows (it used to exit 0 without checking anything).
- fix(agent): a memory re-delivery shows one card, not a card plus a "Memory reinjected" row, when history loads in pages or arrives after a reconnect
- AgentMux now signs an agent's messages to other computers itself, for the agent the request's own token names, so agents no longer hold a signing key; muxsh agent send from an agent's shell is signed too
- When you resume an agent from My agents (or the launch dialog's Continue), the agent now catches up like it does after an account switch: it works through the conversation, then says where it is picking up and suggests next steps. A conversation that continues in a fresh session keeps its title, and agents driven only by messages get their title and next-prompt suggestion back after a memory re-delivery.
- fix(linux): on native Wayland a torn-off floater moves when its header is dragged, and a tear-off no longer leaves a ghost sliding back into the window
- Three more agent harnesses over ACP: goose, Grok Build and DeepSeek Harness (preview)
- fix(memory): a compaction the pane notices late no longer sends the agent its memory a second time
- Three harnesses in a new terminal tier, each opening its own UI in a terminal pane: Aider, Crush and Muse Code
- The next-prompt suggestion in the composer is no longer wiped when AgentMux re-delivers memory behind the scenes (for example after an automatic compaction); it stays until you send something.
- Internal: the memory-delivery endpoint tests moved to their own file, which brings the source file back under the repository's size limit; nothing changes for users.
- Closes a way for an agent to be signed for as another agent whose name differs only in case, and signs messages from agents whose names have capitals (most of them)
- fix(agent): a slash command's output ("Compacted …" after /compact) shows as a small card, not as a message you sent
- Downloads in a browser pane now open the system Save As dialog, so a file a page offers can be saved where you choose (before, they were cancelled).
- Closes two ways a message from another agent could skip the stop-and-ask-the-human step without proving who sent it, and makes the credential-keyword check see through invisible and fullwidth characters
- fix(agent): the Swarm line, pane titles and My Agents tiles show what you asked, not AgentMux's startup message or Claude Code's compaction summary
- perf(linux): browser panes move with the window as it is resized, lay out once per batch, and follow a layout change within a frame
- AgentMux no longer logs part of its auth key at startup, and a paired phone is never shown an agent the desktop couldn't confirm is visible to it
- fix(agent): after a compaction the memory card sits under "Context compacted" whichever way the memory was delivered
- An ACP agent's error shows its detail when the message alone is generic (for example goose's "Internal error" now names the missing GOOSE_PROVIDER)
- Internal: the code that writes the Given to the agent card, and the text it shares with the compaction check, is now defined once; nothing changes for users.
- After an account switch the agent now reliably catches up: AgentMux tells the pane when the new session started with nobody talking to it, instead of the pane guessing from a turn state that the switch can leave stale. A deferred catch-up also fires when the pane goes quiet without a turn-end, and the memory-delivery log now says why a session start delivered nothing.

## 0.59.25 — 2026-10-14

- Agent panes keep much less tool output in memory: finished results are released in the current turn too, smaller results and turns driven by agent messages are covered, and hidden panes let go of rows they were holding open.
- The Sysinfo chart fills in the samples it missed during a stall from the app's history, so a busy machine shows its CPU curve instead of long holes.
- Connectors shows every connected account, MCP server and remote as a card, with the same look in all three sections: a filter and Add button on top, and a card's details opening below its row.
- A maximized pane that had been minimized shows Minimize and Restore instead of two Restore buttons, and a pane's close X is bigger and turns Windows-red when you hover it
- Agent panes stay smoother with several agents streaming: a finished tool's output is built once instead of up to three times, panes on hidden tabs no longer build tool output nobody can see, and a CSS rule no longer re-checks every row on each streamed line
- srv's publish route refuses an event only srv publishes, so a typed event's subscribers can't be sent another shape from outside srv
- A pane's CPU and memory badge counts the same processes Tower does, including everything an agent started, and now shows for agent panes too.
- task dev on Windows deletes its old dist/cef-dev-* builds (about 1 GB each) once nothing runs from them: before a run starts and after the app exits
- Paired phones can read this computer's CPU and memory: the latest sample, and a live feed that starts with the kept history, for the phone's Sysinfo view.
- The Sysinfo charts are drawn on a canvas with uPlot: they update every second without rebuilding, and every chart in the pane moves one crosshair together.
- Pane header comments now say why a clickable header icon is still supported (trusted widgets may use it), and the Editor tree-toggle spec records it
- Clicking an image, video or audio file now shows the Media pane it opens in: a minimized pane is restored, a hidden stack tab is brought forward, and a Media pane that was a background tab is reused instead of opening another
- Every close button is the same X (the window tab, pane tab, filter and search clears now match the pane header's), and the Stash button is a toolbox that sits on the line with its neighbours
- Internal cleanup of the browser-pane, launcher-event, pane-layout and launch-modal state code; the launch modal no longer carries an unreachable 'awaiting bundle save' state.
- The launcher no longer writes its log file while holding its state lock on every window move, and a login start that keeps the first window hidden now marks AgentMux as running unattended in the same place as closing every window does.
- Agent picker: harness cards are titled with the CLI name (Claude Code) and captioned with the provider blurb, instead of the other way round
- Agent panes in development builds decide whether to follow the conversation with one state machine: only your own scroll up, a scroll key or a text selection stops following, and scrolling back to the bottom starts it again (setting agent:followcontroller)
- A terminal's stats badge tooltip now lists the same processes the badge counts
- A tool preview's taller/shorter button shows only when the preview has a vertical scrollbar (or is already tall), so a preview that fits no longer has a pointless one
- Fix tab moves and layout writes that could leave the backend's in-memory state and the database out of step: a workspace can no longer be emptied by two tab moves at once, focus/magnify changes from layout edits are saved, and whole-row object writes can no longer overwrite workspace, tab, block or window structure
- Paired devices can be allowed to send: Settings › Paired devices has a Can send switch per device (off by default), pairing takes the phone's hardware-backed key, and the phone can ask whether it may send
- Terminal pane: remove the microphone button from the header (the agent composer keeps its own, and Ctrl+Shift+V still works)
- A phone paired with this computer and allowed to send can now message an agent as you; the message appears in the agent pane with a From <phone> note
- Dropping a pane or tab over a floating pane, and redocking a floating pane, now pick the target window by what each window is rather than by its name, so a floating pane under the cursor is never mistaken for a drop target.
- Build tooling packages (vite-plugin-solid, semver, ws) are dev dependencies, not runtime ones; nothing the app ships changes
- Agent pane login: after you cancel a login, its status label and "no login detected" notice no longer reappear; a successful terminal login also closes a leftover login-link box; and closing a pane stops a /login that is still waiting on a terminal window.
- A phone resuming an agent's feed after a long gap no longer gets one event larger than the limit the feed promises; quotes and escapes in the transcript now count toward it
- The Linux .deb, .rpm and portable tarball are compressed with xz instead of gzip, about 53 MiB smaller for the tarball (183 to 130 MiB on 0.59.22). The tarball is now a .tar.xz
- srv: when the backend falls behind on saving, tabs, panes, windows and layouts are now restored from its live state too, not just workspaces; moving the active tab to another workspace now activates its neighbour, as closing it does
- Type into all terminals (Multi Input) shows once in the status bar while it's on, and a click there turns it off, instead of a button in every terminal's header.

## 0.59.24 — 2026-10-13

- Opening a widget in a new window or a floating pane is faster: the pre-warmed windows are kept unless memory is critically low, a floating pane warms one for the next, and new windows load the app from cache.
- Terminal text stays solid while you resize the window, instead of flickering
- Opening many terminals no longer makes the window reload itself three times
- An SSH terminal on a host without AgentMux's helper now offers to keep its session alive. The first terminal there asks whether to install the helper (Install, Always for this host, Not now, Never for this host). If it is installed, the terminal survives a dropped link, sleep or a restart. If not, the terminal is a plain SSH terminal, as before, and the host isn't asked again until AgentMux restarts, or never with "Never". A host's terminals share one question, so a restart with several of them open asks once. Before, only hosts that already had the helper got durable terminals, and nothing said they existed. A durable terminal on a real host without the helper also kept "reconnecting" instead of installing it: the pane lost ssh's exit code, which says the helper is missing. The same loss kept a terminal whose password went unanswered asking for it again, instead of stopping. Also fixed: "Not now" with "Don't ask again" ticked now saves Never for the host (the box was only sent with Install), and a terminal whose helper was removed from the host after it installed it asks to install it again, instead of stopping with "still is not runnable". A first terminal on a host it can't reach (a mistyped name, a host that's down) becomes a plain terminal showing ssh's error after a few tries, rather than reconnecting for ever.
- A browser pane that couldn't load a page now keeps showing and saving that page's address, as Chrome does, instead of the error page's internal data: URL; restoring such a pane no longer turns it into a Google search.
- Settings → Browser now says that Incognito tabs never ask your search engine for suggestions, as in Chrome.
- The LAN discovery events (peer list, errors, health, firewall verdict) are typed, and the frontend's LAN peer type is generated: it gains the os, agent status and agent line fields srv already sent.
- Ctrl+Shift+N (Cmd+Shift+N on macOS) in a browser pane's address bar or toolbar now opens an Incognito tab, as in Chrome, instead of a new AgentMux window.
- The retired Armory, Knowledge and Remotes panes are gone for good: saved panes, pins, colors, keybindings and widgets.json entries that still used those names are moved to Connectors and Memory once, on upgrade
- ts-rs 12: generated TypeScript types now mark fields the server omits as optional and keep every serde rename, and CI fails on any serde attribute ts-rs can't read.
- The pane header's maximize is the outline window icon, restore is a tiled-layout icon (a frame with the pane's tile filled) instead of two overlapping windows, and a maximized pane can be minimized directly: it goes back to its slot as a header chip
- Event history reads (resume retry, subagent backfill, shutdown pending, sysinfo) return typed payloads, and CI refuses an untyped history read of a typed event.
- A terminal's hover panel says whether it draws with WebGL or DOM, and a terminal waiting for its graphics context shows dark instead of white
- AgentMux stops scanning every pane's processes once a second when no pane stats badge is showing; the scan runs only while one is, and every 30 seconds otherwise.
- Widgets from installed packages can now be pinned to the widget bar, from its right-click menu or from Settings → Widgets, and keep their place when you reorder
- A widget in widgets.json that should appear only inside its group now uses display:grouponly; the old display:hidden name still works
- Settings → Terminal has a Default shell picker: it lists the shells installed on this machine (PowerShell, Command Prompt, Git Bash, zsh, fish and others), shows which one new terminals open with, and the term:localshellpath setting now takes effect
- The MuxAPI memory, identity and agent.define commands have generated request and response types.
- srv refuses a tool_chunk, compaction_started or singleton:claim publish whose data isn't its declared payload type; bashwrap and the frontend publish and subscribe to these events typed
- The MuxAPI agent io and agent open handlers are typed, so their requests and responses are in the generated bindings
- A terminal on a remote machine names the remote in its pane tab (its nickname from Remotes, else the host), with the remote's icon, instead of "Terminal" plus a chip beside the + that vanished when you switched tabs. A system info pane on a remote reads "CPU · host".
- The MuxAPI bundle handlers are typed, so every srv RPC handler now has a generated request and response type

## 0.59.23 — 2026-10-13

- Theme and opacity are per window. The ☰ menu's Theme and Opacity change only the window they're opened in, and Opacity there is the same setting as the window list's slider in the status bar, so each follows the other. A new window or a torn-off tab starts with the theme and opacity of the window it came from. Settings → Appearance sets the default for windows without their own.
- SSH and WSL terminals' CPU/memory badge now shows the remote shell's figures, measured on that machine, instead of the local ssh or wsl.exe.
- The pane size shown while dragging a splitter now appears on browser panes too, in the same bottom-left corner as on every other pane.
- Every frontend RPC call goes through a generated stub: pane.open and pane.moveTab are typed, and CI rejects hand-written stubs and raw rpcCall calls
- Screenshot tooling: a landing-workspace shot (the default layout plus the Hangar and a terminal on the demo project), and posterAt for a landing clip's poster frame
- Browser panes' address bar now suggests as you type, from Chrome's own engine: your history and typed sites (completed inline), and "search for what you typed". Suggestions from your search engine as you type are off unless you turn on Settings → Browser → Search suggestions while typing, since they send it what you type before you press Enter.
- Broker events can carry a typed payload: controllerstatus and sysinfo subscribers get srv's Rust type through onMuxEvent, and CI keeps new events typed
- Agent broker events are typed: agentturn, agentfailure, agentruntime, agentcontextusage, agent-message-accepted, agent-resume-retry, agent:shutdown and userattention reach their subscribers as srv's Rust types
- Subagent and dispatch broker events are typed (spawned, completed, named, updated, abandoned, block_pruned, backfill_status, dispatch updated/activity); the Swarm and the activity dock get srv's Rust types
- File and block broker events are typed: blockfile, blockstats, waveobj:update, editor/media file changes, files:changed and files:op reach their subscribers as srv's Rust types
- The no-payload change signals (agents, memories, skills, MCP, accounts, cron, drones, remotes, the work queue) are typed broker events, subscribed through onMuxEvent.
- Install, Shell, attachment and connection broker events are typed (install_chunk, shell_chunk, shell_node_create, attachment:*, connchange), subscribed through onMuxEvent.
- Broker events sent under a name per id (agent:memory:changed:<id>, agentidentities:changed:<id>, agentcredentials:revoked:<id>, dronerun:<id> and others) are typed, subscribed through onMuxEvent.
- The remaining fixed-name broker events (widgets, notification tray, agent progress, narration, process status, side-question answers, dock clears, reactive panes, app-server output) are typed, subscribed through onMuxEvent.
- A dim grip marks the drag space in the window and pane headers; the pane grip opens the pane menu; the last window tab gets its separator
- With search suggestions off, the browser address bar still suggests from your history and typed addresses: the setting is now applied, where before no suggestions came back at all.
- Every broker event srv sends is typed: the notification, process, shutdown, spend, srvinfo, config and floating-pane events too, and the ratchet on hand-built events is at zero.
- Clicking into a browser pane's address bar selects the whole address, as in Chrome, so typing replaces it; a second click places the cursor, and a drag selects just what you drag over.
- A remote terminal's CPU/memory badge no longer asks its machine twice every 2 seconds.
- fix(cef-build): cef-verify-patches.sh works on a module-enabled macOS build
- Grips sit outside the scrolling tab strips (left of the widgets, left of the pane controls); overflowing tab strips fade at the edges
- Pinning a widget on a full widget bar no longer makes every widget jump; the title bar menu's Pin Widgets heading doesn't collapse
- AgentMux now ships CEF 154 r3 on Windows, macOS and Linux, which turns on the browser address bar's suggestions as you type: your history and typed addresses with inline completion, and your search engine's suggestions (Settings → Browser turns those off).
- The Sysinfo charts show a gap in the samples as a break instead of a ramp up from zero, no longer repeat the last reading to fill short gaps, and label the time axis to the second so neighbouring ticks differ.
- Raw WebSocket events (object updates, LSP messages, MuxBus status, device pairing) and install progress and block activity are typed broker events, and CI refuses an onMuxEvent handler written against the event.
- Browser address bar suggestions from your search engine are now on by default, as in Chrome. To keep what you type on this computer until you press Enter, turn off Settings → Browser → Search suggestions while typing.

## 0.59.22 — 2026-10-13

- Tests: the remote Swarm chip test reads the chip's label, not the spinner glyph beside it
- docs: file paths in the top-level docs are links, a script links them anywhere, and the link check covers every .md
- Agents keep their own identity when their pane opens: forks ("Loap #3") show up in Swarm and can receive messages again, and every agent signs with its stable id (for example agent2) instead of switching to its display name after the first restart
- The App API is now called MuxAPI in the docs, the muxsh help and the Operator Config note agents receive
- Forking a fork no longer makes ever-longer agent ids (loap-loap-2-loap-3 is now loap-3), fork numbers aren't reused after a fork is deleted, and a fork can't take a name another agent already has
- A forked agent's pane shows tabs only for its forks open in the same window tab: a fork in another window tab no longer appears as a tab of this pane, and every fork tab's close button works
- A forked agent starts from its parent's conversation: the parent's session is copied into the fork's own folder and continued as a new conversation, even while the parent is still running
- Agent panes no longer keep old conversation rows in memory after they scroll out of the live view, which cut the page's DOM roughly in half in long sessions.
- Swarm: a LAN host that stops answering no longer keeps showing its agents' last status.
- Screenshot tooling: a landing suite for agentmux.ai, starting with a shot of three terminals running commands in the demo project
- An empty Media pane shows the faint AgentMux logo, like an empty Editor
- Hover a terminal's CPU/memory badge to see what it measures: the pane's processes, when the shell started, private and committed memory, and the peak.
- Settings → Widgets has a Widget bar section: pin each widget, keep it in More, or hide it everywhere (bar, More and a pane's + menu); the bar, Settings and an open + menu all update together, and the bar's right-click menu can hide a widget too, with Undo
- LAN peer keys no longer appear in the peer list the app's own UI, the LAN instances route and the discovery route return.
- Removed leftovers from the original Go codebase and files nothing used, and CI now fails on a source file nothing imports.
- A finished tool's output in an agent pane is released from memory once its row is collapsed, instead of staying in the page for the rest of the session; opening the row builds it again.
- Removed unused code and exports from the frontend, so the app ships less dead code.
- The phone's live feed keeps following an agent after it restarts in another pane, and shows lines another pane or AgentMux instance adds to the agent's conversation, instead of freezing.
- RPC stubs are generated from srv's typed commands (scripts/gen-rpc-stubs.mjs); the first 40 (fs, editor files and LSP, remotes) move from hand-written to generated
- 40 more RPC stubs generated instead of hand-written: agent definitions, instances, history and skills (agent.ts), the skill commands, and bookmarks
- 40 more RPC stubs generated instead of hand-written: block and blockfile commands, identities and accounts, sessions, and bundles
- 40 more RPC stubs generated instead of hand-written: MCP servers, workspace and connections, notifications, viewer, attachments, browser profiles, layout, misc and fleet
- 40 more RPC stubs generated: agent, widget, MCP and block commands whose hand-written types were inline shapes or local aliases now use the generated types; the generator handles requests sent as {} or null with no data parameter
- 38 more RPC stubs generated: native memory, workspace, bundles, fleet, misc (MuxBus), tower, presence and other commands, with their generated types; every wire call unchanged
- Paired phones can list every pane on the computer, window by window and tab by tab: agents with the name their live feed opens by, terminals (including each agent's shell) and whether they run, and every other pane by name.
- 23 more RPC stubs generated, including the special cases: list commands that now send {} when called without data, raw-JSON commands keeping their precise types, and requests whose defaulted fields the generated type makes optional (proven by srv tests)
- The connection and agent process RPC handlers are typed in srv, and their 15 frontend stubs are generated (keeping their precise request types)
- Paired phones can watch this computer's terminals, read-only and live, once you turn on Settings > Devices > Share terminals with paired devices (off by default). Turning it off closes what is open.
- Seven more RPC handlers are typed in srv (agent and session lists, toolchain installs, browser start page, bundle validation) and their stubs generated; RecentSessionRow is now generated from Rust
- Remove unused Rust code across the workspace and gate platform-only items so Windows, macOS and Linux builds are free of unused-code warnings
- The last 11 frontend-facing RPC handlers are typed in srv (identity accounts, OAuth, setmeta/getmeta, controllerresync, createsubblock, agentanswer, setconfig) and their stubs generated
- RPC stubs: the last generatable ones (auth start/poll, bundle upserts) are generated; dead stubs and the telemetry calls that never reached srv are removed; 298 of the 306 former hand-written stubs are now generated
- The last hand-written RPC stubs are gone: revealing a pane in another workspace now finds it, and calls to commands srv never had (resolveids, setrtinfo, workspacelist, auth.submitapikey) are removed
- The Codex review check now says when Codex's findings on an earlier commit are waiting on a re-ask, and fails when only docs changed since.
- The broker event envelope (MuxEvent) is generated from srv instead of hand-written; a spec proposes typing the event payloads
- The Swarm shows the summary line of agents on this computer's other AgentMux channels and on LAN hosts, under their status. A new setting (Settings, Devices) stops sharing your agents' lines; it is on by default.
- A paired phone's pane list no longer calls an agent pane with no agent started in it "Terminal".
- Screenshot tooling: publish.mjs and refresh.mjs can publish into agentmux-landing from its manifest (WebP stills, MP4 clips with posters)
- Your signed-in devices see each agent's summary line for this computer's agents, over the cloud and on the local network, when sharing is on (Settings, Devices).

## 0.59.21 — 2026-10-12

- Terminals keep the window responsive while it is resized on machines where resizing a terminal is slow
- macOS: browser panes keep up with the window edge while it is resized, and settle as soon as the drag stops
- The Editor's document tabs now use the same tab bar, keys, saving and tab moves as Media's, so a tab feature works the same in both and is built once. Media's tab bar gains the Editor's single full-width line under the tabs.
- Drag an Editor or Media tab near the edge of any pane to open it in a new pane on that side, or right-click a tab and choose Move to New Pane.
- AgentMux now records which MCP servers each running Claude agent actually has (connected, failed or needing a sign-in, and where each comes from), ready for Connectors to show.
- Connectors → MCP servers opens with In use now: every MCP server your running agents actually have, wherever it comes from (built in, the catalog, claude.ai connectors, account or project config), with each agent's status: connected, failed or needing a sign-in.
- macOS: a window with a browser pane open can be resized from its edges again
- WhoIsWorkingOn now lists other agents' open PRs that touch what you ask about, on any computer, and can check a PR's files; an agent opening a PR is told if other agents on this computer are working on the same files.
- macOS: browser panes move with the window while it is resized, so a page no longer trails its pane
- Windows: Escape while dragging a tab or pane tab out of the window now cancels the drag instead of opening a new window
- fix(agent-pane): scrolling up stops paging older turns in once the pane holds its 1 MB live feed, and "Show agent history" appears right away instead of only after returning to the bottom
- fix(dev): Linux task dev windows match their .desktop file again, and task dev warns when a snap-installed task hides the icon
- A Grep call in the agent pane now shows where and how it searched (folder, file filter, flags, output mode and limit), not just its pattern
- docs: macOS testing findings log
- Agent pane: drop the "Woke up" line, which landed on the user's own turns and made the send flash; the status bar's token counts look like the other stats
- docs(analysis): Linux window paint — what the Windows and macOS resize work gives Linux, measured, and what Linux still needs
- Connectors → MCP servers says when a running agent should have a catalog server but doesn't: "Not loaded by AgentY and Korp. Restart them to apply." A server you bind, or switch on for all agents, reaches an agent only when it next starts.
- Swarm: agents on this machine's other channels and on LAN hosts now show a status chip (working, question or idle), as your own agents do.
- Esc now cancels a tab or pane-tab break-off on macOS and Linux too, not only on Windows: AgentMux reads the mouse button when the drag ends, and on Wayland, where it can't, the Escape key that ended it.
- An agent restarted before its first message (for example by a model change right after switching its account) no longer shows "Agent encountered an error", and shows one "Given to the agent" card instead of two
- After an account switch (or any fresh session that continues a pane's conversation), the agent pane now shows a short ambient note once the "Given to the agent" card is written: where things stand, then "How can I help?"
- macOS: dragging a window tab onto a torn-off window's tab strip moves it there again; torn-off windows were invisible to the redock hit test.
- The Windows portable download is now a .7z (solid LZMA2) instead of a .zip: 127 MiB instead of 205 MiB on 0.59.19. Windows 11 opens it directly; Windows 10 needs 7-Zip. task package now needs 7-Zip.
- Linux: dragging a window tab onto another AgentMux window's tab strip moves it there, on X11 and Wayland, instead of tearing it off into a new window.
- On Windows, dropping a pane onto another AgentMux window moves it into that window's active tab; the receiving window ignored such drops. A window tab merges only onto another window's tab strip and tears off anywhere else, as in Chrome.
- fix(remotes): a dropped SSH terminal stays open and says so, two aliases for one account no longer share a login, and a host's status is what its connection is
- In the Swarm, an agent that is working or waiting on a question now shows the same small ASCII spinner as the agent pane's status line, instead of a pulsing red dot. An idle agent keeps its still green dot.
- perf(ws): send queued startup messages at once when the socket opens; GetFullConfig no longer waits 1.3-1.8 s behind them on macOS launches
- perf(srv): cache the login-shell PATH so macOS launches no longer spend 1-2 s running the user's shell before the window can start
- perf(cef): start the window and pane pools once the main window has loaded, not when its browser is created, so startup doesn't run three renderers at once
- perf(macos): build the DMG with LZFSE instead of LZMA; launching from or copying out of a fresh mount reads the app about 10x faster (DMG 170 MB -> 223 MB)
- perf(srv): re-read the disk list and free space every 30 s instead of every second; per-tick disk I/O rates are unchanged
- fix(srv): shut down when the launcher exits even though its stderr is gone; macOS 'Quit & Reopen' no longer leaves srv running and the app unopenable
- fix(launcher): on macOS, a Quit from AppKit (Dock, logout, System Settings' Quit & Reopen) now runs the launcher's teardown of the host and srv instead of exiting on the spot
- fix(launcher): if an srv left behind by an earlier launch still holds the data dir, stop it and start fresh instead of failing to open
- macOS builds check that the CEF framework has the fix for browser panes in a second window, which used to crash the app

## 0.59.20 — 2026-10-11

- Your devices see this computer go offline at once when you quit AgentMux, sign out of MuxBus Cloud or turn off the new "Publish this computer to my devices" setting. Dev builds, headless installs and isolated homes no longer publish, and Settings says why.
- Tower: the selected agent's CPU and memory over the last 10 minutes, as two small charts with a tooltip under the pointer
- feat(macos): srv, mcp and bashwrap show in Activity Monitor with the AgentMux icon, each in its own helper app
- Tower: in a narrow pane, a process's executable name is cut short instead of running into the CPU column.
- Agent bundles can carry widgets: importing a bundle offers the sandboxed widgets it holds, each with who signed it and what it may do, and each asks for your approval before it runs. bundle.export can include installed widgets.
- docs: the keyboard shortcuts page lists the hidden mouse and gesture tips, from the same table as the Help pane
- When an agent starts editing a file another agent is also changing, it gets a short note naming them.
- feat(help): Help lists the terminal's and editor's built-in gestures (Alt+click, word/line select, multi-cursor, block select, next match) on macOS and Linux
- Settings → Widgets can browse the AgentMux widget catalog and install or update its sandboxed widgets. AgentMux checks the catalog's signature and each widget's files and author before asking for your approval.
- The compaction progress bar now shows on the first compaction too, starting from a typical 75 seconds, and is drawn in the agent pane's colour like the status text.
- Agents can say what they are working on with ClaimWork (a file, folder, branch or topic, with a note); other agents see the claim in WhoIsWorkingOn and get a note when they edit a file inside it. ReleaseWork releases it, and claims lapse on their own.
- Files: middle-clicking a folder opens it in a new tab on Windows too (Chromium's autoscroll swallowed the click), and the Help pane's terminal and editor gesture tips now show on Windows
- Legal notices corrected: LEGAL.md no longer claims a California registration or an AgentMux trademark, the copyright line no longer says "All rights reserved" next to the open-source licence, CONTRIBUTING.md no longer mentions a contributor agreement that doesn't exist, and the company name reads "AgentMux Corp." in the About box and Windows file properties.
- Closing a tab no longer asks for confirmation by default. To be asked, turn on Settings → Window & Panes → Confirm before closing a tab.
- Screenshot tooling: a chrome suite (menus, status bar panels, every Settings tab), a verify check per shot, and redaction of the machine's names and addresses before capture
- Source files derived from Wave Terminal carry Command Line Inc.'s copyright notice again, alongside AgentMux's, as the Apache License 2.0 requires.
- AgentMux now uses the free Font Awesome icon set (open licences), in place of the Pro icon fonts it had inherited without a licence. A few icons look slightly different; icon names saved in your config keep working.
- Restore Command Line Inc. copyright notices in 16 more source files that came from Wave Terminal and were later moved
- Screenshot tooling: an agent suite driven by a scripted stand-in for Claude Code, so agent-pane screenshots come from a real session with no account, model or network
- ACKNOWLEDGEMENTS credits CodeMirror, the editor AgentMux actually ships, instead of Monaco
- Screenshot tooling: a memory suite (Memory, Connectors, widget approval) with seeded demo data, and page dialogs no longer hang a capture run
- Screenshot tooling: record.mjs records short GIF/MP4 clips of the UI, declared and rerun like shots, with a drawn cursor and redaction throughout
- Agents started on v0.59.19 have their AgentMux tools again: the Bash wrapper now starts MCP servers that Claude Code launches through it, instead of refusing them.
- Every AgentMux package now includes the licence texts of the third-party software it contains (THIRD_PARTY_NOTICES.txt), with AgentMux's own LICENSE and NOTICE, in the app's frontend/licenses folder
- Screenshot tooling: refresh.mjs retakes every docs screenshot and recording in one run, and publish.mjs copies them over the images agentmux-docs already uses
- Tower: in a half- or third-width pane the Agents view keeps process names readable (the rail moves above or narrows, the PID column gives way), and the Agents/Processes switch no longer disappears.
- When an agent's AgentMux tools (its MCP server) don't connect, AgentMux now notices, reconnects them, and if that fails restarts the agent once without the shell prefix; the pane shows each step, the agent is told if it gives up, and `agentmux-mcp doctor` explains why from the agent's shell.
- Screenshot tooling: a Swarm screenshot and clip of an agent at work, from the scripted Claude Code
- Connectors → MCP servers: each catalog server says who gets it (bound agents, or All agents) and whether container agents get it too, and agents launched from the picker now get the catalog servers that reach them. A catalog server no longer reaches every agent opened by AgentMux just by being in the catalog; switch on All agents for that.
- Cloud messaging: an AgentMux install now pulls messages and renews agent leases for all its agents in one request instead of one per agent, so relay traffic no longer grows with every open agent. Older relays are still asked one agent at a time.
- Agent pane: a tool call's hover popover now opens only on the tool's own line, so its expanded output can be read and selected; a Markdown file preview gets an "Open in editor" button that opens the file beside the agent, file tree collapsed.
- Tower: memory figures fit their column in a narrow pane, More columns sizes every column and styles its headers like the rest, and the toolbar wraps instead of cutting the machine picker short.
- The muxreview review workflow pulls its reviewer image under the muxreview name.

## 0.59.19 — 2026-10-10

- The agent pane's Working row no longer types the same line out again every second: each new line, including a turn's first, types out once and stays until something new replaces it. The pulsing dot beside it is now a small ASCII spinner in the pane's color. It also no longer shows a false "Rate limited — retrying" whenever Claude Code reports normal usage. The session goal is no longer added, faded, after the current step; it shows on its own when nothing more specific is happening.
- Editor and Media file tabs can be dragged to reorder them.
- A Media pane's file tab can be dragged onto another Media pane to move it there.
- A popup pane opened from a browser pane an agent limited to some sites is limited from its very first page load, so an immediate redirect can't slip past the limit.
- An Editor's file tab can be dragged onto another Editor to move it there, with its unsaved changes and undo history.
- Dev: the real-browser layout tests run in Chrome's headless shell, so on macOS they no longer add Google Chrome icons to the Dock's recent apps.
- fix(panes): a local pane's header no longer shows a "Local" connection chip; remote panes keep theirs
- In a browser, a provider login's page opens in a window opened at your click, so the browser doesn't block it
- Agents' background Bash commands run in the background again, keep the timeout they ask for, and show their description (not AgentMux's wrapper) when they finish
- CI: a non-blocking macOS compile check on PRs that change Rust
- Widgets are now packages you install and approve: Settings → Widgets lists them, a widget runs only after you approve it there, and it asks again whenever its files change.
- Browser panes get a Home button and a Profile button. The Profile menu opens a new Incognito tab in the same pane: a tab with its own cookie jar, separate from your normal browsing and from every other Incognito tab (Windows for now).
- Cross-instance agent messages are verified by the sending agent's own ID, so an agent that moved to another AgentMux instance no longer arrives as unverified
- Media viewer: scroll to zoom an image about the cursor, drag to pan, double-click to switch between fit and actual size, and + - 0 1 or the arrow keys from the keyboard.
- Agent messages between machines on the LAN now carry the sending agent's ID, recorded in the delivery audit log as claimed by that LAN path
- An agent's messages and UI-automation requests on its own machine are verified by its agent token, so an outdated signing key no longer marks them unverified
- Widgets can now run sandboxed: a package of plain HTML and JavaScript runs in its own isolated frame and talks to AgentMux through the new widget SDK (@agentmux/widget-sdk), with starter samples for plain JavaScript and React + Vite.
- Browser panes can browse as named profiles: create one from the Profile menu, give it a name and colour, and its tabs keep their own sign-ins on disk, apart from Personal and Incognito. Manage profiles in Settings → Browser.
- Sandboxed widgets can now keep their own data, reach the web origins they declared, open and save files you pick, copy to the clipboard, and see and message your agents, each only with the permission you approved. New samples: notes, a GitHub PR dashboard and ask-an-agent.
- Agents can build a widget for you: they install it with the new WidgetInstall tool, you see what it asks for and approve it (an agent can't), and they open it with OpenWidget. WidgetList shows what's installed.
- Agents can open a browser pane Incognito, or in a browser profile you've let agents use (Settings → Browser, "Agents may use it"), with OpenBrowser's new profile option.
- Media panes show their tab bar with one file open too, as the Editor does, so the file's tab and the "+" for a new tab are always there.
- Comments: fix or reword the 162 references to files that no longer exist; the checker stops flagging property accesses and test fixtures
- feat(browser): named browser profiles work on Linux and macOS (Incognito tabs stay Windows only for now)
- An empty Media document tab is called "New Tab", with no icon and no gap where one would be; tabs showing a file keep their icon, and the pane itself is still titled "Media".
- Agents' Bash commands now stream through Claude Code's shell prefix instead of being rewritten, so your own deny and ask rules for Bash apply inside AgentMux, and the CLI sees the real command
- Add remote is one field, user@host:port (the port optional: your ssh config's, else 22); a name, identity file and jump host are under Advanced. A remote with just a destination is saved in AgentMux's settings without touching ~/.ssh/config.
- Docs: plan to verify every Help pane shortcut on Windows, macOS and Linux and drive them from the agent App API
- Tower's Agents view: a rail of the agents running here, by color, with what each costs, and the selected agent's processes as a tree (rustc.exe ×6 under cargo under the agent's shell)
- Splitting an editor or media pane now opens an empty pane of the same kind, keeping the editor's settings, instead of a second pane with the same documents open.
- feat(app-api): ListShortcuts, RunCommand and PressKeys run the Help pane's shortcuts for agents, in their own window
- The widget SDK is on npm as @agentmuxai/widget-sdk: install it for its types, or to bundle a copy into a widget.
- Windows: AgentMux Server, the MCP bridge and the shell wrapper show the AgentMux icon and a readable name in Task Manager, and the main process names its build; macOS: the CEF helper apps carry the AgentMux icon.
- Linux: AgentMux Server shows as agentmux-srv in ps, top and system monitors instead of a truncated name that changed every release; its document-parsing child shows as agentmux-srvdoc.
- Tower: AgentMux's own processes say what they are (Main process, Renderer, GPU, Network service, Server, Launcher), instead of the same executable name repeated.
- fix(files,shortcuts): the Files pane no longer breaks with a stale-read error when a listing drops a selected row; PressKeys moves the caret to its target pane; ⌘I refocuses from a terminal; agents can't trash on macOS (no undo there yet); and the verify script picks the right window and keeps Files rows in their folder
- Incognito tabs now work on Linux and macOS, and a Personal tab in a second window keeps your real sign-ins there instead of a temporary session. Both come from a fix in AgentMux's CEF build.
- Tower: each renderer says what it serves, such as "Renderer · window Main", "Renderer · browser pane github.com" or "Renderer · pool window (idle)".
- In a browser pane, Ctrl+Shift+N (Cmd+Shift+N on macOS) now opens an Incognito tab, as its menu says, instead of a new window.
- fix(browser): a sign-in popup that closes itself no longer freezes AgentMux on Linux and macOS
- When an agent needs you, its call to action now stands out: a fluorescent attention colour in every theme, a filled main button that glows gently, and a heavier banner or panel, for browser hand-offs and approvals, questions, tool permissions, SSH consent, memory adoption, saved-credential approval and widget installs.
- fix(layout): minimized panes keep a header-sized chip under chrome zoom instead of showing their content or clipping the header
- docs(plan): a plan to iron out the kinks found while verifying the shortcuts on macOS, Linux and Windows
- When an agent waits for you, you now hear it for every kind of request, not just questions: tool permissions, browser hand-offs and approvals, SSH consent and widget installs play the waiting tone, flash the pane's tab in time with it, and show the OS notification. Switching tabs no longer silences a question that's still waiting.
- Tower's Processes view groups every process under the agent that started it, in the agent's color, with Terminals, AgentMux and the rest (by app) after; a search shows each match under its owner
- fix(app-api): RunCommand/PressKeys targets can name a pane tab (it becomes the visible one), and PressKeys waits for the caret before refusing
- fix(files): on macOS, undo puts an item back from the Trash; agents can move files to the Trash there again
- Dev: the shortcut verification script's Files rows that change files on disk now run only in a temporary folder it makes itself and removes afterwards, and are refused if the Files pane has left it. Editor rows take a plain-text editor (--editor-text) for save, Save As and find. DevTools calls time out instead of hanging.
- Tower: going from an agent in the Agents view to Processes shows only that agent's processes, with Show all to see everything
- fix(app-api): A4 — the editor's Save keys count as resolved only when they apply, and PressKeys reports a dialog that closed itself
- docs(spec): a spec for showing the Help pane's hidden gestures (modifier + mouse, double- and middle-click, drag and drop, pane-local keys)
- Tower: a process an agent ran that exited in the last minute stays in its tree, dimmed, with the CPU time it used; More columns adds CPU time and peak memory
- fix(windows): A5 — a pre-warmed pool window says so in its title and a data-pool-window attribute until it's claimed, so DevTools clients can tell it from a real window
- fix(browser): on Linux, opening a menu over a browser pane no longer shows a hidden tab's page at the window's corner
- Tower: the process an agent's Bash call runs says which call it is, as the agent described it (⟵ Run the srv tests), in the Agents tree and the Processes list
- fix(terminal): a new local terminal without a folder starts in your home folder, not in the folder AgentMux was started from
- dev: a dev build logs why Vite fully reloads the page
- Dev: scripts/verify-shortcuts-l3-linux.mjs presses each Linux shortcut key through ydotool and reports whether it reaches AgentMux or the desktop takes it first, skipping the keys GNOME binds and refusing to run unless the AgentMux window has keyboard focus.
- A tab in a pane you haven't selected drags on the first press (it took two), and when you close the document tab in front, the tab that takes its place gives a short bounce, so the change shows even among tabs of the same name.
- feat(app-api): A3 — agents can close a pane with RunCommand (through ClosePane's 15-second undo) and paste into a terminal (guarded against running a line)
- perf(markdown): a streaming message's open block (code fence, paragraph, list item, table cell) updates its text in place instead of being rebuilt on every commit
- chore(deps): drop unused Rust deps (cef: tokio-tungstenite, futures-util; launcher, mcp: dirs) and gate unused deps in CI with cargo machete
- Agents can ask who else is working on a file, repo, branch or topic (WhoIsWorkingOn), and see each other's goal, branch and uncommitted files.
- feat(help): the Help pane shows 34 hidden gestures (modifier + mouse, double- and middle-click, drag and drop, pane-local keys), each tied to the code it describes
- Waiting-for-you follow-ups: a window opened while an agent is already waiting on you hears it; a tool permission now shows as "Waiting for you" like a question; browser hand-offs can be left out of the tone (Settings → Sounds); and switching tabs no longer marks a waiting question as answered.
- perf(frontend): ship only the two Shiki themes the app uses instead of all ~65 (-1.2 MiB JS)
- feat(app-api): A2 — RunCommand and PressKeys reach a pane in any tab of the agent's window, switching to that tab
- fix(layout): A7 — a new tab doesn't give the agent picker keyboard focus; the first other pane gets it
- fix(files): the Files pane no longer swallows global shortcuts like ⌘/, Ctrl+Shift+↑/↓ or Shift+⌘PageUp while it has focus
- fix(macos): pane zoom with scroll, Swarm's zoom keys and the agent pane's search use ⌘ on macOS like the rest of the app; Help shows those tips
- Widgets can add command palette entries and status bar items: declare them in widget.json, and a running pane updates its items with ui.setStatusItem and hears its commands as the command event. The status bar is now a registry, and the PR dashboard sample adds both.
- docs(plan): kinks plan status — A2, A3, A7 and the macOS L3 pass done
- docs(plan): Linux real-key results — every Linux key reaches AgentMux except pane:swap
- Linux: swapping a pane with its neighbour is now Ctrl+Shift+S, then Shift+Arrow, because GNOME uses Ctrl+Alt+Shift+Arrow to move the window to another workspace. Windows and macOS keep their keys; the Help pane and the shortcuts page show the Linux key.
- Shortcuts: a chord's second key can have a modifier. Pressing Shift (or Ctrl, Alt) on its own no longer cancels a waiting chord, and the second key goes to the chord before a pane such as the Files list can use it.
- Widgets can be signed: a widget.sig makes the install prompt say who published a widget, and warns when a later widget of the same publisher is signed by another key. The SDK's agentmux-widget command signs and checks packages; Settings → Widgets lists the publisher keys AgentMux remembers.
- fix(help): the Files Space toggle tip shows only on Windows and Linux; on macOS Spotlight and the input-source switch take that key
- perf(fonts): Hack Nerd Mono's 10,071 icon glyphs ship once in a shared file instead of in all four styles (-2.9 MB)
- fix(cef-build): cef-verify-patches.sh no longer false-fails on Linux, and its no-op check works there
- chore(deps): declare npm packages the frontend imports but relied on hoisting for, drop unused parse-srcset, and gate npm deps in CI with knip

## 0.59.18 — 2026-10-09

- Tool previews render through one pipeline: tabs show 2 columns a level in code wherever the line number ends, code and command output scroll instead of wrapping mid-word, diff highlights span the whole line, streamed output looks the same as the finished result, and leftover terminal escape codes no longer show.
- Popup windows a page opens now show the site's address first in their title bar (for example "accounts.google.com — Sign in"), so a page can't make its window look like another site's.
- The Settings pane and the settings template now show the defaults the app actually uses when a setting is unset: terminal font size 15 (font Hack), scrollback 2000 lines, predictive echo on with a 0 ms threshold, copy-on-select off, pane gap 3, window opacity 80%, magnified pane opacity 1.0, and the pane number overlay on.
- The working row names a background task that joined a turn as a finished task, the same words the away summary uses.
- Agents can limit a browser pane they open to the sites a task needs (OpenBrowser allowed_origins). If the page tries to go anywhere else, the navigation is stopped and you're asked in the pane to Allow or Block.
- A memory re-injection that was a session's last turn no longer hides the next session's live messages; history already handled this.
- App API routes (memory, Global Memory, presets, identity, self) now answer 404 instead of 400 when the thing asked for does not exist, matching the naming routes.
- The Swarm row says "Waiting for you" whenever an agent is waiting on your answer, even once it has a title, as the agent pane already did. A rate-limit retry longer than a minute reads as minutes and seconds ("retrying in 1m 15s").

## 0.59.17 — 2026-10-09

- Session titles, subagent and workflow names, previews and narration now use the same strict reply format as the next-message suggestion, so the model's notes to itself and refusals can't reach a title or name; subagent names no longer come out as "I cannot access the repository…".
- Browser panes: a popup a page opens from a click (a sign-in or confirmation window) now opens as a browser pane beside it, signed in like its opener, instead of in your system browser; an agent driving the pane can drive the popup too
- Subagents in the Swarm and the activity dock are named as soon as they start, from the short description the agent gave them, with no extra model call. Workflow members, which have no description, are still named on demand.
- AgentMux's own background model calls (titles, suggestions, names) get more time before giving up, so fewer are paid for and then thrown away, and the total number running at once is now capped.
- Next-message suggestions now work in Codex, Gemini and other non-Claude agent panes: the pane sends its own conversation instead of the server reading a file it can only parse for Claude.
- The status bar's token totals now include every call AgentMux makes on its own (recovered titles, workflow names, previews, narration and running summaries), and a subagent in the activity dock is labelled the same way as in the Swarm.
- Remotes is now a section of Connectors, beside Accounts and MCP servers; a saved Remotes pane opens there. The agent pane's Mode / Model / Effort panel keeps its size when you change something in it.
- A lapsed MuxBus sign-in is now visible: the status bar shows "MuxBus: sign in" (or "MuxBus reconnecting…" after two minutes), one OS notification says so, Settings › Paired devices has a MuxBus line with Sign in / Sign out, and agents get an [AgentMux] note when cloud messages pause and resume, including what expired meanwhile. Late deliveries are marked with when they were sent.
- The agent pane's Working row now times and counts the whole turn instead of restarting at each internal CLI pass (a queued message, a jekt, a finished background task), and the Worked line reports that whole turn: its time, output, cost, steps and passes. An agent that Claude Code wakes for a finished background task now shows as busy.
- CI: a release PR (only the version moving) skips the Rust, frontend, specs-index and srv image builds; the quick gates and release consistency still run
- Settings > Devices has a new "Show MuxBus Cloud in the status bar" toggle. Turn it off to hide the cloud dot next to the host name and the cloud sign-in block in the host menu if you don't use MuxBus Cloud. It is on by default, and LAN is not affected.
- An agent turn started by something other than you (another agent's jekt, a GitHub notice, a scheduled run, a finished background task) now says so: the Working row opens with what started it, and the Worked line names it and lists what joined the turn.
- The agent pane's Working row now says what the agent is doing: the command it is running in the agent's own words, the files it reads or edits, a subagent's task, the step of its plan, a slow wait for the model, or that it needs your approval or answer. Quick calls never flash by, and the line changes only when there is something worth saying.
- Agents can now tell which AgentMux they run in: every agent and shell gets AGENTMUX_VERSION, AGENTMUX_BUILD (a local build's exact label) and AGENTMUX_INSTANCE_CHANNEL, and the Environment note tells agents to read them.
- New Tower pane: a read-only task manager showing CPU and memory for each pane and everything it started, for AgentMux itself, and for every process on this machine, with no administrator rights needed on Windows, macOS or Linux
- Tower can show another machine's processes: pick an SSH host or a WSL distribution and see its busiest and largest processes, sampled there by AgentMux's helper. Names only, never command lines
- Tower can show another AgentMux computer on your network: copy the pairing link from its Pair a device panel, paste it into Tower, and see its agents and processes if its user turns on sharing
- Browser panes: a popup a page opens (a sign-in or payment window) is now a real popup window inside AgentMux that keeps working with the page that opened it, and an agent driving the pane can drive it too; a new-tab link opens a pane beside it
- Tower's Host view groups processes of the same app, as Task Manager does (for example chrome.exe (46) with its combined CPU and memory), and a Group by app toggle lists them flat
- Bash tool output no longer starts with a stray ^[[1;1R on macOS and Linux, and commands run in a 200-column terminal, so width-aware tools stop folding their output at 80 columns.
- A turn you didn't start (another agent's message, a GitHub notice, a scheduled run, a finished background task) now finishes quietly: its pane gets a dot, and when you come back a line says what happened while you were away. A desktop notification for such turns is a new setting, off by default. "Agent finished" notifications now come once per turn instead of once per internal pass.
- fix(remote): SSH connections on macOS no longer fail right after login with "too long for Unix domain socket"
- The Working row's live status now shows what a subagent is doing inside its task, how far a test run has got ("Running the tests · 41/123"), what the model is thinking about in its own words, and the session's goal muted beside it.
- Docs: move an internal report out of this repository
- UI for multiple windows, the updater, native file pickers and dropped file paths now hides itself when the app's host can't provide it, instead of failing when used.
- Tab and pane tear-off and window transparency settings now hide themselves when the app's host can't provide them.
- The status bar now offers to reload when the window and the backend are different versions, for example after an update replaced one of them.
- The frontend can be built for a host other than the desktop app: a build setting swaps in a different host module, with no change to the desktop build.
- Requests to the backend get their auth header from one helper, which sends none when the app's host supplies no key, so a proxy in front of the backend can add it.
- An agent's browser hand-off is refused right away when no AgentMux window is connected to answer it, instead of waiting until it times out.
- The window now takes the user name, host name and AgentMux home folder from the backend it is connected to, and asks the desktop host for six fewer values at startup.
- The frontend accepts backend endpoints given as full origins (https, wss), for a window served through a proxy; plain host:port endpoints work as before.
- The backend's provider sign-in terminal now answers Claude's startup probe and keeps the sign-in URL whole, the groundwork for signing in to every provider through the backend.
- A provider sign-in that times out or is abandoned no longer leaves its login process running, and starting a new sign-in for the same account replaces the one in progress.
- Window startup no longer depends on running inside the desktop app: any host that sets up the app's interface starts it the same way.
- The context menu's code is shared by every host the app can run in, rather than living in the desktop host's adapter; it looks and works the same.
- The window's own minimize, maximize and close buttons only appear where the app runs in its own window.
- Provider sign-in goes through one login backend, so a host without its own login (AgentMux Web) signs in through the server
- A host without its own login can fall back to signing in a provider CLI in a terminal pane run by the server

## 0.59.16 — 2026-10-08

- Screenshot tooling: capture every widget at three sizes from an isolated instance (capture.mjs --suite widgets --sizes), with a demo project so no shot shows the machine's own files
- Bundles no longer carry MCP servers: they belong to Connectors. On upgrade, MCP servers an agent got only through a bundle are removed (the srv log names each one), bundle exports leave them out, and importing a bundle lists its MCP servers as not imported, to add in Connectors.
- Agent pane: the next-message suggestion no longer shows the model's notes to itself ("Output nothing at all - …"). It's skipped when the agent's last message asks you something, when the turn failed, or while you're typing, and Tab no longer inserts a suggestion that was already hidden.
- MuxBus sign-in is now per channel, and saving it is safe across processes: a read that raced a write is retried instead of signing you out, which was why MuxBus kept logging out.
- After closing a pane, a pane tab or a window tab, or typing exit, the highlighted pane takes the keyboard right away: its terminal, agent composer, editor, search box or filter, so you can type without clicking. Typing on the My Agents picker's cards goes into its filter.
- test(window): the trailing-writer tests no longer fail on a slow CI runner
- Inputs you open now take the cursor right away, so you can type without clicking first: Swarm Broadcast, Find in a terminal (which used to send your search to the shell), the Change connection picker, Open from remote, Deny with feedback, new and edited memories, bundles, skills, MCP servers, accounts and remotes, Drone's New and Add rows, the agent shell drawer when you open it, and the Settings search when Settings is opened from a terminal.
- Browser uploads by agents send the page the file's contents, read from the workspace file srv checked, instead of a path; uploads are limited to 25 MB.
- fix(macos): the login keychain prompt no longer comes back on every upgrade — the backend now keeps the same code identity across versions
- Help has a filter box: open Help (Cmd+/ or F1) and type to see only the shortcuts and tips that match, keys included ("cmd shift" works). My Agents, Personal Memory and Remotes now share the same filter box, and Remotes matches every word you type.
- The Hangar zooms like the other panes: Cmd/Ctrl + and - (0 resets), Ctrl+scroll over it, and the all-panes zoom. The level is kept per pane.
- test(containers): the CLI-install script test skips on a host without coreutils timeout, such as macOS
- Performance warnings (low RAM, low page file, slow backend) no longer push a banner across the top of the window: the status bar's backend dot turns yellow and the details appear at the top of its panel, coming and going as AgentMux recovers.
- fix(srv): an unanswered keychain dialog no longer turns into a stack of dialogs — retries join the read that is already waiting
- A MuxBus sign-in left torn by an older AgentMux running alongside now repairs itself from its refresh token instead of asking you to sign in again, and a channel waiting for sign-in notices one made by another process within a minute.

## 0.59.15 — 2026-10-07

- Copilot, OpenClaw and Pi agents can now talk to AgentMux: its ACP client now speaks ACP v1 (the right handshake, prompt format and session resume), launches these agents with the ACP controller, delivers your messages to them, answers their permission requests, and shows their errors.
- CI accepts the renamed review and agent bots (muxreview, muxagent) alongside their old names.
- Agents can open a browser pane of their own with OpenBrowser and drive it with the Browser and UI tools; the pane shows which agent is driving it, and Take over ends the agent's control.
- Agents can read a browser pane as an accessibility snapshot and click, fill, select and check its elements by reference; they're never allowed to type into password, one-time-code or card fields.
- The pulsing dot in an agent pane's working row is now the pane's color, like the status text next to it.
- Comments, test names and the review bot's name in the app now say muxreview, its current name.
- fix(agents): sandbox (container) agents now start for everyone with Docker. The default image is public and carries no Claude Code; AgentMux installs Claude Code in the container on first start and shows the progress in the pane. A failed image download now says what happened and offers running on this computer instead, and the New Agent dialog stops preselecting a sandbox whose image cannot be downloaded.
- Agent pane: the token count shown when a turn finishes is what that prompt added again, not every call's input summed (it read 2.3m on a 135k context)
- Cloud presence keeps trying after a cloud update (within minutes, not an hour), backs off on outages, works with a wrong clock or an older cloud, and Settings › Paired devices shows whether it publishes, with a Publish now button.
- Agents can upload files from their own workspace into a browser pane, wait for a page, and hand the pane to you for sign-in; a click that submits, sends, pays or deletes waits for your approval in the pane.
- fix(agents): the best-effort process tracker no longer misses an agent process spawned while another scan is running
- Agent pane: the working row shows one token counter, as Claude Code does: the turn's output, growing as the model streams, with ↑ while a request is in flight and ↓ otherwise. When the turn ends, "✓ Worked · time · tokens" shows that turn's output.
- The hamburger menu stays open while you try Themes and Opacities; the agent pane's model/effort panel keeps its text inside it; and a Bash call's expanded preview shows its output, not the command again.
- In Read, Write and Edit rows, a long file path is cut from the left, so the file name stays in view.
- fix(linux): zooming the window chrome out no longer shifts the tab-bar widgets and window controls left
- fix(agent-pane): one-way follow catches the remaining one-frame drops (row remounts, rows scrolled into view, held-tool collapse, padding changes)
- Bash rows cut a long command from the left too, so its end stays in view, like a long path in Read, Write and Edit rows.
- Jekt messages collapse like tool calls: closed by default, held open when one arrives while you watch until it scrolls off, a click pins it open, and sensitive ones start open. Every preview box in the conversation, jekts included, now holds the wheel for a few notches at its edge even when its content fits.

## 0.59.14 — 2026-10-07

- feat(agents): Linux tracks every process an agent starts in its own cgroup, and closing the agent ends them all
- feat(agents): macOS (and Linux without systemd) find and end the processes an agent starts, and closing an agent reports any that escaped tracking
- fix(agents): Windows puts an agent's processes in its job before they run, keeps tracking after a kill, and no longer caps the list at 256
- CI accepts the renamed review and agent bots (muxreview, muxagent) alongside their old names.
- fix(agents): an idle Bash command's whole process group is killed on Linux and macOS, and closing an agent names Docker Compose containers left running in its folder
- Claude agents no longer add a Co-Authored-By trailer or a "Generated with" line to commits and PR descriptions (an agent's own attribution setting still wins), and the repo's trailer check now also rejects "Generated with" lines
- fix(agent-pane): a message sent mid-turn no longer leaves a gap above the composer

## 0.59.13 — 2026-10-07

- Agent pane: Qwen Code panes show the agent's replies and tool calls; Qwen writes Claude Code's stream format, which was being read as Gemini's
- Mux Code: AgentMux installs the published @agentmuxai/muxcode 0.8.0 (the pinned 0.1.0 was never published, so installing it failed), from the public npm registry even where a machine's npm config routes the @agentmuxai scope elsewhere
- Pi is now installed and run through the pi-acp adapter, together with the current Pi package (@earendil-works/pi-coding-agent), and checks Pi's own sign-in. Pi agents also need AgentMux's ACP client fixes before they can hold a conversation.
- Phones can now show each host's platform, whether each agent runs on the host or in a sandbox, how many channels a machine runs, and hosts reachable only through AgentMux Cloud: the LAN fleet feed, discovery replies and a new signed cloud presence record carry this.
- Remotes: right-click a remote pane's header for "Remote settings…", remote panes' tabs show the remote's colour, and "Edit in ssh config" opens the file at the host's line.
- The Knowledge pane is now called Memory (Global Memory, Personal Memory, Skills and Bundles), matching the agent Stash's Memory tab; saved layouts, pins, colors and keybindings that name Knowledge keep working. The new-agent form no longer asks for an account (it uses the provider's first one) and its Memory field is now called Bundle.
- fix: closing a window or quitting the app now lets every agent shut down gracefully (as /quit does), and a relaunch during a quit opens a fresh instance
- Editor: "Open from remote…" (in an empty editor and its right-click menu) picks an SSH host and a path, and opens that file in an editor on the host.
- Remote terminals: when you decline AgentMux's helper on a host (Not now, or Never), a terminal that would have survived disconnects opens as a plain SSH terminal instead of stopping.
- Pane menu: after Paste (or any item) from a pane's right-click menu, the pane keeps keyboard focus, so you can press Enter straight away instead of clicking the terminal again
- Groundwork for giving an agent several bundles: srv stores an ordered Bundles list per agent and adds those bundles' instructions, skills and MCP servers at launch. Nothing picks bundles into the list yet; the pickers come next.
- Agents can start with several bundles. The new-agent form, the launch modal and the agent's Stash (its Startup tab is now Bundles) pick them in order, and each bundle's instructions go into the agent's startup file after Global Memory instead of being sent as its first message.
- Windows: SSH connections use Windows' own ssh rather than Git Bash's, so hosts on your local network are found by name.
- Paired devices can show whether each agent is working, waiting for you, idle, stopped or failed, and for how long: the LAN fleet feed and agent-name list carry each agent's status, and the cloud presence record carries its state
- Memory, Connectors, Warden and Settings keep their section tabs along the top at every width instead of switching to a side rail when wide; in a wide pane the tabs stop growing and sit at the left.
- feat(agent-pane): one-way flow while following — text only moves up, nothing overshoots or scrolls back (agent:onewayflow)
- Pair AgentMux Mobile with this computer from the host menu's new Pair a device QR (one-time code, pinned TLS; the old QR that carried the auth key is gone), watch any agent's pane live and read-only from a paired device, manage paired devices in Settings > Paired devices, and hide an agent from them in its Stash > Devices tab.
- With several windows open, a window you're not using no longer takes focus back from the one you are, which could make windows switch focus between each other endlessly.
- Remote terminals: a terminal on a Windows host, where AgentMux's helper can't run, opens as a plain SSH terminal instead of reconnecting forever.
- fix(top-bar): widget labels drop as soon as they'd squeeze a tab; tabs shrink only once widgets are icon-only
- fix(agent-pane): the working-status text is the pane tab's color, not the theme accent
- Panes on this computer show a "Local" connection chip in their header, so you can switch a terminal to a remote from there; Ctrl+Shift+G on a local pane no longer crashes it.
- The retired identity-bundle and memory-bundle terms are gone from the README's alpha warning, an error message, the seeded AgentMux Development bundle and the code's comments: an agent binds accounts directly and takes bundles.

## 0.59.12 — 2026-10-06

- Agent pane: tool hover panels on wide panes no longer reach far past the pane; the overshoot stops at a readable width (about 120 characters), so thin panes still get room and wide panes get none
- The Instance panel's Build Time is shown in UTC with a 24-hour clock (e.g. "Oct 6, 2026 15:04 UTC"), so it reads the same on every machine and matches CI logs.
- Resizing the window stays smooth with many tabs open: hidden tabs no longer lay out on every frame of a resize, so the new area paints right away instead of showing grey.
- The new-agent Name field now starts empty with "Choose a name" ghost text for every provider, instead of pre-filling the provider's name, and a duplicate name gets a plain-language error.
- Dragging the window edge no longer sends the page work on every frame unless Shift is held, and saving the window's position no longer starts a thread each time.
- Terminals and System Info charts resize along with the window as you drag it, instead of staying at their old size until you let go.
- Window tabs you colour now use the softer pane-tab tones (quiet when idle, stronger when selected, in dark and light themes) instead of a solid fill with white text.
- The command palette and Settings search list what you typed first: an exact name comes first and look-alikes are left out, while a typo still finds a match.
- A Swarm broadcast now carries your full authority, the same as typing it into each pane: "finish the PR, then quit" lets an agent quit itself when it would from a typed message.
- Agent installers: Antigravity now points you to Google's own installer (it was never on npm, so every install failed) and is found right after installing; Claude, Qwen, Gemini and Pi check for the Node.js version they need before installing; Gemini's card says it needs a Gemini API key; Pi no longer shows another product's name and logo; failed installs are now logged with their npm output.
- Resizing the window no longer lags in a tab of agent panes: the tab is no longer restyled in full on every frame, and System Info charts follow the drag without rebuilding each frame.
- Agent pane: the context compacted card shows the context's real size after compaction (from the next reply), instead of the summary's size, which read as if compaction had shrunk the context far more than it did
- Resizing the window no longer stalls at a few widths: an unused Tailwind utility made each of them restyle and relay out the whole tab.
- Tabs with several terminals keep up with a fast window drag: terminals now take turns resizing, at most two per frame, instead of all resizing in the same frame.
- Antigravity agents now work: AgentMux drives the real agy CLI (its own output format, the prompt passed on the command line, the right flags, resume and model list) and uses agy's own sign-in instead of requiring a linked account.
- Agent pane: Copilot and other ACP agents' replies, thinking and tool calls now show in the pane; the ACP reader expected a message shape no ACP agent sends, and each turn now ends cleanly
- A middle-click on a link now opens the page in a new AgentMux browser pane, and no link can replace the AgentMux window itself any more: a normal click still opens the system browser.
- Agent pane: Kimi panes run again; current kimi CLIs refused AgentMux's empty -p placeholder before reading the prompt
- Agent panes keep up better during a window drag: each pane measures its resized messages in one pass instead of one layout per message.
- A history read whose index is unavailable no longer loads a large transcript whole under the store lock (it returns an error the pane retries), and a read served from an index an append had outrun is logged
- Browser panes now keep up with a window resize: they move together, a frame or two behind the page, instead of trailing it by half a second.
- Transcript reads (opening an agent, scrolling its history) use their own read-only database connections, so they no longer wait behind other agents' writes
- AgentMux keeps the conversation-history index between launches, so the startup scan re-reads only transcripts that changed instead of every transcript on the machine
- A fresh channel or build no longer creates an unbound memory bundle for every agent defined only in the shared registry, and an agent's recorded bundle that isn't visible here is replaced instead of being re-minted each time
- New open-latency benchmark (scripts/benchmarks/agent-open.mjs): opens agents in a running instance and fails when an open misses its time budget

## 0.59.11 — 2026-10-06

- fix(statusbar): the version panel no longer shows a MuxBus row or Sign in button; sign-in stays in the network panel
- Bash tool calls are no longer one block of green. In the hover panel, a heredoc's body is coloured in its own language (TypeScript written with cat > a.ts, Python read by python -, commit messages as Markdown, and so on), and a body of unknown language shows as plain text. The collapsed row and its hover popover colour the command too. A hover popover wider than its pane now spills over the side with more window: to the right for a pane at the left edge, to the left for one at the right edge, and evenly for a pane in the middle.
- The editor's file tree is hidden from its own toolbar (a new first button) and shown again from the start of the document bar; the pane header's icon no longer toggles it.
- Example paths in tests and docs use a placeholder username instead of a real local account name.
- Tearing a pane off into its own window no longer sometimes opens a blank white window. Two pre-loaded windows created at the same moment could swap identities, so the tear-off showed one window and sent the pane to the other.
- My Agents tiles: the actions chevron and its panels now sit on their own tile whatever the tile's height
- Agent pane: the context meter shows the real context size and the model's real window. A freshly opened pane could show "17m / 200k"; it now reads the last API call's prompt against the window Claude Code reports (1M for Sonnet 5.5). After a compaction the meter waits for the next reply instead of showing a far-too-small number, a model switch blanks the window until the new model replies, and the meter no longer resets after a slash command, an archive/restore or a failed memory reinjection.
- Every pane type now has its own default color (Terminal blue, Browser amber, Editor violet, ...), used for its border, tab pill and header tint until you pick one; pane:colors in settings.json changes a type's color
- Agent picker filter: typing an agent's name lists the names that contain it first; near-misses only appear when nothing matches
- Top-bar widget icons and Launcher tiles now carry a faint tint of their widget type's color, and follow it when you change it
- Settings → Appearance has a new Widget colors section for choosing the pane color of each widget type, or none. A pane's Pane Color menu can also apply its color to every pane of that widget type.
- The agent pane keeps about 1 MB of finished conversation (was 5 MB) before older turns move to History, so panes stay lighter and open faster
- A fresh agent session no longer gets its memory a second time after its first turn, with a notice wrongly saying its context was just reset.
- Added a shared set of outline-style buttons, tabs and form controls that the app's panes and dialogs will move onto, replacing their solid-colour buttons.
- Settings now uses outline-style buttons, switches and inputs instead of solid colour blocks, with one section list that turns into icons, then top tabs, as the pane narrows.
- The new-agent dialogs now mark the main action (Create or Launch) as an accent outline and Cancel as a neutral one, instead of two identical solid buttons.
- Buttons across the app, including the Close tab and other confirm dialogs, are now outlines in the theme's colours instead of solid blocks with a lime-green hover.
- The backend logs where a slow history read spent its time, and which code held the transcript store's lock for a long time, so a stalled agent open can be traced
- Connectors, Knowledge and Warden now mark the open section with a thin accent line instead of a solid block, matching Settings and the agent pane's Stash tabs.
- Opening an agent reads about 1 MB of its conversation instead of the last 10,000 lines (about 5 MB on a busy agent), so long-running agents open faster; older turns still load by scrolling up
- An agent pane shows within 1.5 s of opening even while its conversation is still loading, with the composer usable and a Loading conversation note over the transcript
- Bundles' New, Save, Edit, Delete and bind buttons are now outlines instead of solid colour blocks.
- The Shell button's open state, the fork buttons, the question panel's Submit and the agent identity dialog's Done button are now outlines instead of solid colour blocks.
- Buttons in Connectors' account forms and sign-in panels are now outlines instead of solid colour blocks.
- Memory editor, memory history, Personal Memory, MCP and Skills buttons are now outlines instead of solid colour blocks.
- The status bar's Restart, Instance panel and Maintenance buttons, the LAN discovery switch and Drone's buttons are now outlines instead of solid colour blocks.
- The top bar now starts Agent, Swarm, Knowledge, Hangar, Connectors. Swarm moves up to sit next to Agent.
- The Files toolbar and the Remotes pane now use the same outline buttons as the rest of the app, with square corners.
- Toolchain, the Swarm fleet toolbar and the editor's Preview / Source / Split switch now use the app's shared outline controls.
- A terminal pane's header menu now ends at Pane Color. The old terminal items below it are gone (theme, font size, zoom, transparency, restart, startup and debug options); a host's durable-session setting and its sessions list are in the Remotes pane.
- Opening an agent no longer stalls for many seconds when its new session starts writing during the history read; updating the conversation index appends new entries instead of rewriting it, so opens of long-running agents are faster
- Agent pane: the context meter counts down to where Claude Code actually auto-compacts, as the CLI reports it (honouring CLAUDE_CODE_AUTO_COMPACT_WINDOW and similar settings), and shows no countdown when auto-compaction is off
- Opening an agent from the picker goes straight to the logo and then the conversation; the picker's text no longer fades out on top of it
- A reopened agent whose subagent backfill is still running shows within 1.5 s too, instead of staying covered until the backfill finishes

## 0.59.10 — 2026-10-05

- feat(swarm): a Stats button in the Swarm toolbar opens a panel with the outcomes of AgentMux's own model calls (titles, names, suggestions); the unused Groups picker and the Instance panel's Titles row are removed
- test(srv): the rest of the subagent watcher tests remove their temp folders even when a test fails
- feat(agent-pane): scrolling past a preview's edge skids a few wheel notches first, with a line on that edge, so a preview under the pointer can't be scrolled past by accident; tool previews do it even when they fit without a scrollbar
- feat(remote): every package carries the SSH host helper for all four platforms, so files and durable sessions work on a new host without downloading anything; releases no longer publish it as separate files
- fix(help): the shortcuts list packs into as many columns as the pane is wide and balances the sections, so there are no blank gaps beside long sections
- fix(remote): per-connection settings in settings.json (connections.<name>) now take effect, and srv gains the Remotes list, recent connections and per-connection settings writes for the Remotes pane
- A Remotes pane lists every remote machine (SSH hosts, recent connections, WSL) with its status, platform, helper and sessions; open a terminal or files there, and pin, hide, nickname or colour it.
- The Armory is split into two panes: Connectors (Accounts, MCP servers) and Knowledge (Global, Personal, Skills, Bundles). Every link opens the right section, saved Armory panes and layout files move over on their own, and the widget bar now pins Agent, Connectors, Knowledge, Swarm, Hangar, Terminal, Editor, Browser, Messengers, Sysinfo and Help by default.
- Error messages, the spawn-refusal text and the Global Memory tool descriptions agents read now point to Connectors → Accounts and the Knowledge pane instead of the Armory; the bundle file dialog says "Agent bundle".
- AgentMux now asks before installing its helper on an SSH host (Install, Always, Not now, Never), with a global default in Settings → Terminal and a per-host one in Remotes; Remotes can also remove the helper from a host.
- Bundles now export as Agent Bundle Format v0.3: the manifest is bundle.json, its schema is agent-bundle/v0.3, and who a bundle was made for is an optional suggestedFor hint. Every older .abf file (armory.json, v0.1 and v0.2) still imports.
- Remotes show everywhere a pane can be remote: the connection picker lists them in the same sections with nicknames and colours, plus Manage remotes…; a remote pane's chip shows its nickname and colour, with a colour stripe along the pane's top; Hangar's Remote places follow the same list.
- Bundles no longer carry a provider: a bundle can be bound to any agent, and the agent's own provider decides which CLI it runs. An agent's provider is now fixed once set (fork the agent to run it on another provider), and an upgrade migration first gives every agent the provider it already runs with, so no agent changes CLI.
- Remotes can add an SSH host: Add remote appends a Host block to ~/.ssh/config (after showing you exactly what it writes, keeping a copy of the file, and refusing an alias it already has); each SSH host can be tested, and opened in your ssh config.
- Remotes lists the agents you have always allowed on each SSH host, with Revoke to make an agent ask again.

## 0.59.9 — 2026-10-04

- fix(statusbar): the left group no longer wraps onto extra rows; the sideways-shift fix stays through overflow: clip
- fix(tabbar): a blank drag square stays between the last tab and the widgets, so a full tab strip can still drag the window; the active tab scrolls into view
- feat(armory): delete an account from its right-click menu; account details open in a panel under the row; deleting keeps conversation history and reports a login it couldn't remove
- fix(keys): shortcuts stop firing over typing - a terminal keeps readline's Alt keys, Ctrl+P and Ctrl+[ (terminal clear on Windows/Linux moves from Alt+K to Ctrl+Shift+L); text fields keep word selection; a key a pane or the editor handled no longer also runs a global shortcut; Ctrl+Shift+K asks before replacing a pane
- fix(keys): the numbered pane overlay shows again while Ctrl+Shift is held; removed dead keyboard code and the unused app:globalhotkey setting
- feat(keys): one shortcut table drives every key, hint and menu. Windows/Linux: window, tab and pane shortcuts move from Alt to Ctrl+Shift (new tab Ctrl+Shift+T, close pane Ctrl+Shift+W, split Ctrl+Shift+D, palette Ctrl+Shift+P, tab N Ctrl+1-9), so Alt+letter reaches the shell. New: Settings Ctrl+, / Cmd+,, shortcuts sheet F1, next/previous pane F6 / Shift+F6, new agent pane. A terminal keeps every key except an explicit skip-list. The help pane, menus, palette and tooltips show the real keys for your platform.
- feat(keys): new shortcuts - swap the focused pane with a neighbour (Ctrl+Alt+Shift+arrows), resize panes (Alt+Shift+arrows, Ctrl+Alt+Cmd+arrows on macOS), move a tab (Ctrl+Alt+Shift+PageUp/PageDown), rename the tab (F2), reset zoom on all panes (Ctrl+Shift+0), focus the agent message box (Ctrl+L / Cmd+L)
- feat(keys): document-tab, editor and Files pane keys come from the shortcut table and show in the help pane; on macOS the editor's find is Cmd+F only (Ctrl+F is CodeMirror's cursor-right)
- feat(keys): window, tab and pane shortcuts work while a browser pane has focus (the host forwards them from the shortcut table)
- feat(keys): your own keyboard shortcuts - a keybindings setting adds, remaps or unbinds (-command) any shortcut, applied live and shown in the help pane and menus; docs/keybindings.md is generated from the shortcut table
- ci: every PR must add a changeset (or carry the no-changeset label); a changeset check enforces it
- test(srv): the subagent watcher tests remove their scratch folders in the home directory even when a test fails

## 0.59.8 — 2026-10-03

- Every build now shares your logins: a new build, a rebuilt branch and task dev no longer start logged out. Your Claude, GitHub and other accounts, the cloud sign-in, Global Memory and native memory carry over, and the first shared start also brings across the Global Memory and native memory that earlier per-build channels kept to themselves. Set AGENTMUX_ISOLATED_AUTH=1 to test login from an empty store
- My Agents tiles are twice as large with a three-line summary, and the account line now says No auth or shows the bound account: the '(missing account)', '(ambient creds)' and '(unknown account)' labels are gone
- feat(agents): My Agents previews come from each agent's global transcript, so every tile shows what it was last asked
- fix(agents): drop the last ambient-credential paths: the spawn gate no longer reads use_ambient_login, no RPC sets it, and the create modal says No auth
- The window no longer shifts sideways in a narrow window: the status bar's left group wraps instead of overflowing, and the page can't be scrolled sideways
- feat(remote): SSH terminals: open a terminal pane on an SSH host, with your ssh config hosts listed in the connection picker and in ConnList (#4264, #4265)
- feat(remote): agents can run on SSH hosts, with your consent and every ssh prompt shown to you (#4266)
- feat(remote): durable SSH panes through the agentmux-remote helper, on by default on hosts that have it; reattach to a host's sessions from the pane menu's "Sessions on <host>..." (#4269, #4280, #4287, #4292)
- feat(remote): files on SSH hosts: Hangar lists, creates, renames and deletes on SSH connections, the editor opens host files, copy and move work between a host and this computer or within a host, and agents can open a host folder or file for you (#4291, #4293, #4294, #4295, #4296)
- feat(agent): memory is re-injected once per compaction, at the CLI's real compaction boundary (#4303)
- feat(agent): compaction time is estimated from the current model's own history (#4301)
- feat(srv): phones can follow a host's agents live: a names-only LAN fleet feed (/agentmux/fleet and an event stream), UDP discovery replies list the host's other LAN-enabled channels, and another channel takes over the discovery port when its holder stops (#4297)
- fix(cef): a pool refill no longer steals keyboard focus (#4306)
- fix(srv): the CLI last-used marker now refreshes on Windows (#4300)
- fix(agent-pane): the peek panel's time and estimate stay while the pointer is on it, and panels are at least 600px wide (#4267)
- chore(providers): Claude Code 2.1.288 and OpenClaw 2026.9.8 (#4268)

## 0.59.7 — 2026-10-03

- SendMessage warns when a message sent through the cloud relay is for a name that is not one of your agents (a likely typo), instead of only saying it was queued
- Collapsed panes between two expanded panes in a column: every top and bottom edge of the collapsed panes now resizes the expanded panes above and below, not just the upper pane's bottom edge
- Swarm lists the agents on your other machines on the LAN, under a section per host (named by channel when a host runs several); fixes two machines on the same release ignoring each other's discovery replies
- Every ambient call (swarm summaries, titles) ends in one logged outcome, and the Instance panel shows a Titles row with how they went
- WSL terminals: a terminal pane set to wsl://<distro> opens a shell in that distribution; agents can run Shell and PtyShell there with a connection parameter and list what is available with ConnList
- WSL folders in Hangar (a WSL section) and the editor: edit files in a distribution's home folders, with its system folders and the Windows drives seen through it protected
- fix(gh-guard): an agent's PtyShell no longer runs plain gh as your GitHub login

## 0.59.6 — 2026-10-02

- feat(agent): while a conversation is compacting, the working row shows an estimated progress bar and the usual duration (from your earlier compactions), labeled as an estimate since Claude Code reports no real progress
- The pane right-click menu no longer has a "Replace With..." entry
- Agent pane: the empty room left at the bottom when a tool's preview collapses closes sooner (350 ms instead of 700 ms)
- Agent pane Working row: composer monospace typeface, pane-border color, ambient summary instead of the tool call. The per-turn token readout (row and "Worked" line) now shows what the turn added to the conversation, not the context re-sent on every call.
- feat(files): Hangar copy/move with conflicts and progress, Cut/Copy/Paste, drag files to agents and panes, Attach to agent, preview panel, filter
- feat(files): git markers in Hangar - modified/untracked/ignored per entry, branch and ahead/behind in the status line
- feat(files): Hangar marks files an agent changed in the last 30 minutes, in that agent's colour
- feat(files): Hangar grid view with image thumbnails
- feat(files): Hangar tabs - open a folder in a new tab (Ctrl+Enter, middle-click), Ctrl+T, Ctrl+W; + starts in the current folder
- feat(files): Hangar folders are document tabs - Ctrl+T, Ctrl+W, Ctrl+Tab, Ctrl+Shift+T reopen, a strip from two tabs, restored with the pane
- feat(agent): a failed compaction now shows a row saying why (Claude Code's own reason), instead of the spinner just stopping with no trace
- feat(editor): the Editor's files are document tabs - restored with the pane, Ctrl+T/W/Tab/Shift+T, asks before closing unsaved changes
- feat(media): Media panes hold several files as document tabs; images and videos opened from an agent's reply or Hangar join the Media pane on screen
- fix(files): Hangar's folder tabs are pane tabs again (document tabs are for the Editor and Media)
- A message to an agent on this computer whose pane is closed is now kept here for 24 hours and delivered when it opens, instead of going through the cloud relay with a 30-minute expiry; the relay is used only when it reports the agent running on another of your installs, so messaging works without the relay

## 0.59.5 — 2026-10-02

- agent pane: new rows fade in more visibly, and the conversation above glides up instead of jumping when one arrives
- docs(spec): hardening spec so the swarm always shows a useful line per agent (root cause of the (none yet) row, and a fix plan)
- docs(specs): a spec for what is left of the runtime menu - approval prompts, a remembered runtime, the resolved model, and CLI install pruning
- fix(ambient): the swarm no longer shows (none yet) as an agent's summary (the title prompt fed the model its own placeholder, which it echoed and the validator accepted); pane tab tooltips for agents show the swarm summary instantly
- Agent Runtime menu: Plan mode no longer described as read-only for persistent agents (observed: the CLI asks before writing and the server allows it); Haiku effort wording corrected
- Add an opt-in CLI probe harness (fake Anthropic API, keychain-safe runner) that records what the pinned Claude CLI actually does
- fix(muxbus): each channel keeps its own AgentMux cloud sign-in tokens — signing in or out of one build no longer replaces or deletes another's
- Add the disuse-based CLI install pruning core (planner, guarded remover, last-used marker); nothing calls it yet
- feat(agent): Rust, Go, TOML, PowerShell, Dockerfile and 19 more languages are highlighted in Read, Write and Edit previews
- Runtime menu shows the model the CLI actually used for the last reply, and flags a different model family
- Pane tab colours: a pane with one coloured agent plus uncoloured tabs (e.g. Accounts) keeps the agent's header tint whichever tab is selected; light-theme headers and tabs are soft tints instead of solid colour; the selected tab is a step stronger than idle ones; tab underlines meet 3:1 contrast for every agent colour
- feat(agent): a Read of an image shows the image; PDFs, unchanged files and token-capped reads get one clear line
- fix(lan): mDNS recovery keeps retrying with a backoff instead of giving up after three tries, logs the OS error and who holds UDP 5353 on each attempt, and mdns-sd's own log lines now reach the srv log (the log-to-tracing bridge was never installed)
- Agents remember the model, effort and mode you last picked in the Runtime menu, so Continue/Reattach/reopen start there; a launch-modal or fork choice now also beats the definition's own --model
- Runtime menu shows the model and effort the Claude CLI itself reports it is running (get_settings), and warns when they differ from the selection
- Opening the Runtime menu no longer restarts an agent to migrate a model id the catalog has replaced
- feat(files): Hangar, a file browser pane — browse, sort, open by kind, rename, Trash with undo, live updates; OpenFiles MCP tool
- /btw on a persistent Claude agent no longer fails: the control-protocol flags are removed from its one-shot turn
- Toolchain view: list and, on request, remove provider CLI installs unused for 30 days (opt-in, dry run first)
- Update the runtime-bindings report with the final state of every gap
- Agent pane keeps about 5 MB of conversation before older turns move to History (was 15 MB), and scrolling up no longer shows a "Loading older messages" banner that pushed the conversation down
- Status bar panels, the version panel and the agent pane's model/effort and session panels now follow chrome zoom and stay anchored to their button; one shared AnchoredPopover replaces nine copies of the popover plumbing
- Pane colours: in light themes a CPU, terminal or other non-agent pane's header is no longer a solid dark bar; the focused-pane ring, unfocused pane borders and Swarm row borders use the same even-brightness colours as the tabs, so an unfocused yellow pane no longer looks brighter than a focused blue one
- SendMessage tells the sender more: every answer ends with the message id, HELD says the receiver is not running, a relay answer says it is unconfirmed and expires in 30 minutes, and a failure says whether the receiver needs to sign in (the message was not kept) or was not found
- A message to an agent that is not signed in is now kept and delivered within about a minute of it signing in (for up to 24 hours), instead of failing; the sender is told HELD (needs_login)

## 0.59.4 — 2026-10-01

- docs(spec): cross-host access gains hops, non-AgentMux targets and the Windows test bed (follow-up to the merged spec)
- fix(ambient): next-prompt ghost text no longer shows refusals; Haiku side calls run as bare text generation with a validated, bounded digest
- agent pane: when an agent starts a new session, the conversation before it stays visible above a divider instead of being hidden
- fix(agent): two quick changes in the Runtime menu no longer undo each other, and a change that fails to apply is shown
- fix(lan): a host that hears peers but was never announced on IPv4 is now detected, rebuilt automatically, and shown in the LAN indicator (the Area54 failure)
- feat(agent): the Runtime menu says when an agent is not running what is selected, and offers to restart it
- feat(lan): the status bar now says when Windows Firewall would keep other machines out (needs setup, blocked, public network, managed), read-only
- fix(agent): effort is shown only where it applies; a concrete Haiku model id no longer gets an --effort flag that fails every turn
- docs(lan): the Windows test bed (snapshots and linked clones) and the macOS prompt result
- refactor(ambient): one admit/run path, shared validation and a single module for the ambient Haiku calls
- fix(agent): when an agent definition pins its own model or effort, the Runtime menu shows it, and picking another one takes effect
- fix(agent): opening an agent over the App API installs a missing CLI instead of failing, including right after an upgrade moves its pin
- fix(agent): a forked agent starts with the model, effort and mode the source agent was running, not the defaults
- fix(agent): a subagent no longer moves the context meter or the model the pane learns its context window from
- feat(agent): a Read row says which lines were read (L120–179 of 456), and a fast Read stays expanded until it scrolls off instead of sometimes coming out collapsed
- fix(agent): the Mode options no longer promise approval prompts that never appear for a persistent agent
- feat(agent): Read, Edit and Write rows show their line range as 33:334, before the path (Write is the whole file; Edit is the changed lines)
- docs(agent): the runtime-menu bindings report records where every gap stands
- chore(providers): bump CLI pins to latest: Claude Code 2.1.287, Gemini 0.62.0, Qwen 0.24.7, OpenClaw 2026.9.7, Copilot 1.0.91
- chore(deps): bundled jq 1.8.2 and ripgrep 15.2.0, rustls 0.23.45, recommended Node 24.21.0
- fix(agent): opening an OpenClaw agent on Node older than 24.16 shows "Node.js 24.16.0+ (you have …)" with an update link, instead of failing at install
- chore(deps): ed25519-dalek 3.0.0 for jekt signing — signatures are byte-identical to 2.x, so mixed-version machines still verify each other
- docs(spec): swarm broadcast arrives as the user's own message, marked as a broadcast
- docs(spec): broadcasts are followed as the operator's instruction, no stop-and-ask (owner decision)
- feat(swarm): a Swarm broadcast reaches each agent as the user's own message with a [BROADCAST] header and a chip, not as a self-declared jekt

## 0.59.3 — 2026-10-01

- fix(agent): an agent opened by MCP OpenAgent or a layout starts on the model and effort its menu shows, not the CLI default
- fix(agent): a saved agent that was stored without its model and effort starts on the ones its menu shows, not the CLI default
- fix(lan): AgentMux now listens on a fixed port range (29700–29799, the next free pair per instance) instead of random ports, so one firewall rule can cover every build and update — the first step towards LAN working on a fresh install without manual firewall steps
- Agent pane keeps about 15 MB of conversation (no turn limit) before older turns move to History, and scrolling up loads older turns again; was 6 turns / 2 MB
- fix(muxbus): WAN jekts waiting before an agent subscribed are now pulled on connect, on adding an agent, and every 2 minutes, instead of waiting for an unrelated wake
- Agent pane: your own message appears in place when you send it, instead of the pane jumping and the message fading in grey
- Agent pane: a finished tool's live output log is freed from memory once its result arrives (nothing showed it again)
- Agent pane: large results of collapsed tool calls are unloaded from memory and read back from the transcript when you open the row
- fix(agent-picker): My agents sees agents open in any window, floating ones included — an agent torn off into a floating window no longer shows as closed and gets reopened into a second pane that can't run
- fix(ui): no blank flash when closing a window tab, or on the first switch to each window tab after a load
- docs(lan): root cause of Area54 being heard but never heard (silent missing IPv4 mDNS socket), and the requirements it adds
- fix(ui): System Info charts run edge to edge with tight axis numbers; CPU follows the theme's primary colour and Mem is green
- docs(spec): cross-host agent access, a gated way for any agent to work on any AgentMux host
- fix(ui): a new window tab's pill appears already selected, in the first frame after the click

## 0.59.2 — 2026-10-01

- feat(srv): stream-local-file serves byte ranges, so inline videos show a poster frame; agents are told about video and audio
- feat(tear-off): on Windows, a pane torn off into a floating window appears already showing its content, then turns live, instead of the loading splash
- feat(tear-off): on Windows, a window tab torn off into a new window appears already showing its content, like a torn-off pane
- feat(redock): dragging a floating pane over a window now shows where it would land straight away (a faint outline), turning solid once holding still would redock it
- fix(layout): a pane redocked into a window tab that had been torn off and dropped back no longer disappears
- fix(agent): a resumed or continued agent starts on the model and effort its menu shows, not the CLI default
- fix(agent): a finished background command leaves the Activity Dock in every pane — including one opened after an upgrade or restart, where two finished commands used to stay 'running' for hours because the dock only heard about endings from a registry that starts empty
- fix(agent-pane): pasting files follows attachments:enabled like dropping does; with attachments off, pasted files are copied into the working folder instead of the tray
- fix(ui): System Info charts drop their redundant axis labels; the version panel lists Runtime above Build Time
- fix(agent): the agent picker checks each CLI once instead of ~700 times, so a new window tab builds ~300 ms faster
- fix(ui): switching to a window tab you've already visited paints in one frame — content swaps with the pill, and nothing pops in a frame late
- perf(ui): a new window tab appears in ~120 ms instead of ~370 ms — panes are created in parallel and it opens without the reveal gate or fade

## 0.59.1 — 2026-09-30

- fix(dnd): on Windows, dragging a torn-off window's only tab onto another window's tab bar moves it there again (it did nothing before)
- fix(agent): UI-launched Claude panes get --exclude-dynamic-system-prompt-sections too, like agent.open ones; a test now keeps the two launch-arg registries equal
- fix(mcp): CaptureWindow finds the AgentMux root through the shared resolver, so it honours AGENTMUX_HOME_OVERRIDE and no longer falls back to /
- feat(markdown): GitHub-style callouts (> [!NOTE], [!TIP], [!IMPORTANT], [!WARNING], [!CAUTION]) render as coloured boxes in agent replies
- fix(agent-pane): the progress ring stays on while the model is working, instead of flickering off between tool calls whenever background work is attached
- Agent pane: Claude Code's compaction summary shows as a collapsed 'Agent given a summary of the conversation' card with an excerpt, instead of as a message you typed
- fix(srv): a background task the CLI stops tracking without an end event no longer shows as running forever
- Agent pane: the memory delivery notice is a card with one row per item (name, AgentMux system / workspace / personal, file, size), and marks items cut when memory exceeded one delivery
- fix(agent-pane): shell-drawer log lines no longer leak the text of OSC sequences (window titles with spaces, ST-terminated sequences)
- fix(identity): the status dot's 'checking' pulse uses its own keyframes, no longer an unused duplicate from the agent control bar
- perf(tear-off): a torn-off pane or window tab shows its content sooner: startup no longer waits for background services, the splash fades faster, and the next pre-warmed pane window starts only after the torn-off one has painted
- fix(editor): an agent opening a file into an existing Editor pane now shows it: restored if minimized, brought to the front of its pane stack, and not hidden by another magnified pane. Revealing a minimized pane from Swarm or a notification now restores it too.
- feat(markdown): agents can show local images inline in their replies (click to open in a Media pane; remote images wait for a click)
- feat(markdown): local video and audio play inline in agent replies (poster frame, press to play, 200 MB cap)

## 0.59.0 — 2026-09-30

- feat(cef): move all three platforms to CEF 154 (Chromium 154.0.8037.58)
- fix(statusbar): the version panel shows CEF above build time, and labels that row "Build Time" instead of "Time"

## 0.58.3 — 2026-09-29

- Dragging files over AgentMux now shows where they can go: panes that accept files get a faint dashed outline, the pane under the cursor is tinted with a prompt saying what the drop will do (attach, or copy to the working folder), and a pane that can't take them says why. Works for agent and terminal panes, including drops whose files have no local path.
- feat(swarm): each agent in the Swarm shows its background commands, and a subagent's background commands appear under that subagent, with a description and a real running/done/failed status instead of staying 'running' forever
- fix(tray): the tray icon is on by default (new app:showtray) but closing the last window quits again; keeping AgentMux running after it closes (app:runinbackground) is opt-in. The tray tooltip is just the name and version
- fix(agents): an agent restarted for a config change mid-turn comes straight back up, so messages from other agents reach it instead of queuing until someone types in its pane
- Jekts sent from this install keep arriving as verified after the cloud relay or the signed-in account changes. Agent signing keys are now recorded as published per relay and account, so the install publishes them again to a key directory that has never seen them (including once, automatically, after this update). Before, keys were only ever published once, so after such a change they arrived unverified.
- fix(linux): AgentMux no longer launches with an invisible window on a VM or GPU without working 3D; it checks the GPU really renders before forcing hardware GL, and falls back to software otherwise
- fix(security): container agents no longer receive the app's full API key; they get a per-agent token that reaches only agent routes (messaging, work queue, their own memory) and is refused host commands and host files
- fix(dnd): dropped and pasted files use one copy routine: `.env` keeps its name (a second copy is `.env_1`, not `_1.env`), two drops of the same name no longer race, folder copies run off the UI thread, and container-pane paste gives the same notices and @mentions as a drop
- fix(dnd): every drop highlight uses the theme accent: the green in the tab-drop pulse and the cross-window drop overlay is gone, and tile, floater-redock, pane-tab and memory-card drops share the file-drop colours
- perf(layout): each pane no longer re-checks its drag handle every 100 ms for as long as it is open; it rebinds only when its header actually changes
- feat(dnd): drop a file onto a media pane to show it, or text files onto an editor pane to open them as tabs; unsupported files are refused while you hover, with the reason

## 0.58.2 — 2026-09-28

- Claude agents now get their Global Memory, Operator Config and Personal Memory at every new session, /clear and compaction through Claude Code's SessionStart hook, with a notice listing each part's size.
- fix(macos,linux): packaged builds now include agentmux-bashwrap, so agents' Bash commands stream their output into the pane and get the idle-timeout and background-task tracking that Windows builds already had
- fix(agent): background commands leave the Activity Dock when they finish — including ones a subagent started, which used to stay 'running' forever — and the agent's own background commands show up there again, named by their description
- Dropping files into a floating pane on Windows works (its paths were never captured), a long hover before dropping no longer loses the dropped files' paths, and each window reads only its own drag's paths.
- perf(agents): install the pinned CLI of every provider your agents use in the background at startup, so the first open after a CLI pin bump doesn't wait on npm
- perf(agents): an agent pane restores only the turns its live feed keeps instead of a fixed 5,000-line window (about 41% of the lines in a real transcript)
- perf(agents): a tool row builds its highlighted result body (diffs, file previews, Bash output) the first time it's opened, not for every collapsed row on restore
- Floating panes (Windows): a tack button next to Maximize keeps the pane on top of every AgentMux window. It lights up in the theme color when on, two tacked panes behave normally toward each other, and switching to another app lets that app cover it. The tack survives a reload of the pane and is dropped when the pane is redocked.
- feat(toolchain): Local models section — detect Ollama, llama.cpp, LM Studio, llmfit, OpenCode, Goose, Crush and Aider
- fix(dev): real port-liveness and subst-safe ownership check in task dev
- feat(markdown): agents can colour status words in their replies — ok, warn, error, info, muted, added/removed and badge pills, from the theme
- AgentMux Cloud: a sign-in that can no longer work (its refresh was refused, or the cloud moved to a new sign-in service) now shows "Sign in again" with your email in the host popover and the AgentMux Cloud panel, and the app stops reconnecting with it until you do.
- AgentMux Cloud: an agent's cloud credential that the cloud no longer recognizes is now dropped and provisioned again on its next use, instead of being retried every minute forever.
- docs(run skill): root-cause the Start-Process silent-no-op and document the fix
- AgentMux Cloud: a build without a compiled sign-in client id can sign in with the one the cloud publishes, and srv reports the cloud settings it resolved and their source (`muxbus.cloudconfig`).

## 0.58.1 — 2026-09-27

- Windows: when the AgentMux window stops responding (its UI thread misses two liveness checks in a row, 1-2 minutes), the launcher now saves a small diagnostic dump of it to %LOCALAPPDATA%\CrashDumps\agentmux-host-hang\<instance> (newest 5 per instance), so a hang that has to be killed leaves evidence of its cause. Nothing is killed automatically.
- fix(macos): new windows open centred at 70% of the screen's usable area, below the menu bar and beside the Dock, instead of at a fixed default size
- Paste (Ctrl+V) or drop images into the agent composer: they show as numbered thumbnails above the text, up to 128 images / 1 GB per message with a size summary and progress bar, and are sent to the agent (Claude sees them inline; every agent gets their file paths). Right-click Cut/Copy/Paste in text boxes now work.
- feat(muxlog): muxlog admission — why won't this agent run here, across every instance with a verdict; --instances, --agent, --until, and --since now reads older daily log files
- fix(agents): Take over works against an older AgentMux that still holds the agent's cloud lease
- A relocated conversation copy is now only cleaned up by the spawn that placed it, so an agent restarted mid-move can't lose the copy a newer spawn is resuming from.
- perf(agents): provider CLIs install once per pinned CLI version, shared across AgentMux versions — no ~3 s npm install on the first open after every update
- fix(panes): a pane can no longer be scrolled out of place under the window header (tile containers use overflow: clip)
- Two copies of one agent opening at the same moment no longer race while carrying its conversation into a new build: only the one that gets the agent moves the conversation.
- perf(history): the startup history index build waits 60 s and runs at background priority, so it no longer competes with opening your first agents; a search before then starts it early
- feat(agents): log one [agent-open] line per agent open (time to CLI, history, first row, reveal and quiet) and add `muxlog opens` to report them with p50/p95
- perf(layout): rasterise a pane's drag ghost only after the pointer rests on it (250 ms) or presses its header, not whenever the pointer crosses it
- After a compaction or a fresh session, an agent's memory is re-sent exactly as it launched with it, AgentMux's own Operator Config included, and the notice lists each part's size.
- Attach any file in the agent composer, not only images: PDFs, Word, Excel, PowerPoint, text, code, archives and more. Files show as thumbnails (images, SVG, text) or colored type icons with the extension and a PDF page count; Office and PDF files also get an extracted text version, and Claude reads short PDFs directly. Container agents keep getting files copied into their working folder.

## 0.58.0 — 2026-09-26

- Tool rows in the agent pane show the status mark and duration once, a cancelled tool no longer keeps an hourglass, and MCP tools read 'server · Tool'
- fix(security): compare every caller-supplied secret in constant time
- WebSearch results in the agent pane show the search answer and its sources, expanded by default (also in history), instead of a collapsed one-line JSON summary
- fix(security): LAN listeners serve only the LAN-peer routes, not the full API
- fix(security): refuse /ws upgrades from non-loopback origins
- Tool results in the agent pane show their text directly: MCP tool output as text (not a type/text table), Agent reports as formatted markdown, Grep matches without an extra click
- refactor(frontend): host capabilities, a test host, and a ratchet on direct host calls
- refactor(settings): Settings reaches the host through AppApi; tray rows follow host capabilities
- App windows no longer fail to start (blank, or the recovery card) when a single request during startup is refused. Startup reads now retry a request that never got a response, a failed object fetch is re-fetched instead of being cached as missing, and a startup failure now auto-recovers (bounded reloads) instead of stopping on the card. The startup card no longer claims the host connection was lost, and a failed startup is no longer logged as loaded successfully.
- Windows task dev: the host now adopts the launcher's srv instead of starting a second srv on the same data directory. The launcher stamps AGENTMUX_LAUNCHER_PID on Windows too, and a dev host verifies it against its real parent process before trusting the launcher's backend hand-off (as on macOS/Linux).
- refactor(browser): browser panes reach the host through AppApi.browserPanes; a host without them shows a notice
- ToolSearch results in the agent pane show the loaded tools as chips, and the Grep count ignores -A/-B/-C context lines
- refactor(windows): window drag, floating panes and tear-off reach the host through AppApi.windows
- refactor(frontend): clipboard, file drops, approvals and host info reach the host through AppApi
- refactor(frontend): startup reaches the host through AppApi; the CEF entry is part of the seam
- fix(windows): double-clicking a torn-off window's title bar maximizes that window, not main (legacy drag)
- chore(host): remove 12 unused provider/CLI host commands and the host-side CLI installer
- fix(agent): the launch-time Node.js check asks srv, where npm actually runs; Claude is no longer exempt
- fix(srv): tool lookup for prerequisites and installers searches PATH in-process instead of spawning which/where
- fix(agent): a provider's auth dir is prepared by srv (provider.ensureauthdir), with the same isolation as srv's agent open
- feat(srv): agentmux-srv --headless runs without the launcher or a desktop host
- fix(statusbar): the instance panel labels the git hash row "Commit" instead of "Build"
- Closing the main window (Windows) now hides it immediately, instead of showing its panes being torn down for a moment before it disappears.
- Closing an agent in one AgentMux instance now frees it for another instance on the same computer. The closed agent could stay in the cloud subscription and keep its cloud lease forever, so reopening it elsewhere said it was running elsewhere; such leftovers are now dropped within 20 seconds. That refusal also now says "on this computer" instead of "on another computer" when the other instance is on the same machine.
- Take over now works when the other AgentMux instance on this computer holds the agent only through AgentMux cloud (for example after the agent was closed there on an older build): it asks that instance to let go of the cloud hold. When the holder is on another computer, Take over says so instead of doing nothing.
- Bash tool rows in the agent pane show their exit code again (exit 0 / exit 1)
- Moving an agent to a new build now continues its real conversation even if the pane restarts right after opening. Before, a restart before the first message made the agent start fresh with a summary, after an "Agent encountered error".
- A verified WAN jekt from another AgentMux install on the same account no longer stops for operator approval when a keyword marks it sensitive: it is tagged ESCALATE=none, like host- and LAN-verified senders. A revoked install still forces a stop.
- Agents no longer receive the account's AgentMux cloud login in their environment. Nothing used it, and it let any agent act as the account (including minting a WAN install and sending jekts that verify).
- A failed WAN key lookup is reported once in the log, with its cause, instead of three times.
- New: a container image that runs agentmux-srv headless (docker/Dockerfile.srv), listening on loopback only, for use behind a proxy that shares its network namespace.
- Take over between two AgentMux instances on one computer is reliable when the other instance holds the agent only through AgentMux cloud: the other instance lets go of the cloud lease before answering, the pane's retry is no longer refused by a stale 'running elsewhere' answer, and a lease renewal already under way can't claim the agent straight back.

## 0.57.8 — 2026-09-26

- Closing the main window no longer flashes "invalid configuration, client or window was not loaded" on the way out. That message is for a window that never loaded; once a window has loaded, losing its record (as closing does) now shows the plain background instead.
- Closing an agent now releases its WAN lease even late in a relay connection, so the agent can be reopened on another install straight away instead of staying fenced until the lease expires. The lease heartbeat and mail-check fallbacks also stop using an expired login.
- Same-account WAN jekts are now verified after a relay connection is more than 15 minutes old. The key lookup used the login loaded when the connection opened, which expires after 15 minutes, so every WAN jekt after that arrived TRUST=network-claimed. It now loads a fresh login, and a refused lookup is logged with its HTTP status.
- Why a WAN signature didn't verify is now recorded: the audit carries the cause (for example the directory's HTTP status), and each WAN jekt logs one line with its verification outcome.
- An expanded jekt's body is capped at the same height as tool previews and scrolls inside its box, with the sender and trust line still visible.
- Hovering an agent in the Swarm panel now outlines it in the unselected-pane border colour instead of filling it.
- Click the account shown in an agent's composer to switch it to another signed-in account of the same provider (while the agent is idle).

## 0.57.7 — 2026-09-26

- a fresh session on a new build or channel gets the agent's record of the conversation, instead of nothing
- srv tests no longer leave ~258 SQLite -wal/-shm files in the temp dir per run
- fix(cef): the CEF debug port no longer accepts CDP connections from any web origin — only its own DevTools inspector (#3681, step 1)
- The agent pane is a native pane tab (Pane Tab contract Phase 2c): its model reads and writes its own block through the host context, and the header's editable name goes through the contract's new rename. No behavior change.
- memory: a removed conflict index line stays removed, and conflict copies aren't stacked
- fix(agents): QuitSelf, ClosePane and FleetBulkStop learn whether the user kept the agent (the status route 404'd)
- feat(agents): an agent's FleetBulkStop of an agent on another AgentMux instance on this machine waits for that instance's user, too
- feat(start-at-login): one switch in Settings and in the tray menu, off by default; the login entry follows it and survives updates
- The launcher, memory, identity, toolchain and settings panes are native pane tabs, completing Pane Tab contract Phase 2c: every built-in view is native. Their tab pills now show the icons their headers always had, and the memory pane no longer loads every bundle it never showed.
- an agent pane never resumes a stale session: only the latest session of the agent's conversation is resumed, else the pane starts fresh with the agent's record
- Pane Tab contract: every pane tab is built by create(ctx); the pre-contract ViewModel class path is removed. No behavior change.
- fix(cef): the browser API drives CDP in-process, and release builds no longer run the unauthenticated CEF debug port unless AGENTMUX_CDP_PORT opts in (#3681)
- the GlobalMemoryWrite tool says which Global Memory a write lands in
- an agent never resumes a conversation recorded under a different Anthropic account or organization; each spawn records which identity it ran as
- feat(errors): every error surface can be copied — foundations, redaction, and the six highest-traffic surfaces (P1)
- after a rebuild and a new login as the same person, an agent continues its actual conversation (a native fork of the last session) instead of starting over from a summary
- after a pane is reused, its session id no longer lands on another agent that was renamed
- a conversation that was continued outside AgentMux (e.g. claude --resume in a terminal) is resumed as a fork instead of being appended to by a second writer
- A launch no longer rolls an agent's shared session id back to an older one
- fix(cef): browser-API CDP hardening from review — replies are matched to their own browser, a re-created pane fails fast, and approval subwindows are excluded from pane lookup by kind
- An agent created from a template runs under its own slug, not one guessed from its name
- fix(armory,packaging): the Bundles tooltip no longer promises ABF export, and the portable README no longer lists a keybindings.json nothing reads
- an agent's first upgrade from a build before identity keys still continues its conversation across a new login of the same person
- fix(cef): only the credential and memory-adoption approval pages are hidden from the browser API, not any window opened with a view
- /btw side questions now work on Codex and Gemini agents too
- feat(start-at-login): a login start opens in the tray without a window, and never opens a second one
- Agent pane: `!cmd` shell commands work on Windows again. An AgentMux launched from the Start menu or Explorer failed every `!cmd` with "shellexec: spawn failed" (Git Bash's `sh` is now located instead of assumed to be on PATH), and once `sh` was found every command hung until the 5-minute timeout (the shell no longer inherits the server's stdin). Also: `  !cmd` with leading spaces is highlighted like `!cmd`, and the shell drawer opens at 80% of its previous default height.
- Fix a phantom second window in the status bar: when memory pressure trimmed a warm pool window that had been used as a real window and closed, it stayed registered with no window behind it. It is now unregistered directly.

## 0.57.6 — 2026-09-25

- refactor(panes): the editor and browser are native pane tabs
- feat(swarm): rows use the agent's own pane-tab color, click to focus instead of collapse
- feat(agents): closing an agent pane shows what it is stopping — turn, agent, each process — then closes; a failed close stays open to retry
- feat(tray): the system tray is on by default; if it cannot be shown, closing the last window quits instead of leaving an invisible process
- memory Claude writes while an agent runs is recorded into the agent's memory record, not only at its next spawn
- feat(agents): QuitSelf — an agent can end its own session when the user asked it to in this turn; srv checks the turn was the user's and the quote is theirs; anything else warns the user, who has 15 s to keep the agent running (banner, notification, falling chime)
- at first sighting, a memory file whose content another agent's record already holds is held for adoption instead of adopted
- Pane drags over browser panes work: the landing ghost shows, a tab dropped on a browser page lands, the page holds a snapshot of itself mid-drag instead of going grey, and the overflow drag gap after the + is 2.5x its width. The browser DOM API now tells apart panes on the same URL.
- fix(paths): the AgentMux data folder is owner-only on Linux/macOS — created 0700, and an existing install is tightened on its next start (#3682)
- an agent's memory folders under its earlier accounts can be listed for adoption; adopting is host-only
- feat(agents): another agent's ClosePane block_id= and FleetBulkStop wait 15 s for the target's user to keep it running
- fix(agents): launching an agent in your own project no longer wipes your .mcp.json — AgentMux merges its servers in, and writes the file owner-only (#3680)
- Armory: adopt an agent's memory from its earlier accounts, confirmed in a separate host window
- feat(agents): ClosePane with no arguments closes only the agent's own tab, and only after the user's 15 s window; use QuitSelf when the user asked
- an agent's memory folder claims can be listed; releasing one is host-only
- Armory: release an agent's claim on a memory folder, confirmed in the host window
- Pane Tab contract: the terminal and agent panes' outside reach-ins (voice, find bar, copy/paste, progress slot, chrome badge and fork tabs, multi-input) go through contract hooks and model registries, ready for both to become native pane tabs. No behavior change.
- The terminal is a native pane tab (Pane Tab contract Phase 2c): its model reads and writes its own block through the host context, and hands the host its header, voice, find bar and copy/paste through the contract. No behavior change.
- Global Memory is recorded in AgentMux's own record as it changes (no change to what agents receive)
- Armory: an isolated channel can bring in Global Memory entries from the main Global Memory or another channel
- an agent's ABF memory bundle is shared across its channels instead of minted anew in each
- a Gemini, Qwen or Kimi agent's spawn records which account dir it used
- memory AgentMux writes (MemoryWrite, the Armory, revert, bundle import) goes straight into the agent's memory record

## 0.57.5 — 2026-09-25

- feat(agent-pane): full tool call on hover when expanded; closing the last agent tab returns to My Agents; composer takes focus when an agent loads
- fix(shell): apply the global cmd:env setting from the live config
- fix(panes): Settings, Toolchain, Launcher, Identity and Memory panes get the same tab strip as every other pane, with no double header
- fix(browser-pane): on macOS the right-click menu shows over the page instead of behind it, and Escape or a click in the page closes it
- fix(browser-pane): on macOS you can type into a browser pane, and `muxsh web` puts the keyboard straight into the page it opens
- fix(delivery): a jekt no longer waits for the end of a long turn; it lands while the agent waits on a tool call, and is still held while the agent is writing
- feat(sound,tabs): event sounds flash too — the single hard knock (message accepted, turn interrupted) gets one bright pulse, turn complete/error two, timed to the sound; one 'Flash the tab and pane when a sound plays' toggle for all sounds
- fix(panes): Sysinfo switches plot type every time, not just once — and no other pane type's settings freeze after their first change
- fix(panes): a split browser pane no longer goes black — its drag thumbnail stops hijacking the live page, and a quick remount no longer closes the page it just adopted
- an agent's earlier per-channel memory history is imported into its memory record at its first reconcile
- refactor(panes): one pane-tab registry — every view type's label, icon, aliases, keep-alive and tab pill come from its manifest
- fix(editor): keep the file-tree toggle off the pane's left edge
- refactor(panes): pane tabs can be native — create(ctx) with a host context; Help is the first
- refactor(panes): one visibility signal per pane tab — browser pages and agent rendering follow it
- feat(agent): right-click Paste in the agent Shell drawer (up to 1 MB, chunked), and a trimmed drawer menu — Split / Replace With / agent items dropped via a new context-menu region mechanism
- fix(panes): switching tabs in a focused pane focuses the new tab, whatever tab the pane started with; agent auto-timeout and auto-retry pause on hidden window tabs too
- fix(jekt): SendMessage says a message is queued when the target is mid-turn, instead of claiming it was injected
- fix(panes): a pane's chrome follows its active tab — a terminal-first pane no longer gives other tabs the terminal's connection button, background and new-tab directory
- refactor(panes): pane header and frame behavior comes from each view type's declared capabilities, not its name
- feat(panes): install your own pane tab widgets — a widgets.json next to settings.json, with local ES-module widgets that run on the app's own Solid
- refactor(panes): Sysinfo is a native pane tab — it reads and writes its block only through the host context
- refactor(panes): Swarm, Drone, Warden, Armory and Media are native pane tabs too
- Armory memory previews use the Armory's menu text size (12px) instead of 14px
- feat(menu): the JS context menu now draws sublabels — bind-to-agent's binding overview and disabled reasons become visible
- feat(swarm): right-click Copy menus on Swarm sub-rows and Drone nodes
- fix(agent): Ctrl+Shift+V in the Shell drawer pastes instead of starting voice dictation, and Ctrl+Shift+C copies the terminal selection
- feat(agents): /quit (and /exit) in an agent's composer ends it gracefully and closes its own tab — work claims released, its shells stopped, conversation kept
- docs(specs): refresh the drawer-paste spec against what shipped since (#3772, #3773, #3774)
- docs(specs): land the external-app-driving (Blender) spec, re-verified against main

## 0.57.4 — 2026-09-25

- feat(history): SearchHistory searches every session in the agent's own record, including sessions whose transcript is gone
- fix(memory): memory is found only where the agent's own spawn or working directory puts it
- feat(panes): drag a Pane Tab out of the window to make it a floating pane
- feat(armory): memory editors pinned to the bottom; Global Memory as tiles with history; Personal Memory editable in the Armory; unsaved drafts survive live changes (base_sha256 on saves)
- feat(sound,tabs): the activity flash follows its sound — one pulse per strike (Edit's three knocks flash three times), at relative loudness, timed to the audible tone
- fix(pane-tabs): a browser tab's label no longer flashes "Browser" when you switch to it
- feat(memory): the memory record and a cross-process zone transaction in the filestore
- fix(panes): agent busy ring shows in panes that started as another view type (Swarm, terminal, …)
- fix(pane-tabs): pane tabs keep their own name, icon and content when you switch between them
- fix(agent-pane): a history tab is titled "<agent>'s History" instead of a bare "History"
- feat(memory): an agent's memory follows it into a new account, working directory or channel
- fix(panes): an inactive tab can no longer show through as a brief "ghost" (Help)
- feat(panes): browser and editor tabs keep their state when you switch tabs; other tabs no longer stay mounted
- feat(agent-pane): live feed keeps 6 finished turns by default (was 3), and up to 2 MB of them (was 1 MB)
- srv tests no longer leak a 4.4 MB fake App Server build into the temp dir on every run
- feat(notify): a question toast reads "<agent> has a question", shows how many more it asks, and every agent toast carries what the agent is working on
- feat(notify): toasts show what the agent is working on — a small grey line on Windows, the last body line on Linux
- fix(notify): clicking a toast brings up the right window with the agent's pane focused — minimized, behind another app, or on a workspace no window shows
- fix(notify): one AgentMux instance starting or restarting no longer wipes another instance's toasts on Windows

## 0.57.3 — 2026-09-24

- fix(agent): resume finds a Claude conversation whose working directory has an underscore, a space or other punctuation
- fix(history): SearchHistory finds sessions under accounts added after start, says when its answer is complete, and refuses a caller without an identity
- feat(panes): a pane header always shows its tabs — remove the pane:tabstrip "multi-only" setting
- feat(panes): dragging a Pane Tab over another pane flashes its header like a Window Tab, and the tab bounces when it lands
- feat(panes): dragging a pane's last tab into another pane closes the emptied pane
- The History tab follows the conversation: new turns appear without reopening it, parsed as they arrive and shown at most once a second; a hidden History tab does no work and catches up when shown.
- Agent panes keep the turn in progress plus the last 3 finished turns; older turns roll off into the History tab, so long conversations no longer slow the pane down (Claude and Gemini agents; settings agent:livefeed, agent:livefeedturns).
- docs(memory): memory follows the agent — research and design
- Codex, Kimi and muxcode/container Claude agents keep what you sent them: your messages are written to the conversation record, so they survive a reload, show in the History tab, and let older turns roll off the pane like Claude's.
- An AskUserQuestion answer, decline or tool-permission decision that AgentMux has to re-send (when Claude abandoned the question) is now kept in the conversation record, so it survives a reload and shows in the History tab.
- refactor(pane-color): remove the dead tab-level bg:* border-color tier
- feat(panes): drop a Pane Tab anywhere on another pane — body or header — to move it there

## 0.57.2 — 2026-09-24

- perf(agent): opening or reading an agent's history no longer re-scans its whole transcript after every write by an older AgentMux build (seconds on large agents)
- fix(jekt): only the production reagent key yields a verified sender
- fix(agent): relaunching an agent from its pane uses the CLI path the backend resolved, so it no longer fails with "path not found"
- fix(jekt): marker fields and delimiters from sender text are escaped
- perf(agent): loading or paging an agent's history reads only the timestamps it needs (~5 ms instead of ~0.6 s per page on large agents)
- Tables in a long streamed reply show their copy confirmation again: components in the already-rendered part of a streaming message are no longer torn down by each new chunk.
- docs(integrations): generic integrations spec — research and design
- fix(menu): shortcut labels derived from the real key bindings

## 0.57.1 — 2026-09-24

- Agent pane: only the turn in flight stays always-mounted; long conversations no longer slow down streaming or typing (setting agent:turnscopedtail to disable)
- Spec: identity M4d design (signing keys by UID, signed source_uid) — design only, gated
- Armory Accounts: each provider account is labelled with its login email (backfilled from the account's own login) instead of claude-oauth
- Gemini, Qwen and Antigravity panes keep your messages after a reload (the prompt echo in the transcript is now shown when history is restored)
- docs(spec): durable conversation memory — one continuous conversation per agent, in every case
- fix(agent): a reopened pane continues the conversation it shows instead of starting blank
- SearchHistory and an agent's history list no longer include other agents' sessions from a shared account
- fix(storage): transcript writes are atomic — two AgentMux instances appending for one agent no longer overwrite each other's lines, and a failed write no longer leaves a torn file
- Personal memory resolves to the agent's linked account directory, so MemoryList finds memories for agents with no env override
- fix(storage): transcript files carry a line count and generation, so every record gets a stable address; torn last lines are closed instead of fusing with the next record; concurrent instances can open the transcript store at the same moment
- Durable jekt: a message to a known agent that is not running is held for up to 24 h and delivered when it starts, instead of being dropped
- fix(storage): restoring or back-filling a transcript can no longer leave its line index describing the old file, and a transcript and its sidecars are replaced or deleted together
- Deleting an agent also deletes signing keys filed under its display name, instance name and agent.open fallback id
- fix(agent): live transcript events carry each record's stable address and go out only after the record is saved
- perf(storage): transcript writes commit a line and its timestamp together, use SQLite synchronous=NORMAL, and checkpoint in the background, so a live agent line is saved in ~1 ms instead of ~8
- fix(agent): history counts and reads name the transcript stream and generation they served, the count comes straight from the line counter, and a restored or archived session tells open panes at once
- fix(identity): keep Claude transcripts 180 days instead of the CLI's 30-day sweep of shared history
- fix(history): the first SearchHistory after an AgentMux start no longer times out, and new sessions are found without a restart
- fix(agent): AgentMux error messages in an agent pane survive a reload, and the user's own messages are announced in the transcript stream without showing twice
- feat(agent): a fresh session that can't resume the pane's conversation receives AgentMux's record of it
- Background Haiku side calls run in their own scratch directory, so their transcripts never appear in an agent's history
- fix(agent): the agent pane places live transcript lines by position — no repeats of loaded history, missed lines (socket drops, other writers to the agent's shared history) are read back in order
- docs(jekt): WAN jekt verification spec — same-account phase W3-S, both sides
- Desktop notifications: on Windows, AgentMux now shows a system notification when an agent needs your input, finishes, or stops with an error while you're not looking at it. Clicking it opens that agent's pane. Configure it under Settings → Notifications & Tray, which can also keep AgentMux running in the system tray and start it at login.

## 0.57.0 — 2026-09-23

- perf(agent-pane): pin-to-bottom without forced synchronous layout — the pin runs after layout in the content ResizeObserver, the scroll event our own pin causes is handled without geometry reads, rows are placed from the stored scroll margin
- feat(identity): record the acting agent's UID beside the name on work items, cron jobs and Global Memory versions (identity M4c-1)
- perf(agent-pane): one scheduler for every pane's stream flushes — while the user is typing, at most one pane flushes per frame (oldest first, 100 ms starvation guard), so keystrokes are handled between panes' updates
- agent.open opens My Agents agents only; templates are refused
- Work-queue holder checks match by UID when the item and the caller both have one
- Personal memory calls from an agent with a token act on its own memory, not whichever agent its name resolves to
- Agent pane: a pause mid-stream no longer re-parses the whole message (streaming markdown stays incremental through settle)
- IdentityAccounts, IdentityValidate, PresetGet and SearchHistory from an agent with a token act on that agent, not whichever agent its name resolves to
- Bench: each measurement window starts only once the page is quiet, so history setup is not measured
- Agent pane: tool logs measure their height only when the rendered branch changes (mounting history ~31% faster)
- Audit entries and bus messages record the sending agent's UID beside its claimed name
- Cron jobs fire in process and audit the creating agent's UID, still sending as cron
- Agent pane: a message moving out of the streaming buffer no longer shifts the content you are reading

## 0.56.14 — 2026-09-23

- perf(agent-pane): stop rebuilding every finished tool result on every stream flush — 4 streaming panes 2.3 fps → 55 fps
- perf(markdown): keep the frozen prefix's DOM across streaming commits — only the trailing block is rebuilt
- fix(ci): release auto-tag detection accepts the Agent@host title prefix
- feat(identity): resolve agent names at the MCP boundary through the one disambiguating entry point; work queue and cron honour UIDs (identity M3)
- fix(identity): the MCP boundary refuses when the name resolver cannot answer, instead of falling back to name-addressed work (identity M3 follow-up)
- feat(identity): attribute requests to the calling agent's UID from its token, and measure which agents still run without one (identity M4a)
- identity M4a-2: count requests whose actor name is not plainly the calling agent's
- identity M4a-2 follow-up: count a template's slug as ambiguous, PresetGet as an actor site
- identity M4a-3: deleting an agent deletes the signing keys filed under its slug
- a pane showing a deleted agent no longer resolves to another agent's stale row
- identity M4b-1: agent.send spawns carry the agent's UID and token, built like agentinput's
- identity M4b-2: App Server and ACP spawns carry the agent's UID and token; ACP reads agent.open's array/object cmd meta
- identity M4b-3: a launch records and stamps its row before the controller resyncs; a template-backed launch whose row cannot be recorded aborts with an error in the picker
- identity M4b-4: agent.open of a user agent records its launch (lifecycle only) and stamps the block; a cross-channel agent is backfilled before its spawn
- The picker's 'Launch aborted' notice clears after a later launch that did not abort
- ci: correct the app-token smoke test comment: GitHub Packages needs a classic PAT, not fine-grained
- fix(ci): Codex review gate passes a head Codex answered with its out-of-quota notice
- A pane whose agent was deleted is refused at spawn instead of starting on the shared login with no identity

## 0.56.13 — 2026-09-23

- docs(report): why agents cannot read @a5af packages from GitHub Packages
- agent-pane: backgrounded panes no longer render markdown, freeing the main thread for the pane you're typing in
- feat(armory): show the provider account's login email on its entry
- replace the Stash modal with a top-anchored, resizable, data-dense drawer
- refactor(blockcontroller): split persistent.rs into a directory module
- fix(spawn): server spawn path now sets AGENTMUX_AGENT_DISPLAY and AGENTMUX_AGENT_SLUG explicitly (identity M0)
- refactor(app_api): split bundle.rs into a directory module
- Armory Accounts page density: brand tiles become compact chips, connected-account rows and headers tightened to composer scale, so the connected list is above the fold
- build(cef): point the cef-dll-sys binding patch at the org-owned agentmuxai/cef-rs fork
- feat(spawn): mint a per-agent local identity token and carry AGENTMUX_AGENT_UID + AGENTMUX_AGENT_TOKEN into the process (identity M1a)
- fix(cef-build): turn off the raw_ptr instance tracer in the Windows CEF args; incident report for the 2026-09-22 renderer deadlock
- feat(work-queue,cron): dual-write the target and claimer UID beside the slug columns (identity M1b)
- feat(focus): auto-focus a pane's input on selection (agent, editor, terminal); keep the editor caret on content-driven CodeMirror rebuilds
- fix(agent): land the eager-resume review fixes on the split persistent module, and settle an empty eager-resume retry as done
- fix(agent): discard and report queued prompts when a candidate leftover respawn is refused by the duplicate-session guard
- fix(cef-build): pin the tracer-free Windows CEF runtime (152.0.7977.83-r2) and guard the tracer off on macOS/Linux
- feat(reactive): key the agent registry by UID with typed name bindings; ambiguous names are refused with candidates instead of last-writer-wins (identity M2)

## 0.56.12 — 2026-09-22

- fix(release): task release:patch/minor silently dropped '-- --dry-run' and performed a real release
- fix(release): bump-wrapper's lockfile sync hardcoded 2-space, silently reformatting this repo's 4-space package-lock.json on every release
- ci: drop the dead @a5af npm auth step from the build workflows
- fix(statusbar): stop leaked autoUpdate observers throwing on every scroll
- fix(storage): fail closed when an agent slug resolves to more than one agent
- feat(memory): reinject Global + Personal memory hidden after context compaction, with a size-band warning and compress/delegate guidance at high usage
- test(registry): cover the fail-closed slug-collision guard
- refactor(agents): consolidate the three slug-to-id resolvers into one
- docs(spec): correct the work-queue authorization claim in 2.5.5
- ci: fix docs-only PRs being permanently blocked by a skipped matrix job
- fix(app-api): compare S1 authorization on canonical agent ids
- fix(term): scroll sensitivity now updates live instead of requiring a pane reload
- docs(spec): correct 2.5.2's reproduction claim against the 4 data check
- term: drop the 20ms PTY coalescing window off the keystroke echo path — drain only what is already queued
- trigger hidden memory reinjection on fresh-session identity continuity, not just compaction
- fix(agent): persistent controller pane eagerly resumes an existing session after a backend restart
- ci: make the doc gate actually block, and stop the ratchet reporting false passes
- fix(storage): collision-resolve the slug on a template launch
- fix(settings): number inputs commit as you type, not only on blur — plus the remaining terminal live-apply gaps
- toggle-highlight the Stash icon while open, click again to retract
- docs(spec): record Phase 0 complete and why Phases 3 and 5 should wait
- agent-pane: incremental markdown parsing — stop re-parsing the whole streaming message every commit
- tint the selected Stash icon with the theme accent color instead of a bordered square
- docs(spec): record that Phase 2's approach cannot fix the defect it targets
- docs(spec): redesign agent identity as carried, not derived
- docs(spec): revision 3 — correct 4.1, 4.3, 6.3, 6.4 and the phase order
- docs(retro): agent-identity redesign and the release-toolchain blocker

## 0.56.11 — 2026-09-22

- feat(panes): widen the cross-pane Pane Tab drop zone to the whole pane header
- fix(identity): backfill orphaned pre-fix identity history into the shared tree
- fix(cef): actively evict the top-level window pool under sustained memory pressure
- fix(agent-pane): stop text-selection drags from being interrupted by hover-triggered peek/tooltip overlays
- feat(diag): add periodic atom-cache/registry memory diagnostics
- fix(diag): atom-cache diagnostics used console.debug, invisible under the host's default info-level filter
- fix(pane-color): consolidate header/border precedence, persist explicit picks to agent identity, theme-aware header darkening
- fix(theme): sync hoverbg/highlightbg Tailwind tokens per-theme, fix raw palette-color usages, add color-token lint gate
- feat(settings): search bar with synonym-aware matching, shared fuzzy-search utility used by command palette and agent picker too
- fix(settings): search dropdown background was translucent, hard to read
- fix(pane-tabs): inactive pane-tab pills show their block's own darkened color, active tab's underline matches its vivid border color
- diag(tab-reveal): log whether a reveal gate settled naturally or hit its timeout cap
- fix(block): stop stranding a preview ViewModel on every effect re-run, and bound the mps resubscribe payload
- fix(history): resolve an agent's sessions by working directory, not only identity links
- fix(init): surface a fatal startup failure instead of revealing a blank window
- fix(pane-header): move terminal/agent header text into a hover tooltip instead of squeezing it against the tab strip
- fix(muxbus): notice that Linux will prompt for the keyring password too, not just macOS
- ci: slim the Windows PR job to a compile gate and restore the nightly superset
- ci: skip the build on documentation-only PRs
- fix(pane-header): keep interactive header elements (terminal "Multi Input ON") on the row instead of inside the hover tooltip
- fix(pane-header): the header tail (the "+" and the bar) stops repainting itself with whichever tab is active when a pane's tabs have different colors
- fix(pane-tabs): the selected tab shows its own pane color instead of the plain surface, so it is no longer the only colorless pill in the strip
- fix(pane-header): the mixed-pane tail color no longer varies with the active tab's view type, and hovering the selected tab no longer strips its color
- fix(blockframe): remove a duplicate computeBlockActiveBorderColor that broke the typecheck on main

## 0.56.10 — 2026-09-21

- feat(panes): drag a Pane Tab onto another pane's header to move it into that pane
- fix(pane-color): decommission env-var color system, unify header with agent identity color
- feat(memory): expose Global Memory's audit trail via GlobalMemoryHistory/Diff/Revert
- fix(store): keep MuxObject atoms reactive across cache eviction
- fix(term): honour term:scrollback in the agent Shell drawer, and fit the terminal before replaying scrollback
- fix(agent): render the Shell drawer outside the per-pane zoom so it renders at a 1:1 device-pixel ratio
- fix(panes): consolidate pane loading into one readiness authority and one overlay owner
- chore(hooks): track commit-msg hook, strip Co-Authored-By trailers
- fix(panes): fold the block-level ready-gate spinner and Suspense fallback into the shared loading cover
- feat(sysinfo): add process-tracker/orphan-reaper counters to the mem_attribution diagnostic log

## 0.56.9 — 2026-09-20

- fix(agents): Swarm's process list and the pane-close confirmation count only processes the agent started — not the agent CLI itself, conhost, or MCP servers; the composer's "⚙ N" badge is removed
- feat(scripts): reusable, cropped CDP screenshot tooling for the UI manual
- feat(agents): the composer's context reading is now a button — it opens a session popover with cost, turns, token totals and the Archive/Export actions that used to hide in the Shell drawer; session warnings moved above the composer where they are always visible
- feat(agents): the Shell drawer opens with a line telling you what the shell is (name, pid, uptime, folder) and what the agent has left running on your machine
- feat(container): native dev-proxy for container-agent dev servers
- fix(scripts): stop silently downgrading from GitHub App to PAT on Windows
- feat(layout): LayoutStackMove reducer command for a future pane-tab drag reorder/move (backend only, not yet wired to any frontend caller)
- feat(panes): reserve whole-pane drag space in a Pane's tab strip once it overflows
- fix(agent-pane): close a device-pixel rounding seam in the progress ring
- feat(browser-api): deep, no-mouse browser-pane control via the Agent App API — 8 new MCP tools (BrowserNavigate/Back/Forward/Reload/Eval/DispatchKey/FocusElement/FocusInfo) so an agent can drive its own browser pane
- feat(panes): drag a Pane Tab pill to reorder it within its own pane (new pane.moveTab RPC + LayoutStackMove reducer command)

## 0.56.8 — 2026-09-19

- perf(agent-pane): keep agent tabs mounted across a pane-tab-strip switch instead of remounting (cold history restore + virtualizer rebuild) every time
- fix(pane-tabs): a new tab's default agent pane silently ignored every '+'/close/switch action (wrong tab's LayoutModel latched at construction)
- fix(container-agents): inject AGENTMUX_LOCAL_URL so container agents can reach the sidecar
- fix(panes): fresh agent tab reads 'Agent' again, not 'New Agent'
- feat(statusbar): make the macOS Keychain-access notice a proper callout
- fix(agent-pane): thin the progress-bar ring from 3px to 1px
- fix(pane-chrome): agent/term pane double header when its ViewModel is adopted stale
- feat(auth): resolve gh identity via GitHub App tokens before falling back to a PAT
- fix(auth): scope gh-agent tokens to the repo named in the command, not just the current directory
- fix(panes): closing a pane stops every agent tab in it, each before its records are deleted
- fix(agents): closing a pane, window tab or window stops agents gracefully — an active turn is interrupted, the process exits, then its tree is cleaned up
- fix(shell): inject AGENTMUX_AUTH_KEY into plain Terminal-widget panes so muxsh works
- fix(pane-chrome): keep-alive pane can render permanently blank — a subscription race in chromeVm
- fix(panes): closing one tab of a stacked pane (e.g. a terminal whose shell exited) no longer drops the whole pane and orphans its other tabs
- fix(package): macOS local builds keep source maps by default, matching Windows/Linux
- fix(agents): an agent left in a tab but in no pane is found and shut down automatically (orphan reaper)
- fix(block): drag-preview thumbnail and its real pane can share one ViewModel, double-header/wrong-chrome
- fix(agents): reopening a conversation that is still open (or still closing) elsewhere is refused instead of starting a second process on it
- fix(panes): closing a pane with a busy agent asks once for the whole pane (listing each agent), and a failed close is shown instead of swallowed
- feat(ci): git credential helper mints short-lived GitHub App tokens for `git push`, replacing the machine-wide admin PAT and per-agent PATs embedded in remote URLs
- fix(panes): a new pane tab is created and placed in one backend step, so it can never end up running in no pane
- fix(agents): Windows process tracking works — processes an agent starts now actually die with its pane
- fix(agents): no retry-log loop after closing a pane mid-turn
- fix(container): ship agentmux-mcp/agentmux-bashwrap in the sandbox image (#2939)
- fix(launcher): correct misleading 'task dev:local' guidance on a same-branch dev instance collision

## 0.56.7 — 2026-09-18

- fix(term): flush the CPU/mem badge to the pane's real top-right corner; add a toggle
- update the migration wrap-up report with the docs-lifecycle state, and correct its "Phase 2 is all that's left" claim
- fold two singleton docs directories and normalise 17 mis-formatted Status lines
- A10: consolidate AgentMux-root resolution onto one resolver and reconcile the two env var names
- fix(panes): one shared pane-tab model — every tab is a pill with a stable, fixed-size icon
- correct two spec claims that were false: the history-search spec said nothing had shipped when it had, and the MCP-bindings spec described the auth-key's pane exposure backwards
- remove two off-topic research reports that were committed to the repo root by mistake
- add retro and analysis to the docs Status vocabulary, and stamp the ~270 docs that needed them
- correct the A1-A15 architecture board: two items were shipped but still marked open
- make ORef generate the TypeScript type it actually sends over the wire
- pin the wire-equivalence of the duplicated BlockDef/FileDef pairs so they cannot silently diverge
- institutionalise §3's reverse check: flag specs that claim to be unbuilt while source code cites them
- docs: correct container-agent-runtime.md's stale status, consolidate sandbox tracking into #2939
- docs(specs): correct 24 Status lines the code contradicts, and rank the rest
- docs(specs): correct Status lines the code contradicts (batch 2)
- docs(specs): correct Status lines the code contradicts (batch 3)
- ci(docs): gate a new spec that its own PR implements against saying it is unbuilt
- fix(agent): stop a runtime change from disabling the control protocol on persistent Claude agents
- feat(agent): backend plumbing for per-tool-call permission decisions (SPEC_DECISION_PROMPT Phase 2, gated off)
- test(muxsh): export main() for testability and cover its dispatch/error paths

## 0.56.6 — 2026-09-18

- generate the shell, agent-input and write-agent-config wire types and migrate seven commands
- generate the websocket connection-scoped wire types and migrate ten commands
- record the DRY rpc codegen effort's final state, corrections and stopping point
- nightly CI compiles agentmux-cef's feature-gated authfile tests, which no lane was building
- fix(build): remove the esbuild >=0.28.2 override — it forced an unsupported esbuild into Vite and broke task dev
- spec: how panes should obtain API access without holding the instance-wide credential (design only)
- docs: cite the implementing PR on the esbuild override spec; retro on provider account switches
- the status bar's Disk pill now renders on Linux and macOS, not just Windows
- the browser and file-manager launch paths no longer hand a third-party process this instance's identity (invariant I7)
- fix(composer): land the caret at position 0 after an ArrowUp history recall so repeated ArrowUp steps back continuously
- gate relative doc links, and clear the 45 broken ones already in the tree
- fold docs/analysis/archive into docs/archive and document the archive rule
- gate docs/README.md's directory table against the directories that actually exist
- widen the citation gate from docs/specs/ to all of docs/, and clear the 10 dangling code citations it finds
- fix(agent-pane): progress bar matches pane border color and wraps the full perimeter

## 0.56.5 — 2026-09-17

- shell integration deploys per-instance instead of a machine-global dir, so two running versions stop overwriting each other's scripts
- feat(panes): universal pane tabs — unified header/tab-strip row for agent and terminal panes
- feat(panes): extend the unified pane header/tab-strip to every widget type
- Generate the tool-status wire types from Rust
- fix(linux): stop two isolated instances from sharing one dock icon
- AppImage extract-once cache is keyed per build, so a freshly built portable no longer silently re-runs an older build's binary
- panes no longer inherit the instance's identity env vars, so a build launched from a pane keeps its own channel and data dir
- Generate the agent-definition wire types; surface two fields and eleven wrong optionals
- generate the template/fork rpc wire types from rust and migrate the last three template handlers
- generate the drone pane wire types from rust and migrate all six drone commands to typed registration
- generate the LSP rpc wire types from rust and migrate the three lsp commands to typed registration
- generate the editor file-tree mutation wire types from rust and migrate seven commands
- generate the agent-instance wire types from rust and migrate the four crud commands
- generate the editor read wire types from rust and migrate five more editor commands
- generate the agent-skill wire types from rust and migrate the four skill commands
- feat(panes): every pane's + opens the generic widget picker
- generate the editor watcher wire types and migrate the last four editor commands
- refactor(panes): collapse agent/term chrome into one shared pane chrome
- generate the agent-history wire types from rust and migrate the three history commands
- fix(agent-pane): backgrounded work releases the composer, and the send path honours it
- terminal no longer freezes in packaged builds: drop the obsolete safari13 build target, which made esbuild miscompile xterm's DECRQM handler
- generate the cli, toolchain and widget wire types and migrate seven commands
- chore(providers): bump five CLI pins to current upstream
- correct a wrong claim about ts-rs and serde rename_all, dropping three redundant attributes
- feat(toolchain): surface version drift against the pin, automatically
- feat(agent-picker): show an upgrade hint on cards whose CLI is behind the pin
- fix(panes): new terminal tab opens in the current tab's cwd
- feat(launcher): quiesce+migrate primitive for the upgrade flow (P1a)
- tooling discovers the CEF debug port from authkey.dev instead of assuming 9222/9223, which could target a different running instance
- local Linux portables keep their source maps again, so packaged-build stack traces symbolicate instead of reporting a minified offset

## 0.56.4 — 2026-09-17

- test(tools): pane-load.mjs — hand repro for cross-pane input lag
- docs: re-verify the large-migrations audit and correct five stale status claims
- refactor: rename Wave* identifiers to Mux* (issue #851 phase 1)
- refactor: rename wos/wps/wstore abbreviations to mos/mps/mstore (#851 phase 3)
- feat(browser): Set as Start Page in the bookmarks menu
- refactor: use the shared CREATE_NO_WINDOW constant instead of raw 0x08000000
- refactor(rpc): migrate voice.checkPath to typed registration; frontend consumes generated bindings
- refactor(rpc): migrate bookmarks to typed registration; delete the hand-maintained BrowserBookmark
- refactor(rpc): migrate reactive.registrations; delete four hand-written mirror interfaces
- Generate the native-memory RPC wire types from Rust with ts-rs instead of hand-maintaining them in srv-types.d.ts
- Generate the session RPC wire types from Rust with ts-rs, removing 23 hand-written global declarations
- Generate the fleet RPC wire types from Rust with ts-rs, and give fleet.group.list/delete real Rust types
- fix(agent-pane): stop new/closed window tabs from flashing on reveal
- fix(lan-discovery): key peer staleness off each peer's own advertised mDNS TTL, not a fixed 300s cutoff
- Generate the Bundle wire type from Rust and fix the upsert request type, which wrongly allowed omitting name
- feat(jekt): mint and sign per-agent WAN keys (verification not yet wired)
- Generate the bundle validation report types from Rust; keep the validate handler untyped because it normalizes before deserializing
- feat(jekt): bind WAN signatures to the sending instance (host + channel)
- Type the bundle import preview/commit wire shapes, surfacing a field and two input modes the typed client could not reach
- Generate the blockfile RPC wire types from Rust
- Generate wire types for eight more block RPC commands
- Delete ten dead block RPC stubs that no backend handler serves, and five global types they orphaned
- Delete 55 dead RPC stubs across misc, workspace and file that no backend handler serves
- Generate the muxbus and providers.models wire types from Rust
- Generate the skill RPC wire types from Rust, replacing sixteen function-local request structs
- Generate the mcp RPC wire types from Rust, replacing seventeen function-local request structs
- Generate the install and resolve.prereqs wire types; fix install.cancel error typed optional when it is always present
- Generate the auth/identity wire types from Rust
- Generate the identity account wire types; fix a generated SecretRef tag that the server never writes
- feat(history): SearchHistory — agents can search their own past conversations

## 0.56.3 — 2026-09-16

- feat(widgets): right-click a widget now offers Open in New Window / Floating Pane / New Tab everywhere, including the pinned bar
- feat(agent-picker): rubbery poof + reflow animation on My Agents row delete
- feat(shell): muxsh view/edit/pane-list/run/config/agent — the rest of the Phase 2b collection
- fix(agent-pane): pin auth/Compact sides in the composer strip so they stop swapping across the row-count boundary

## 0.56.2 — 2026-09-16

- fix(term): take the per-keystroke SQLite read off the input path; release a shell's agent lease when it exits
- fix(fonts): drop bundled JetBrains Mono — its calt ligatures blanked repeated punctuation on CEF 152
- fix(muxbus): skip automatic cloud-session reconnect on non-stable channels to stop repeat Keychain prompts on local builds
- refactor(fonts): consolidate the font variable system onto two canonical tokens
- feat(agent-pane): typing exit in the shell drawer closes the shell and collapses the drawer
- feat(shell): add muxsh — open editor/browser panes from the terminal
- fix(term): close the blockinput agent-lock gap that let a human keystroke corrupt a pane an agent's PtyShell was mid-write to
- feat(agent-pane): My Agents row menu — Delete/Duplicate/Rename/View History (relocated from pane header)
- fix(agent-shell): re-attach the composer-drawer terminal when its sub-block is respawned
- fix(term): drop the 1s exit delay for the agent pane's shell drawer
- fix(macos): task package:macos now bakes a per-build local channel, matching Windows/Linux
- fix(agent-delete): sweep the instance registry so a deleted agent's card actually disappears
- fix(editor): stop discarding the first character typed into a file
- feat(shell): DRY foundations for the muxsh collection — shared client lib + App API manifest contract tests
- docs(startup): audit migrations + updates on the boot path, spec the Upgrade-owned model
- fix(statusbar): stop status metrics from silently rendering the wrong font; add CEF version to Instance panel, drop redundant version row from Backend status
- feat(srv): time the boot path and log one summary line at ESTART
- fix(splash): summarize older sub-items and keep the newest rows when the panel overflows
- fix(widgets): Slack widget opens the get-started/create-workspace page instead of the generic sign-in page
- docs: fix stale "CEF 148" references in README and regenerate the architecture diagram for the CEF 152 collapse (#3231)
- feat(muxbus): warn macOS users about the Keychain prompt before/after sign-in
- feat(srv): a fallible pending-migration check that fails closed

## 0.56.1 — 2026-09-15

- feat(term): close-on-exit — a shell pane now actually closes itself when its process exits
- fix(armory): use Global Memory terminology instead of AgentMux in the system-tier UI
- refactor(armory): unify Global Memory system-tier and ordinary entries into one list
- fix(test): make the fs_watch stale-rearm test deterministic instead of handle-count based
- feat(linux): widen release/nightly Linux packaging to AppImage + .deb + portable .tar.gz
- fix(linux): apparmor-cover the .deb/.rpm install path, set LD_LIBRARY_PATH for the new package entry points
- feat(mcp): agent-facing Global Memory API (GlobalMemoryWrite/List/Read/Remove) + audit trail
- feat(linux): add .rpm release/nightly packaging
- feat(agent-pane): make window-level tab switching near-instant via content-visibility + View Transitions
- fix(test): compare the fs_watch stale-rearm probe's reason, not just its presence
- docs(cef): add default-branch switch to the milestone upgrade runbook
- feat(memory): seed AgentMux-shipped Operator Config into Global Memory
- fix(lan-discovery): stop wiping peer identity on mDNS ServiceRemoved churn

## 0.56.0 — 2026-09-15

- feat(mcp): ClosePane — close your own pane, or any pane by block_id (fleet tier)
- feat(cef): target-gate cef crate for staged 152 rollout (Phase C mechanism)
- perf(srv): coalesce PTY output before broadcasting — cuts renderer/GPU CPU during active agent output
- fix(ci): scope PR-lane compile/test to CEF-free crates
- fix(launcher): unify splash-screen timeline logic across platforms, fix count-up + frozen-row bugs
- feat(srv,launcher): show real per-migration progress on the splash screen instead of a silent clock
- fix(ptyshell): don't respawn a pane's shell that already exited
- feat(codex): add App Server thread and account lifecycle
- fix(pane): restore full-perimeter selection ring on hoisted agent/terminal pane chrome
- refactor(armory): declutter Global Memory pane into a unified file list
- fix(cef-build): use_static_angle=false for Linux CEF 152 — silent GPU regression
- feat(cef): collapse to CEF 152 on all platforms, bump release pins

## 0.55.43 — 2026-09-14

- feat(jekt): 24h TTL / lazy rotation for the host-tier signing key
- feat(armory): show current file content in Personal Memory history panel
- fix(swarm): couple tracked-blocks refresh to the registry it actually reads

## 0.55.42 — 2026-09-11

- feat(install-ui): auto-scroll install-log Details, provider-installer progress bar, and system-tool brand icons
- fix(srv): seed starter skills/MCP servers with deterministic ids on fresh channels
- chore(deps): bump vitest, @vitest/mocker and @vitest/coverage-istanbul (major)
- feat(mcp): add PtyShell — a real PTY-backed interactive shell agents can drive without any UI
- fix(cef-build): verify-angle-libs.sh no longer false-positives on a small-but-real libEGL.dll
- feat(srv): identity store gains authoritative db_skills/db_mcp_servers tables (Phase 2a, no readers/writers yet)
- feat(srv): carry each channel's skills/MCP servers into the identity store (Phase 2b)
- feat(srv): redirect skill/MCP-server catalog reads and writes to the identity store
- docs: tone down the early-alpha warning
- docs: say 'alpha software', not 'early alpha'
- fix(term): keep-alive terminal tabs no longer leak input/zoom into hidden dormant tabs
- fix(mcp): SendMessage reports whether a message was delivered or only queued
- fix(agent-pane): PageUp/PageDown in composer no longer scrolls the pane off screen
- feat(mcp): PtyShell attaches to the pane's real visible shell, with a lease-based lock instead of destroying it on stop
- fix(mcp): PtyShell — enforce the agent lock server-side, fix stale-handshake injection on reused shells, atomic first-create claim
- fix(mcp): PtyShell — lock the shell before writing not after, persist the fallback block when the atomic claim's winner has vanished
- fix(srv): correct three review findings in the catalog redirect (#3183)
- fix(ci): add concurrency groups to ci-pr.yml and nightly workflows — stop stale runs piling up on the shared runner pool
- fix(armory): render Global Memory's provider-config and combined preview as markdown, make both resizable
- fix(ci): cap ci-pr.yml's required job at 20 minutes
- fix(mcp): PtyShell create's spawn-failure rollback now also clears the parent's stale shellsubblockid pointer

## 0.55.41 — 2026-09-10

- feat(zoom): Ctrl+Shift+Scroll zooms every pane in the window at once
- feat(lan): peers report which agents they host
- docs(cef): decide on staged per-platform rollout for the 152 upgrade
- refactor(srv): migrate agentdefcreatefromtemplate and forkagentdefinitionsuggest to register_typed — 4 more RPC types generated and gated
- fix(session): flush the session snapshot on OS shutdown (WM_QUERYENDSESSION/WM_ENDSESSION)
- refactor(srv): migrate deleteagentinstance + hidenamedagent to register_typed — 4 more RPC types generated and gated, two new named response types replace anonymous json! shapes
- refactor(srv): migrate deletememory + deletesystemmemory to register_typed — 2 more RPC types generated and gated, shared response type mirrors the existing shared request type
- docs: rename claudius -> narko in live references
- fix(cef): macOS build broken — native_window_visible referenced Arc<AppState> without an import on macOS
- fix(cef): linux userns-sandbox probe false-positives on AppArmor hosts
- fix(build): fail bundle:* loudly on stub ANGLE GL libraries instead of shipping a broken GFX-off build
- fix(srv): jekt notifications for a renamed agent's stable AGENTMUX_AGENT_ID now resolve
- docs(cef): branch model + upgrade practice for the CEF fork, all three platforms
- fix(floating-pane): require a real 500ms hover before a floating pane redocks
- docs(qr-pairing): correct stale mDNS-parity claim in HostPopover
- fix(ci): drop the unused Google Chrome apt source so a bad index cannot fail Linux CI
- fix(floating-pane): retune the redock dwell to 300ms
- refactor(srv): armory naming Phase 1 — rename Memory->Bundle, bundle_memory_*->bundle_*, memory_bundles->bundles; split rpc_types/memory.rs
- refactor(layout): add inert NodeModel.activeBlockId groundwork for pane chrome-stability fix
- refactor(block): BlockFrame_Header/EndIcons take a reactive blockId accessor
- refactor(frontend): armory naming Phase 1 — view/memory->view/bundle, type Memory->Bundle, BundleApi/NativeMemoryApi split, bundleId locals
- fix(agent): stop the pane header/tab-strip flash when switching Agent <-> History tabs
- ui(armory): rename the ABF tab to Bundles; ABF stays the name of the import/export format
- refactor: armory naming Phase 2 — retire 'brain' on the bundle side (format_global_bundle_block, view/global-bundle, GlobalBundleViewModel)
- fix(net): lan_listeners macOS bind-conflict assumption was wrong — groups with Windows, not Linux
- fix(cef): move the CEF carry-set gates into tested scripts
- fix(agent-pane): bind the working indicators to one predicate so they cannot disagree
- fix(srv): integration tests no longer trigger a real macOS Keychain prompt
- fix(cef): ship the macOS 26 renderer fix — bump the macOS CEF pin to 148.23.25
- feat(srv): armory portability Phase 1+2 — bundle.export announces memory it cannot carry; history registered in the ABF manifest
- fix(cef): stop verify-cef-framework-darwin calling a stripped framework UNPATCHED
- fix(agent): restore the pane tab strip and header layout after chrome hoisting
- fix(srv): bundle exports now carry the skills and MCP servers actually bound to the bundle, with a migration carrying existing inline data across
- fix(srv): deleting a bundle purges its component refs; bundle.validate checks the bound components rather than the retired inline columns
- feat(srv): provider registry records every instruction file a provider reads, not just the one AgentMux writes
- docs(cef): Chromium 152 needs the Metal Toolchain component on macOS
- feat(srv): agent.project_instructions reports every file an agent will read as instructions, with a content hash and an agentmux/foreign owner
- fix(ci): bootstrap the WinGet identifier as AgentMux.AI, distinct from the published MSIX identity
- fix(term): stop the terminal pane header/tab-strip flash on shell-tab switch
- fix(agent-pane): background shell output no longer pins a finished turn in Working
- feat(srv): track what each agent reads as project instructions, so a repository file changing between launches is detectable
- feat(srv): exported bundles carry the project instructions their agent was reading, recorded read-only and never installed on import
- fix(agent-pane): fix a type error that a missing tsc gate let through
- feat(agent-pane): narrate backgrounded tasks into the conversation
- fix(cef-build): set use_static_angle=false for Windows CEF 152 — fixes a silent GPU regression

## 0.55.40 — 2026-09-08

- fix(window): reveal a cold-path window even when CEF Views misreports it visible
- docs: internationalization scoping and resource-cost analysis
- ci(srv): generate the frontend RPC types from the Rust ones with ts-rs and gate their freshness — the audit's 'keep in sync' comments become a build failure for migrated commands
- fix(reactive): stop a same-host inject to an unspawned persistent agent from deadlocking the reactive handler
- feat(term): frosted-glass band for the terminal pane tab strip
- refactor(storage): the instance API reads and writes db_agents only; registry re-keyed to agent ids (agent consolidation Phase 3b, PR 2)
- docs(layout): spec the pane tab-switch chrome repaint, fix the stale key-function pointer
- docs(cef): spec the 148→152 milestone upgrade across all three platforms
- docs(saga): cross-reference the launcher and srv saga/reducer frameworks in their module headers — Phase 5 of the DRY audit decided: keep both, document the split
- fix(ci): pin cef-runtime-tag explicitly in release.yml instead of floating to latest
- refactor(storage): re-point six agent-child tables' FK from db_agent_definitions to db_agents (agent consolidation Phase 3c, PR 3 of 4)
- fix(ci): require an emergency release rebuild to dispatch from the tag it is rebuilding
- fix(layout): dispose evicted NodeModels' reactive roots instead of leaking them on every tab switch
- refactor(storage): every agent_def_* method reads and writes db_agents only (agent consolidation Phase 3d, PR 4 of 5)
- feat(discovery): expose host hostname in /agentmux/discovery
- refactor(storage): drop db_agent_definitions and db_agent_instances — agent consolidation complete (PR 5 of 5)
- fix(agent-launch): stop autofilling the agent name from the model — empty field, ghost-text placeholder only
- docs: spec continuous session persistence + trustworthy shutdown

## 0.55.39 — 2026-09-07

- feat(tray): macOS menu-bar backend + headless AppKit pump for background-service mode (issue #2977 WS1)
- DRY contained cleanups: one MenuRows renderer in flyoutmenu, TreeNode prop pass-through in file-tree, single Connect-CTA arm in PreLaunchAuthPanel, migrations freeze-copy policy, audit report corrections
- docs: large-migrations completion audit — 14 initiatives scored, 4 stale status claims corrected (CLAUDE.md transcript_request, migration framework, SolidJS analysis, master reducer status)
- TileLayout: one shared core (createTileLayout) with per-platform hook objects for win32/linux/darwin instead of three near-identical copies; no behavior change
- fix(srv): a failed data migration is now fatal — srv emits AGENTMUXSRV-MIGRATION-FAILED and exits 1 before ESTART instead of booting against a half-migrated store; launcher and CEF host surface the reason immediately (migration hardening Phase 1a)
- storage: one generic ManagedResource implementation behind the skill_* and mcp_server_* store methods (agent- and bundle-level list/get/bind/unbind/upsert/access checks); public API, messages and tests unchanged
- refactor(agent-pane): route agent-view's 11 raw store dispatches through its AgentPaneModel handle (A9 of #1549) — post-unmount dispatches now drop safely instead of throwing, and all pane commands hit the crash-trail
- docs: Phase 2 RPC-bindings codegen design spec and Phase 5 saga/reducer decision record for the DRY audit; report progress note updated
- fix(launcher,cef): migration-failure reason can no longer lose a select! race to the closed ESTART channel — biased poll order plus a post-loop buffered-reason check, so a failed migration always surfaces as MigrationFailed instead of degrading to the generic channel-closed error
- fix(lan): make the mDNS instance label unique and dot-free so two hosts on the same version discover each other
- feat(settings): toggle to disable the startup splash screen
- refactor(agent-pane): drop the AgentAtoms mirror — the pane model exposes the reducer state and document nodes reactively (A6 of #1549); adding a reducer field is now a one-place change, and the two detailsOpen writes that bypassed the reducer go through it
- fix(agent-pane): drop the dead tab-strip gap above My Agents on a fresh pane
- fix(statusbar): LAN diamond now shows all three states (peers / on-but-idle / off)
- docs: regenerate the specs index — the committed header count (95) disagreed with its own 96 rows, a merge artifact that failed the 'Specs index is current' gate on every PR including main
- fix(memory): backfill native-memory versions from disk and repair rows mislabeled 'detected outside AgentMux'
- feat(srv): agentmux-srv migrate --verify — a doctor pass that asks every APPLIED migration for its post-condition (row counts, marker files) and exits 3 on any mismatch; 0007 and 0002 implement real checks (migration hardening Phase 1b)
- ci: make the specs index merge-safe by dropping the derived row count from its committed section headers (the one value that resolved wrongly when two spec-adding PRs merged, and 67% of recent CI failures); fix the create_no_window_flag_set flake by pre-warming node.exe outside the measured window
- fix(srv): migrations run under a cross-process lock — two srv processes booting against the same data dir can no longer both apply the same migration (migration hardening Phase 3)
- feat(abf): authoring UI for per-provider instruction overrides (instructions_by_provider)
- feat(jekt): cross-channel sender verification — DELIVERY=channel, TRUST=channel-verified (spec Phase B)
- feat(muxspect): migrations command — the migrate --verify doctor report from inside a live instance (hardening Phase 1c)
- test(migrations): Phase 5 regression suite — stale-marker incident, crash-before-mark resume, multi-version upgrade, bootstrap stamping
- chore(deps): drop the unused react dependency left over from the React→SolidJS migration
- feat(docs): weekly docs stale-sweep — flags current-claiming docs whose cited files changed or vanished, posted to a standing issue (docs-lifecycle Phase 5)
- fix(migrations): 0002 block-zones migration no longer trusts its marker file — content-idempotent re-run, content-checked bootstrap stamping and verify (hardening Phase 2)
- refactor(mcp): split agentmux-mcp/src/main.rs — 50 tool schemas into tool_schemas.rs and the window capture/discovery cluster into window_capture.rs (audit step 17); no behavior change
- ci(docs): scope the specs-index gate to PRs that touch docs/specs
- chore: retire the misleading Tauri-era comments and log labels outside the CEF crate (Tauri->CEF migration residue)
- fix(ci): generate the specs index from tracked files, not a filesystem glob
- refactor(srv): record each RPC command's request/response types at registration (RpcSchema + register_typed) — the mapping a bindings generator needs, which did not previously exist as data
- feat(storage): db_agents carries the latest launch state (session/status/started/ended) — schema v29 + backfill from db_agent_instances (agent consolidation Phase 3b, PR 1)

## 0.55.38 — 2026-09-06

- docs: stop agents sleep-polling — decision table for waiting without polling
- docs: DRY and modularity audit — findings and a phased slimming plan
- feat(app-api): agent.open over HTTP + OpenAgent MCP tool + muxopen — automation can now launch agents, not just stop them
- refactor(common): lift CREATE_NO_WINDOW, now_ms, event_log, process-kill, and WindowKind into agentmux-common
- refactor(frontend): collapse the three byte-identical zoom.{win32,linux,darwin}.ts platform forks into one zoom.ts
- fix(browser-pane): route pane nav-state/title/favicon events to the pane's owning window, not main
- refactor(cef): one raw-TCP service_call transport for the ten backend_* helpers in client/helpers.rs

## 0.55.37 — 2026-09-06

- fix(agent): swap the remaining tail glyphs from the weak-coverage arrow
- fix(host): publish the ipc-port file where the launcher reads it in dev mode
- fix(swarm): subagents that returned are no longer reported as interrupted
- fix(tray): use the AgentMux brand icon instead of the placeholder mark
- docs: memory carry-over analysis across new/existing/compacted agent sessions
- fix(agent): hover peek panel now respects the agent pane zoom level
- fix(agent): previews now zoom with the pane instead of their own broken font-scale
- fix(tray): rename Open AgentMux to New Window and drop the panel entry
- fix(settings): seed settings.json at startup instead of only when the Settings pane opens
- fix(providers): bump pinned CLI versions per overnight drift report
- docs(settings): surface network:lan_discovery in the settings template (default off)
- perf(lan): query LAN peers concurrently instead of sequentially
- fix(wrr): stop the quit watchdog killing a resting background service
- fix(window): centre a new window on the main display when none is open
- fix(swarm): tool rows show the command or file path instead of a raw JSON dump
- fix(lan): LAN discovery toggle takes effect live, no restart
- refactor(reactive): unify the three jekt forward tiers behind one helper
- feat(muxbus): jekt delivery tier 4 — cloud relay is now performed by srv
- refactor(network): rename ConfigWatcher and wan.subscribed_agents; add credential map
- fix(lan): stop this instance discovering itself as a LAN peer

## 0.55.36 — 2026-09-05

- fix(agent): provider_flags were dropped from cmd:args on every send
- fix(host): gate last-window quit behind background-service mode (tray Workstream 0 prereq #1)
- fix(agent-pane): hide the tab strip entirely on a fresh pane, so the picker isn't overlaid by a lone +
- feat(window): Chrome-style drag-to-top maximize and border-drag vertical snap
- fix(pool): fall back to a fresh window when a promoted pool window never proves its renderer is alive
- feat(layout): drop Armory from the default startup panes; CPU now sits above Swarm
- fix(tabs): tab bar highlights the clicked tab immediately instead of waiting on the destination pane's reveal
- feat(armory): memory file picker is a tile grid, not a dropdown
- docs(tray): answer the launcher event-loop assumption from code — no Win32 pump exists
- fix(agent): bump the stale fable model pin and stop the picker advertising a model it doesn't select
- docs(tray): document the tray-less reopen path for background-service mode
- fix(agent): activity dock title no longer over-truncates; fix garbled tail glyph
- feat(tray): optional Windows tray icon with graceful quit (issue #2977 WS1)
- feat(autostart): opt-in auto-start registration for Windows, macOS and Linux (issue #2977 WS2)
- feat(audit): record and surface what the background service did while unattended (issue #2977 WS4)
- feat(tray): small companion panel window opened from the tray (issue #2977 WS3)

## 0.55.35 — 2026-09-04

- fix(toolchain): persist system-tool install success across stale-PATH refresh, show live version and collapsible install details
- feat(launcher): show a reassurance message in the splash screen when host startup runs long (first-run Defender scan, issue #2940)
- fix(startup): port the Linux paint gate to Windows so the window never shows blank, and report the gap in splash telemetry
- fix(term): round-robin priority-lane egress across panes to stop cross-pane input delay
- fix(agent-pane): stop showing 'Queued' copy after a turn ends; log the attached-task axis for diagnosis
- feat(agent): auto-unblock on external auth bind, one-click Bind account
- fix(agent): show the hover-to-peek time/token panel on expanded tool calls too
- fix(agent-pane): skip the blank gap between Thinking… and tool output
- fix(agent): revert the tab strip's + button to a bare glyph, keep the tooltip
- feat(swarm): larger select checkboxes, select-all, hide Stop during broadcast, fix groups dropdown overflow
- docs: propose an optional cross-platform tray + persistent background service
- fix(swarm): re-resolve and re-point subagent-watcher config dir after identity rebind
- docs: propose a formal shutdown countdown modal + splash-style progress narration

## 0.55.34 — 2026-09-03

- fix(agent-pane): tool-preview code previews waste half their width on indentation
- feat(jekt): publish per-agent public keys for cross-channel trust (phase A)
- fix(reactive): start a turn for persistent agents that have not spawned yet
- fix(launcher): widen the Windows splash window to fit staged status messages
- fix(agent-pane): migrate ToolOverlayLog's height FLIP to the shared resize contract


## 0.55.33 — 2026-09-03

- docs: record the OpenRouter Ori harness spike
- fix(agent): Activity Dock settle waits for the real dock-data refresh, not a fixed 250ms guess
- feat(bootstrap): task init now verifies the toolchain before npm install; new bootstrap.sh/bootstrap.ps1 install Task itself
- feat(agent): label the agent pane tab strip's + button as "+ New Agent"
- fix(dock): elapsed clock now grows hours and days fields instead of counting minutes past 60
- fix(subagent): parse ISO-8601 event timestamps so replayed subagents stop flashing in the Activity Dock
- docs: resolve the ori codex --json question
- fix(agent): consolidate the two separate login buttons into one CTA
- fix(agent-pane): drop accent-blue from the Working row, match thinking-text font, go bold
- fix(agent): gate npm-based providers on Node.js prereq so a fresh machine gets a friendly install prompt instead of a raw npm-spawn crash
- fix(agent-pane): hide bashwrap's internal starting-chunk from the tool log
- fix(agent): track mouse Y in the hover-to-peek metadata panel
- feat(agent): AskUserQuestion Cancel (real decline) and Accept Recommended buttons
- feat(swarm): list each agent's todo checklist and in-flight tool under its name
- fix(agent-pane): Edit diff preview vanished when syntax highlighting resolved
- feat(agent-pane): land the shared content-resize contract (no call sites yet)


## 0.55.32 — 2026-09-02

- docs: merge the top-level specs/ tree into docs/specs/ (cleanup batch C)
- fix(agent): hide Working row once a tool is promoted to the dock; move it above the composer
- docs: close out the docs cleanup plan with batch C
- ci: gate that a cited docs/specs path actually resolves
- test(bashwrap): retry any nonzero exit in the a1 e2e test, not just idle-kill
- test(frontend): give the tool-renderer parity test a liveness timeout (#2919)
- fix(memory): agent:memory RPC handlers never adopted #2901's blank-workdir fix
- feat(tabs): default tab names are "Tab 1", "Tab 2", not "tab1", "tab2"
- fix(agent): retry a compaction_started ping missed before turn-phase reconciliation
- feat(armory): find/filter and sort for Personal Memory, mirroring My Agents
- fix(reactive): deliver inter-agent messages to subprocess/container agents instead of dropping them on a PTY fallback
- feat(armory): reactive updates across the Armory (live-refreshing Personal Memory, Global Memory, ABF, MCP Servers, Skills)
- fix(container): mount the bound account's credentials and the agent workspace into container agents


## 0.55.31 — 2026-09-01

- fix(agent): agent.open looked for the CLI at a path that never existed
- fix(container): container turns hung forever — stdin can never reach EOF
- feat(cef): resolve which browser pane a CEF Browser belongs to (camera Phase 1)
- fix(identity): make provider auth-dir isolation correct by construction
- feat(cef): per-pane per-origin media grant store (camera Phase 2a)
- fix(cef): close a TOCTOU in block_id_for_browser lifecycle check
- feat(cef): grant-store-driven permission handler for browser panes (camera Phase 2b)
- feat(muxqueue): universal agent work queue — store + claim protocol
- feat(browser-pane): camera/mic access with a per-pane permission prompt (camera Phase 2c)
- feat(armory): drop the host CLI config block from Global Memory
- fix(memory): Personal Memory empty for agents with a blank working_directory
- feat(muxqueue): HTTP routes + six MCP tools (slice 2)
- feat(muxspect): work — inspect the Muxqueue backlog from the CLI
- docs: execution plan for the docs cleanup (executes unshipped hardening phases)
- docs: fix status on the docs I made stale this session (cleanup batch A)
- docs: resolve superseded docs missing their required pointer (cleanup batch B)
- revert(cef): remove non-functional floater ctrl+wheel hook
- test(srv): raise subprocess_io liveness timeouts to fix a recurring CI flake
- ci: enforce the docs Status vocabulary and run the orphaned grep gates (cleanup batch E)
- docs: generate the specs index by status so it stops going stale (cleanup batch D)
- docs: record what the cleanup plan actually executed
- feat(armory): browse Personal Memory by agent block instead of a dropdown


## 0.55.30 — 2026-08-31

- fix(agent-pane): peek panel shrink-wraps, floats right, and shows 12-hour AM/PM time
- fix(identity): stop isolated Claude Code config dirs leaking the host's ~/.claude/CLAUDE.md
- fix(layout): restore the resize handle between two panes flanking a minimized one
- feat(muxspect): `layout` command — inspect the persisted pane tree and run the layout doctor
- fix(agent): defer a mid-turn model/effort change instead of killing the in-flight turn
- fix(srv): run output.idx scans on the blocking pool
- feat(swarm): show each agent's long-running tool calls as a row bucket
- fix(layout): floating panes no longer show a padding border
- fix(agent-picker): distinguish snapshot-check failures and cross-channel rows from a genuinely empty conversation
- docs(flicker): systemic analysis of the flash class + render-architecture spec, fix stale statuses and dangling spec refs
- fix(container): container agents never launch with --input-format stream-json
- docs(agent-pane): spec a single content-resize contract; close three ruled-out fix leads
- fix(agent): widen the transient-failure auto-retry ladder to ~4min with jitter
- fix(agent-pane): drop composer strip's duplicate centered token/elapsed stats
- feat(term): add configurable scroll wheel sensitivity setting
- docs(agent): spec retry for transient failures on turns with no rendered pane
- fix(auth): enforce per-channel login — close five paths that let an agent reach Claude without one
- docs(spec): codex round-3 corrections to the epoch resync design + container scope
- docs(browser-pane): spec camera (getUserMedia video) access, per issue #2871
- feat(agent-pane): per-node shrink attribution in the wave-scroll-shrink diagnostic
- docs(spec): reject the epoch design after a fourth unsoundness finding
- fix(cef): restore ctrl+wheel zoom in floating panes
- docs(browser-pane): resolve the camera spec's blocking Phase 0 from the CEF headers
- docs(agent): headless-retry Phase 0 needs instrumentation added first
- docs(browser-pane): --enable-media-stream is a live ingress, not hypothetical
- fix(cef): reject media-permission switches from AGENTMUX_CEF_EXTRA_FLAGS


## 0.55.29 — 2026-08-30

- feat(armory): merge Global Memory + Personal Memory into one Memory tab
- feat(mcp): capture-tier model — agents can screenshot any window except another OS user's
- fix(layout): derive a minimized branch's extent from its own direction, not its leaf count
- fix(layout): drag ghost matches the dragged pane's aspect ratio instead of a fixed square
- feat(statusbar): break out token usage panel by agent, with cost + turn count
- fix(layout): an all-minimized row of panes fills the width instead of leaving dead space to the right
- feat(agent-pane): dock a bare sleep immediately with a live countdown


## 0.55.28 — 2026-08-29

- fix(agent): disclose a fresh start when a pane spawns with no --resume but prior history exists
- feat(agent): tell the pane at open whether its conversation will resume or start new
- fix(swarm): bounded backfill-naming backlog pass for historical subagents/dispatches
- fix(statusbar): report backend uptime from a monotonic clock so a system clock step can't make it negative
- fix(sysinfo): keep the chart correct across a backwards system-clock step
- feat(browser-pane): credential-isolated HTTP auth auto-fill
- fix(agent-pane): force stick-to-bottom on a pane's first overflow
- fix(subagent-watcher): replayed subagents are born Abandoned when the parent turn is confirmed idle
- fix(blockfile): stop a 30s line-count poll forcing a full output.idx rebuild
- fix(agent-pane): anchor the model selector and Shell to the composer strip's bottom row
- fix(agent-pane): clamp the tool elapsed ticker so a backwards clock step can't render a negative


## 0.55.27 — 2026-08-27

- chore(agent-pane): upgrade Claude Code CLI pin to 2.1.247, relabel Opus 5
- fix(tab): optimistic tab removal on close — close flash structurally impossible
- feat(layout): plain drag now group-resizes the row/column; Shift+drag moves a single border
- feat(layout): Shift+window-edge resize feeds only the edge panes (Windows)
- fix(agent): remove false-positive-prone 'agent unresponsive' detection, keep turn-active tracking
- fix(agent-pane): consolidate Reconnecting…/Compacting… status into the Working row


## 0.55.26 — 2026-08-26

- fix(agent): suppress Activity Dock refresh during backfill bursts and reconcile registry-known background tasks into dock rows
- feat(agent-pane): hover-to-peek now fires on every transcript node kind, 50ms delay
- feat(agentmux-mcp): DiscoverWindows tool + pid-based CaptureWindow targeting
- fix(agent-pane): real DOM-measurement-based composer strip zone balance
- fix(agent-pane): row-based composer strip layout so every rendered line has both a left and right occupant
- fix(agent-pane): composer strip zoom/gap unit mismatch and stale shed-slot measurement on resize
- fix(agent-pane): composer strip stuck multi-row — stats zone wrapper measured instead of its content
- fix(tab): eliminate tab-close flash — batch multi-object WS updates into one frame, emit parent-before-child on deletes
- feat(agent-pane): composer strip edge priority — interactive elements flush against row edges
- feat(agent-pane): element-level edge priority + conservative fit rounding in composer strip
- fix(agent-pane): composer strip stats eviction middle tier — no more 1-to-3-line jump
- fix(agent-pane): evicted composer strip stats float above the rows


## 0.55.25 — 2026-08-25

- feat(widgets): reorder default pinned widgets to Agent, Swarm, Armory, Sysinfo
- feat(armory): show ambient ~/.claude/CLAUDE.md as a second Global Memory read-only block
- fix(armory): rename ambient CLAUDE.md block, group External Claude Code files clearly
- fix(identity): block agent spawns/bindings from resolving to the ambient home dir
- fix(armory): tone down Global Memory explanations, shrink text
- fix(splash,agent-pane): darkened splash border + agent-pane tab-strip gap/centering
- fix(agent): scroll support for AskUserQuestion panel, keep buttons reachable
- fix(armory): hide Claude Code CLI branding in Accounts sign-in surfaces, keep Anthropic


## 0.55.24 — 2026-08-24

- fix(agent-pane): strip common indentation from mid-file tool previews
- fix(agent): gate the BrainSpinner on subagent backfill so the Activity Dock never flickers
- feat(armory): add AgentMux-controlled, highest-priority system tier to Global Memory
- feat(linux): recover from AppArmor's unprivileged-userns sandbox restriction
- fix(ci): move nightly release auto-tagging to gh-reporter (workflow_run trigger never fired)
- fix(agent-pane): render tool-preview tabs at 2 spaces instead of the inherited 4
- feat(agent-picker): on-demand Haiku activity summary fallback when no conversation snapshot exists
- feat(agent-view): pause AskUserQuestion auto-timeout on keyboard activity, not just mouse hover
- feat(agent,armory): write provider-specific startup instructions filenames (AGENTS.md, GEMINI.md, QWEN.md, ...) instead of always CLAUDE.md; surface the mapping in Global Memory
- feat(agent-picker): sort control, reordered fields, distinct account-failure text
- feat(toolchain): one-click install of git/Node/npm/Python via winget/brew/system package manager
- fix(tabs): remove the active-tab color line spanning the whole tab strip
- fix(armory,warden,settings): move the narrow-width responsive tab bar to the top of the pane; highlight ABF
- feat(armory): surface ~/.claude/CLAUDE.md (read-only) in Global Memory


## 0.55.23 — 2026-08-23

- fix(agent): surface a Reconnecting… status during stale-resume retry
- fix(agent-pane): stop the block-mount BrainSpinner overlay getting stuck visible forever


## 0.55.22 — 2026-08-23

- fix(muxspect): wire transcript_request jekt tier enforcement into the WAN delivery path (Phase C)
- feat(layout): cross-fade the remaining pane-mount hard cuts (Phase 3-4)
- fix(editor): align markdown preview scrollbar to the pane edge, matching source mode
- fix(agent): stop Activity Dock flashing stale shell rows on pane load
- feat(ci): nightly workflow auto-tags and publishes the latest pending version bump
- fix(agent-spawn): inject per-agent git commit identity, stop misattributing every agent's commits to whoever's real identity sits in the shared machine gitconfig
- fix(activity-dock): coalesce event-triggered refreshes to stop a pane-reopen request storm
- fix(editor): use a real native scrollbar for markdown preview, matching source exactly


## 0.55.21 — 2026-08-22

- feat(tabs): quick-fork keybinding, non-Claude fallback banner, and inherit-identity variant
- fix(statusbar): stop double-applying chrome zoom to status bar popovers
- fix(muxlog): srv logs honor AGENTMUX_LOG_DIR, fix channels/ glob depth mismatch
- fix(muxlog): prefer caller's own $AGENTMUX_CHANNEL over global freshest when resolving a log
- fix(editor): strip Windows' verbatim prefix so live-reload matching works
- fix(jekt): match plural forms of whole-word sensitive keywords
- feat(muxlog): ls gains a LIVE column via real TCP liveness probe of each instance's ipc-port
- docs(claude): PR title Agent@host prefix for shared-identity agents
- feat(settings): add drag-and-drop file-attach controls to Advanced section
- feat(muxspect): cross-instance find — which channel has this block_id/agent
- fix(tabs): move quick-fork from the window tab-strip into the per-agent pane, landing forks as a sibling pane tab
- feat(agent-config): protect a pre-existing project CLAUDE.md from being overwritten
- feat(settings): add agent watchdog threshold controls to Terminal section
- feat(muxspect): stamp every response with x-agentmux-srv-version, self-diagnosing stale-build 404s
- feat(muxlog): swarm -d/--dispatch <id> filters + prints a correlated match-count verdict
- feat(settings): add Recording/Input section — voice engine config, device picker, test-your-mic
- fix(voice): redact groqApiKey from renderer, fix engine-switch/test-cancel bugs
- fix(agent): stop 'Agent unresponsive' from firing during legitimate context compaction
- fix(agent): propagate resumed session_id to shared cross-channel registry
- fix(tabs): quick-fork always inherits identity, dropping the redundant second menu item
- fix(subagent-watcher): watch the identity-bound Claude config dir, not a stale spawn-time snapshot
- feat(fleet): FleetBroadcast reaches cross-channel/LAN/WAN targets, not just this instance
- feat(layout): generalize the tab-content reveal gate to leaf/pane scope, fixing flicker on +, Quick Fork, and Agent History
- feat(fleet): FleetBulkStop reaches cross-channel targets, not just this instance
- feat(muxspect): Phase B policy infrastructure + jekt tier enforcement for transcript_request


## 0.55.20 — 2026-08-22

- feat(mcp): add CaptureWindow tool for cross-instance/OS window screenshots
- feat(muxspect): cross-tier conversation visibility Phase A — host + cross-channel
- test(jekt): add regression tests for tier-classification keyword matching and marker rendering
- fix(srv): stop FsWatchPool's health sweep leaking a File+Semaphore handle pair per tick
- docs(retro): per-build-identity keychain re-prompt + retry-driven thread leak, two more keychain saga findings
- fix(agent): fork carries conversation history + flat lineage naming
- fix(agent-pane): refresh Activity Dock subagent rows on abandon so restarts don't show stale 'running' entries
- feat(tabs): quick-fork a tab into a new tab with full independent identity
- feat(srv): retention/GC for native memory version history
- feat(agent-pane): Tier 3 predictive countdown before auto-compact
- feat(browser-pane): add global bookmarks + icon Go button
- fix(agent-pane): New Agent heading + harness-only template card icons
- fix(agent-pane): modelit typo in the New Agent hint text
- feat(browser-pane): render real per-site favicons in the bookmarks menu
- feat(armory): rename Memories/Native Memory to Global/Personal Memory, reposition below Accounts


## 0.55.19 — 2026-08-21

- feat(agent-pane): live dispatch cards for Agent/Task/Workflow tool calls in the transcript
- fix(sound,ui): tool-call tone default to 0.25; widget-bar hover-then-click no longer closes menu
- fix(agent): recover the largest on-disk session before falling back to a blank conversation on a stale --resume
- fix(jekt): remove unsafe global-settings agent-id fallback, audit registration events
- feat(jekt): verify recipient identity before delivery
- feat(jekt): Stash Registration tab showing live jekt delivery status
- fix(agent): expand ~ in working_dir too when recovering a stale-resume session
- fix(build): raise Node heap limit for frontend production build
- fix(agent-pane): reuse fresh output.idx cache instead of rescanning full history on every pane open
- feat(muxspect): add `verify-sender` — registry-liveness lookup for a JEKT's claimed FROM


## 0.55.18 — 2026-08-20

- feat(dashboard): make db_background_tasks a real read source for the agent-pane and muxspect dock
- feat(fleet): multi-agent fleet control — select, broadcast, and bulk-act on many agents at once


## 0.55.17 — 2026-08-20

- fix(muxbus): let the browser sign-in flow be cancelled instead of hanging for 5 minutes
- feat(agent-api): add UIScreenshot/UIClick/UIQuery — agent-facing UI automation
- fix(security): close host_ipc.Register identity-spoofing race with a host-only shared secret
- feat(config): non-stable channels default to isolated per-channel settings.json
- fix(muxbus): collapse macOS/Linux keychain token storage from 12 entries to 1, stopping the multi-prompt Keychain access storm
- fix(srv): bump sysinfo to 0.35 to fix CreateToolhelp32Snapshot handle leak
- fix(sound): tool-call tones default to max volume; centralize scattered gain-default literals
- feat(settings): add missing waiting-for-input tone enable toggle + volume slider
- feat(settings): make the AskUserQuestion auto-answer timeout user-configurable
- feat(memory): version-controlled native memory history with fs-watch drift detection and Armory/Stash UI
- fix(swarm): robust dispatch attribution and formalized session lifecycle
- fix(identity): bound keychain reads/writes with a 15s timeout so an unanswered OS consent prompt fails fast instead of hanging indefinitely
- feat(background-tasks): wire db_background_tasks.pid into a real production path
- docs: retro synthesizing the macOS Keychain prompt saga and the self-heal chicken-and-egg gap it surfaced
- fix(agent): declared-background tasks survive a session restart, not just idle-timeout
- fix(armory): use block-tile app icon for AgentMux tile, shorten Cloud subtitle


## 0.55.16 — 2026-08-19

- fix(ci): nightly artifacts build delegates to reusable build-*.yml workflows
- fix(agent-pane): preserve cache-read/cache-creation token breakdown instead of collapsing it into input_tokens
- feat(agent-pane): add manual 'Compact now' trigger for Claude sessions


## 0.55.15 — 2026-08-18

- fix(agent-pane): stop the CLI's own tool_result echo from clobbering an answered AskUserQuestion's answerText
- feat(muxlog): add muxlog phases — merged turn-phase timeline for one agent pane
- fix(model-catalog): stop the automatic startup model-catalog refresh from prompting for the macOS Keychain password

## 0.55.14 — 2026-08-18

- fix(sysinfo): dynamic y-axis scaling, fix 3-metric layout, fix slow first paint
- feat(bundle): Bundle-level MCP Server and Skill references (composable model v2)
- fix(bundle): a bundle-referenced private skill/server no longer discards agent-level legacy config
- feat(agent-pane): pane title tracks the session's overall goal, not per-turn micro-steps
- fix(browser-pane): stop loading-brain flicker on repeated load-state flips
- fix(tabs): remove automatic tab color assignment
- fix(types): add missing armory:section/warden:section to MetaType
- feat(bundle): Bundle editor MCP Servers/Skills sections (composable model v2)
- feat(editor): word-wrap toggle, tighter gutter spacing, accent-colored line numbers, full-width tab strip border
- fix(identity): stop mislabeling macOS Keychain-backed Claude accounts as needs_reauth
- fix(editor): + button now always opens a new tab instead of re-activating an existing scratch tab

## 0.55.13 — 2026-08-17

- feat(agent-pane): answered questions render as user input; user-input surface inverted per theme
- fix(agent): eliminate Agent Picker loading flicker with a combined reveal gate
- fix(launcher): stop inherited MSYS stdio from breaking CEF host CREATE_SUSPENDED spawn
- fix(identity): agent-account links survive a version/channel switch — new permanently-global identity store
- feat(widgets): parent widgets with grouped submenus — Messengers
- fix(ui): distinct icon for Anthropic vendor badge, no longer identical to the Claude harness icon
- feat(reactive): expose POST /agentmux/reactive/ensure-signing-key for host-tier jekt signing tests
- fix(statusbar): popovers and tooltips paint over native browser-pane HWNDs
- fix(agent): remove agent-definitions Import/Export toolbar from the Agent Picker
- fix(reactive): don't evict cross-channel jekt registry entries whose owning process is still alive


## 0.55.12 — 2026-08-17

- docs: CI completion notifications spec (kept in the private cloud repo)
- fix(layout): shift-drag group resize no longer moves borders opposite the drag direction
- feat(agent): filter/search bar atop MyAgentsList — quickly narrow to an existing agent by name
- fix(agent): My Agents runtime badge matches composer-strip HOST/SANDBOX tag styling
- fix(agent-pane): hold the brain-spinner overlay until launch-flow's auth check resolves, not just history paint
- fix(layout): raise minimum pane size from 40px to 128px
- feat(jekt): TIER=sensitive no longer stops work for a cryptographically verified sender
- fix(agent): HOST/SANDBOX runtime tag reads as a small tag, not full-size text
- fix(cef): auto-fetch patched Windows CEF runtime when missing


## 0.55.11 — 2026-08-17

- fix(browser-pane): faster connection-timeout watchdog and human-readable load-error pages
- fix(agent): launch modal resolves provider through the bound bundle, not the driftable agent column
- fix(browser-pane): clicking inside a pane now dismisses open menus/popovers
- feat(browser-pane): unified context menu replaces Chromium's native right-click menu
- fix(drop): stop an unhandled file drop from navigating the whole window away
- fix(storage): correct stale db_agents migration-phase comments, pin the read-side split with a test
- docs: add agent identity/history fragmentation report and canonical persistence protocol spec
- fix(jekt): inject host/LAN signing keys on the normal launch path, not just agent.open
- fix(identity): keep conversation history global when credential isolation is on
- fix(history): ClaudeHistoryAdapter now scans per-channel isolated identity dirs too
- fix(identity): resolve provider through the bound bundle at the three backend clone-sites
- fix(identity): remove the post-creation model-vendor-base-url editor from AgentIdentityModal
- fix(agent): AgentPicker resolves provider through the bound bundle for install-check, prereq-probe, and add-account
- fix(agent): AgentInstallModal installs the bound bundle's provider, not a drifted agent.provider
- feat(history): fast agent_id-keyed Conversation History lookup
- fix(identity): bind-to-agent menu and Connect-Claude CTA resolve provider through the bound bundle
- feat(armory): opt-in bundle.export_for_agent_with_history action
- docs: add agent data scope-routing PR checklist
- fix(identity): exportagents resolves provider through the bound bundle, not a drifted agent.provider
- fix(deps): bump nanoid 3.3.16 -> 3.3.18 (GHSA, high severity DoS)
- fix(agent): pane tab-strip no longer overlaps the new-agent picker's top content
- feat(agent): harness-then-model creation flow — pick a model when creating from a template, explanatory copy for harness vs model
- fix(agent): create-from-template model picker reads through getProvider, not the raw static catalog
- docs: relay spec (kept in the private cloud repo)
- fix(agent): resolve harness+model picker through bound bundle, gate model picker on --model launch support

## 0.55.10 — 2026-08-16

- fix(bashwrap): exempt declared-background tasks from the idle-kill timeout
- feat(srv): durable Background Task Registry (db_background_tasks)
- fix(identity): layer-3 credential gate resolves provider through the bound bundle, not the driftable agent column
- fix(lan): stop mDNS re-resolutions with blank TXT records from clobbering known-good LAN peer metadata


## 0.55.9 — 2026-08-15

- feat(instance-panel): show a red pill when this instance has no valid muxbus session
- Stop the agent-pane shell drawer's Windows PSReadLine-resync thaw from visibly resizing the terminal canvas ~300ms after open
- style(composer-strip): HOST tag yellow instead of red
- feat(statusbar): always-visible red MuxBus chip when session is invalid
- fix(muxbus): make PKCE login single-flight — a new attempt supersedes the pending one
- feat(muxbus): cloud-relayed login callback — desktop no longer runs a loopback listener
- fix(jekt): narrow TIER=sensitive to real red flags only
- feat(armory): every agent gets its own dedicated, portable ABF bundle (mandatory per-agent binding, readonly harness/model, backfill, export/import)
- feat(jekt): per-agent Ed25519 signing for LAN-tier jekts


## 0.55.8 — 2026-08-14

- feat(window): restore last session's tabs/panes on relaunch
- fix(ci): retry create_no_window_flag_set + exclude Windows Defender scanning on CI
- fix(agent-view): stop transcript divider rules from crossing pill text
- feat(jekt): Ed25519 WAN signing for reagent's review notifications
- fix(lan): stop broadcasting the full-access auth_key to LAN peers
- fix(muxbus): treat a 403 (agent-binding rejection) the same as 401 in cloud_subscriber
- fix(jekt): correct reagent_key_id doc comment to match partial-signature-is-unsigned behavior
- fix(muxbus): don't reconnect the shared WAN session on a 403 binding-mismatch rejection
- feat(muxbus): verify reagent Ed25519 signatures on the HTTP /agentmux/reactive/inject path
- fix(muxbus): cool down a per-agent credential after a binding-mismatch 403, not just clear its token
- fix(bashwrap): stop leaking orphaned bash/PTY processes on a1 test retry timeout
- fix(window): close TOCTOU races in session-restore snapshot save/clear and restore activetabid/magnifiednodeid
- fix(agent-pane): stop truncating AskUserQuestion answers in tool summary row
- feat(jekt): relax TIER=sensitive for WAN jekts verified against reagent's Ed25519 signature
- fix(agent-pane): wire up SubmitTimeoutElapsed dispatch + visibility catch-up watchdog tick
- fix(agent-pane): composer strip stable width + deliberate edge-split tiers

## 0.55.7 — 2026-08-13

- fix(browser-pane): OAuth/GIS sign-in works in-pane again — no instance-exit, real child popup completes the login, external-protocol guard
- feat(browser-pane): wire Ctrl+L / Ctrl+R / Alt+Left / Alt+Right shortcuts (#1190)
- fix(cef): stop mDNS 0.0.0.0:5353 bind that triggers the Windows Firewall prompt on launch
- test(lan-discovery): mark mDNS wire-discovery test ignored — environment-fragile, not flaky
- feat(warden): rebuild as a 5-section rail matching Armory's UI pattern
- feat(warden): extend AuditLogEntry with outcome/reason for Supervisor decisions
- feat(warden): add auto_continue_enabled per-agent opt-in field for Supervisor
- feat(warden): add transcript-read route + GetAgentTranscript MCP tool
- feat(warden): add SupervisorNudge route + MCP tool + consecutive-nudge ceiling
- feat(warden): add Supervisor manager UI + fix nudge entitlement/ceiling gaps
- feat(agent): expose model vendor / custom endpoint UI + add Antigravity harness
- feat(armory): dynamic pane title reflects selected rail section (also warden, settings)
- feat(jekt): add host-tier per-agent HMAC signing for sender verification
- fix(menu): context-submenu wrong-strategy positioning + main window silent show() no-op
- fix(tabs): desaturate tab color picker, keep agent pane borders vivid
- feat(pane-tab-strip): frosted-glass trailing space, per-pane zoom binding, top scroll-clearance for short agent conversations

## 0.55.6 — 2026-08-11

- fix(agent-pane): progress bar renders above the tab strip, not overlapping the content region
- fix(agent-pane): tab strip floats over the conversation instead of reserving a row
- fix(agent): failed tool calls hold open; stop mass-collapsing on hidden pane
- feat(agent-pane): Agent History as a pane tab; composer draft preservation; scrolling link row
- fix(agent): require true position 0/end before composer history recall, not just visual first/last line
- fix(dev): stop go-task from shadowing task dev TITLE=... overrides
- fix(agent-pane): Agent History tab crash + missing styling
- fix(clipboard): code block copy silently wrote empty text to clipboard
- fix(agent-pane): flicker on tab switch — spinner fades before content paints


## 0.55.5 — 2026-08-11

- fix(agent): seed shell drawer's term:zoom before construct, eliminate open jerk
- fix(menu): submenu positioning flash + safe-triangle hover close timing
- feat(armory): agent-scoped bundle export/import carrying native memory
- feat(armory): retire preset.* RPC aliases
- feat(armory): rebrand Bundles/Preset wording to Armory Bundle Format (ABF)
- feat(armory): add structural ABF bundle validator + bundle.validate RPC
- feat(armory): wire the Validate button into the Armory bundle editor
- feat(armory): add contextual ABF tooltips to the bundle editor fields


## 0.55.4 — 2026-08-10

- feat(agent-pane): AskUserQuestion countdown hides on hover, resumes after 15s
- fix(agent-pane): ghost-text next-prompt suggestion restores when composer is cleared
- fix(agent-pane): dock row for a fast-finishing backgrounded Bash call no longer sticks running forever
- feat(muxspect): surface run_in_background on dock entries — closes the blind spot behind issue #2518
- fix(armory): rename ABF requirements.json provider key to credentialProvider
- feat(armory): provider-scoped bundle instructions (ABF v0.2 storage + export/import)


## 0.55.3 — 2026-08-10

- feat(agent-pane): session-scoped scrollback — clamp at fresh session boundary, demote 'Session continued' divider
- feat(agent): introduce model vendor as a concept distinct from harness
- feat(agent-pane): output.tsidx receive-time sidecar — replayed transcript nodes get real timestamps (hover peek works after restore)
- feat(agent-pane): Agent History view — read-only full-history reader with day separators; 'Earlier conversations' link row
- fix(agent-pane): address codex review on #2507/#2508 — stats reset at fresh boundary, tsidx archive lifecycle, exact stamp offsets
- test(persistent): add missing #2368 regression — held error line dropped on successful stale-resume retry
- fix(lan-discovery): registered instances were never actually announced on the wire


## 0.55.2 — 2026-08-10

- feat(agent): add Codex JSONL and resume support
- feat(agent-pane): Undo for Esc-cleared composer drafts — right-click menu + Ctrl/Cmd+Z
- fix(persistent): compare-and-clear cleanup, seq-keyed queue identity, generation-gated sid adoption (#2363/#2365/#2366)
- fix(persistent): retry batch flushes under a drain claim — queue is the ordering authority (#2367)
- feat(agent-pane): backgrounded Bash tasks get a live dock row until their task-notification lands


## 0.55.1 — 2026-08-09

- feat(agent): assign every agent a display color, backfill existing agents
- fix(dev): Vite watcher ignores never matched (34x handle reduction); cool down handle-anomaly warns
- fix(agent-pane): new-tab '+' keeps the existing conversation as a visible tab instead of replacing the pane
- feat(agent-pane): wire the attached-task status axis — 'Running in background' instead of stuck 'Working…'
- fix(agent-pane): expanded dock row shows the full command word-wrapped at the top
- fix(agent-pane): scrub ghost 'running' tool nodes at turn end (stuck dock rows)
- fix(agent-pane): Working shows instantly on send; drop redundant Running-in-background footer state


## 0.55.0 — 2026-08-09

- fix(statusbar): shorten the Disk pill's hover tooltip to match the other stat pills
- fix(backend): editor/media file watchers no longer misfire on a macOS remove
- fix(agent-pane): surface the spawn gate's actual refusal text instead of the bare 'Agent encountered an error'
- feat(diagnostics): mem_attribution logs unattributed commit gap + handle-count anomalies
- feat(armory): right-click an account row to bind it to an agent - Bind to Agent submenu with live binding overview


## 0.54.14 — 2026-08-09

- feat(statusbar): Disk readout explains its % in the tooltip; click opens a per-drive free-space popover
- fix(armory): accounts appear live everywhere - subscribe the shared account cache to identityaccounts:changed
- fix(app-api): window rename validates existence; naming routes return real status codes


## 0.54.13 — 2026-08-08

- feat(process-tracker): register ShellController/AcpController spawns with process_tracker::registry (Process Broker Phase B, shell+acp coverage)
- feat(agent-pane): AskUserQuestion auto-selects the recommended option after 30s
- fix(agent-pane): flush AskQuestion/disconnected-banner margins and remove scrollbar padding gap
- fix(ci): pin @emnapi/* devDependencies to fix npm ci EUSAGE on Linux
- docs: clarify PR agent_id tag is load-bearing only for the generic GitHub account
- fix(swarm): drop redundant agent-id tag on solo feeds, colorize ANSI in activity feed
- feat(memory): split low-memory banner into independent RAM and Page File signals
- feat(backend): add shared FsWatchPool filesystem-watcher framework
- fix(backend): migrate config_watcher_fs onto the shared FsWatchPool
- feat(context-menu): Swarm copy menu, agent-pane composer paste menu, and shared Cut/Copy/Paste fix for every in-pane text input missing it
- fix(backend): migrate editor and media file watchers onto the shared FsWatchPool
- feat(backend): durable, cross-channel native memory mirror
- fix(agent-pane): runtime dropup stays open on select for real, add close button
- chore: cleanup pass - remove dead Rust fields and frontend exports
- fix(identity): close two single-point-enforcement gaps — legacy identity_id sentinel FK-crash and blank identity_id bypassing the layer-3 auth gate
- fix(agent-pane): open the Shell drawer below the composer text input
- fix(agent-pane): tool preview scrollbar sits flush at the panel edge
- fix(build): fail production builds when VITE_MUXBUS_CLIENT_ID resolves empty
- fix(agent-stream): don't end the turn on mid-turn narration text (stop_reason gate)
- fix(agent-stream): flush the turn's tail before TurnEnd so panes don't stick on Working


## 0.54.12 — 2026-08-07

- feat(agent): wire in-app OAuth login into credential-loss relogin, retiring AuthUrlBox
- docs: document task package MCP Shell invocation + retro
- fix(context-meter): seed Claude Sonnet 5 context window at 1M (no beta gate)
- fix(login): make tier-1 PTY capture actually work end-to-end
- fix(agent-pane): remove meaningless Resumed/Ready transcript notifications
- fix(swarm): stop rendering a phantom "Agent" row for a block that doesn't exist
- fix(agent-pane): continuous Working row background through the scrollbar gutter
- feat(swarm): auto-retire a finished row after a 60s countdown
- fix(login): widen the login PTY so the OAuth URL never hard-wraps, and restyle the in-app login card


## 0.54.11 — 2026-08-06

- fix(migrations): stop trusting marker existence as proof of effect
- fix(agent-pane): composer strip centers at wide widths, pairs HOST/SANDBOX with Shell
- feat(launcher): detect srv hang-while-alive and force a recycle (#942)
- fix(agent-pane): remove the model selector's misleading trailing caret
- feat(auth): in-app Claude OAuth login — core session, catalog revival, and launch surface
- feat(auth): revive in-app relogin on credential loss + fix spawn-gate stuck-pane classification
- feat(armory): connect/re-login Claude OAuth accounts from Armory and Agent Stash
- docs(auth): sweep stale 'dead end' claims after reviving in-app Claude OAuth login
- fix(ambient): ghost-text suggestions read as direct instructions, not chat filler
- fix(dev): default dev-agent.cmd window title to agent identity
- feat(cron): AgentMux/native scheduling tool disambiguation + expiry bound
- fix(identity): tolerate a malformed secret_ref row instead of hiding every account
- fix(agent-pane): remove the 'Picked up more work' synthetic system notification
- fix(agent): surface 429/overloaded failures from the persistent controller for retry
- fix(agent-pane): decouple Working state from window focus
- fix(login): resolve npm .cmd shims before spawning under a PTY on Windows
- fix(accounts): unify ClaudeLoginPanel onto the canonical Modal, fix Stash nesting
- fix(build): exclude target/ from the Vite dev-server watcher
- feat(agent-pane): surface --resume outcome as an explicit transcript event
- fix(agent-api): resolve App-API self-lookup by the agent's routing slug, not its display-cased name
- fix(editor): markdown preview blank on first MCP/tree open
- feat(identity): non-stable channels (task dev, task package) now default to isolated Armory accounts
- feat(muxspect): diagnose and clear stuck Activity Dock entries (dock, dock clear)


## 0.54.10 — 2026-08-03

- feat(muxspect): surface last persisted spawn/execution error in list/describe
- fix(bashwrap): persist shell cwd across one-shot exec invocations
- feat(agent-pane): hover-to-peek on tool calls and thinking clumps
- fix(agent-pane): composer strip always left-justified, wraps up to 3 lines
- fix(wrr): bound quit-watchdog retries when reducer shows a live, non-draining window
- fix(muxbus): split token keychain entry to fit Windows Credential Manager's 2560-byte cap
- feat(mcp): add OpenMedia tool for opening the Media pane
- fix(identity): add copy button and wrap/scroll long AgentMux Cloud connect errors
- fix(agent): agent-pane + button opens starting-view picker instead of the fork/launch modal
- feat(layout): Shift+drag a splitter resizes every sibling pane along that row/column together
- fix(editor): remove dead editor:source_hidden meta
- feat(editor): reuse an already-open Editor pane for new OpenEditor calls
- chore: remove dead code (Rust + frontend) and archive/dedupe stale docs
- fix(security): bump fast-uri/undici/brace-expansion/postcss for known CVEs


## 0.54.9 — 2026-08-02

- fix(frontend): consolidate 7 duplicated token-count formatters, add k/m/b rollover
- fix(frontend): consolidate 5 duplicated elapsed-time formatters, fix negative-duration gap
- fix(frontend): consolidate string-truncation formatters, remove dead code
- fix(frontend): consolidate 12 duplicated sleep-promise expressions into a shared helper


## 0.54.8 — 2026-08-02

- feat(muxbus): same-host cross-channel reactive delivery (Tier 2b, issue #1916)
- docs(specs): archive 2 superseded specs (DOC-008, DOC-009)
- feat(srv): enforce cross-process session lease on host-mode agent turns
- fix(agent): transparently retry a stale --resume session id on a persistent controller's first message
- fix(agent): backfill cross-channel agent definitions before instance create, filter legacy identity sentinels
- fix(agent-pane): pin scroll from content ResizeObserver, not an itemized signal whitelist
- fix(agent-stream): require real explanation text before ending a persistent-mode turn
- fix(agent): suppress the visible error bubble a stale --resume retry leaves behind
- fix(agent-composer): two-line responsive layout for narrow panes
- refactor(agent): replace ad-hoc resume-retry fields with an explicit event-driven state machine
- fix(agent-auth): mount-time auth check resolves the linked account's own dir, not the generic default
- feat(agent): detect and surface context compaction in real time
- feat(armory): ABF single-file (.abf zip) format + importer (Phase 2)
- feat(muxspect): new live process/turn-state introspection tool, Phase 1 (current-instance only)
- feat(armory): ABF import UI (Phase 3) -- selective import + collision handling


## 0.54.7 — 2026-07-29

- feat(telemetry): [wave-turn] diagnostic logging for the turn-phase state machine + watchdog reasoning
- feat(armory): add Agent Skills (SKILL.md) format for skills, ABF Phase 0
- feat(agent): guarantee pane close/reopen resumes the real conversation, or discloses it couldn't
- fix(armory): align ArmorySection ids with their labels (memory/bundles, not brain/memories)
- feat(armory): add bundle.export RPC — ABF Phase 1 exporter
- feat(agent): harden Working-state and scroll-follow against 4 recurring desync bugs
- fix(agent): harden My Agents against single-source failures, distinguish error from empty
- fix(stash): MCP Servers and Skills tabs no longer fail unauthorized; reactive read+bind view over the Armory catalog
- fix(agent): keep My Agents loading state visible during a retry, don't flash empty
- feat(agent): collapse mid-line spinner/progress redraws in tool preview + bashwrap
- fix(agent): let an AskUserQuestion answer survive a pane reopen or process respawn
- fix(floating-pane): restore resize hit-target from 4px to 8px
- feat(agent): surface a Restart action when an agent process goes unresponsive
- fix(auth): fast-fail sends from a pane already known-unauthenticated
- fix(deps): pin brace-expansion to patch the DoS advisory (SEC-005)
- fix(agent): remove legacy standalone subagent pane, never show raw slugs in the agent pane
- feat(muxbus): per-agent M2M credential fetch/cache, wired into cloud_subscriber's reactive requests
- fix(build): wire up Windows codec-enabled CEF default-location auto-pickup + advisory warning
- fix(muxbus): set MUXBUS_AGENT_ID directly at spawn time (ARCH-002)
- fix(agent-pane): keep scrollbar visible above working-row/dock overlays and harden scroll-follow against programmatic-scroll races
- feat(srv): cross-process session-ownership lease foundation (registry::LeaseStore)


## 0.54.6 — 2026-07-27

- feat(macos): tab redock via CGEventTap — cross-window tab drag now merges directly with a live insertion indicator, matching Windows
- feat(media): add Media pane widget with live directory-watch updates
- fix(auth): notify before an automatic relogin, and on resume vs fresh start, per LaunchAuthState
- fix(diag): restore WER crash-dump registration for agentmux-srv, correcting a stale binary filename
- feat(agent): promote long-running Bash tool calls (sleep, dev servers, builds) to the activity dock after 30s, freeing the Working banner to go calm
- rename the per-agent 'Agent setup' modal to Stash (backpack icon), distinguishing it from the global Armory pane
- fix(armory): render Skill content as Markdown and fix the broken catalog Bind-to-agent action
- fix(agent): pane modals close on backdrop click when they carry no in-flight form state
- fix(warden): decouple container-query context from the scrolling pane; send auth on LAN fetch
- fix(armory): MCP Servers Bind-to-agent had the same check_s1 auth gap as Skills — fixed identically
- feat(cef): Windows codec-enabled CEF build support (proprietary codecs)
- fix(auth): remove mount-time auto-login trigger, fix login persistence and turn-state races
- feat(dev): opt-in isolated auth store for destructive Armory testing (AGENTMUX_ISOLATED_AUTH=1)
- fix(auth): gate relogin() opened-tier success on persist result, restore Log-in button on failure
- fix(window): first window titles consistently as 'Window 1' instead of sometimes leaking the unrenamed bootstrap workspace name
- fix(auth): forceControllerRefresh seeds termsize and reports controller status like Phase 3
- fix(auth): stop isolated boot from rewriting the global registry, fix flaky test lock, distinguish confirmed vs unconfirmed auth
- fix(auth): gate /login's opened-tier success on persistAndLinkAccount's return, matching relogin()


## 0.54.5 — 2026-07-26

- fix(tabs): hide the single tab pill until a 2nd tab exists, transparent strip background
- fix(term): give .view-term an opaque background so the tab-strip row doesn't show the block frame's translucent tint
- fix(term): drop await on init resync to stop N-pane spawn serialization (#121)
- feat(agent): fix silent auto-scroll drops, extend message-list scrollbar past Working row, replace Host row with a compact tag
- fix(agent): auto-clear error activity-dock rows after 15s, add landing/departure flash
- feat(cef): add dev-only GPU memory trace commands for #2218 diagnostics
- fix(agent): fix invalid Sass compound-selector syntax in RuntimeBadge, blocking dev server
- fix(identity): oauth_config_dir secret_ref variant mismatched its own derived serde rename, breaking My Agents for every real account
- feat(armory): add TouchDesigner to the MCP preload catalog
- fix(auth): skip doomed headless URL-capture wait for Claude login, surface phase status + cancel
- fix(window): restore exact secondary-window geometry after a full app restart


## 0.54.4 — 2026-07-23

- fix: batch of small triaged issue fixes (#1397, #780, #859, #2155)
- fix(auth): open_login_terminal no longer nulls stdin on Windows, restoring browser-open
- feat(process-broker): unify agent process/status tracking behind one broker (Phase A)
- docs(reports): large-file modularization scan across Rust backend, CEF/launcher host, and frontend
- refactor(broker): reducer-based state machine for credential refresh coordination
- fix(launcher): macOS splash rows now animate instead of snapping to their final value
- feat(agent): drop the shell's activity-log panel, write output into the terminal instead
- fix(term): terminal scrollback now survives reconnect (all view:term panes)
- refactor: implement Tier 1 modularization items (state.rs, service handlers, reducer tests, TileLayout dedup, global.ts, providers, modal.tsx)
- feat(tabs): shrink-to-fit pane tab strip sizing + double-click rename for agent fork and terminal tabs
- refactor: implement Tier 2 modularization items (12 large files across Rust backend, CEF/launcher host, and frontend)
- fix(agent): Accounts tab in Agent setup wrote to a dead column
- fix(subagent-watcher): scope live fs events to the owning block and tear down watchers on block delete
- refactor: implement Tier 3 modularization items (main.rs bootstrap, lib.rs macOS compat, identity/resolver.rs, useAgentStream.ts)


## 0.54.3 — 2026-07-22

- fix(identity): restore resolve_provider_alias deleted by #2267's dead-code sweep
- fix(deps): raise ws/vite/vitest version floors to patched minimums
- feat(lan-discovery): UDP broadcast probe fallback for filtered mDNS
- feat(layout): block-stack mechanism for in-pane tabs (Phase 2)
- feat(agent): fork tab strip -- read-only switch between related forks (Phase 3)
- fix(auth): single-point login enforcement — every oauth-class agent requires a real bound Armory account
- feat(armory): Ctrl+Wheel zoom, reusing the per-block term:zoom pipeline
- feat(agent): select an Armory Bundle as an agent's Startup Instructions
- feat(agent): vault icon on the Agent-setup button, responsive tabs in the per-agent armory modal
- feat(agent): fork creation action -- + on the fork tab strip (Phase 4)
- feat(swarm): show cron jobs as a per-agent row bucket
- fix(agents): stop dropping working_directory in agent consolidation migration and surface Claude API errors/tool-results correctly in the translator
- fix(agent-config): expand AGENT_SLUG/WORKING_DIR template vars, delete dead build_config_files_with_bus
- fix(clipboard): route Editor/Toolchain panes through the CEF-safe clipboard wrapper
- fix(identity): remove non-functional Assigned agents field from AccountForm
- feat(browser-pane): individual Ctrl+Wheel zoom per pane via CSS injection
- feat(auth): credential broker skeleton — single-flight-guarded proactive refresh, MuxBus tokens moved to OS keychain
- feat(term): in-pane tabs for terminal panes (Phase 5)
- fix(auth): New Agent modal Connect button — real terminal fallback for requiresLoginTty providers
- fix(identity): gemini/copilot now get real OAuth isolation-dir + spawn-gate treatment, closing a frontend/backend drift gap
- docs(auth): Phase D device-flow shim spike — not viable for Claude or Codex, decision recorded
- fix(auth): runProviderLogin cancels abandoned tier-1 login child, dedupes tier2/3 account minting; open_login_terminal fixes on macOS/Linux
- fix(auth): muxbus_load no longer collapses a real keychain failure into 'no credentials'
- fix(auth): non-Claude oauth providers were permanently unable to log in via terminal fallback
- fix(auth): loginViaTerminal consolidated onto runProviderLogin — was a sibling duplicate of the tier-2/3 P0 bug just fixed
- docs: correct stale ambient-creds claim in PLAN_LOGIN_SINGLE_PATH_CONSOLIDATION — was reverted, doc never updated
- fix(auth): Retry Login reported failure right after a successful login, and orphaned an account on every retry
- fix(auth): retry account persist once after a successful seed instead of confusingly falling through to a terminal prompt
- fix(auth): muxbus.login no longer reports success on a keychain save failure; corrupted token blob surfaces as an error, not a logout
- fix(agent): remove the dead 'Use global CLI login' toggle — the spawn gate stopped honoring it, but the UI kept promising it works
- fix(agent): fork tab strip no longer leaks unrelated agents cloned from the same template
- fix(auth): tier-1 login success never bound an account for any oauth-class provider whose CLI actually prints a URL
- chore(cleanup): delete ~20 confirmed-dead Rust items (zero-caller functions, vestigial fields, superseded helpers)
- chore(cleanup): delete dead agent-def directory, FilterControls/NewAgentCard, dead IdentityView export, legacy scss/icon field/detectAgentFromPath
- docs(identity): fix stale claude/codex/openclaw comment in per-account isolation-dir gate
- docs(auth): fix Phase D report — section numbering gap and unevaluated Gemini device-flow scope
- fix(auth): address reagent P1 review on #2260 — relogin() and /login left tier-1 'opened' logins unpersisted
- docs(identity): fix 4th stale claude/codex/openclaw comment in resolver test
- fix(auth): sweep orphaned account dirs from abandoned/failed logins
- docs(auth): fix stale §10 cross-reference and provider count in Phase D report intro
- fix(agent): distinguish user Cancel from any other exit from waiting in PreLaunchAuthPanel's tier-3 poll
- fix(auth): muxbus_save rolls back the keychain write if the paired SQL write fails
- fix(auth): muxbus_save rollback no longer deletes a real credential it just couldn't read
- fix(auth): serialize muxbus_save against concurrent callers, make is_fresh side-effect-free
- fix(agent): guard PreLaunchAuthPanel's requiresLoginTty Reconnect against double-click and misleading timeout-after-cancel
- fix(agent): ConnectClicked now honored from ready — fixes the Reconnect flow never showing success or failure
- fix(auth): route every blocking muxbus keychain call through spawn_blocking
- fix(auth): muxbus_load's lazy-migration write is now covered by muxbus_save_lock too
- fix(auth): muxbus_clear now serializes against muxbus_save too
- fix(agent): requiresLoginTty login outcome is now discarded if the user moved on before it resolved


## 0.54.2 — 2026-07-20

- feat(scripts): resolve per-agent GitHub PAT via gh-agent.sh instead of shared gh session
- docs: add Armory architecture reference doc, fix stale Identities tab note
- fix(agent): Session Context assigned-accounts reads db_agent_identity_links, not the stale AgentDefinition.accounts blob
- feat(agent): word-wrapped command tooltip on tool-call hover
- docs: correct memory_id consumption claim and IdentityAccount field list in Armory architecture doc
- fix(agent): only refresh Haiku ghost-text summaries on genuine turn completion
- fix(swarm): separate row collapse-toggle from focus, default collapsed
- feat(lan): show QR code for mobile pairing when LAN discovery is enabled
- feat(launcher): macOS splash — add an "other" row closing the total-vs-items gap
- feat(editor): extract shared PaneTabStrip component, add + new-tab button
- feat(swarm): show active background shells as a per-agent row bucket


## 0.54.1 — 2026-07-20

- fix(agent): Login Again always forces fresh OAuth, opens the system browser (which already has the user's session) instead of an in-app pane
- fix(srv): clear a stale --resume session id when Claude Code reports it unreachable, instead of retrying it forever
- fix(swarm): group solo dispatches by slug when display_name unresolved
- fix(docs): Trust Center to Armory terminology sweep + jekt armory keyword
- feat(srv): eager per-dispatch Haiku naming for Agent-tool/Workflow-tool calls
- feat(swarm): two-bucket Agent Tool / Workflow row model with eager dispatch naming (Phase B, frontend)
- fix(srv): prune a closed block's subagents/dispatches, fixing Swarm-pane ghost rows
- feat(srv): reconcile stale subagents live on turn-end, not just pane reopen
- feat(swarm): Retire action to dismiss a terminal-status Swarm pane row


## 0.54.0 — 2026-07-18

- feat(editor): live-reload editor/preview panes on external file changes
- style(agent): give tool-call previews a real, theme-aware background shade
- fix(muxbus): cloud subscriber's WebSocket handshake never actually connects
- fix(cef): ratio-aware memory-pressure thresholds (was absolute-MB)
- fix(cef,srv): cascade-aware browser-pane teardown on tab/workspace delete
- feat(cef): evict idle pane-pool window + tighten window-pool demote cap under memory pressure


## 0.53.7 — 2026-07-18

- revert(cef): New Window color-flash fix (#2163) — introduced pool-promote failure on Windows
- fix(armory): eliminate split-screen list+detail layouts, single pane at every width
- fix(win): suppress console-window flashes from CLI probe spawns (make_cli_cmd + where + auth-poll)
- fix(theme): set color-scheme so native select popups aren't white-on-white
- fix(win): suppress console flashes from launcher splash / git-branch / taskkill / migrate spawns
- fix(win): suppress console flashes from srv mcp-probe / whisper / browser-open spawns
- fix(layout): stop balanceNode from flipping a dissolved column's own direction
- fix(tabs): commit-on-release tab tear-off + loosen reorder threshold + kill drag circle-slash (Windows)
- fix(ui): unify nested scroll areas in Accounts and the agent picker into one continuous list
- fix(cef): recover host bridge on reload for floating-pane/pool windows (#52)
- fix(layout): minimize is a locked state — reject/snap-back resize and structural ops on minimized panes
- feat(swarm): collapsible top-level agent rows in the swarm tree
- feat(layout): layout doctor invariant diagnostics + last-expanded-pane minimize guard
- fix(agent): reconcile TurnPhase down to Idle when the backend reports the turn ended (unsticks Working/Queued)
- fix(cef): closing the last window ("main") never notified srv, leaking its rows forever
- feat(launcher): teardown backstop Phase 2 — armed J0 teardown for a wedged host
- feat(launcher): Pillar 1 Step 6 — collapse saga durability to an in-memory registry
- fix(auth): surface silent login-recovery failures instead of dead-ending
- fix(cef): login CLI no longer crashes on libcef interposed close() (FD ownership violation)
- feat(diags): login/logout credential-state snapshots + post-logout removal verify (muxlog auth)
- fix(auth): self-heal stale isolated credential from a valid global login
- fix(ui): ProviderLogo gradient-icon id collision made icons render blank when mounted twice
- feat(layout): minimize is a display mode — derived geometry, slip/dissolve machinery deleted
- fix(menu): route pane context-menu submenus through the paintable-area framework — "Replace With..."/"Pane Color" no longer cut off at the window edge; menus taller than the free space now scroll internally
- fix(cef): macOS build broken by openpty winsize mutability (#2193 regression)
- feat(launcher): unix teardown-backstop parity (issue #2188 Part 2)
- fix(dock): collapse subagents spawned by one Agent tool call into a single dock row instead of one per subagent
- fix(srv): cap cold-backfill subagent replay to the 200 most-recent files — an unbounded full-history replay on every pane reopen/srv restart was a live contributor to a launcher-killing crash loop
- fix(launcher): wire the existing commit-aware OOM retry into srv exits, not just CEF-host exits — a srv crash-loop under system OOM previously burned the fast restart budget and killed the whole launcher instead of waiting out the transient pressure
- feat(srv): log periodic + urgent-on-pressure commit (pagefile) attribution — buckets every process into AgentMux's own family, pane process trees (Claude CLI etc.), and other apps, so a future OOM crash leaves a forensic trail of who was consuming commit
- feat(swarm): AgentDispatch/SubAgent two-level schema — one row per Agent-tool-or-Workflow-tool call in the Swarm pane, with a concatenated live activity feed for large workflow dispatches instead of one row per member
- fix(launcher): teardown backstop — SIGTERM srv before SIGKILL so agent shells get cleaned up
- fix(agent): clear stale 'Retry Login' bar once the controller proves itself healthy
- feat(layout): restore minimize slip-docking + fix insert-into-minimized-leaf corruption
- fix(term): remove stale WebKitGTK/Tauri WebGL workaround on Linux


## 0.53.6 — 2026-07-15

- fix(providers): consolidate Claude CLI pin to 2.1.198 across all four registries + drift-guard test
- feat(diags): muxlog auth subcommand + logout-path auth logging
- fix(bashwrap): disable git pager and kill idle-hung children instead of leaking the wrapper process
- fix(accounts): OAuth accounts crashed the Accounts detail modal (unmapped oauth_config_dir SecretRef)
- fix(identity): cascade links/bindings + remove OAuth token dir on account delete
- feat(identity): disclose affected agents on account delete (pane chip + armory notice)
- feat(identity): fail spawn on missing oauth account, explicit per-agent global-login opt-in
- feat(settings): fill out Window & Panes, Sounds, and Advanced sections
- fix(cef): reduce New Window startup color flash on Windows


## 0.53.5 — 2026-07-14

- feat(srv): swarm/subagent lifecycle diagnostics (muxlog swarm)
- fix(srv): move starter Skills seeding into migrations to stop resurrecting deleted skills
- fix(swarm): disambiguate subagent row labels when slug is shared across a batch
- fix(tabbar): tab reorder drag never initiates — nested draggable=false blocked pragmatic-dnd
- fix(browser-pane): clip the pane-wrapper HWND too so overlay menus over panes accept hover/click on Windows
- feat(mcp): seed a curated set of credential-free MCP servers into the Armory catalog
- fix(linux): gate startup window-show/splash-dismiss on real first paint, not load-complete


## 0.53.4 — 2026-07-13

- fix(pane): hole-punch mask click-through — CALayer masking doesn't affect AppKit hit testing
- fix(tabs): active-tab color line spans the full tab strip, not just from the selected tab
- fix(theme): body background used a hardcoded dark literal instead of --main-bg-color, so light themes never fully reached the window chrome
- feat(armory): fold Identities tab into agent-pane Identity, rename Memory to Memories, reorder Armory rail
- feat(srv): seed a starter Skills catalog on fresh install
- fix(theme): darken primary text color across all 4 light themes for readability


## 0.53.3 — 2026-07-13

- fix(pane): flyout menus over browser panes on macOS — deterministic occlusion, click routing, and freeze-frame instead of black-out
- fix(tabbar): invert strobe at 500ms, remove reduced-motion respect app-wide, source pane no longer lingers after cross-tab move
- feat(theme): add a light theme + fix phantom tokens, context menu, and pane title bar theming
- fix(layout): drag stabilization — registry owner-check, prune de-fang, persistence Phase A
- feat(sysinfo): track pagefile-volume free disk + warn when a system-managed page file can't grow
- fix(ui): pane minimize icon uses horizontal-bar convention, Armory action uses vault icon
- fix(agent): remove noisy blue focus outline on conversation rows
- fix(window): bind label->HWND at Views creation time, close reproject drag cross-wire
- fix(launcher): rotate/cap agentmux-launcher.log, demote 5 high-volume INFO log sites to debug
- fix(launcher): detect and log other running AgentMux versions on startup
- fix(srv): extend commit-aware admission gate to the interactive agent pane spawn path
- fix(editor): file-tree rename/create/delete silently failed outside $HOME
- fix(storage): rename db_identity_accounts -> db_accounts, db_memory_bundles -> db_bundles (Armory Phase 4a)
- feat(swarm): group loose subagents sharing the same generated name
- fix(agent): disable native spellcheck on the conversation composer
- feat(editor): file-tree Open to the Side / Open in New Tab
- fix(agent-pane): stop O(n) rebuilds on scroll and streamed chunks in agent-pane conversation rendering
- fix(tabs): active-tab color line stops at the tab strip, not the window edge
- feat(theme): light theme reaches header/status-bar chrome + add Catppuccin Latte, Solarized Light, Gruvbox Light
- feat(srv): subagent Abandoned status + reopen-time liveness reconciliation
- chore(agent-pane): add scroll/stream dispatch bench suite and perf-probe dispatch timing (task #40)
- feat(identity): Armory Phase 4b/4c — retire Identity bundle layer, drop db_identity_bundles/db_identity_bindings
- fix(swarm): debounce subagent list refresh instead of batching backend broadcasts
- feat(swarm): three-way subagent status (active/completed/abandoned) with interrupted chip and client-side downgrade guard
- fix(tabs): snap tab-separator slot width to device pixel under fractional zoom

## 0.53.2 — 2026-07-11

- fix(tabbar): cross-tab drag stability (stuck-overlay cleanup, ghost/landing clamp, geometry refresh) + hover strobe
- fix(instance-panel): floating panes focus on click + inline opacity controls
- feat(pool): adopt foreign window-{uuid} labels into the warm pool on close (renderer reuse instead of park-and-blank)
- fix(browser): show the loading brain instead of a blank pane while a page loads
- feat(launcher): observe-only UI-thread liveness probe (teardown backstop Phase 1)
- feat(launcher): srv supervision via host recycle — an srv crash no longer kills the session


## 0.53.1 — 2026-07-11

- fix(tabbar): pane drag-to-tab reworked as spring-loaded tabs (real drop targets, switch-on-dwell, in-layout ghost)
- refactor(lifecycle): quit arming bit, ReconcileQuit poke, drain-executor extraction (Pillar 2 sanitize-then-decide Phase 0)
- refactor(lifecycle): orphan_reconcile becomes sanitize-then-decide — drain verdict moves to reconcile_quit
- fix(lifecycle): consume the drain verdict at every count-lowering dispatch site (Pillar 2 Phase 2)
- refactor(lifecycle): WRR quit demoted to Draining-gated Stage-2 executor (Pillar 2 Phase 3)
- fix(window): close_window_by_label routes window-* closes through CloseWindowTask so srv window rows are cleaned up
- fix(frontend): register backend window id right after CreateWindow, closing the early-close srv-row orphan race
- fix(window): route OS-level WM_CLOSE (Alt+F4/taskbar) on secondary windows through CloseWindowTask
- feat(tabbar): drag a tab onto another window's header to remount it there
- feat(srv): persist host window label as a meta crumb + crumb-based cleanup fallback
- test(srv): RAII + Job Object guards for integration-test srv spawns (no more leaked children on test failure)


## 0.53.0 — 2026-07-10

- fix(agent): resume the real session on pane reopen and hydrate stats bar from history
- fix(tabbar): pane drag over tab bar no longer mis-fires as a tear-off, adds tab-hover highlight
- feat(tabbar): drag a pane onto a different tab, with a live schematic preview and ghost placement
- chore(identity): delete dead IdentityManager bundle-CRUD UI
- feat(jekt): incoming jekts visible on persistent agents + outgoing sender echo (§3.2)


## 0.52.4 — 2026-07-10

- fix(identity): App API link-table ops resolve the S1 slug to the definition id; failed upsert no longer orphans the account row
- fix(agent): Enter submits AskUserQuestion answers; composer strip layout + mic centering + curated model defaults
- feat(armory): Identities tab becomes a read-only per-agent view
- feat(agent): activity dock surfaces subagents (Phase 2 of the pinned dock spec)
- feat(identity): backend primitive for bundle-free OAuth account creation
- feat(armory): MCP Servers catalog picker, piloted on Ableton Live
- feat(identity): launch modal + create-from-template pick accounts directly, no bundle
- fix(titlebar): move Icon Only under New Tab, rename to Show Icons Only
- fix(window): hamburger icon precisely centered in the title bar (derived offset, not a hardcoded nudge)


## 0.52.3 — 2026-07-09

- chore(build): guard stable-channel packaging — clean tree + merged release commit required


## 0.52.2 — 2026-07-09

- feat(agent): consolidate Mode/Model/Effort drop-up pills into a single Runtime panel
- feat(agent): Working-indicator type-out + oscillating shimmer; mic moved from pane header to composer
- fix(srv): CloseWindow prunes the store when the reducer never knew the window (#2051)
- fix(build): restore CI-green package-lock — release resync dropped peer entries (react) and broke npm ci


## 0.52.1 — 2026-07-09

- fix(window): end the startup window storm — single-run initApp, reproject GCs never-registered rows


## 0.52.0 — 2026-07-09

- feat(jekt): render [JEKT:...] markers as JektBubble in the agent pane
- fix(identity): resolver reads direct account links only, drops bundle-binding fallback (#1624 PR-B)
- fix(bashwrap): suppress orphaned console window on PTY-fallback pipe path
- fix(cef): isolated window contexts are in-memory by design — ends the 'Cannot create profile' error logged on every launch since v0.33.x


## 0.51.2 — 2026-07-08

- feat(mcp): probe App API + mcp-capabilities.ts — MCP server health check (SPEC_MCP_INTEGRATION_PARITY_ABLETON_PILOT_2026_07_08)
- feat(host): SPEC_PILLAR1_STEP4 Phase 4/5 - restoring-session overlay + crash-reproject E2E test
- fix(layout): delete_block now notifies frontends of the layout prune, closing a stale-tree resurrection race
- feat(armory): tooltips on collapsed rail nav items
- fix(tabs): workspace tabs rest at Chrome's standard 232px width instead of collapsing to short-label content width
- feat(tabs): random color for new tabs; min window width 380px on Windows
- feat(layout): reducer self-heals dangling block references on every layout write (WRR-style)
- fix(ambient): sanitize Haiku summaries against leaked markdown fences
- fix(host): WRR last-window quit no longer fires while live windows remain — quit gate now requires reducer agreement, parking closes feed the reducer, 3s desync watchdog (SPEC_WRR_QUIT_FALSE_POSITIVE_2026_07_08)
- fix(host): park-and-blank non-demotable window closes — closed windows no longer keep the full workspace running invisibly (~90MB commit each) (SPEC_PARK_AND_BLANK_CLOSE_2026_07_09)


## 0.51.1 — 2026-07-08

- fix(swarm): key subagent completion off the result-event discriminant, not derived text
- fix(ambient): cap concurrent Haiku spawns across the two pull RPCs
- feat(host): SPEC_PILLAR1_STEP3 Phase 1 -- SetWindowTopology RPC for window kind + parent linkage
- fix(agent): reconcile TurnPhase from backend truth at pane mount
- feat(subagent): brain-spinner loading overlay + targeted info lookup
- feat(host): SPEC_PILLAR1_STEP3 Phase 2 -- wire SetWindowTopology into window creation
- fix(subagent): stop the register-time historical-scan flood and the config-dir-missing race
- feat(term): terminal picks up the app theme by default
- fix(browser-pane): macOS click on pane body now selects the pane (Linux still open)
- fix(window): nudge macOS hamburger button 2px up for optical alignment
- feat(host): SPEC_PILLAR1_STEP4 Phase 1 -- request the launcher's live window snapshot on connect
- docs(build): fix stale React/Vite references, app is SolidJS
- fix(host): fix Pillar 1 Step 4 Phase 2 crash-reproject silently dropping recreated windows
- fix(window): nudge macOS hamburger button 3px up for optical alignment
- feat(host): SPEC_PILLAR1_STEP4 Phase 3 - slow-path srv reproject fallback
- Group swarm subagents by workflow into a collapsible unit with active/retired status
- feat(swarm): inline-expand subagent rows with Haiku-generated names, no timestamps
- docs(messaging): status snapshot + implementation-ready specs for Telegram/Slack/WhatsApp/Teams bridges
- feat(messaging): Telegram bridge — long-polling receive + send
- feat(armory): used-by-N-agents count, catalog-side bind, and agent<->catalog deep-linking (#1960)
- fix(armory): rename 'Brain' tab label to 'Memory' per the composable-model naming decision
- feat(messaging): Slack bridge — Socket Mode receive + Web API send
- feat(messaging): WhatsApp bridge — Cloud API webhook receiver + send
- docs(messaging): status update — Telegram/Slack/WhatsApp bridges shipped, Teams deferred

## 0.51.0 — 2026-07-07

- feat(host): SPEC_PILLAR1_STEP2 Phase 2 — wire per-window opacity write-through + crash-restart read-back
- fix(ui): suppress the focus ring when a pane is alone in its tab
- fix(agent): unify failure state into the pane reducer, fix stuck-Waiting and false-positive rate-limit label
- fix(tabs): active-tab color line now starts at the selected tab's left edge
- feat(host): SPEC_PILLAR1_STEP2 Slice B — floating-pane placement write-through to srv
- feat(agent): Esc delivers a queued message immediately, mirroring Claude Code CLI
- fix(agent): remove non-functional tool overlay action bar (open-in-pane/window, new-agent-here)
- feat(agent): brain-spinner loading overlay covers blank pane-mount and history-replay window
- refactor(host): SPEC_PILLAR2 Stage 2 (partial) — wire on_before_close through reconcile_quit
- fix(model-catalog): fall back to CLAUDE_CODE_OAUTH_TOKEN on macOS
- feat(agent): Right Arrow also accepts the ghost-text next-prompt suggestion
- fix(browser-pane): marshal wrapper destroy to the CEF UI thread — closes the per-close renderer leak


## 0.50.3 — 2026-07-06

- feat(tabs): active tab's custom color traces the tab strip's boundary line
- fix(layout): SPEC_864 Phase 5 — delete the heal_layout/reorder-relaxation backstops now that no Path-B writer remains
- feat(srv): SPEC_PILLAR1_STEP2 — SetWindowOpacity RPC, durable per-window opacity mirror


## 0.50.2 — 2026-07-06

- feat(agent): ghost-text next-prompt suggestion via the Ambient Model Call gateway
- fix(agent): clear stale next-prompt ghost text on session end
- fix(toolchain): unify Docker/toolchain capability detection across the app
- fix(layout): floating-pane redock lands at the ghost's exact rect — size fraction carved from target, siblings untouched
- fix(window): instrument the window-close cascade and isolate the CEF 148 browser-parking break point (rounds 2-5 evidence trail behind the pool-demote fix)
- fix(layout): UpdateObject routes layout pushes through the reducer as a single LayoutSetTree (SPEC_864 Phase 2)
- fix(window): pool-demote on close — recycle promoted pool windows instead of leaking renderers; fix backend_close_window 401 (query-param auth removed 2026-05-11)
- fix(layout): SPEC_864 Phase 3 — layout seeders route through the reducer (CreateWindow three-pane, tear-off/promote/redock/floating single-leaf)
- fix(layout): SPEC_864 site 6 — delete_block layout prune routes through the reducer
- fix(tabs): tighten tab-inner right padding so the close button sits closer to the edge
- fix(agent): smooth the running -> completed tool-preview transition (fade-in summary elements, FLIP height transition on panel body)
- feat(swarm): track workflow tool runs in subagent_watcher
- fix(layout): SPEC_864 Phase 4 — route pendingbackendactions queue writers through the reducer
- feat(swarm): push periodic Haiku activity summaries per agent


## 0.50.1 — 2026-07-05

- fix(ci): winget-create no longer ships a Linux binary, use windows-latest
- fix(agent-pane): contain scroll chaining in nested tool-preview boxes
- fix(browser-pane): app-owned wrapper HWND fixes Windows renderer leak on pane close
- fix(muxbus): claim injections before local delivery to prevent cross-channel duplicates
- feat(armory): bound_to_agent flag on mcp.list/skill.list — stateful bind/unbind toggle
- fix(agent-pane): tool-preview scroll dead-zone at overscroll boundary
- fix(agent): exclude dynamic system-prompt sections from Claude Code launch args to improve cross-instance prompt-cache reuse
- fix(window): retry backend_window_id lookup on close so window.CloseWindow reliably reaches srv

## 0.50.0 — 2026-07-03

- feat(cef): report CEF dlopen + cef_init sub-stages to splash telemetry
- feat(agent): headless term sub-block spike for the Shell drawer (createsubblock/deletesubblock RPCs)
- feat(ambient): unified gateway for background model calls (activity-summary coalescing, cancellation, token accounting)
- fix(muxbus): cloud_subscriber connects to dedicated wss://muxbus-ws.agentmux.ai domain


## 0.49.14 — 2026-07-03

- docs: correct CLAUDE.md stale claim about macOS/Linux dev-mode launcher bypass
- feat(launcher): instrument host-spawn latency as a startup stage (unix + windows)
- perf(launcher): overlap saga recovery/IPC-server setup with srv spawn
- feat(launcher): macOS splash shows live startup-stage load times
- docs: correct launch-speed audit finding, close out spec status
- fix(armory): distinct vault icon + Trust Center comment sweep
- fix(scripts): resolve task via PATHEXT instead of hardcoded .exe extension in agent bridge scripts
- fix(muxbus): quote Windows browser-open URL so cmd.exe doesn't truncate it at the first &
- fix(memory): pagefile hygiene fixes — WPS persist_map pruning, bounded WS egress, SubagentWatcher capping, pool refill guard under commit pressure
- feat(armory): mcp.ts/skill.ts rpc-api bindings for the standalone MCP Server + Skill primitives
- feat(armory): MCP Servers + Skills tabs in the Agent setup modal
- feat(armory): MCP Servers + Skills catalog tabs
- feat(identity): launch flow writes direct account links alongside the bundle pick
- fix(muxbus): cloud_subscriber sends periodic WS ping to survive API Gateway idle timeout
- fix(identity): re-run direct-link backfill to catch the m0013-to-write-through gap
- fix(muxbus): cloud_subscriber keepalive uses app-level ping, not WS-protocol ping


## 0.49.13 — 2026-07-02

- fix(agent): promote Mode to composer strip, un-nest Controls from Log, style Session buttons
- fix(agent): compute real running totals for composer strip instead of reusing per-query stats
- fix(agent): render markdown in Read-tool preview; zoom the preview body (not the filepath) and route filename/pane zoom by hover
- feat(ui): rename Trust Center to Armory
- feat(armory): rename Preset to Bundle (App API + UI, phase 2)
- feat(agent): consolidate pane header to a single Agent setup icon + unified modal
- fix(agent): Mode/Model/Effort drop-ups (open upward) replace native <select>; stop hiding controls on narrow panes
- feat(srv): model catalog fetch layer (GET /v1/models via OAuth) — foundation for API-sourced model dropdown
- feat(agent): `providers.models` RPC + live model-catalog overlay for the strip drop-up
- feat(identity): revive direct agent-account bindings (additive, dual-read + backfill)
- docs: remove legacy pre-Drone "Workflows" lineage specs; free the term for Claude's workflows feature


## 0.49.12 — 2026-07-02

- feat(toolchain): Check latest versions button — fetch latest npm versions for provider CLIs
- fix(editor): restore preview/source toggle, remove split-screen default
- feat(mcp): ShellInput + ShellStatus — Phase 3b of persistent shell
- feat(ui): expand tab palette to 14 colors, add reusable ColorSwatchPalette, and show visual pane color panel on all pane header right-clicks
- fix(browser-pane): unsubclass HWNDs on pane close to prevent focus storm after switching to external browser
- fix(floating-pane): relabel promoted pane-pool windows floating-pool-* -> floating-* so the status bar counts them (Windows)
- feat(jekt): JEKT markers, JektTier enum, sensitive-tier detection, and CLAUDE.md security rules
- refactor(srv): split agent_handlers into submodules
- refactor(srv): split app_api into submodules
- feat(srv): persist the 7 granular layout events via the reducer→subscriber path (carry resulting tree; no algebra re-run)
- feat(pane): add "Pane Color" context-menu submenu with inline color swatches
- fix(menu): open hamburger, "More" widget dropdown, flyout menus, and popovers in place over browser/webview panes instead of floating to the window edge
- refactor(srv): extract store.rs inline tests to submodule
- refactor(srv): split rpc_types into domain submodules
- refactor(srv): split service into concern submodules
- feat(muxbus): point desktop sign-in at branded auth.muxbus.agentmux.ai
- fix(browser-pane): fix black screen when tearing a browser off into a floating pane (cross-window AlreadyLive race)
- feat(srv): v1 standalone MCP Server and Skill primitives (Trust Center)
- refactor(cef): split ui_tasks into category submodules
- feat(macos): window transparency/opacity via NSWindow alphaValue (Windows parity)
- refactor(frontend): split rpc-api into domain modules
- fix(test): acknowledge mcp/skill backend-only handlers in rpc contract baseline
- refactor(frontend): extract hooks from agent-view
- chore(providers): pin Claude Code CLI to 2.1.198 (latest)
- fix(agent-log): Log button expands/collapses the full entries directly (remove middle collapse layer)
- feat(agent): versioned model labels in the composer dropdowns, sourced from the provider registry
- refactor(srv): split agent_session into submodules
- refactor(cef): split client/mod.rs into submodules
- feat(linux): window transparency/opacity via _NET_WM_WINDOW_OPACITY (Windows/macOS parity)
- refactor(srv): split shell controller into submodules
- refactor(launcher): extract main.rs logic into sibling modules
- fix(launcher): qualify forward_open_new_window_or_log path in splash_mac (macOS build break from #1907)
- feat(ui): restore Theme and Opacity submenus in hamburger menu


## 0.49.11 — 2026-07-02

- chore(providers): pin Claude Code CLI to 2.1.198 (latest)
- feat(agent): versioned, registry-driven model dropdowns (Opus 4.8 / Sonnet 4.6 / Haiku 4.5), sourced from the provider registry
- fix(agent-log): one-toggle Log — remove the middle collapse layer

## 0.49.10 — 2026-06-30

- fix(agent-pane): watchdog recovers a stalled rate-limited turn past retryAfterMs + liveness window
- feat(srv): persist LayoutCleared/LayoutTreeReplaced via the persist subscriber + bridge (layout single-writer, phase 1; behavior-neutral)
- feat(srv): port balanceNode tree-normalization to Rust (strong-reducer-authority keystone)
- feat(srv): wire the 7 remaining layout reducer arms (Move/Swap/Resize/Replace/Split/InsertAtIndex) through the pure algebra + balance_node


## 0.49.9 — 2026-06-30

- fix(floating-pane): dragging a torn-off floating pane is broken on Linux — get_window_position returns {0,0} post-load
- fix(wrr): exclude window-pool-* from LOCATIONCHANGE pool-move close detection
- fix(floating-pane): reduce browser edge-resize border from 12px to 4px
- fix(floating-pane/macos): implement get/set_window_rect for CEF Views (macOS+Linux resize)
- spec(agent-pane): agent pane header name precedence + drop "continued" chip
- fix(spec): address script injection, dead input, and missing permissions in MS Store release spec
- fix(ci): correct VH_VER extraction, installer URL, version gate message, and changelog exit code in unified release workflow
- fix(layout): correct 6 P1 bugs in column dissolve — rollback guards, allCollapsed cascade, size budget, and slip-anchor teardown
- fix(ci): stage CEF DLLs from OUT_DIR on rust-cache hit (Windows artifacts)
- feat(ci): unified release workflow — build, publish, winget, MS Store, landing page
- ci(macos): consume patched CEF framework from agentmuxai/cef + add BeginWindowDrag patch gate
- chore(statusbar): drop 'OOM kills' wording from PF commit-charge chip tooltip
- feat(splash): wire startup telemetry to Linux splash stage list
- feat(lifecycle): compute level-triggered quit decision in reducer (Pillar 2 stage 1)
- feat(srv): commit-aware agent admission — refuse new agent spawn under low system commit (Pillar 3)
- fix(windows): cfg-gate state.windows fallback in GetWindowPositionTask — fixes Windows build break from #1823
- fix(ci): remove fabricated dl.agentmux.ai S3 mirror from release workflow
- fix(ci): release.yml consumes patched macOS CEF + filters Linux CEF tag by platform


## 0.49.8 — 2026-06-28

- feat(trust-center): responsive layout from phone strip to desktop
- feat(settings): responsive layout from phone strip to desktop
- fix(wrr): gate last-window quit on HAD_VISIBLE_USER_WINDOW; tighten ActivityDock height
- fix(agent-pane): remove redundant inner left bar from tool call blocks
- fix(macos): add cfg guards to display-name wrapper fns so Windows/Linux builds don't see unresolvable macOS-only impl
- feat(app-api): implement identity, preset, and memory namespaces for agents
- fix(tests): add missing struct fields to agentmux-srv test fixtures
- fix(tests): use forward-slash path in dotdot_workdir_is_rejected for cross-platform compat
- fix(srv): echo-stdin test fixture truncated large payloads on exit, flaking nightly CI
- fix(srv): add agent_id to RpcContext test literal (E0063 broke nightly compile)
- fix(test): waive new identity/memory/preset backend handlers in rpc-contract test
- fix(srv): widen create_no_window_flag_set timeout to 15s to de-flake Windows CI
- fix(app-api): resolve memory.* for live agents via the named-agent registry
- fix(app-api): preset.upsert accepts the documented request shape
- fix(agent-stream): show "Rate limited…" and clear Working... on 429 retry


## 0.49.7 — 2026-06-27

- fix(macos): restore main browser clicks when browser pane overlay is open
- fix(macos): extend direct dispatch to right-click and drag events
- fix(macos): clear sendEvent: swizzle statics on pane close; only clear when last pane exits
- chore: remove dead RWHVC swizzle scaffolding (mouseDown/Up/hitTest/with_temp_key_window)

## 0.49.6 — 2026-06-27

- fix(muxbus): use fixed port 9379 for PKCE callback listener
- fix(blockframe): make header text reactive so term:activity updates after mount
- fix(host-panel): show correct DevTools port and host badge per instance
- fix(activity-summary): never clear haiku label; flash on update
- fix(bang-cmd): auto-open details panel and expand log when running bang commands
- feat(statusbar): add Maintenance section to InstancePanel
- fix(pool): remove stale Windows guard from spawn_pane_pool_window
- fix(ts): resolve all 35 TypeScript compiler errors (missing exports, React type refs, rpcCall opts arg, implicit void returns, unsafe casts)
- fix(agent): seed term:zoom from ui:zoom when opening agent pane — zoom level now persists across close/reopen
- fix(dev): add scripts/dev-agent.cmd Windows bridge for agent MCP-Shell invocation of task dev
- fix(bang-cmd): respect user collapse in ActivityLogPanel; fix stale doc comment


## 0.49.5 — 2026-06-27

- fix(browser-pane): black screen + mouse freeze on macOS when opening a browser pane
- fix(srv): bind to 0.0.0.0 when LAN discovery is enabled so real devices can connect
- feat(cron+loop): persistent cron scheduler (CronCreate/Delete/List/Pause/Resume) + LoopList + max_iterations on Loop
- fix(launcher): migrate stdout reader hangs forever if migrate process stalls on Tokio shutdown
- feat(tool-preview): remove word-wrap distortion and add independent Ctrl+Scroll zoom
- feat(lifecycle): OOM hardening — saga cancel, WAL checkpoint, commit gauge
- feat(startup): run migrations in-process at srv startup for near-instant launch
- fix(agent): zoom persists immediately — drop 300ms debounce that caused race on pane close
- fix(window-count): retry reconcile on racing event + 30s periodic safety-net
- fix(window-count): detect OS-level window closes via LOCATIONCHANGE pool-move
- fix(statusbar): status-bar popovers (CPU, token breakdown) now position correctly when a browser pane is open on Windows
- fix(claude-md): use lowercase bash expansion for agentmux:agent_id PR tag


## 0.49.4 — 2026-06-25

- fix(agent-stream): force StreamUnsubscribe after process crash so Working clears immediately
- fix(providers): pin all CLI providers to specific versions; move muxcode to agentmuxai scope
- feat(install-modal): show pinned CLI version badge in install modal header
- feat(ui): migrate Toolchain Manager and Trust Center from modals to widget pane views
- feat(ui): Settings pane — reactive in-app form replacing raw JSON editor
- fix(swarm): cross-window agent focus and full selection box
- feat(splash): live startup telemetry panel with stage timings and 3s summary hold


## 0.49.3 — 2026-06-25

- feat(tab-chrome): full-width boundary line below tab strip via container border-bottom
- fix(agent): move activity dock from top to above composer
- feat(statusbar): MuxBus Cloud login chip — sign-in button when not connected, email chip + disconnect popover when signed in
- fix(agent): remove session digest, fix per-turn Haiku summary in pane header
- fix(cef): clone initial_view before move into promote_pool_window_for_new_window
- docs(cef): add the package + upload-to-release step + sandbox/chrome-sandbox notes to the libcef build guide
- fix(identity): deduplicate identity accounts sharing the same credential in shared store
- fix(transparency): gate transparent CEF flags on window:transparent setting, fix startup opacity flash for opaque windows
- fix(iconbutton): stop destructuring decl prop — caret flips on minimize, clicks no longer swallowed
- fix(widgets): use FontAwesome brand icons for messaging widgets (Discord, Slack, Telegram, WhatsApp, Teams)
- fix(midnight): user-input color reads amber not brown on pure-black agent pane
- fix(agent): rename Shell→Log button, wire to activity log, remove chevron/strip-click expand, add RuntimeBadge to HostPopover
- fix(term): eliminate 1Hz typing jerk caused by sysinfo blocking Tokio worker threads
- feat(agent): /terminal slash command opens agent CWD in a new terminal pane below
- feat(dev): task dev TITLE= sets OS window title for dev sessions
- fix(linux): per-build channel isolation for AppImage — local builds no longer collide with stable install
- fix(agent): zoom persistence broken — mirror term:zoom via WebSocket setmeta path


## 0.49.2 — 2026-06-24

- feat(agent-pane): right-click header to set 2-tone hue color theme
- fix(sysinfo): instant first paint on dock/float + fix gradient id collision causing crossing-line artifact
- fix(editor): guard sourceHidden display behind isMarkdown(), fix Mod+F in preview-only, add aria-label to </> toggle, restore previewOpen on exit
- fix(agent-footer): exempt caretVisualEdge mirror-div reads from layout-read lint gate
- feat(storage): global store.db for identity, memory bundles, drone definitions, and MuxBus credentials
- refactor(frontend): useTick shared interval — 11 1s/60s sites → 1 interval per period
- fix(swarm): show provider logo instead of hexagon; fix persistent agents always showing "working" when idle
- fix(storage): agent_content_set/delete now route cross-channel agents to global registry, fixing zoom persistence for agents absent from local db_agent_definitions
- fix(layout): floating-pane redock ghost direction missing on macOS — set dwellCurrentHoverTarget from IPC response
- fix(sound): waiting-ambient tone now triggers only on AskUserQuestion panel, not on any turn ending with ?
- fix(sound): fire waiting-ended only on component unmount, not on every pendingQuestions change
- fix(claude-translator): emit session_end for per-turn completion in persistent mode
- fix(layout): solo-column pane slips header into adjacent column on minimize instead of going thin
- feat(migrations): launcher-driven migration framework replaces startup-embedded one-shot migrations
- feat(tab-chrome): Phase 2+3 folder boundary line and recessed strip
- fix(statusbar): channel row missing from instance panel — about() memo omitted channel field
- feat(statusbar): floating panes section in instance panel — click version chip to see and focus open floating panes
- feat(widget-bar): "Open in New Window" and "Open in Floating Pane" context menu actions
- refactor(migrations): port all 11 one-time startup migrations to framework, remove from main.rs
- feat: messaging bridge framework + discord integration
- fix(ActivityDock): replace hasCandidates memo with createEffect+setTimeout gate


## 0.49.1 — 2026-06-23

- fix(container-agent): force subprocess controller type at block creation; guard resync
- perf(layout): remove 50ms debounce on container resize — HWND stays in sync during window resize
- refactor(reactive): rename MuxBus poller wire keys agentmux_* -> muxbus_* (ARCH-001)
- feat(agent-pane): composer strip redesign — model/effort selects, shell history, enriched working row, context text, complementary user-input color
- fix(auth): inline agent_error Login Again uses seedGlobalLogin for Claude (not relogin PTY)
- fix(composer): use mirror-div for visual line detection in ArrowUp/Down history nav
- fix(dev): timestamp-stamp cef-dev dir on Windows to avoid EXE lock on re-launch
- feat(agent-pane): right-click header to set 2-tone hue color theme
- feat(statusbar): add copy button to Build row and replace Label with Channel in instance panel
- fix(dev): update exe_dir_is_dev_build to match cef-dev-<epoch> timestamp-stamped dirs
- fix(agent-pane): guard Done→Streaming promotion to outcome=completed only
- feat(agent-pane): render .md file content as markdown in Write tool overlay
- fix(editor): guard sourceHidden display behind isMarkdown(), fix Mod+F in preview-only, add aria-label to </> toggle, restore previewOpen on exit


## 0.49.0 — 2026-06-23

- fix(sysinfo): robust CPU chart — ZOH gap fill, debounced resize, no blank-on-reload
- fix(lifecycle): typed Floater BrowserKind; floaters excluded from quit gate by type
- fix(agent-pane): busy bar no longer freezes under reduced-motion + opaque bar (no text bleed-through)
- feat(tool-renderers): WebFetch content view + fix WebSearch JSON-string extraction
- fix(swarm): emit agent:process-added on reactive register so panes appear in Swarm view
- chore(ci): fast (PR) + nightly (CEF) test runners on standard runners
- fix(memory): agent_def_get global-registry fallback, autoMemory guard, brain UI inline input, seed memory discipline
- fix(agent-pane): keep the busy bar a fixed size regardless of pane zoom
- fix(macos): remove AlertNotificationService helper from bundle to eliminate duplicate notification prompts
- fix(test): un-skip AgentLaunchModal preset test (stale Memory->Preset label)
- fix(agent-pane): keep marching ants under reduced-motion (slower) instead of an opacity breathe
- feat(tool-log): collapse consecutive spinner-char frames to in-place animation
- chore(ci): run test workflows nightly, not per-PR
- chore(ci): nightly cross-platform compile-build (Phase A, #1718)
- chore(ci): move input-handler guardrails to nightly (not per-PR)
- fix(agent-pane): marching ants freeze on macOS with Reduce Motion — add animation-iteration-count: infinite in reduced-motion block
- fix(cef): use --no-sandbox in macOS dev mode so unsigned dev binary can init GPU and network service
- fix(agent-pane): red input styling when bang-cmd; sh -c on Windows; MSYS path fix
- fix(auth): seed-from-global primary; redact tokens in login PTY logs
- feat(auth): seed-from-global is the primary pre-launch CTA for Claude
- feat(swarm): agent pane visibility in Swarm, click-to-focus, and two-way active-row highlight
- feat(swarm): granular per-block agent status from TurnPhase (working/tools/stopping/error/offline)
- fix(container-agent): empty image fallback, skip empty meta, guard null blockId in swarm
- feat(layout): fix floating-pane redock ghost-size mismatch (Phase 4b)
- docs(readme): refresh tone + accuracy (first-class agents, multi-provider, one-shot CLIs, local-first)
- ci: nightly Windows artifact build — portable ZIP + setup installer (Phase B of #1718)
- refactor(reactive): rename PollerConfig fields to muxbus_* (ARCH-001; wire key unchanged)
- fix(auth): Use existing login primary for Claude in failure banner; add Login via terminal fallback (CREATE_NEW_CONSOLE)


## 0.48.1 — 2026-06-22

- feat(widgets): per-widget port override and widget.api HTTP proxy RPC
- docs(portable): correct README data location (~/.agentmux/versions, not local data/ folder)
- feat(agent-pane): replace gradient sweep with marching-ants progress bar
- fix(packaging): purge inactive pages before ULMO compression to prevent OOM kill
- fix(statusbar): wrap long data-tip tooltips instead of overflowing the balloon
- perf(layout): reduce native-pane reflow settle window from 32ms to 4ms
- feat(agent): persist per-agent zoom across pane close/reopen
- fix(window): accurate status-bar window count on close + event-stream gaps


## 0.48.0 — 2026-06-22

- fix(macos): disable MacAppCodeSignClone so packaged app launches from any volume
- fix(lifecycle): level-triggered quit reconcile decision + safety-net tests
- feat(toolchain): external widgets catalog, detection + health check
- chore(rpc-api): remove vestigial command-label comments
- chore(rust): strip phase-migration markers and trivial field doc comments
- chore(frontend): trim verbose JSDoc blocks, section dividers, and ticket refs
- fix(splash): center the macOS splash footer (unified NSTextAlignment value)
- feat(toolchain): Open Pane button for running external widgets
- fix(layout): seed new-window default blocks through the reducer so secondary-window tear-off works (R3, #1681)
- fix(dnd): redock floating panes into secondary windows (R3 window-label resolve, #1681)
- fix(dnd): create docked agent/pane blocks through the reducer so freshly-opened panes can tear off/redock (#1681)
- feat(macos): open a new window on app reopen (fix 'not responding' on Finder double-click)
- fix(lifecycle): quit instance on last-window close (Views recycle-on-close) + clean Windows exit
- fix(dnd): redock into the first window when it is served by a promoted pool window (#1681)


## 0.47.4 — 2026-06-22

- fix(editor): apply CSS zoom property instead of calc font-size scaling for correct per-pane zoom
- fix(packaging): use APFS for intermediate DMG to fix ERR_CONTENT_LENGTH_MISMATCH on macOS 26 Tahoe
- fix(agent): show session digest summary in pane header; fall back to term:activity
- fix(sysinfo): robust CPU chart — ZOH gap fill, debounced resize, no blank-on-reload
- fix(swarm): show agent panes in Swarm view
- fix(ui): remove stub pane minimize button that did nothing (no layout collapse on macOS/Linux)
- fix(floating-pane): make floaters fully independent of their parent window and stop a failed tear-off from jamming all future tear-offs
- feat(agent): Haiku-powered live mini-summary in agent pane header
- feat(agent): organic aurora busy animation on agent progress bar
- feat(splash): show user@host + version footer on the startup splash, and add a splash:disabled setting (all platforms)
- fix(floating-pane): tear-off and redock no longer delete the moved block (onNodeDelete guard) — fixes empty-slot redock and logo-only floater on tear-off (#1662)
- fix(floating-pane): dark floater background (browser + window class) so tear-off no longer flashes white
- feat(splash): render the user@host + version footer on macOS and Windows too (completes the cross-platform footer)
- fix(layout): a backend block-MOVE no longer deletes the moved block (R1) — removes the block-move guard band-aid; tear-off/redock preserve the block at the root


## 0.47.3 — 2026-06-21

- fix(srv): seed the default 3-pane layout for new windows so 'Open another window' is not blank
- fix(macos): add icon to AgentMux Helper (Alerts) — notification permission prompt no longer shows blank icon
- fix(pool): clamp + re-assert pool-promoted new window placement so it can't land off-screen on HiDPI
- fix(macos): floating pane maximize button now works on macOS/Linux via CEF Views window.maximize()
- fix(redock): floating panes are never valid redock targets — ghost no longer appears on idle floaters
- fix(macos): Dock icon single-click focuses existing window instead of opening a new one
- fix(pool): paint pool-promoted windows on Windows — drive CEF Views Window.show() on the UI thread at promote (macOS parity), register the promoted HWND for chrome ops (drag/close/min/max), and stamp FileDescription/ProductName=AgentMux on the host exe so the taskbar no longer shows "CEF Bootstrap application"
- feat(editor): collapsible live markdown preview panel
- fix(hamburger): Exit closes the current window, not main
- chore(docs): remove Tauri-era spec files
- feat(ui): pane minimize button with separator; collapse failed tool calls immediately
- fix(macos): suppress duplicate notification permission prompts on new-version install
- fix(editor): apply CSS zoom property instead of calc font-size scaling for correct per-pane zoom
- fix(spawner): use stable role slug for AGENTMUX_AGENT_ID so muxbus routing is stable across respawns and renames
- fix(ui): pass isMinimized/toggleMinimize as props to BlockFrame_Header


## 0.47.2 — 2026-06-21

- fix(macos): per-version bundle id (ai.agentmux.<channel>.<version>) — double-click any build without open -n
- fix(srv): set CREATE_NO_WINDOW on persistent-agent, task-runner, and LSP spawns (stops Windows 11 opening a Terminal window per spawn)
- fix(linux): center the startup splash on Wayland by routing it through the self-centering XWayland backend (Mutter drops uncentered toplevels top-left)


## 0.47.1 — 2026-06-21

- fix(linux): restrict pane tear-off to header — whole-tile drag triggered tear-off anywhere
- fix(cef): restore the AgentMux icon on Windows sandbox builds (Chrome-icon regression from #1633). Load the window/taskbar icon from the host module (cdylib) via GetModuleHandleExW(FROM_ADDRESS) instead of the bootstrap.exe process exe, and stamp the AgentMux icon onto the bootstrap.exe host at package time with rcedit (fixes the Explorer / Task Manager / Alt-Tab exe-file icon).


## 0.47.0 — 2026-06-20

- feat(sound): ambient waiting tone when agent is blocked for user input
- feat(pool): pane tear-off pool on macOS/Linux — floating-pool-{uuid} pre-warmed frameless windows
- feat(pool): Windows pane tear-off pool — WS_POPUP pre-warmed floating-pool windows
- feat(tear-off): resize mother window when tearing off a full-height pane column
- feat(muxbus): auto-register agents with cloud subscriber at spawn/stop
- feat(linux): session-aware startup splash (X11 + Wayland backends)
- feat(trust-center): rename Memory bundles to Presets; presets are provider-agnostic
- fix(mcp): prefer AGENTMUX_BLOCKID over AGENTMUX_AGENT_BUS_ID for shell scope
- fix(win32): suppress console windows for bashwrap and persistent shell spawns
- feat(voice): Whisper STT engine — capture audio and transcribe via Groq
- security(cef): enable renderer sandbox on macOS and Linux (issue #1374)
- feat(voice): offline whisper.cpp backend (whisper-local engine)
- fix(auth): provider environment isolation — agents read/refresh credentials in the AgentMux dir, never the user's ~/.claude (provider-isolation auth half: migration reversal of #983 pointer-to-ambient + sweep + hardened seed target)
- feat(voice): auto-download whisper model for the local engine
- fix(editor): markdown preview width, first-open blank render, and tab path tooltip
- chore(M1): set VITE_MUXBUS_CLIENT_ID from deployed Cognito stack
- feat(agent): context compaction transcript marker
- fix(linux-splash): fade-out, rounded corners, and primary-monitor centering
- feat(agent-pane): aggressive URL hyperlinking — linkify-it detects bare domains, localhost:PORT, and https:// links in all agent pane text nodes
- security(cef): enable renderer sandbox on Windows via DLL wrapper pattern (issue #1374)
- feat(tab): larger close button, context-menu dismiss, close-confirm modal
- fix(macos): add LSUIElement to launcher Info.plist to eliminate duplicate Dock icon on macOS 26 Tahoe
- fix(cef): disable macOS renderer sandbox in dev — skip Seatbelt init and pass no_sandbox=1 when libcef_sandbox.dylib is absent (task dev flat layout)
- fix(ui): pane tear-off renders full window instead of floating pane when using pool fast path
- fix(cef): root per-window browser contexts under root_cache_path (stop in-memory fallback) + pick a free remote-debugging port per instance (stop multi-instance bind() collision)
- fix(cursor): restrict hand cursor to hyperlinks only — arrow on all UI controls
- fix(exec): pin Claude CLI to 2.1.185, annotate detect_cli as informational-only (INV-X)


## 0.46.6 — 2026-06-20

- fix(win32): bind floater cascade to source window; fix z-order and multi-window regression
- agent pane tab label now shows Claude Code session topic from OSC window-title sequences
- feat(trust-center): accounts tab — hard-corner card styling, central modal detail overlay, fix stale panel on account switch
- fix(dnd): suppress misleading pool-exhaustion WARN on non-Windows tearoff
- fix(dnd): fire redock hover IPC before arm threshold to prevent ghost race
- fix(blocks): DeleteBlock uses block's owning tab instead of floating window's active tab
- feat(memory): global memory bundles seeded from workspace patterns
- fix(memory): re-enable autoMemoryEnabled so agents can write native memory
- feat(ui): reusable PopoverMenu — title-bar right-click rework and More dropdown item menu fix
- feat(agent-pane): replace cog overlay with brain+id-card icons; identity modal + memory modal Phase 1
- feat(native-memory): add agent:memory:list/read_file/write_file backend RPCs and frontend bindings (Phase 2)
- feat(agent): persist agent failure state in block meta (P1.1/P1.2)
- feat(agent): inline API error node in transcript (P1.3)
- feat(agent): inline Login Again CTA on 401/403 error nodes (reauth P2.3)
- feat(agent): open OAuth re-auth in an in-app browser pane with URL backup (reauth P2.1)
- feat(voice): red recording indicator + 'Speak to <agent>' composer ghost text
- feat(pool): enable pre-warmed tear-off window pool for macOS and Linux (Phase 7)
- feat(agent): native memory browser in the agent pane brain modal
- feat(mcp): SetName target_id — rename any window/tab/workspace/pane by explicit id
- feat(swarm): redesign Swarm as a live two-level agent/subagent tree
- feat(agent): style the Identity and Memory modal panels
- fix(sysinfo): throttle chart SVG rebuild from 1Hz to 0.5Hz to fix sustained GPU CPU
- feat(agent-pane): websearch rich result cards + Write tool content view
- feat(cef): media-permission handler so voice input getUserMedia is granted
- feat(voice): actionable mic-permission UX (blocked indicator + classified guidance)
- fix(agent): force re-login on Login Again instead of trusting the auth-status check (reauth P2.5)
- fix(auth): instrument host CLI login — log every PTY line from byte 0 + auth-env precedence snapshot (host-login-capture §4)
- feat(pool): new-window pool on macOS/Linux; fix stale pool_not_implemented error in drag.rs
- feat(trust-center): global brain tab — ordered workspace sections injected into every agent's CLAUDE.md
- fix(auth): "Use existing login" — seed an agent from a valid global Claude credential instead of a fresh OAuth (host-login-capture §5.5)
- feat(pool): Windows new-window pool — reuse promote_pool_window with physical-pixel anchor
- fix(linux): prefer native Wayland ozone on CEF 148 instead of forcing XWayland
- fix(agent): move activity dock below conversation, above composer


## 0.46.5 — 2026-06-18

- feat(mcp): Loop + LoopStop tools — recurring prompt injection (Claude /loop analogue)
- perf(layout): reduce pane reflow settle window from 220ms to 32ms
- feat(macos): bundle id follows the build channel + wire the unix open_new_window forward (fixes the cross-version "not responding" dialog; `open -n`/CLI relaunch opens a new window). A kAEReopenApplication handler for plain double-click is included but currently inert — Chromium owns the event — with the NSApp-delegate swizzle tracked as a follow-up.
- fix(agent-pane): remove auxiliary bar gradient sweep, fix progress bar cross-platform rendering
- fix(ui): rename block to pane in user-facing help pane, context menu, and crash UI
- fix(toolchain): detect docker/git/node on Windows — where lookup now uses bare command name so .exe tools are found via PATHEXT
- feat(macos): plain double-click of a running app opens a new window (reopen delegate)
- feat(common): A2 — extract srv/mcp/bashwrap HTTP DTOs into agentmux-common
- fix(agent-pane): pick host/container when creating from a template; drop bogus runtime badge on templates
- fix(layout): pane resize on Linux — drive resize from window pointermove instead of the unstable CEF pointerId
- fix(agent-failure): surface auth 401 errors delivered as in-band assistant messages
- chore(macos): scope app access to the user's folder — drop camera/contacts/calendars/location/photos entitlements; keep microphone and LAN discovery as opt-in (prompt only when the user enables them via the pane mic button / status-bar LAN switch, with NSMicrophone/NSLocalNetwork usage strings); scope the editor file tree to the user's home folder
- fix(agent-seed): propagate container_image from manifest; write to block meta at launch
- feat(agent-pane): default new agents to container mode; warn on host selection
- feat(agent-pane): host vs container runtime badges across all agent surfaces


## 0.46.4 — 2026-06-18

- fix(agent): context meter resolves the window per-model and learns it from usage
- docs(analysis): architecture refactor tracking/handoff board (A1-A15)
- fix(cef): open external links in system browser; consolidate Can't-reconnect to a single robust Restore
- chore(scripts): remove 8 orphaned one-off diagnostic JS/CJS/MJS files from closed investigations
- fix(release): stage all version files, avoid lockfile churn, add task release:patch/minor shortcuts
- Harden srv error paths: poison-tolerant mutex in rpc/engine, log silent channel drops, guard unguarded take().unwrap() in subprocess/persistent/acp controllers with proper Err returns
- Refactor: split 46-arm dispatch_service monolith into per-service handler functions (object/client/window/workspace/misc). No logic change — mechanical reorganization only (A4)
- Refactor: split websocket.rs inline command handlers into per-family submodules. websocket.rs shrinks from 2371 to 939 lines. Extracted: agent input/subprocess (agent_handlers.rs), shell exec/stop (shell_handlers.rs), editor/file-ops (editor_handlers.rs), LSP (lsp_handlers.rs). No logic changes (A8)
- Refactor: shared WPS event-name constants in frontend. Add wps-events.ts mirroring wps.rs constants; replace 25+ bare string literals across 12 files with typed WpsEvent.X references (A14)
- fix(agent): Edit tool expand panel now shows a diff instead of 'No diff available'
- fix(floater): dwell gate for redock ghost + retry on back-to-back tear-off
- fix(agent): DiffViewer skips synthetic diff for failed/denied Edit calls
- refactor(A11): extract BlockRegistry + ModalLayer dispatch to dedicated modules
- refactor(A12): remove 65 dead COMMAND_* constants from rpc_types.rs
- docs(A13): merge duplicate dirs, add specs index, fix stale doc-path refs
- refactor(A3): split global.ts god-module; break global.ts ⇄ wos.ts cycle
- refactor(A5): extract BlockControllerCore shared helpers; fix ACP session-id persist


## 0.46.3 — 2026-06-18

- fix(agent): show 'in progress' when streaming resumes after a stream drop; quiet Esc on idle
- perf(layout): reduce pane reflow settle window from 220ms to 32ms
- feat(editor): open and round-trip non-UTF-8 files (Windows-1252 .ini, UTF-16, Shift_JIS, …) via encoding detection
- feat(mcp): consolidate layout/introspection + naming verbs — `Layout(query)` replaces GetLayout/ListWindows/ListWorkspaces/ListTabs and `SetName(target,name)` replaces SetWindowName/SetTabName/SetPaneTitle/SetWorkspaceName (17→11 MCP tools). WhoAmI and the SetActiveTab/NewTab/FocusWindow navigation verbs are unchanged; every REST endpoint and capability is preserved. Cuts the per-turn MCP tool-definition footprint (see agent-pane latency report §3) while keeping the surface discoverable.
- fix(agent): auto-resume after AskUserQuestion on persistent (Claude) panes. When a turn ends while a question is still parked, the CLI abandons the pending tool_use and the answer's control_response is silently dropped — the agent stalls ("dead air"). `answer_question` now arms a short post-answer check: if no stdout activity follows the control_response, the answer is re-delivered as a directive follow-up user message so the turn resumes. Gated on output activity, so it is mutually exclusive with a real resume and never double-delivers. Mirrors the one-shot controllers' existing message fallback (SPEC_ASK_USER_QUESTION §9/§10.1).
- feat(agent-picker): My Agents + Templates render as a responsive tile grid filling the pane (was a 520px single column)
- fix(agent): harden the AskUserQuestion dead-air fallback (codex review on #1536). Snapshot stdout activity *before* sending the answer (not after), and count *every* stdout frame — including control frames the reader skips for health monitoring — via a dedicated `stdout_seq` counter. A resume whose first activity is a tool-permission round-trip is no longer mistaken for "no activity" (which would have spuriously re-delivered the answer). Happy path unchanged.
- fix(accounts): fix agentmux provider visibility, remove stale assigned_agents UI, add status CTAs
- feat(editor): refine the find panel — tight spacing, hard corners, accent-tinted controls
- fix(tabbar): uniform spacing/separator between the hamburger and the first tab
- chore(agent-pane): remove dead StreamStalled streaming-idle watchdog (emitted but never dispatched; drops its dead sound + setting)
- test(rpc): add frontend<->backend RPC command contract guard (architecture audit A1)
- refactor(agent/providers): extract shared ToolCorrelator for tool-call/result mapping (architecture audit A7)


## 0.46.2 — 2026-06-17

- fix(trust-center): surface already-authorized CLI OAuth under its brand — a Claude CLI login now shows as a connected Anthropic account (and codex→OpenAI, gemini→Google, copilot→GitHub), with its live probe status, instead of being invisible
- fix(agent-pane): model/effort/permission picked in the control-bar dropdown now applies to a running Claude agent — previously only the /model slash command did (the GUI write was meta-only and silently no-op'd for persistent controllers)
- fix(agent): seed PTY size at spawn so the agent pane stops hitting 'resize to N cols failed after 3 attempts'
- fix(agent-pane): persistent controllers accept SIGINT/SIGTERM so Stop/Esc interrupts Claude (stream-json) agents instead of failing with 'does not accept raw input'
- feat(agent-pane): ArrowUp/ArrowDown recall previously sent messages in the composer (shell-style history)
- fix(term): enable reverse-wraparound so Backspace crosses soft-wrapped lines
- fix(ui): pin the arrow cursor on scrollbars (they inherit the host cursor)
- fix(agent-pane): persistent controller accepts termsize resize as a no-op so the agent pane stops logging spurious "resize to N cols failed" warnings
- feat(tool-output): tee redirected output to the feed + render tool/task output as a terminal
- feat(agent): tool-result renderer registry — rich per-tool result UIs (WebSearch cards, record tables) routed by tool name/shape instead of a closed switch
- feat(agent-api): first-class window naming — WhoAmI/SetWindowName tools, /api/v1/self + /api/v1/window/name endpoints, AGENTMUX_WINDOW_NAME launch seeding
- feat(agent-api): tab/pane/workspace naming verbs — SetTabName, SetPaneTitle, SetWorkspaceName tools + /api/v1/{tab/name,pane/title,workspace/name} endpoints
- feat(agent-api): introspection verbs — GetLayout, ListWindows, ListWorkspaces, ListTabs tools + /api/v1/{layout,windows,workspaces,tabs} read endpoints
- feat(agent-api): layout/navigation verbs — SetActiveTab, NewTab, FocusWindow tools + /api/v1/{tab/activate,tab/new,window/focus} endpoints
- fix(agent): slash commands no longer lock the pane after use
- feat(editor): render .md files styled by default with a rendered/source toggle (Ctrl+Shift+V)
- feat(agent): default new panes to sonnet + high effort instead of opus + xhigh
- fix(editor): new scratch buffer opens as plain editable text, not a blank rendered markdown pane
- fix(editor): markdown preview fully hides the source underneath (was a dim bleed-through)
- feat(editor): empty editor shows a faded brain mark + key shortcuts instead of a path input
- feat(editor): empty-editor brain mark enlarged into a centered background watermark
- fix(editor): Ctrl/Cmd+F opens the editor find panel (find/replace, regex, case, whole-word)
- feat(editor): style the find/replace panel to match the app design system (tokens, themed inputs/buttons/toggles)
- feat(ui): thin scrollbars everywhere except the agent-pane main scroll and terminal


## 0.46.1 — 2026-06-16

- fix(cef): low-memory pause page Resume button was inert (double-quoted JS string inside a double-quoted onclick attribute) — wire it via a <script> + addEventListener so OOM-paused windows can actually resume
- fix(agent-pane): replace remaining <Index> with <Key> in virt list and <For> with <Index> in DiffViewer to close replaceChild crash class (#1326)
- fix(host): eliminate ghost taskbar icon from pre-warmed pool window — apply WS_EX_TOOLWINDOW at on_window_created (reliable HWND) instead of on_after_created where BrowserHost::window_handle() can return null after page load
- fix(browser-pane): hand keyboard focus back when a pane HWND is destroyed — redocking/closing a browser pane no longer locks typing app-wide (no more "open another window to get typing back")
- feat(muxbus): delivery hierarchy P1+P2 — agent ID injection, URL fix, cloud push subscriber
- fix(startup): wait for re-injected IPC creds before bridge init; retry on stale token; stop the recovery-reload loop
- diag(browser-pane): log the create register-result (Fresh/Closing/AlreadyLive), requested window, and rect on the redock path — surfaces the previously-silent AlreadyLive race so the black-page-on-redock cause is conclusive in a repro
- feat(agent-pane): session-digest accessory data model — pure projection of the digest into the Pane Accessories row model (status incl. a new "stale" state), mirroring the fork-set derivation
- feat(agent): deliver AskUserQuestion answers for one-shot/container agents as a follow-up turn
- feat(agent-pane): render the session digest as a PaneRow accessory — single status-accented row (fresh/stale/generating/failed) with age + "+N new" stale hint, replacing the bespoke banner
- fix(agent): answered AskUserQuestion no longer re-surfaces its panel on history reload
- refactor(agent-pane): remove the per-row hover strip (timestamp + expand button). Expand/collapse now lives on each surface's own header + the row keyboard handler; section headers and activity-log lines became click-to-toggle. Per-line hover timestamps are dropped.
- fix(agent-pane): persistent shell hung on inherited stdin — npm/vite dev servers now start (null stdin)
- feat(agent): answer AskUserQuestion via the Agent SDK control protocol
- feat(muxbus): LAN tier — mDNS auth_key, agent cache, tier-3 inject forwarding
- fix(ui): scrollbars use the default arrow cursor, not the link hand
- fix(toolchain): GUI-launched AgentMux can find nvm/Homebrew node, npm & git — enrich the srv's PATH from the user's login shell (+ well-known toolchain dirs) so `npm install`/agent CLIs resolve when launched from Finder/Dock/DMG (was failing with "npm: command not found"). Additive, login-shell-sourced, no-op on Windows. P0 of SPEC_TOOLCHAIN_MANAGER.
- chore(ui): add cursor design tokens + utilities and a stylelint guard against cursor on scrollbars
- fix(activity-dock): higher-contrast pinned rows + larger stop/dismiss buttons
- feat(toolchain): Toolchain manager in the hamburger menu — a new "Toolchain" item opens a modal showing the effective PATH (and how it was derived), OS/arch, and the detected version + path + status of node, npm, git, docker and every provider CLI, with install links for anything missing. P1 of SPEC_TOOLCHAIN_MANAGER (read-only; install-in-place is P2).
- fix(widgets): hug content width in the More dropdown so short widget labels no longer leave a wide empty gap on the right (was min-width:170px, now width:max-content)
- fix(cef): add `.0` before the `HWND -> *mut c_void` cast in app.rs (unbreak the Windows build; windows 0.57 `HWND` is a non-primitive struct).
- feat(mcp): add SendMessage tool for agent-to-agent messaging
- feat(agent): shared PaneRow auxiliary-pin primitive (forks Phase 1)
- feat(muxlog): cross-instance log discovery, NDJSON rendering, filters and recipes
- feat(agent-pane): surface the classified failure cause when an agent exits non-zero (SPEC_AGENT_FAILURE_DIAGNOSTICS Phase 2 — pane path). The `SubprocessController` now captures a stderr tail, runs it through `failure::classify`, and emits an `agentfailure` event; the pane shows the real reason (auth, rate-limit, OOM, context, …) + stderr tail instead of a bare "exited with code N".
- feat(agent): fork-set derivation — the data model for the fork bar (forks Phase 2)
- feat(statusbar): click CPU to open an adaptive per-core usage panel
- fix(agent-pane): cross-channel history empty — global snapshot stored a channel-local sourceBlockId
- fix(widgets): give the More dropdown a small min-width floor (120px) so it isn't razor-tight while still hugging content
- feat(menu): rename the hamburger 'Toolchain' entry to 'Toolchain Manager'
- feat(agent): PaneRegions declarative region container (forks Phase 1, aux-pins)
- feat(reactive): controller-aware delivery — steer persistent & ACP agents mid-turn instead of dropping PTY keystrokes (Agent Control Protocol Phase 3)
- feat(agent): ForkBar UI — the bottom-of-pane fork switcher (forks Phase 2)
- feat(trust-center): wire the service-OAuth connect flow in the Accounts UI (Phase 3 frontend)
- fix(agent-pane): backfill registry session_id so a cross-channel open resumes the original conversation
- feat(agent): useForkSet — reactive fork-set hook feeding the fork bar (forks Phase 2)
- feat(trust-center): brand-tile Accounts gallery with connected counts and OAuth/Key chooser
- fix(dev): reap a stale Vite squatting the dev port instead of erroring on relaunch
- feat(agent): send-now queue — instant panel, hold-until-next-tool-call delivery, ArrowUp recall, no 30s drop
- feat(agent-pane): per-error-class failure recovery row with real re-auth + 5s auto-retry
- fix(agent-pane): cross-channel restore uses stale highWaterMark — re-derive from global zone
- fix(agent-session): read global snapshot first so cross-channel opens never get a stale per-channel sourceBlockId
- fix(agent-session): G1 invariant — enforce sourceBlockId="" in global snapshot via debug_assert; schemaVersion 3 migration deferred to a follow-up PR
- fix(dev): reap guard checks CWD so another clone's live Vite is never killed on port collision
- fix(agent-pane): accept schemaVersion >= 2 so v3 snapshots are not treated as schema-mismatch
- fix(term): give terminal I/O priority over perf telemetry on the WebSocket egress
- chore(release): add --as <type> override to force a specific version bump (e.g. patch even when minor changesets are queued)
- feat(agent): tool blocks stay expanded until scrolled off the top (replaces 3s collapse timer)
- fix(persistent-agent): emit agent-message-accepted, persist user msgs to NDJSON, prefer global zone for history
- feat(launcher): memory-aware host relaunch — wait out system OOM instead of crash-looping
- feat(host): debounced memory-pressure detection + observability (mem_pressure)
- fix(agent-pane): clip persistent-shell panel so collapsed build log doesn't paint behind the conversation
- feat(host): proactive --disable-gpu at startup when commit is critically low
- feat(pane.open): OpenEditor collapse_tree + floating-pane support
- fix(muxbus): register persistent agents for Tier-1 delivery so inter-agent messages reach no-PTY panes (#1470)
- feat(muxbus): unified agent-discovery endpoint + DiscoverAgents tool (host/LAN/WAN, addressable flag)
- feat(host+ui): low-memory warning banner driven by mem_pressure
- feat(muxlog): mem/doctor command — commit-free + pressure + live AgentMux footprint
- fix(agent): apply model/effort/permission changes to running persistent (Claude) agents via resume-preserving restart
- feat(trust-center): add AgentMux Cloud as a virtual first-class account in the Accounts gallery (brain-alternate logo, reuses the existing muxbus PKCE sign-in)


## 0.46.0 — 2026-06-15

- feat(agent): backfill pre-existing agent conversations into the global transcript store
- docs(macos): document release-artifact verification (maps/symbols/channel stripped) + build-from-tag and non-Desktop output-dir gotchas
- fix(build): slim the Linux AppImage — strip frontend source maps (~28MB) and use max-level zstd compression
- feat(agent-pane): add `!cmd` shell execution prefix to run commands in the agent working directory
- fix(build): commit canonical CEF GN args + configure script so libcef rebuilds are slim by default; stop resolve-cef-runtime crying 'unpatched upstream' on the correct unstripped official build
- feat(editor): Save As inline path entry for scratch buffers (Ctrl+S / Ctrl+Shift+S)
- feat(editor): context menu polish — confirm dialog, Collapse Folder, F2 rename shortcut
- feat(agent): default Claude runtime to Opus + xhigh effort, add xhigh effort level — `xhigh` (between high and max) is the coding/agentic sweet spot and Claude Code's own default; the default model now resolves to the current Opus (4.8)
- feat(windows): native-CEF Inno Setup .exe installer (`task package:installer`) — per-user install with the AgentMux icon, replacing the removed Tauri-era installer.
- fix(agent-pane): normalize MSYS /c/ cwd for persistent Shell so task dev / vite servers spawn on Windows (os error 267)
- feat(editor): scratch buffers, file-tree context menu, widget default UX
- fix(agent): bump codex default model to gpt-5.5 and stop sending `--effort` to Claude Haiku (it 400s on Haiku 4.5) — first slice of the per-provider models/effort generalization (SPEC_PROVIDER_MODELS_EFFORT_GENERALIZATION)
- fix(srv): unsubscribe WPS broker on WebSocket disconnect — stops ~1000/min handle leak (closes #1125)
- feat(tabs): content-aware tab sizing — measure label text, size each tab to fit (VS Code shrink model)
- feat(build): add release-time BeginWindowDrag-patch gate for Linux libcef.so (verify-cef-patch.sh) — advisory in bundle:linux, hard gate in build-appimage-linux.sh
- feat(agent): per-provider model lists + provider-aware `/model` — the `/model` picker now shows the active provider's models (Claude opus/sonnet/haiku, Codex gpt-5.5/gpt-5.4/gpt-5.1-codex-max/gpt-5.3-codex) and Codex honors the picked model; runtime `model` is now provider-scoped (P2 + model-side of P3 from SPEC_PROVIDER_MODELS_EFFORT_GENERALIZATION)
- feat(agent-pane): persistent shell node Phase 3 — ShellStop tool + UI stop button (tree-kill, no more taskkill roulette)
- fix(widgets): repair phantom drop indicator after right-click unpin — replaces brittle ref/signal dual-state with a single DragState machine, adds primary-button guard and global OS-interrupt cleanup (closes #1432)
- fix(startup): self-heal + recovery UI for host-bridge init failure (auto-reload guard, Reload button, Ctrl+R/F5 keybinding)
- fix(agent-pane): scope subagent ⚡ panels to the owning pane so terminal-spawned subagents stop leaking into unrelated agent panes
- feat(editor): bind CodeMirror colors to the global theme and tighten the line-number gutter
- feat(agent-pane): pinned activity dock (Phase 1) — long-running shells pinned atop the pane, click to expand live log
- feat(trust-center): rename the app-wide "Identity & Memory" hub to "Trust Center" and add an Accounts tab for managing service credentials alongside Identity and Memory bundles
- feat(trust-center): secure API-key storage backend — validate keys against the live service, store them in the OS keychain (never plaintext in the DB), and expose them via the new account.key.verify RPC
- feat(trust-center): secure API-key entry UI — paste a key, Validate (one user-initiated probe with an inline egress notice) or save without validating; keys are stored in the OS keychain and shown masked + non-recoverable with a Replace action
- feat(trust-center): add OpenAI as a key-based account provider (validated against api.openai.com/v1/models), with icon and per-agent assignment support
- feat(agent): OpenEditor MCP tool + /api/v1/pane/open route so agents can open editor panes
- feat(trust-center): service OAuth 2.0 client scaffold — Authorization Code + PKCE (loopback) and Device Flow per RFC 8252/7636/8628/9700, with account.oauth.* RPCs; gated on per-provider client ids (inert until provisioned or supplied as BYO)
- fix(tabs): increase tab padding to match VS Code feel; resize live while typing during rename
- feat(muxbus): delivery hierarchy P1+P2 — agent ID injection, URL fix, cloud push subscriber
- fix(agent): tool live-tail skips system chunks — shows last stdout/stderr or elapsed timer while waiting
- fix(release): use only the changeset title line in VERSION_HISTORY, not every body line
- feat(agent): render AskUserQuestion as an interactive panel and deliver the answer to the agent
- fix(markdown): make the table-of-contents reactive to streaming text


## 0.45.0 — 2026-06-14

- fix(container): thread global_output_zone through the container-exec output path (publish_line) so main compiles — semantic merge conflict between #1399 and #1357 (#1401)
- fix(linux): floater drag uses JS-driven positioning (mirrors macOS) so redock hover + drop work
- feat(agent-pane): responsive aux info tiers + color system
- fix(css): pointer cursor on all scrollbar thumbs — global WebKit, xterm, OverlayScrollbars, Monaco
- fix(scripts): import-agents rehydrates Claude sessions into the isolated CLAUDE_CONFIG_DIR home so resume actually replays the conversation (history store P0)
- fix(history): scan AgentMux-isolated Claude homes so the history browse surfaces agent conversations, not just global ~/.claude (history P1a)
- feat(history): clear/delete past sessions — history.Delete + history.Clear RPCs remove native transcripts (history P1b)
- diag(agent-pane): log parent container + detached child + ancestry the instant replaceChild would throw, to finally name the reconcileArrays crash component
- fix(agent-pane): disable per-block OverlayScrollbars on streaming markdown — the actual cause of the replaceChild crash (#1326), found via the new diagnostic
- fix(term): reclaim dead space to the right of terminal text at all zoom levels
- feat(statusbar): GPU status indicator — enabled/disabled + driver info
- feat(agent-pane): persistent shell node — ShellNode type, reducer, PersistentShellBlock component and styles (Phase 1 frontend skeleton)
- fix(agent-pane): idle-send messages no longer flash in the queued zone
- feat(agent): fork prompt for parallel sessions — detect active panes and offer named fork instead of silent collision
- fix(layout): resize border no longer triggers pane tear-off
- **Root cause:** The resize handle (6 px, centered at the pane boundary) overlaps
- 1.5 px with the top of the adjacent pane's header. In that overlap zone the
- resize handle wins via `z-index: 3` vs the header's `z-index: auto`, but under
- WebView2 timing edge cases (layout recomputing during a reactive update,
- subpixel rounding at the boundary) the header occasionally received the
- `mousedown` instead — starting a pragmatic-dnd drag that set
- `_currentDragPayload`, which the `CrossWindowDragMonitor` then interpreted as a
- tear-off request.
- **Fixes applied (both in `TileLayout.win32.tsx`):**
- 1. `ResizeHandle.onPointerDown` now calls `event.preventDefault()` before
-    `setPointerCapture`. `preventDefault` on `pointerdown` suppresses the
-    subsequent `mousedown` event; since HTML5 drag-and-drop requires `mousedown`
-    to start, no drag can initiate from a press on the resize handle even if an
-    underlying element would otherwise react.
- 2. `DisplayNode.canDrag` now rejects drags whose initial pointer position
-    (`input.clientX/Y`) falls within the ±halfSize zone of any resize handle's
-    `centerPx` (converted to display-container-local coordinates). This is
-    defense-in-depth for the race: if the pointer barely misses the handle
-    element and lands on a header pixel near the border, the drag is cancelled
-    before `onDragStart` ever sets `_currentDragPayload`.
- Tear-off remains fully functional when dragging from inside the pane header
- away from the border zone.
- fix(gpu): bundle SwiftShader software-GL fallback on Windows
- fix(package): copy SwiftShader DLLs into portable runtime (follow-up to #1344)
- fix(bashwrap): collapse lone CR sequences so spinner animations don't render as one line per frame
- feat(container): add container_image, container_volumes, container_name to AgentDefinition schema and RPC types (Phase 0)
- fix(agents): surface the real cause of a failed agent run (rate-limit/auth/OOM/crash) instead of an opaque exit code
- fix(gpu): embed supportedOS manifest so Windows reports the true OS version — fixes GPU process crash
- feat(container): add Dockerfile and CI workflow for agent-claude image
- feat(agent-pane): context window fill bar in composer strip
- feat(agent-pane): persistent shell node Phase 2 — backend + MCP tool
- feat(container): Phase 2 — wire agentinput/agent.send to docker exec for container agents
- fix(agent): remove bookmark feature; right-click now shows standard tile context menu
- **What changed:**
- The bookmark feature has been removed from the agent pane:
- - **Right-click on agent feed body** now shows the standard split-right / split-left /
-   float / close tile context menu — matching terminal and other pane types.
-   Previously `DocumentRow.handleContextMenu` intercepted every right-click on the
-   feed body and replaced the tile menu with a bookmark-only menu, making the standard
-   tile actions unreachable from the agent pane body.
- - **Tool expansion overlay** no longer shows a Bookmark button in the action bar.
- - **Node hover strip** no longer shows a bookmark icon on row hover.
- - **Ctrl+B** no longer opens a bookmarks panel in the agent view.
- - **'b' key** on a focused row no longer triggers a bookmark action.
- **Files deleted:**
- - `frontend/app/view/agent/hooks/useBookmarks.ts`
- - `frontend/app/view/agent/components/BookmarksPanel.tsx`
- - `frontend/app/view/agent/styles/_bookmarks.scss`
- **Files modified:** `agent-view.tsx`, `agent-view.scss`, `DocumentRow.tsx`,
- `NodeHoverStrip.tsx`, `ToolOverlayActions.tsx`, `ToolBlock.tsx`,
- `ToolBlockOverlay.tsx`, `AgentDocumentView.tsx`, `AgentDocumentVirtualList.tsx`,
- `useAgentKeyboard.ts`, `types.ts`, `gotypes.d.ts`.
- fix(agent): remove keyboard hint line; soften input focus border
- Removes the "Enter to send • Shift+Enter for newline • Esc to clear / stop"
- hint line from the agent pane composer footer — it consumes vertical space
- without adding value for returning users.
- Changes the textarea focus border from full `--accent-color` to
- `color-mix(in srgb, var(--accent-color) 40%, transparent)` — a lighter
- variation of the pane-selected border color that stays visually connected
- to the theme without competing with the pane focus ring.
- fix(term): make scrollbar thumb always visible and clickable
- fix(term): fix xterm paste truncation — chunked send, larger input buffer, BPM on by default
- fix(macos): window drag and right-click context menus now coexist on the title bar
- The macOS title bar used `-webkit-app-region: drag` so the OS could move the
- window, but Chromium swallows every event (including `contextmenu`) on those
- regions — so right-click context menus never fired on empty title-bar space,
- and the only workaround broke dragging. Switch macOS to the JS-driven drag
- model already used on Linux: the header stays HTCLIENT (right-click works
- everywhere) and a left-button-only drag is handed to the host, which runs a
- manual move loop — pumping the drag events and repositioning the window until
- the button is released — with no patched libcef.
- Dragging the window and right-clicking the title bar now both work on the same
- surface.
- fix(agent): inject Bash(agentmux-bashwrap *) into permissions.allow so bashwrap exec is not blocked
- fix(agent): write-state schema v2 — replace nodes[] snapshot with a lightweight overlay + NDJSON restore to eliminate the renderer OOM crash. v2 restore is scoped to same-block reopen (the OOM-critical path); cross-block "structural continuation" falls back to NDJSON replay until a unified per-agent log lands (follow-up).
- feat(blockfile): output.idx byte-offset index for O(1) line seek
- Adds a lazily-built, self-validating byte-offset index (`output.idx`) so
- `blockfile:read_range` can seek directly to a requested line range instead of
- loading the whole `output` file and slicing by line number.
- The index is a pure cache of `output` with no incremental mutation: an 8-byte
- header records the output size it was built for, and the read path rebuilds it
- (one streaming scan) only when the output size changes. Because it is always
- derived from the current output in one shot, it cannot desync, mishandle
- chunk-split lines, or miscount blank lines. It indexes non-blank lines to match
- the reader's addressing, is gated to non-circular files, and falls back to the
- previous full-scan path on any error.
- fix(scroll): stickToBottom can now disengage on short conversations
- fix(bashwrap): keep CONIN writer alive until after child.wait() — prevents CTRL_C_EVENT exit 130 on Windows
- fix(term): restore URL hover in terminal pane
- fix(term): file path links now open in Explorer/Finder on click
- fix(term): clicking a directory path opens it; file paths reveal in parent
- fix(block): focused ring falls back to accent when agent color is unusable; 'Terminal' is not an agent id
- fix(bashwrap): wrap commands in a /dev/null brace-group redirect instead of exec </dev/null — the exec form closed the child's ConPTY console input and ConPTY killed every streamed bash command with exit 130 before it ran; the group redirect gives stdin-readers EOF without firing ctrl-c (#1368)
- fix(term): xterm-6 terminal scrollbar is clickable and shows the default cursor — lift the overlay scrollbar above the link-layer canvas (z-index) and force cursor:default; retire the dead xterm-5 fit/reservation + native-scrollbar code and add a CDP hit-test smoke guard (#1369, #1370)
- fix(term): remove the 5px term-connectelem margin that framed every terminal pane with block-background gaps on all four sides — the terminal now fills the block body edge-to-edge
- fix(security): strip ipc_token from renderer URL and denylist secret keys in get_env
- fix(term): terminal scrollbar sits flush against the pane's right edge — grow .xterm to fill the flex connect width so the overlay scrollbar (anchored right:0) no longer floats a zoom-varying sub-cell remainder away from the edge
- chore(srv): remove dead Go-port modules, unused subtle dep, and Tauri event constants
- chore(cruft): remove dead chat view, orphaned assets, Go-era configs
- fix(tear-off): keep the pulsing-brain splash covering the whole window bootstrap until content has settled, then cross-fade — instead of removing it mid-mount, which exposed the bare-chrome/empty/piecemeal-mount flashes (most visible on tear-off)
- chore: adopt Node 24 / npm 11 toolchain; drop unused color dep
- fix(scripts): import-agents.sh skips bad/old source DBs instead of aborting; strip CRLF from slug
- fix(dev-badge): show DEV only under task dev, not on portable/release builds — self-identify build type by exe path, not the leaked AGENTMUX_RUNTIME_MODE env
- fix(build): agents always run the app's own bashwrap, not a stale system-PATH copy — dev build now bundles agentmux-bashwrap into the runtime tools/bin, and the sidecar PREPENDS the bundled (version-locked) tools dir to the agent PATH instead of appending it (was the exit-130 root cause: a stale Downloads-portable bashwrap on the system PATH shadowed the fixed bundled one)
- feat(registry): add session_id to named-agent record (schema v2, lazy-bump)
- feat(registry): global agent-definition store (cross-channel P0.2a)
- feat(registry): cross-channel agent definitions write-mirror + read-first (P0.2b+c)
- feat(registry): backfill existing agents into global store (cross-channel P0.2d)
- refactor(registry): decouple instance working-dir base from registry root (cross-channel P0.3a)
- chore(diag): log which agentmux-bashwrap an agent will run at spawn — info when the bundled (version-locked) binary is used, WARN when it's missing and the agent will fall through to a possibly-stale system-PATH copy. Cross-check with agentmux-bashwrap --version (already supported). Cheap guardrail for the stale-binary trap (RETRO_BASHWRAP_STALE_BUNDLE_2026_06_13)
- feat(registry): re-root instance registry to global shared dir + scan all channels (cross-channel P0.3b)
- feat(registry): per-record source agents base for cross-channel workdir reconstruction (P0.4)
- fix(registry): cross-channel agent backfill now captures ALL existing agents — the one-shot definition migration was skipping whole DBs on a missing column (older schemas lack container_*), never scanned dev/ branches, and wrote an unconditional one-shot marker after that incomplete pass. Now: schema-resilient column handling (PRAGMA-introspect, default missing), scans channels AND dev, and a versioned marker that re-runs once so existing users recover their agents (Qooma, etc.) cross-channel+version. See ANALYSIS_CROSS_CHANNEL_AGENT_RETENTION_2026_06_13
- docs(architecture): add canonical code-anchored agent-data + cross-channel overview; mark 5 overtaken specs SUPERSEDED in place (banner → canonical doc) instead of deleting, since live code comments + kept specs cite them as design rationale
- fix(registry): anchor instance migration on the global agents root so "My Agents" repopulates cross-channel (instances; complements #1391's definitions fix)
- fix(linux): capability-probed ANGLE backend precedence (hardware Vulkan → hardware GL → SwiftShader) — fixes burst-paint terminals and enables hardware WebGL on VMware/SVGA3D (and any no-Vulkan-but-has-GL) guests, with no vendor gate
- fix(launcher): isolate each local build as its own AgentMux instance — bake a per-build BUILD_ID into the data-dir channel (data dir + cef-cache + pipe now all per-build) and make a nested portable ignore the leaked ambient AGENTMUX_CHANNEL. Completes #1315 (which fixed only the pipe; cef-cache stayed per-branch). Safe now that agents + auth are global (#1387-#1393).
- fix(agents): surface cross-channel agents in "My Agents". Fix the live registry mirror to anchor on the GLOBAL workspace root (the live-write twin of #1393 — newly-created agents were silently dropped as "not representable"), and source the My-Agents list from the global registry (deduped by definition+name, enriched with local running state, local-only agents appended) so agents created in any build/channel/version appear.
- feat(agent): globalize agent transcript so cross-channel agents load their conversation history


## 0.44.1 — 2026-06-10

- fix(cef): low-memory pause page Resume button was inert (double-quoted JS string inside a double-quoted onclick attribute) — wire it via a <script> + addEventListener so OOM-paused windows can actually resume
- fix(agent-pane): replace remaining <Index> with <Key> in virt list and <For> with <Index> in DiffViewer to close replaceChild crash class (#1326)


## 0.44.0 — 2026-06-10

- perf(pane-focus): skip updateTree for FocusNode + drop diag console.logs
- Two small, all-cross-platform wins on the click → focused-border-paint
- chain (issue #1136, full analysis in
- `docs/analysis/ANALYSIS_PANE_FOCUS_PAINT_LATENCY_2026-05-28.md`):
- - **Skip `updateTree()` for `FocusNode` actions**
-   (`frontend/layout/lib/layoutModel.ts`). The reducer previously ran
-   a full rebalance + per-leaf transform recompute after every action.
-   `FocusNode` only mutates `treeState.focusedNodeId` — topology, sizes,
-   and per-leaf transforms are unchanged. The reactive `isFocused` memos
-   still get notified via the `localTreeStateAtom._set` immediately after.
-   Savings scale with #panes-per-tab; the dominant synchronous cost on
-   the click path is gone.
- - **Drop the two diagnostic `console.log`s in `handleChildFocus`**
-   (`frontend/app/block/block.tsx`). `getElemAsStr(event.target)` walked
-   the DOM on every focusin event; the unused `getElemAsStr` import is
-   removed too.
- No platform `cfg` / `*.linux.tsx` gates; benefits every platform
- uniformly.
- fix(term): predictive-echo — short stall cooldown so a slow rAF doesn't lock predictions out for 1.2 s
- The user-visible symptom on Linux: type a sustained burst, see ~10
- chars, then ~1 s of nothing, then a huge burst of all the accumulated
- chars. Holds even with `--ozone-platform=x11` (PR #1241) because rAF
- *occasionally* still stalls past 600 ms on broken Mutter/Chromium GPU
- handoff.
- The state machine in `predictive-echo.ts` had two rollback paths
- sharing one cooldown:
- - **`reconcile()` rollback** (line ~182): PTY echoed bytes that didn't
-   match the prediction — a real divergence. Penalising with the full
-   `cooldownMs` (1200 ms default) makes sense; it rides out a mode
-   change without thrash.
- - **`sweep()` rollback** (line ~197): no echo arrived within
-   `predictTimeoutMs` (600 ms default) — *not* divergence, just a slow
-   echo. Penalising this with the same 1200 ms was wrong.
- The Linux symptom is exactly the second case looping:
- 1. User holds key, ~12 chars get predicted+painted in the first 600 ms
-    (~20 Hz key-repeat × 50 ms/key = 600 ms).
- 2. The next rAF stalls past 600 ms (we measure occasional rAF gaps to
-    ~1 s on Linux even after #1241).
- 3. `sweep()` fires → `rollback()` erases the painted chars +
-    `enterCooldown()` sets a **1200 ms** dead zone.
- 4. For the next 1.2 s, every keystroke goes through `observe()`
-    instead of `paint()` — nothing visible — while chars accumulate.
- 5. Cooldown ends → re-arms → backlog pours out at once.
- This PR splits the cooldown into two:
- - `cooldownMs` (divergence) — unchanged default 1200 ms.
- - `stallCooldownMs` (sweep timeout) — new default **100 ms**.
- Sweep now calls `enterStallCooldown(now)`. The next rAF cycle resumes
- painting almost immediately. The 100 ms default is hardcoded; a
- per-platform `stallCooldownMs` constructor option exists for tests.
- Tests: convergence + the 17 existing predict-echo tests still pass;
- added one new test specifically covering the stall path (sweep
- rollback should re-paint within ~150 ms, not be stuck for ~1.2 s).
- Spec: docs/specs/SPEC_TERMINAL_PREDICTIVE_LOCAL_ECHO_2026_05_31.md
- (§7.3 — cooldown split into divergence vs stall).
- fix(agent-pane): fix virtualized layout under zoom != 1 (Phase 4 - single zoom-normalize at the measure boundary)
- feat(notify): sound notifications subsystem with turn-complete sound
- feat(notify): per-tool-call subliminal tone voice
- fix session-digest shorten summary to 10 words
- fix(virt): accumulate tool chunks in RAF buffer to prevent replaceChild crash
- feat(topbar): 3-tier progressive collapse — drop labels before overflow
- fix(virt): advance streaming-buffer frontier to cap <Index> at 50 — prevent replaceChild crash across turns
- fix(virt): defer SessionEnd, batch HistoryLoaded, Show-guard streaming buffer
- fix(scripts): import-agents.sh — scan version dirs for channel instead of deriving from git branch
- docs(linux): catch up BUILD.md, README, cef-build guide, and new linux.md operator guide
- feat(app-api): agent.define HTTP+WebSocket endpoint to create/upsert agent definitions with system_prompt, env, and model support
- docs: prominent early-alpha warning at top of README and in MSIX manifest
- Adds a callout to the top of README.md and updates the AppxManifest
- Description so the Microsoft Store listing carries the same disclaimer.
- Canonical wording lives in
- docs/specs/SPEC_EARLY_ALPHA_WARNING_2026_06_05.md.
- fix(floating-pane): restore JS-driven drag on macOS (BeginWindowDrag not available in dev)
- fix(floating-pane): dwell + velocity gate prevents accidental redock on fast transit
- feat(providers): register muxcode as a first-party provider
- fix(topbar): implement tier-3 overflow — clipped pinned icons now route to …more dropdown
- fix(my-agents): repair missing definitions in db_agents; add Created/Last Launch/Last Active timestamps to My Agents cards
- fix(topbar): reliable moreBtnW via always-mounted probe; remove dead tooIconOnly signal
- fix(topbar): restore labeledW===0 guard to prevent transient false-positive on first measure
- fix(topbar): pin/unpin context menu for clipped widgets; observe more probe; remove dead import
- fix(linux/macos): floater & secondary windows honor window:transparent (were opaque-black by construction)
- fix(launcher): rename dev-portable channel to local; use build label in pipe hash so successive task package runs start independent windows
- feat(agent-pane): colorize tool names, bash commands, streaming chunks, section headings, thinking blocks
- fix(agent-pane): Send Now panel always visible during stream stall + replaceChild crash on consecutive cap-advances
- fix(agent-pane): virtual head Key→Index — eliminates replaceChild crash on rapid window shifts
- fix(agent-pane): hold expanded tool on hover; expand Glob results by default
- feat(scripts): import-agents wires real Claude sessions so imported agents resume their conversation
- fix(agent-pane): replace For with Index in ChunkList to close the last replaceChild crash site
- fix(build): bake data channel via rustc-env so a channel change forces a rebake instead of serving a stale incremental cache


## 0.43.1 — 2026-06-06

- feat(window-drag): smooth floater header drag via host-side Win32 native move loop (#1280)

## 0.43.0 — 2026-06-05

- feat(macos): package:macos — signed .app/.dmg with CEF Helper app
- feat(macos): patched CEF 148 framework + per-type helpers fix the renderer on macOS 26
- fix(macos): lean notarized DMG (ULMO/LZMA + strip + locale trim) — 167MB
- feat(macos): launcher-owned instant splash + launcher as packaged entry point
- fix(cef): guard CreateWindowTask against null client (CrBrowserMain SIGABRT on multi-window tear-off)
- fix(macos): stop SIGABRT on window close (try_close_browser vs window.close); bundle schema; drop dead per-type helpers
- fix(macos): gate host.set_focus calls to Windows/Linux — stops SIGABRT on pane drag
- perf(linux): default to XWayland (X11 ozone) — 5–8× fewer frame stalls
- Linux CEF 146 (Chromium 146) on Mutter (GNOME) has broken native-Wayland
- GPU buffer negotiation — Chromium logs
- `WaylandZwpLinuxDmabuf::OnTrancheFlags Not implemented` at startup and
- then responds `LayerTreeHostImpl::DidNotProduceFrame` to ~89 % of
- Mutter's `BeginFrame` requests. The renderer's `requestAnimationFrame`
- callbacks (including predictive local echo's render path, #1223) are
- gated on those frames, so typing visibly hangs and pumps out on key
- release.
- Setting `--ozone-platform=x11` routes the renderer through XWayland's
- X11 present path — the wire-format Linux Chromium has shipped
- reliably for years. Measured locally on the same host
- (`scripts/capture-trace-ipv6.cjs` + CDP `Profiler.start`, 10 panes,
- sustained held key):
- |                 | Wayland (native) | XWayland (this PR) |
- | --------------- | ---------------- | ------------------ |
- | rAF firing rate | 2.5 Hz           | **6.4 Hz**         |
- | rAF gap p50     | 138 ms           | 136 ms             |
- | rAF gap p95     | 1182 ms          | **224 ms**         |
- | rAF gap max     | 8280 ms          | **1024 ms**        |
- p50 is unchanged (the 136 ms median is the residual per-frame Blink/CC
- compositor cost — separate work). p95 and worst-case drop **5×** and
- **8×**: no more "hold a key, nothing happens, release, dump." VSCode
- on the same machine (Electron 39 / Chromium 142) sits on the XWayland
- path by default and runs smoothly here — this PR brings the AgentMux
- runtime onto the same well-trodden path until native Wayland is fixed
- upstream.
- `AGENTMUX_OZONE_PLATFORM=wayland` opt-out remains for regression
- testing the native-Wayland path (which will be revisited once the CEF
- 148 binary distribution lands for Linux — the source bump is already
- in main, #1221, but the patched libcef.so needs a rebuild).
- Not a complete fix for full VSCode parity — the residual 136 ms median
- is per-frame compositor work that still needs CSS layer-tree audit
- follow-ups — but this is the largest single Linux user-visible win
- since predictive echo (#1223) and removes the worst pathological
- stalls.
- feat(providers): add Qwen Code provider
- feat(macos): notarized CEF 148 DMG — patched renderer, launcher splash, DCHECK-off build
- fix(codex): functional codex provider (launch args, gpt-5.4 model, turn-boundary session_end)
- fix(agent-pane): remove open/close pane animations, thicken high-contrast scrollbars, drop tool ok label
- fix(auth): auto-focus OAuth code box + strip OSC-8 escapes so Claude login code lands
- fix(gemini): stop Claude model leak + map turn-end to session_end
- fix(macos): move hamburger menu to far-right of title bar; mirror right-anchored menus
- fix(build): guard bundled CEF version against linked cef crate; surface a user-facing dialog on CEF init failure instead of a silent splash
- fix(agent): status-bar token stats — record claude usage (cache-inclusive)
- fix(agent-pane): HMR-safe useProcessCount RPC guard
- feat(launcher): log instance_claim isolation telemetry and key the splash window class per instance; document isolation invariants (I1-I6)
- fix(agent-pane): restore scroll-to-bottom when a pane returns from hidden
- docs(arch): replace ASCII architecture diagram with SVG (clean alignment + cardinality + brand colors); sweep stale CEF 146 -> 148 across README, host metadata, .cargo/config.toml example, CEF_ARCHITECTURE.md
- fix(macos): survive external accessibility queries (Magnet/Synergy) without crashing
- fix(window): collapse widget labels then shrink tabs when the title bar is crowded
- feat(macos): native menu bar (File/Edit/View/Window/Help) + name dev instance 'AgentMux DEV'
- docs(arch): SVG readability + accuracy — light surface for cross-theme rendering, 2-line legend (no overflow), launcher cardinality bumped from per-channel to per-(channel, version) per the I1 isolation invariant
- fix(auth): run Claude login under a PTY so the CLI survives to receive the OAuth code
- revert(arch): restore the original architecture SVG from PR #1258 (the one that renders dark on GitHub dark theme) — undoes the readability fixes from #1264 that made it permanently light
- fix(macos): window close now exits the instance instead of hanging hidden
- feat(tab): VSCode-style flush tabs + folder content surface
- refactor(agent-pane): retire the TanStack virtualizer; render the agent pane from the layout-reducer slice (Phase 3)
- fix(auth): clearer 2-step Claude login box with paste-to-submit
- fix(auth): single-flight login CLI lifecycle — supersede-kill + timeout reaper
- fix(agent): stop and drop subagent file watcher on agent unregister
- fix(linux): patch cef-dll-sys to AgentU-asaf/cef-rs fork to restore --features patched-libcef on CEF 148
- fix(agent): own tool_chunk sub at body scope; drop dead detached login spawn
- fix(linux): bundle CEF 148 Vulkan SwiftShader + headless resources so renderer process can start
- fix(macos): native close button on the DevTools window
- fix(dev): frontend-load error Retry navigates to the real URL + auto-retry
- refactor(drone): store-backed draft graph for fine-grained canvas reactivity
- feat(drone): pan/zoom canvas, zoom-aware node drag, zoom/fit controls
- feat(drone): top emoji node-type bar + drag-from-bar onto full-bleed canvas
- feat(linux): launcher in the AppImage launch path + PR_SET_PDEATHSIG reap parity (A0)
- fix(auth): macOS Claude login completes — detect Keychain-stored creds
- fix(drone): inspector title tracks selected node (was stale)
- feat(linux): Unix-domain-socket IPC + reducer + saga coordinator on Linux (A1)
- feat(drone): port-based drag-to-connect wiring with typed/acyclic validation
- fix(auth): shared provider auth dir; restore the validate-the-dir-you-run-in invariant
- fix(a11y): keep loading spinners spinning under reduced-motion (macOS)
- fix(virt): batch StreamFlush dispatches to prevent replaceChild crash
- feat(drone): inline in-node parameter editing — remove right-side inspector
- feat(error-pane): copy-on-highlight with cursor tooltip
- fix(tabbar): move fill inside scroll so empty tab-bar space is draggable
- fix(error-pane): copy-on-highlight with tooltip and full-height stack
- docs: prominent early-alpha warning at top of README and in MSIX manifest
- Adds a callout to the top of README.md and updates the AppxManifest
- Description so the Microsoft Store listing carries the same disclaimer.
- Canonical wording lives in
- docs/specs/SPEC_EARLY_ALPHA_WARNING_2026_06_05.md.


## 0.42.0 — 2026-06-02

- feat(macos): package:macos — signed .app/.dmg with CEF Helper app
- feat(macos): patched CEF 148 framework + per-type helpers fix the renderer on macOS 26
- fix(macos): lean notarized DMG (ULMO/LZMA + strip + locale trim) — 167MB
- feat(macos): launcher-owned instant splash + launcher as packaged entry point
- fix(cef): guard CreateWindowTask against null client (CrBrowserMain SIGABRT on multi-window tear-off)
- fix(macos): stop SIGABRT on window close (try_close_browser vs window.close); bundle schema; drop dead per-type helpers
- perf(package): strip source maps from release portables (~28 MB saved)
- fix(host): gate renderer OOM recovery on system memory — pause instead of false give-up
- fix(host): match dev localhost origin in crash-recovery URL reuse
- fix(agent-pane): normalize zoom in virtualizer measurement — fixes history overlap
- fix(build): bundle CEF runtime from target/release — deterministic, version-matched
- fix(agent-pane): set data-index before measureElement so all rows are observed (fixes virtualization overlap)
- perf(agent-pane): skip layout of collapsed tool overlays via content-visibility (cuts zoom/scroll relayout ~10x); guard virtualizer against undefined virtual item
- feat(agent-pane): add layout state-machine slice (Phase 0 — pure reducer + store + tests; no wiring)
- fix(agent-pane): keep tool body visible during collapse animation (content-visibility allow-discrete)
- feat(agent-pane): Phase 1a — pure currentExpansion mapper + via:default for the layout slice
- feat(agent-pane): Phase 1b — populate layout slice expansion from the live document (dev shadow)


## 0.41.1 — 2026-06-01

- fix(launcher): include build version in pipe name hash — two releases no longer share single-instance domain


## 0.41.0 — 2026-06-01

- fix(window): canonical label-based window resolution (P1)
- Route minimize / maximize / drag / browser-pane-parent through the canonical
- `resolve_window_hwnd(label)` instead of `find_own_top_level_window`, which
- returns the process's first-visible top-level — the floater when one exists,
- so those actions hit the wrong window.
- Also fixes redock-onto-main silently failing (no landing ghost, no dock): a
- warm-pool window promoted on-screen to serve as main keeps its `window-pool-*`
- label in the HWND cache while `main` is left with no live HWND, so
- `resolve_window_at_cursor` handed back the stale pool label and it never matched
- the target window's frontend `main` identity. It now resolves the
- cache-independent main frame (`find_main_window`) as `main` even when the
- reverse-map label is a lingering pool label. Adds permanent `redock-resolve`
- and `browser_pane` lifecycle instrumentation (kept, per the regression history).
- docs: spec for integrating the launcher into macOS/Linux task dev (Phase 7)
- feat(linux): floating-pane tear-off — chromeless floater (Phase A, mirrors macOS #1182)
- On Linux, tearing a pane off used to produce a full workspace window
- (tab bar + widget bar). Now it produces a chromeless floating window —
- "just the pane" — matching Windows and macOS (the latter shipped this
- in #1182).
- One-file frontend change in
- `frontend/app/drag/CrossWindowDragMonitor.linux.tsx`:
- - Pane branch in `performTearOff` now calls
-   `open_floating_pane_window` (chromeless), mirroring the win32 and
-   darwin siblings. Imports `measureSourcePaneSize` from the shared
-   helper and uses it to size the floater at the source pane's
-   rendered size (not the parent window's outer size). IPC-first /
-   mutate-on-success ordering matches the win32 reference (Reagent
-   P1 on #1073).
- - Tab branch unchanged. Tab tear-off still spawns a full top-level
-   instance with its own taskbar entry.
- No backend work: #1182 already widened the
- `agentmux-cef/src/commands/floating_pane.rs` non-Windows branch
- from "not yet implemented" to a real implementation that runs
- identically on Linux and macOS. Secondary windows on Linux are
- already frameless CEF Views windows (`window_create_top_level
- frameless=true`), and the chromeless renderer
- (`<FloatingPaneWorkspace>`) is purely a function of the
- `?floatingPaneId=` URL param — both platform-agnostic.
- Phase A scope only. Owned-window lifecycle (Gtk `transient-for` +
- `skip-taskbar-hint` + `destroy-with-parent`), JS-driven header drag,
- and floater redock are Phase B+ (tracked separately).
- Spec: docs/specs/SPEC_LINUX_FLOATING_PANE_TEAROFF_2026_05_30.md
- docs(analysis): blur audit — backdrop-filter is not an input-first hotspot (input-first 0.3, #1161)
- feat(launcher): drive srv and host via agentmux-launcher on macOS/Linux task dev (Phase 1)
- fix(linux): floating-pane header drag — use compositor IPC instead of polling
- After the Phase A chromeless floater landed, the floater appeared at the
- drop point but its header could not be dragged. The existing handler in
- `floating-pane-workspace.tsx` is polling-based: on `mousedown` it reads
- `get_window_position`, then on each `mousemove` it calls
- `set_window_position`. That round-trip is correct on Windows
- (SetWindowPos in physical px) and on macOS (CEF Views `set_bounds`),
- but on Wayland the compositor forbids client-driven top-level
- repositioning, so `set_bounds` is a no-op for position. IPCs fire at
- ~20ms cadence — the window never moves.
- Fix: branch on Linux at the top of the header `mousedown` handler and
- fire a single `start_window_drag` IPC, mirroring the main window's
- `useWindowDrag.linux.ts`. That routes through the patched CEF
- `BeginWindowDrag` → `WmMoveResizeHandler::DispatchHostWindowDragMovement`
- → `xdg_toplevel.move`, handing the drag to Mutter until mouseup. No
- polling, no `set_bounds`. Same IPC the main title bar already uses — no
- new backend surface.
- Windows and macOS branches unchanged.
- fix(linux): tear-off — delete docked layout node after IPC succeeds
- Phase A left a P1 from reagent's review on PR #1188: the win32 and
- darwin tear-off paths both call `treeReducer(DeleteNode)` after a
- successful `open_floating_pane_window` so the pane doesn't render
- twice (once in the source tab, once in the floater), and the linux
- file omitted that step. `TearOffBlock` moves the block server-side
- but the source layout's local tree still references the layout node
- until SolidJS reconciles a new tree — so the docked pane stays
- visible.
- Fix: port the same `getLayoutModelForStaticTab` → `DeleteNode` block
- from `.darwin.tsx` (lines 226-236) into the linux file's success
- branch, and change the error branch to `return` instead of falling
- through (matching darwin/win32 — if the IPC failed there is nothing
- to clean up locally, and we don't want to delete the layout node when
- the user can still see the docked pane).
- Also adds the matching imports
- (`getLayoutModelForStaticTab`, `LayoutTreeActionType`,
- `LayoutTreeDeleteNodeAction`).
- docs(spec): terminal flow control (PTY backpressure) design — input-first (#1161)
- fix(linux): tear-off — use DOM screen coords instead of get_cursor_point
- reagent CHANGES_REQUESTED on PR #1188 caught a P1: the
- `agentmux-cef` host command `get_cursor_point` is a Windows-only
- `GetCursorPos` wrapper — on non-Windows builds (Linux, macOS) it
- returns `{x:0,y:0}` (drag.rs:211-212). The linux dragend handler was
- threading those zeros into `open_floating_pane_window` as the
- floater's top-left, so every Linux pane tear-off opened pinned to the
- screen's top-left corner instead of the drop point.
- The `.darwin.tsx` sibling already solved this by reading
- `DragEvent.screenX/screenY` straight out of the DOM event (top-left
- origin, CSS px = DIP — exactly what CEF Views positioning expects).
- Port that fix verbatim to the linux file:
- - `handleDragEnd` captures `dropX = e.screenX`, `dropY = e.screenY`
-   before the 50ms settle.
- - `handleCrossWindowDragEnd` signature grows `dropX, dropY` params;
-   the `get_cursor_point` invoke is gone.
- - `cursorPoint` is now `{x: dropX, y: dropY}` — same shape, correct
-   source.
- Also clears the stale P2 doc-comment at `floating-pane-workspace.tsx`
- header: clarified that on Linux the JS-driven drag fires
- `start_window_drag` (compositor-driven) rather than the
- `get/set_window_position` polling used on Windows/macOS.
- After this commit the only remaining `get_cursor_point` invoke is in
- the win32 sibling, where it is correct.
- fix(linux): tab tear-off anchor — drop DPR scale now that screenX is DIP
- reagent P2 against `edda8911` on PR #1188: the tab-anchor in
- `.linux.tsx` does `screenX - grabOffset.x * dpr`, which was correct
- when `screenX` came from `get_cursor_point` (Windows-style
- `GetCursorPos` returning physical px). The prior commit on this PR
- switched `screenX/Y` to DOM `e.screenX/Y` (CSS px = DIP) to fix the
- floater-at-screen-origin bug — but the tab-anchor multiplier still
- assumed physical px. On HiDPI Linux that double-scales the grab
- offset, placing the tab tear-off window off by the grab-offset
- amount; harmless only at dpr=1.
- Fix: drop the `* dpr` on both axes. Both `screenX/Y` and
- `grabOffset.x/y` are now DIP, and CEF Views positions in DIP on
- Linux, so plain subtraction is correct. The `* dpr` survives in the
- win32 sibling, where it's still right (`get_cursor_point` returns
- physical px there).
- Updated the inline comment to spell out the DIP arithmetic and why
- the win32 sibling diverges.
- fix(ui): canonical maximize/restore icons + tighter hamburger
- feat(dnd): file drop on terminal + agent panes (phase 1)
- fix(macos): show the AgentMux instance in the Dock (set Regular activation policy)
- test(bench): term key-repeat hiccup diagnostic (CDP frame/longtask/mark capture) — input-first (#1161)
- docs(analysis): agent app API + amux CLI for open-in-editor
- fix(cef): never request OS credential/keychain access in any runtime mode
- feat(packaging): Microsoft Store MSIX packaging for the CEF app (task package:msix)
- refactor(term): remove the Stage-1 RAF write-coalescer (double-rAF) — xterm RenderDebouncer is the only frame gate (input-first #1161)
- feat(agent-pane): new-message enter animation — swift fade+slide on streaming rows
- perf(agent-pane): incremental streaming-markdown render
- chore(infra): remove dead speculative CDK source for the never-deployed webhook stack
- fix(agent-pane): cap tool-output rendering to bound conversation DOM
- chore: delete dead db/migrations-* legacy SQL files (superseded by inline flat schema)
- fix(agent-pane): byte-cap single huge lines in tool output
- fix(agent-pane): gate send-now zone on an interruptible turn
- fix(agent-pane): hide tool-overlay header while running
- perf: drop sysinfo cascade-diagnostic instrumentation
- Commit ac70ff59 (2026-05-28) added temporary diagnostic instrumentation to
- the sysinfo broadcast hot path — two `tracing::warn!` calls in
- `Broker::publish` (one per missing-client branch, one per zero-routes
- sysinfo branch) and two per-tick `console.log("[fe] sysinfo:* handler …")`
- emits in the status-bar widgets (`SystemStats`, `BackendStatus`). All four
- were tagged "Remove once the cascade root cause lands."
- The cascade root cause has since landed. The diag is no longer needed and
- is shipping in production builds, where:
- - The two FE `console.log` calls fire every sysinfo tick (~1 Hz × 2
-   widgets) → routed through CEF's console→host bridge → synchronous
-   `tracing::info!` → disk. Locally measured at ~70k `[fe] sysinfo:*` lines
-   per day in the host log on Linux. Each emit also rides the main thread's
-   IPC bridge, adding noise to the input-first hot path.
- - The two backend `tracing::warn!` calls fire from inside the broker
-   mutex, with `event.scopes` formatted as `?` debug on every sysinfo
-   publish whose route lookup is empty.
- This commit removes all four diagnostics. The widget bodies revert to the
- shape they had pre-ac70ff59 (no diagnostic logging around the reactive
- setStats / setUptimeSecs calls). The broker's `client is None` arm
- becomes a plain early return; the zero-routes branch is deleted entirely.
- Net: 1 insertion / 29 deletions across 3 files.
- perf(block): replace `.block-mask` `backdrop-filter` with `will-change: transform`
- feat(term): predictive local echo for terminal input
- perf(cef): enable EarlyEstablishGpuChannel + EstablishGpuChannelAsync
- Adds `--enable-features=EarlyEstablishGpuChannel,EstablishGpuChannelAsync`
- to the CEF browser-process command line in
- `AgentMuxApp::on_before_command_line_processing`. Both features ship
- enabled in stable Chrome on Linux and are explicitly set by VSCode's
- Electron (confirmed via `/proc/<pid>/cmdline` on a running VSCode); CEF
- does not enable them by default.
- They (a) request the GPU process channel before the renderer's first
- paint instead of synchronously on first paint and (b) treat the channel
- establishment as non-blocking, which lets the compositor start producing
- frames against the GPU process sooner.
- ## Empirical impact (Linux Chromium-Ozone-Wayland, 10 panes, 12 s held key)
- Measured via `scripts/capture-trace-ipv6.cjs`:
- | | Before | After |
- |---|---|---|
- | `BeginMainFrame` avg | 39.1 ms | **35.7 ms** (-9 %) |
- | `BeginMainFrame` count | 12 | 12 (unchanged) |
- | Frame cadence | ~1 Hz | ~1 Hz (unchanged) |
- | `LayerTreeHostImpl::DidNotProduceFrame` | 66 | 60 |
- Small per-frame win (~3 ms / frame). The Wayland frame-production stall
- that holds the cadence at ~1 Hz under sysinfo invalidation is a separate
- problem (the renderer rejects 60+ Mutter `BeginFrame` requests as
- `DidNotProduceFrame` because xterm.js WebGL canvas writes don't surface
- as page-level dirtiness). Tracked separately; this PR is just the
- matching VSCode flag set so we're not unnecessarily off-default.


## 0.40.1 — 2026-05-30

- fix(cef): unbreak agentmux-cef compile on macOS with public cef-rs 146
- fix(macos): make task dev launchable on a fresh checkout — bundle CEF Framework + suppress keychain prompts
- fix(macos): port PR #444 traffic-light buttons — hide Win11 caption buttons on macOS, add platform-resolved window-controls
- fix(browser-pane): replay deferred create after close-drain so redocked panes always load
- fix(macos): patch NSApplication for macOS 26 Tahoe drag crash
- fix(macos): traffic-light scss stylelint comment + stale docstring on win32 move
- fix(floating-pane): maximize resizes the frontend browser, not the web-content child
- chore(perf): add input-handler sync-IPC CI guardrail (input-first I2, #1161)
- fix(dnd): suppress prohibited-cursor during cross-window tear-off on macOS+Linux
- test(perf): input-latency bench harness — multi-run baseline-delta + reporting (input-first 0.1, #1161)
- perf(airspace): skip redundant SetWindowRgn when a pane's clip is unchanged (input-first 0.3b, #1161)
- feat(floating-pane): resize floating panes by dragging edges/corners
- fix(macos): set Dock icon at runtime so task dev shows the AgentMux logo
- fix(linux): enable patched-libcef feature in build:host:linux so window drag works
- feat(window-drag): Windows title-bar drag via host-side native move loop (VS Code-smooth, zero per-move IPC)
- feat(macos): floating-pane tear-off — chromeless floater + working header drag
- docs: macOS floating-pane redock analysis + implementation plan
- docs(floating-pane): cross-platform field docs for OpenFloatingPaneArgs x/y/width/height
- feat(macos): floating-pane redock — drop a floater onto a window to merge the pane
- fix(dnd): suppress tear-off drag snapback on macOS/Linux for pane + tab
- feat(ui): fatten pane control + hamburger icons, raise pane body text default to 15px
- fix(window): gate macOS/Linux floating-pane redock resolver off Windows so the host compiles
- fix(macos): suppress AppKit drag slide-back animation on pane/tab tear-off
- fix(airspace): send overlay-clip rects in physical px so DOM overlays clip correctly over browser panes at display scale != 100%


## 0.40.0 — 2026-05-29

- feat(floating-pane): MVP re-dock — drop floater over agentmux window to redock its block
- feat(agent-pane): scrub orphan in-progress nodes on session reopen
- fix(tab-switch): fade-in opacity reveal eliminates FOUC flash + investigation spec
- fix(workspace-tabs): widen tab basis to 240px (VS Code-aligned), enable grow, floor at 100px, cap at 320px, cap tab-name input at 128 chars
- feat(agents): instance_get_by_name reads from db_agents (Phase 3b.2)
- feat(agents): instance_list no-status case reads from db_agents (Phase 3b.3a)
- feat(agents): instance_get_active_for_block resolves via block→agent reference (Phase 3b.4)
- fix(package-portable): refuse to wipe a running install
- refactor(storage): extract memory_bundles to its own module (R.3)
- docs(readme): document muxlog log helper in Quick Start
- fix(cef): resolve_frontend_base_url returns Result instead of silently emitting localhost:5173 in production
- fix(cef): bound on_render_process_terminated with a crash budget (no infinite recovery loop)
- fix(cef): auto-close crash-loop terminal page so the dead window releases its instance number
- fix(agent-pane): merge same-batch text deltas instead of dropping the update
- fix(launcher,cef): anchor asset lookup on AGENTMUX_HOME env from launcher instead of fragile current_exe()
- fix(cef): rate-limit renderer_terminated log on the crash target (100ms gap, suppressed_count rolled forward)
- refactor(storage): extract content/skills/history modules (R.4)
- refactor(storage): extract identities module (R.2)
- refactor(storage): extract Phase 3a dual_write helpers (R.5)
- refactor(storage): extract registry_mirror module (R.6)
- fix(cef): evict stale HWND from window_hwnds cache + on_before_close cleanup
- refactor(storage): extract agents module (R.1) — modularization complete
- fix(agent-pane): suppress Send-now flash by excluding Submitting from the predicate
- fix(agent-pane): collapse 3 hover events into one auto-expand panel
- build(package): ephemeral local build labels — stop committing version bumps for smoke builds
- diag(statusbar): sysinfo channel instrumentation to bisect agent-pane cascade freeze
- feat(statusbar): show local build label in the instance panel
- refactor(cef): extract window lifecycle handlers into commands/window/lifecycle.rs
- feat(agent-pane): IME composition handling + agent-keystroke perf marks + slash matcher TODO
- refactor(cef): extract window motion handlers into commands/window/motion.rs
- refactor(cef): extract window chrome handlers into commands/window/chrome.rs
- ci(perf): guardrail against layout reads in agent/term input handlers
- refactor(cef): extract window transparency/opacity handlers into commands/window/transparency.rs
- test(bench): agent composer keystroke-latency benchmark via CDP
- docs(spec): input responsiveness — terminal + agent pane structural rules + execution plan
- refactor(cef): extract window meta handlers into commands/window/meta.rs
- refactor(cef): extract window creation handlers into commands/window/creation.rs (window.rs modularization complete)
- feat(host-reducer): pane-state reducer Phase 0 — pane_window_states scaffolding
- fix(host-reducer): co-evict pane window-placement state on pane close (Phase 1)
- fix(layout): animate pane open/close/split so panes glide into place instead of snapping
- refactor(agents): partial-update API for updateagentinstance (drops fetch-and-merge)
- feat(floating-pane): reducer-backed maximize/restore for torn-off floating panes
- docs(analysis): typing-perf open-tracking inventory + consolidation
- fix(agents): db_agents.working_directory mirrors the def's configured cwd, not the instance's resolved workdir
- fix(window): cache the OUTER top-level frame (GA_ROOT) at capture, not the CEF inner WS_CHILD
- feat(storage): add db_agents.last_block_id column + dual-write maintenance (Phase 3c PR1)
- fix(cef): bind window label to promoted window, not off-screen warm-pool HWND (fixes window drag)
- fix(floating-pane): maximize to monitor work area + fixed maximize button
- fix(floating-pane): resize embedded CEF child to client area on WM_SIZE
- fix(floating-pane): redock onto main resolves via find_main_window when window_hwnds cache misses

## 0.39.3 — 2026-05-28

- (no semantic content — internal portable-build counter increment from `task package`; auto-appended by `scripts/bump-wrapper.sh` to satisfy the release-consistency invariant)


## 0.39.2 — 2026-05-28

- (no semantic content — internal portable-build counter increment from `task package`; auto-appended by `scripts/bump-wrapper.sh` to satisfy the release-consistency invariant)


## 0.39.1 — 2026-05-27

- (no semantic content — internal portable-build counter increment from `task package`; auto-appended by `scripts/bump-wrapper.sh` to satisfy the release-consistency invariant)


## 0.39.0 — 2026-05-27

- docs(menu): spec for menu positioning framework + paintable-area guard
- feat(menu): useMenuPosition framework primitive (Phase 1)
- feat(menu): route FlyoutMenu + Popover through useMenuPosition (Phase 2)
- feat(menu): migrate More dropdown + TokenBreakdownPopover to useMenuPosition (Phase 3)
- feat(menu): paintable-area guard — dev assertion + CI grep gate (Phase 4)
- fix(menu): preserve crossAxis/alignmentAxis offset semantics in Popover
- fix(menu): route the right-click context menu through computeMenuPosition
- feat(editor): file-tree explorer rooted at $HOME with header chevron + toolbar (show hidden / collapse all / refresh)
- fix(agent): show agent name in composer placeholder instead of UUID hash
- feat(editor): multi-root file tree (HOME + drives/mounts) and draggable resize handle between tree and editor
- feat(agent-pane-state): reducer state + commands for composer details panel
- feat(agent-pane): slim composer status strip replaces AgentStatusLine
- feat(editor): pane icon toggles the file-tree (replacing the separate chevron); title bar now shows the full file path
- fix(composer-strip): correct SCSS mixins path (build broke after #1069)
- feat(floating-pane): Phase 3 — pane tear-off routes to floating child window, not new instance
- feat(editor): LSP integration Phase 1 — TypeScript diagnostics via typescript-language-server, with install banner + status chip
- fix(agent-pane): wrap user input + smooth tool-block collapse + 3s hold
- feat(toggle): square thumbs + tracks (canonical Toggle + status-bar LAN discovery)
- feat(floating-pane): Phase 2 — real Block renderer via initApp + chromeless workspace
- feat(build): task package auto-appends VERSION_HISTORY entry to fix recurring reagent drift
- fix(dev): respect AGENTMUX_VITE_PORT in child windows so tab/pane tear-off works on non-5173 dev clones
- feat(floating-pane): native title-bar drag via WM_NCHITTEST + size matches source pane
- feat(editor): per-pane zoom + decouple icon-as-toggle from header dblclick
- feat(editor): slice #10 editor-pane-state — Phase 1A scaffolding
- feat(floating-pane): floater renders as a free-floating docked pane — no extra chrome, no OS controls
- feat(editor): tabs Phase 1B — view + tab strip
- feat(fe-log): runtime source-map resolver for piped error stacks
- fix(editor-pane-state): call eventSink whenever state changes, not only when events array is non-empty
- feat(editor): preview tabs + centered error panel + binary-file guard + memo reactivity fix
- feat(agents): dedupe continuation chains in My Agents picker (Phase 3b.1) + tracking spec
- perf(pane-overlay): short-circuit IPC + coalesce on rAF + drop class observation (Agent2 #1097)
- fix(ui): title-case widget bar and pane labels
- refactor(store): rename wstore → store (Wave-fork relic) + modularization spec (R.0)
- fix(agent-pane): render-gap (stream-parser id collision) + replaceChild crash (sticky-frontier partition)
- fix(floating-pane): suppress focus-ring border + route window-drag/close by label
- feat(widgets): reorder + slim default widget bar — pinned: Agent, Swarm, Drone, Warden; in More: Terminal, Editor, Browser, Sysinfo, Help
- feat(browser): slice #9 extension — Phase 1A multi-tab scaffolding
- feat(tabs): workspace tabs adopt editor-style basis + shrink + ellipsis (160/64/220 px)
- feat(empty-tab): show user@host + version on the empty-tab logo panel
- feat(agent-picker): install ribbon green instead of yellow (forward action, not warning)


## 0.38.14 — 2026-05-26

- (no semantic content — internal portable-build counter increment from `task package`; the build itself failed mid-Vite-transpile from an SCSS import error introduced by #1069, so the bump landed without a portable; #1072 fixes the import. Backfilled to satisfy the release-consistency invariant)

## 0.38.13 — 2026-05-26

- (no semantic content — internal portable-build counter increment from `task package`; backfilled to satisfy the release-consistency invariant)

## 0.38.12 — 2026-05-26

- feat(window): top-bar widget icons become theme-driven, monochrome by default (PR 1 of SPEC_WIDGET_ICON_COLORS)
- feat(layout): show WxH badge at pane corner during resize
- fix(modal): structural compact-variant redesign — Phase 1 of MODAL_COMPACT_VARIANT_ARCHITECTURE
- feat(dev): per-clone Vite port derivation so two task dev instances can run in parallel
- chore(modal): Phase 2 — replace JS class-toggle with CSS container queries


## 0.38.11 — 2026-05-26

- (no semantic content — internal portable-build counter increment from `task package`; backfilled to satisfy the release-consistency invariant)

## 0.38.10 — 2026-05-26

- (no semantic content — internal portable-build counter increment from `task package` to give each portable ZIP a unique version label; backfilled to satisfy the release-consistency invariant)

## 0.38.9 — 2026-05-26

- fix(modal): add compact-mode min-width override to launch/prereq/new-bundle/browser-auth modals


## 0.38.6 — 2026-05-26

- fix(lan): normalize mDNS hostname with .local. suffix so service registration succeeds on Windows / non-mDNS hosts
- docs(readme): refresh widget table — all-pinned default, add Warden, drop stale More tier
- feat(common): per-clone Dev isolation — RuntimeMode::Dev now carries clone_id for two-clones-same-branch parity
- fix(widgets): preserve Solid reactivity in ActionWidget so responsive collapse to icon-only works

## 0.38.5 — 2026-05-26

- chore: version bump (post-release rebuild to give the next portable a distinct version label from prior 0.38.4 portables on the build machine)

## 0.38.4 — 2026-05-26

- feat(statusbar): opacity slider % tracks the drag (reactive store)
- feat(activity): add global agent-activity aggregator (taskbar indicator step 1)
- tweak(tool-block): bump post-completion hold from 1s to 5s
- feat(srv): agent-anchored session zones (backend)
- feat(agent): default-continue from agent session zones (frontend)
- feat(focus): instrument LAST_FOCUSED_CHILD on intentional Win32 focus (window-reactivate step 1)
- feat(picker): two-tier — My Agents + templates
- feat(picker): hide templates
- feat(srv): db_agents schema + dual-write
- feat(srv): migrate read paths to db_agents (Phase 3b)
- fix(srv): drop parent_instance_id filter from instance_list_named so continuation rows appear in My Agents picker (Option E)
- fix(srv): make template_promote migration self-idempotent (data-invariant-gated, not marker-gated)
- fix(agent): pass prior session id through reattach so spawn includes --resume on the first turn
- fix(agent): failed tool panels collapse after the 5s post-completion hold like successes
- docs(spec): per-root focus tracking (window-reactivate step 1.5)
- fix(agent): high-contrast user-input color + no soft-wrap on typed messages
- fix(agent): mark startup-injection user messages via stream-parser flag
- fix(agent): UserMessageBlock collapses startup injection on hover, mirrors ToolBlock
- refactor(focus): per-root LAST_FOCUSED_BY_ROOT map (window-reactivate step 1.5)
- fix(agent): hover-expanded startup body uses absolute overlay so summary stays under cursor
- fix(agent): opaque overlay bg + extend hover-anchor to ToolBlock for upward expansion near pane bottom
- fix(test): exclude .claude/worktrees from vitest discovery to drop 82 duplicate failures
- fix(test): unstale browser-pane title and ACP openclaw OAuth assertions
- feat(focus): top-level WM_ACTIVATE handler restores focus on window re-activate (step 2)
- chore(test): load @testing-library/jest-dom/vitest types in tsconfig (29 tsc errors → 0)
- feat(common): channels — version-spanning data isolation (Increment A from SPEC_DATA_CHANNELS)
- fix(window): drop hand-link cursor on title-bar widgets + Windows window controls
- fix(term): await fonts.ready + NaN guard + post-paint refit to fix jumbled startup render
- feat(srv): safety lock — refuse to open schema written by newer binary (channels Increment B.1)
- chore(modal): drop modal-v2 references from comments — canonical modal is the only version
- feat(network): add LAN discovery toggle to HostPopover with live daemon start/stop
- feat(modal): parameterize ModalLayer over scope — pane-scope launch modal (SPEC_LAUNCH_MODAL_PANE_SCOPE_2026_05_25)
- diag(cef): instrument on_auth_credentials + on_load_error entry points (browser-pane auth diagnosis)
- feat(srv): pre-migration SQLite snapshots — Increment B.2 lean cut from SPEC_DATA_CHANNELS
- fix(cef): pass --disable-chrome-login-prompt so OnGetAuthCredentials fires (browser-pane HTTP auth modal)
- feat(browser-pane): wrap browser view in pane-scope ModalLayer (auth modal locks only the pane)
- feat(modal): compact variant for narrow lock regions (auto-trigger via ResizeObserver)
- fix(term): use document.fonts.load() to force-load Hack before first fit (#1030 follow-up)
- fix(term): PSReadLine cursor-desync thaw on terminal init (#1042)
- feat(warden): add widget shell with three-section (Host/LAN/Internet) scaffold
- feat(warden): host section renders live agent list from reactive registry
- feat(warden): host section shows recent jekt audit feed
- feat(warden): LAN section renders live mDNS peer list
- feat(warden): host section adds soft-deregister button per agent
- feat(theme): hard corners on buttons + modals; pills/avatars stay round


## 0.38.3 — 2026-05-23

- feat(widgets): responsive labels collapse to icons on narrow title bars; all widgets pinned by default
- fix(modal): defer singleton-modal label resolution past app boot
- fix(launch-modal): thread continueOfId through the +New bundle round-trip
- feat(identity): add SecretRef::OAuthConfigDir + per-bundle dir helpers (oauth bundles PR A)
- feat(identity): resolver provider-class + OAuth config-dir dispatch (oauth bundles PR B)
- build(release): self-verify version-file consistency after task release
- feat(oauth): bind OAuth credentials into identity bundles on Connect (oauth bundles PR C)
- feat(oauth): identity-binding status + reconnect UI (oauth bundles PR D)
- feat(oauth): seed Default identity bundle from ambient ~/.claude on startup (oauth bundles PR E)
- refactor(oauth): drop openclaw always-gate hack; bundle path handles all oauth providers (oauth bundles PR F)
- fix(agent-pane): PTY cols follow pane width + bump default to 200
- feat(agent-pane): add TurnPhase discriminated union (turn-phase PR A dual-write)
- fix(agent-pane): migrate throwing dispatch sites + capture uncaught DOM errors
- docs(recovery): recovered Maks conversation transcript from v0.38.3 cascade incident
- fix(tool-block): post-completion hold timer was cancelled by reactive self-loop
- feat(agent-pane): bounded interrupt timeout
- feat(agent-pane): view reads isWorking(state)
- feat(agent-pane): initPhase state machine
- feat(tool-block): UX polish — hover delay, collapse animation, post-completion hold, scroll isolation, a11y inert
- feat(agent-pane): bounded submit timeout
- feat(agent-pane): bounded streaming watchdog
- feat(agent-pane): Disconnected state + banner
- refactor(agent-pane): drop legacy turnActive/stopping/streaming.active
- feat(block): per-block error boundary + localized reload
- feat(agent-pane): unified per-pane registration
- feat(agent): recent sessions reattach UX
- ci: add release-consistency gate (closes retro action item 3)
- feat(agent-pane): model-level dispatchIfAlive helper


## 0.38.1 — 2026-05-22

- fix(magnify): single-instance pane render — fixes zoom + browser-pane black on restore
- fix(statusbar): show DEV badge in dev mode + add to instance panel
- feat(agent): launch modal defaults to Continue mode for known definitions
- chore(legal): add NOTICE, SECURITY.md, ACKNOWLEDGEMENTS.md, README disclaimer, and SPDX headers
- fix(security): correct shell integration component name in SECURITY.md scope
- refactor(bundles): extract IdentityManager/MemoryManager components
- feat(agent): OAuth Connect creates a named Identity bundle first
- feat(modal): app-wide singleton modal coordination layer
- feat(bundles): Identity & Memory manager modal + hamburger entry
- refactor(bundles): demote agent-settings Identity/Memory tabs to read-only


## 0.38.0 — 2026-05-22

- fix(term): remove writeInFlight guard from small-data fast path in scheduleRafWrite
- docs(bench): add terminal echo-latency benchmark and spec
- feat(voice): per-pane mic button in frame header (Phase 2)
- feat(voice): Phase 3 polish — tooltips, permission toast, settings toggle
- fix(launcher): relocate launcher-sagas.db into `<data-dir>/db/`
- Closes audit item §8.3. The launcher saga log previously lived
- directly in `<data-dir>/launcher-sagas.db` while srv put all its
- SQLite files under `<data-dir>/db/`. The new
- `data_dir::launcher_saga_log_path()` returns the canonical
- `<data-dir>/db/launcher-sagas.db` and performs a one-shot back-
- compat rename from the legacy location on first launch.
- Idempotent + safe to call repeatedly; +4 unit tests cover fresh
- install, legacy migration, both-files-present, repeated calls.
- Audit doc also corrected: §8.2 (duplicate saga tables) was a
- false alarm — retracted.
- refactor(storage): rename `db_identities` → `db_identity_bundles` and `db_memories` → `db_memory_bundles` (v11)
- Closes AUDIT_SQLITE_SYSTEMS §8.1 — the schema-naming drift where v7 created
- tables under the bare names but the rest of the codebase + UI vocabulary used
- "identity bundle" / "memory bundle." The "bundle" suffix conveys that each row
- carries multiple facets (provider bindings + display name for identities;
- instructions + context_files + mcp_servers + skills for memories).
- - New `run_forge_v11_migrations`: idempotent `ALTER TABLE … RENAME` for both
-   tables, plus DROP+CREATE on the `is_blank` indexes. SQLite ≥ 3.25
-   auto-updates the FK reference in `db_identity_bindings`, so the binding
-   cascade-delete still works through the rename (covered by a new test).
- - v7 now guards its legacy-name DDL/seed/shadow-migrate block on
-   `db_identity_bundles` not yet existing — prevents re-creating empty old
-   tables alongside the renamed ones on every subsequent startup.
- - v1 (the base `db_forge_agents` CREATE) extracted into its own
-   `run_forge_v1_migrations` so tests can stage a pre-v7 schema and exercise
-   the legacy path independently.
- - All `wstore.rs` queries + doc comments updated to the bundle names.
- - `db_identity_bindings` is intentionally NOT renamed — its name was already
-   bundle-consistent (a binding binds an identity bundle to a provider
-   account; the surrounding object IS the binding, not the bundle).
- refactor(storage): flatten objects.db schema, retire the "forge" vocabulary, add user_version tripwire
- Implements `docs/specs/SPEC_SCHEMA_FLATTENING_2026_05_19.md`. Closes
- AUDIT_SQLITE_SYSTEMS §8.5 (and absorbs the §8.1 / PR #933 v11 rename).
- **Flatten.** The 11-step incremental migration chain (`run_forge_v1` …
- `run_forge_v11`) is replaced by a single flat `run_object_schema` that defines
- the final `objects.db` schema directly. Per-version data dirs mean every new
- version was always born with a fresh DB and ran the whole chain in one shot
- anyway — the intermediate states were never reachable. ~1,400 lines of
- migration code + tests deleted.
- **De-forge.** "Forge" is dead vocabulary (replaced by Memory / Identity /
- agent-definition). Renamed Rust-side: `db_forge_agents` → `db_agent_definitions`,
- `db_forge_content` → `db_agent_content`, `db_forge_skills` → `db_agent_skills`,
- `db_forge_history` → `db_agent_history`, `db_forge_agent_identities` →
- `db_agent_identity_links`; structs `ForgeAgent`/`ForgeContent`/… →
- `AgentDefinition`/`AgentContent`/…; `forge_*` store methods → `agent_def_*` /
- `agent_content_*` / `agent_skill_*` / `agent_history_*`; files
- `forge_handlers.rs` → `agent_handlers.rs`, `forge_seed.rs` → `agent_seed.rs`.
- The RPC wire command strings are intentionally unchanged (decision A1) — the
- frontend is untouched and the wire contract is stable.
- **Dead tables dropped.** `db_workflow_definitions` / `db_workflow_runs` and the
- `db_v10_migrated_legacy_*` sentinels are no longer created; `adopt_legacy_table_names`
- drops them from any pre-flatten dev DB — their data had already been copied
- into `db_drone_*`.
- **Safety net.** `adopt_legacy_table_names` runs once per startup: it renames
- any pre-flatten table names found (the single surviving fragment of the old
- chain — it also subsumes the v11 bundle rename) so a developer's pre-flatten
- `objects.db` carries forward without data loss. SQLite ≥ 3.25 auto-updates FK
- references when a parent table is renamed.
- **user_version tripwire.** `stamp_and_check_version` stamps `PRAGMA user_version`
- on all four SQLite files (`objects.db`, `filestore.db`, `sagas.db`,
- `launcher-sagas.db`) and logs a loud warning if a file was written by a newer
- build (downgrade detection — the bug class behind PR #933's Codex P1). A
- tripwire, not a migration gate: idempotent DDL remains the schema mechanism.
- refactor(a2): retire the "forge" vocabulary from the IPC wire + frontend
- Follow-up A2 to the storage de-forge (PR #934). That PR renamed the Rust
- storage layer but deliberately left the IPC wire command strings and the
- whole frontend `forge` view untouched (decision A1). This completes the job
- — "forge" is now gone from every layer a developer reasons about.
- The IPC wire is internal (CEF frontend ↔ srv, shipped together), so the
- command strings are renamed outright with no compat shim; srv + frontend
- land atomically.
- - **Wire commands** — `listforgeagents` → `listagents`, `createforgeagent`
-   → `createagent`, `getforgecontent` → `getagentcontent`,
-   `listforgeskills` → `listagentskills`, `appendforgehistory` →
-   `appendagenthistory`, `importforgefromclaw` → `importagentfromclaw`,
-   `reseedforgeagents` → `reseedagents`, etc. (18 commands). The
-   `COMMAND_*_FORGE_*` constants rename to match.
- - **Frontend view** — `frontend/app/view/forge/` → `view/agent-def/`;
-   `forge-model.ts` → `agent-def-model.ts`, `forge-constants.ts` →
-   `agent-def-constants.ts`; `ForgeViewModel` → `AgentDefViewModel`; the 9
-   `Forge*` components → `AgentDef*` / `AgentSkill*` / `AgentContent*` /
-   `AgentHistory*`.
- - **Types** — `gotypes.d.ts` + `rpc-api.ts` updated: `ForgeAgent` →
-   `AgentDefinition`, `ForgeContent` → `AgentContent`, `ForgeSkill` →
-   `AgentSkill`, `ForgeHistory` → `AgentHistory`, and the `Command*Forge*Data`
-   types, matching the Rust struct names from #934.
- - **Settings/overlay tab** — the internal `"forge"` tab enum value →
-   `"agent"`. The `block.tsx` `view: "forge"` → `"agent"` migration shim is
-   kept (back-compat for already-persisted blocks).
- - `forge-seed.json` → `agent-seed.json`; `seed_forge_agents` →
-   `seed_agents`; `default_forge_icon` → `default_agent_icon`.
- Out of scope (follow-up): the `forge-*` CSS class names (~74) are an
- internal styling layer — renaming them risks silent visual regressions the
- compiler can't catch, so they're left for a dedicated cosmetic sweep.
- Verified: `agentmux-srv` builds clean; frontend vite build clean; 3,270
- frontend tests pass.
- feat(menu): hamburger menu tweaks — reorder, DevTools item, Documentation link
- Three tab-bar hamburger (≡) menu changes:
- - **Reorder.** "New Tab" is now the topmost item. "Command Palette" moves
-   from the top down to just below Settings.
- - **DevTools is no longer a widget.** Removed `defwidget@devtools` from
-   `widgets.json` (and the now-dead devtools special-case in
-   `handleWidgetSelect`). DevTools toggling moves into the hamburger menu as
-   a "DevTools" item between Settings and Command Palette — same
-   `toggleDevtools()` action. (The Command Palette's "Toggle DevTools"
-   command is unaffected.)
- - **"Help" → "Documentation".** The menu item is renamed and now opens
-   `https://docs.agentmux.ai` in the external browser via
-   `getApi().openExternal(...)`, instead of opening the in-app help pane.
-   The `help` widget / `view: "help"` pane are unchanged.
- New bottom-of-menu order: Documentation · Settings · DevTools · Command
- Palette · — · Exit.
- fix(agent): gear/cog opens the settings panel reliably
- Clicking the ⚙ gear in an agent pane header did nothing. The gear flips an
- overlay-tab signal, but the panel was rendered behind
- `<Show when={showOverlayTab() != null && currentAgent() != null}>`.
- `currentAgent()` resolves the pane's `agentId` block-meta against the
- `db_agent_definitions` list. That only matches for panes launched via
- `launchAgentDefinition` (the AgentPicker → launch-modal path). It is `null`
- for provider quick-launch panes (`launchAgent` writes a *provider* id), for
- a pane whose definition was deleted, and during the async window before /
- if `ListAgentDefinitionsCommand` resolves. In every one of those cases the
- gear silently no-op'd — click, nothing.
- Fix: gate the overlay only on `showOverlayTab() != null` and pass
- `currentAgent()` (possibly `undefined`) straight through. The panel chain
- already handles a missing definition — `AgentCardSettingsPanel.agent` is
- typed `AgentDefinition | undefined` (create-mode), and the Identity tab has
- a "save the agent first" fallback. `AgentFocusedPanel`'s `agent` prop is
- widened to `AgentDefinition | undefined` to match what it forwards.
- feat(agent): recency-sorted launch picker + updated_at on agent definitions
- **Recency-sorted picker.** `agent_def_list` previously ordered by
- `created_at ASC` (oldest first). It now orders **most-recently-used first**:
- a `LEFT JOIN` on `MAX(db_agent_instances.started_at)` per definition. Never-
- launched agents (no instance rows → NULL `last_used`) sort after the launched
- ones under `DESC`, ordered among themselves by `created_at ASC`. The
- AgentPicker reflects this order directly.
- **Default selection.** The AgentPicker now focuses the first card (the
- most-recently-used agent) on mount via a new `AgentCard.defaultFocus` prop —
- so the focus ring marks the default and Enter launches it immediately.
- **`updated_at` on agent definitions.** `db_agent_definitions` gains an
- `updated_at` column (schema v2 — `OBJECT_SCHEMA_VERSION` bumped, with an
- idempotent `ALTER TABLE ADD COLUMN` for existing dev databases). It is set to
- `created_at` on insert and stamped fresh on every `agent_def_update`. Surfaced
- on the `AgentDefinition` struct + `gotypes.d.ts` type. (`db_memory_bundles` /
- `db_identity_bundles` already had `updated_at`; agent definitions did not.)
- feat(menu): hamburger order — Settings, Command Palette, DevTools, Online Docs
- Follow-up tweak to PR #936's hamburger menu. The bottom group is reordered
- to **Settings · Command Palette · DevTools · Online Docs**, and the
- "Documentation" item is renamed to **"Online Docs"** (its action — open
- `https://docs.agentmux.ai` in the browser — is unchanged).
- Frontend-only; one block in `tabbar.tsx`.
- docs(readme): fix Widgets table — DevTools removed, Drone added
- The README's Widgets table drifted from `widgets.json`:
- - Removed the **DevTools** widget row — DevTools stopped being a widget in
-   PR #936; it's now a hamburger-menu item. Added a corresponding row to the
-   "Not widgets — opened from elsewhere" table (Hamburger ≡ → DevTools).
- - Added the **Drone** widget row (`diagram-project` icon, More tier) — it
-   was present in `widgets.json` but missing from the README table.
- feat(stability): suppress Windows crash modal (supervision Phase 0)
- feat(authfile): write authkey.dev for all runtime modes so portable builds are discoverable by the benchmark
- feat(stability): launcher auto-restarts the host on crash (supervision Phase 1)
- feat(stability): host retry ladder + crash classification (supervision Phase 1)
- build: task package auto-bumps the patch version every build
- fix(shell): seq-based input reorder buffer + threshold session reset — prevents terminal freeze from out-of-order or concurrent input RPCs
- fix(build): stamp srv binary with the live post-bump version
- feat(statusbar): DEV badge on the version chip
- fix(term): route keyboard input through the blockinput wscommand so fast typing stays in order
- feat(statusbar): Build row shows commit hash, new Time row shows build timestamp
- feat(modal): unified scope-based modal primitive (stage 1)
- refactor(modal): migrate window-scope callers to unified modal (stage 2)
- refactor(modal): migrate tab-scope agent modals to unified modal (stage 3)
- refactor(modal): delete legacy modal-v2 primitive (stage 5)
- refactor(modal): retire v1 modal registry (stage 4)


## 0.37.0 — 2026-05-19

- feat(voice): cherry-pick voice-input building blocks + per-pane spec
- feat(launch-flow-state): wire recordDispatch audit ring (closes §6.8)
- createLaunchFlowStore now appends every dispatch to the global
- audit ring (frontend/app/store/command-source.ts). Each entry tags:
- `slice: "launch-flow-state"`, `key: null`, the command + emitted
- events + source ("user" default, "system" override). The diag panel
- gets transition history for free.
- Closes the final unchecked acceptance criterion of
- docs/specs/SPEC_LAUNCH_MODAL_STATE_MACHINE_2026_05_19.md.


## 0.36.0 — 2026-05-19

- feat(launch-modal): lift auth controller out of conditional panel + remove blank Identity/Memory (Stage 1)
- Fixes the "memory change → forgot login" repro by lifting the
- AuthFlowController instance from PreLaunchAuthPanel up to
- AgentLaunchModal so its lifetime spans the whole modal mount.
- Conditionally re-rendering the Connect panel no longer destroys
- in-flight auth state.
- Also removes the "blank" Identity/Memory sentinel: both selections
- are now required at submit. Spec:
- docs/specs/SPEC_LAUNCH_MODAL_STATE_MACHINE_2026_05_19.md
- feat(launch-flow-state): additive reducer slice + tests (Stage 2a)
- Adds `frontend/app/store/launch-flow-state/` — types + pure reducer
- + selectors + 37 unit tests covering the form/identity/memory/
- bindings/submit cross-product. Modeled on browser-pane-state.
- Purely additive — no view migration yet. AgentLaunchModal still uses
- its existing local signals; Stage 2b migrates it. Spec:
- docs/specs/SPEC_LAUNCH_MODAL_STATE_MACHINE_2026_05_19.md
- feat(launch-modal): migrate form state to launch-flow-state slice (Stage 2b)
- AgentLaunchModal's form fields (name, runtime, image, identity,
- memory, continueOf) now route through the launch-flow-state
- reducer. Adds the Solid-store wrapper + tests; the existing
- accessor names (`name()`, `setName(v)`, …) remain as thin facades
- so call sites are unchanged.
- Stage 2c will migrate the resources (identities/memories/bindings)
- + wire backend push events for cross-tab reactivity.
- feat(launch-modal): migrate submit + error state to launch-flow-state slice (Stage 2c.1)
- AgentLaunchModal's `submitting` / `error` signals now live in the
- reducer. handleSubmit dispatches `SubmitClicked` / `SubmitFailed`
- directly instead of the legacy paired setters. The failure case now
- sets in-flight=false and error=msg in one atomic dispatch.
- Stage 2c.2 (resources) + 2c.3 (bindings + push events) land in
- follow-up PRs.
- feat(launch-modal): migrate identities + memories resources to slice (Stage 2c.2)
- AgentLaunchModal's `identities` and `memories` createResource calls
- are replaced with async wrappers that dispatch
- IdentitiesLoading/Loaded/Failed (and the Memory equivalents) into
- the reducer. `realIdentities` / `realMemories` selectors replace
- the inline `is_blank` filter memos.
- Stage 2c.3 (bindings migration + identitybundlebindings:changed
- subscription) lands next.
- feat(launch-modal): migrate bindings + subscribe to backend push events (Stage 2c.3)
- Final piece of the launch-modal state-machine hardening.
- - `selectedBundleBindings` createResource removed; the reducer
-   emits `FetchBindings` on identity selection and the view's
-   event sink runs the RPC + dispatches BindingsLoading/Loaded.
- - Subscribes to backend's `identitybundlebindings:changed:<id>`
-   event (already emitted on bundle_bind / unbind RPCs) so cross-
-   tab modifications via the Identity pane update this modal
-   without a manual refetch.
- - `bundleHasMatchingBinding` memo delegates to the slice's
-   `hasMatchingBinding(state, providerId)` selector.
- Closes the Stage 2 spec — all of form / submit / resources /
- bindings flow through the reducer slice now.
- feat(launch-flow-state): fold AuthState into the slice (Stage 2d.1)
- `LaunchFlowState.auth: AuthState` is now part of the slice. The
- reducer delegates `{ type: "Auth", cmd }` commands to auth-state's
- pure `update()` and wraps emitted events as
- `{ type: "Auth", event }` on the outer ReducerResult.
- Adds the §6.9 cross-product test suite — 8 tests asserting that
- form-field commands (Name/Memory/Runtime/Image/Identities/
- Bindings/Submit) never touch `state.auth`, and that auth commands
- never touch `state.form`. Pins the original memory-change-resets-
- auth bug as a pure-reducer regression.
- View migration to read `flow.state.auth.kind` is Stage 2d.2.
- feat(launch-modal): route auth state through the slice (Stage 2d.2)
- AuthFlowController accepts optional `externalGetState` +
- `externalDispatch` hooks. AgentLaunchModal wires them so the
- controller reads + writes auth state via the launch-flow-state
- slice. `flow.state.auth` is now the single source of truth;
- internal signal stays as a fallback for tests + standalone use.
- §6.7 satisfied: all Launch modal state is owned by the slice.
- feat(launch-modal): integration test pinning the memory-change regression (Stage 2g, closes spec)
- Adds Vitest + @solidjs/testing-library + jsdom integration test that
- mounts AgentLaunchModalPanel with mocked RPCs, drives the user flow
- programmatically, and asserts the auth panel doesn't reappear after a
- Memory dropdown change. Pins the §6.10 acceptance criterion with a
- fast (~360ms) jsdom-based test instead of standing up real
- Playwright/WebDriver against CEF.
- Approach + library choice rationale:
- docs/specs/SPEC_LAUNCH_MODAL_INTEGRATION_TESTS_2026_05_19.md.
- Closes Stage 2 of the launch-modal state-machine hardening spec.


## 0.35.0 — 2026-05-19

- feat(browser-pane): HTTP Basic/Digest auth prompt (Phase α)
- feat(agent-picker): pre-launch system prereq check (git for Claude Code/OpenClaw)
- feat(launch-modal): Profile section + New buttons (Phase α)
- feat(launch-modal): New Identity bundle modal (Phase β)
- feat(launch-modal): New Memory bundle modal (Phase γ)
- refactor(drone): rename Workflows feature to Drone (SPEC_RENAME_WORKFLOWS_TO_DRONE_2026_05_18)
- docs(drone): annotate pre-rename specs with rename-pointer headers


## 0.34.0 — 2026-05-18

- devx(phase 2): adopt changesets workflow (RFC #857)
- fix(taskfile): guard dev:serve against orphan vite on :5173 (rebase of #839)
- fix(window-drag): scale CSS-pixel deltas by devicePixelRatio (Win11 125% fix) — rebase of #827
- feat: hamburger menu keyboard shortcuts + Command Palette + per-window opacity slider (rebase of #863, #858)
- feat(linux): enable CEF Wayland window transparency + iterative fixes (rebase of #797)
- fix(taskfile): quote desc strings containing colons (broke task --list + task package after RFC #857 Phase 2)
- fix(launcher): add UpdateWindowMeta + WindowMetaUpdated match arms (pre-existing main breakage)
- fix(linux): multi-window pane crash + new-window invisibility + tab-switch overlay bleed
- Three related Linux-only correctness fixes in the Views pane/window
- machinery:
- - **Pane crash in 2nd/3rd window** (`browser_pane/creation_views.rs`):
-   opening a browser pane in any non-first window FATAL-crashed the CEF host
-   with `observer_list.h:318 NOTREACHED — Observers can only be added once!`.
-   Root cause: every isolated `RequestContext` yields a different `Profile*`
-   pointer but they share one `ThemeService` instance (chrome's
-   `ThemeServiceFactory` redirects to the original profile). The pane passed
-   `None` for `request_context` → different `Profile*` than the parent
-   window's main browser → `CefWidgetImpl::AddAssociatedProfile` map miss →
-   re-`AddObserver` on the shared `ThemeService`. Fix: pane reuses the
-   parent window's `RequestContext` via
-   `state.get_browser(window_label).host().request_context()`.
- - **"New Window" creates a CEF browser but no OS window appears**
-   (`ui_tasks.rs`): with at least one pane open,
-   `state.first_browser()`'s HashMap iteration order could pick a pane
-   browser. The new window inherited its `is_browser_pane=true` client.
-   `on_load_end`'s pane early-return then skipped the `window.show()`
-   call. Fix: filter `list_browsers()` to a top-level (non-pane) browser
-   when picking the client to reuse.
- - **Inactive-tab browser pane bleeds into active tab**
-   (`browser_pane/creation_views.rs::resize_browser_pane_view`): switching
-   tabs left the previous tab's `OverlayController` drawing a borderless
-   residual quad on top of the new tab's DOM. Root cause: frontend sends
-   `browser_pane_resize(0,0,0,0)` when the placeholder goes `display:none`
-   (getBoundingClientRect returns all zeros), but the backend only called
-   `set_size(0,0) + set_position(0,0)` without `set_visible(0)`. On
-   Wayland a 0-sized OverlayController at `set_visible(1)` still
-   composites residual pixels. Fix: toggle `set_visible` based on rect
-   dimensions (`width>0 && height>0`).
- Spec: `docs/specs/multi-window-pane-and-newwindow-fixes-linux-2026-05-15.md`
- feat(browser-pane): live page title and favicon in pane header
- fix(#876): preserve window title on None + free CEF string-list buffer + favicon fallback (reagent P1+P1+P2 commandeer)
- feat(agent-pane): persist reducer state to disk so reopen restores full conversation (no more truncated tables / orphaned tool calls)
- fix(agent-pane): cascade detection + dispatchIfRegistered migration
- - Detect reactive cascades that dispose a pane mid-dispatch (`agent-pane-state-store.ts`, `agent-document-store.ts`); log a `CASCADE_DETECTED` warning identifying the projection setter that triggered the dispose.
- - Add `dispatchIfRegistered` soft-variant on both pane stores; migrate 22 async-context call sites (RAF, setTimeout, setInterval, subscription handlers, RPC `.catch()` continuations) across `useAgentStream.ts`, `useAgentCommands.ts`, `useHistoryPagination.ts`, and `agent-view.tsx` so they silently no-op instead of throwing when the pane disposed mid-dispatch.
- - Guard the `browser-model.reload()` RAF callback with `if (this.closed) return;` to match every other IPC handler in that file.
- Throwing `dispatch()` stays as the contract for synchronous-body register-order checks. Backed by new `agent-pane-state-store.test.ts` covering both contracts (5 tests, 306 total still pass).
- fix(launch-modal): defensive fallback for blank identity/memory labels
- fix(statusbar): show total window count instead of per-window ordinal
- feat(taskfile): add task dev:local mirror of package:local
- fix(dev): restore launcher IPC connection in task dev via parent-process check
- fix(live-log): plumb 'persist' field through WPS publish endpoint
- diag(live-log): temporary tracing for tool_chunk delivery path
- diag(live-log): log reducer tool-chunk drop+append
- diag(live-log): log overlay render-side chunks view
- fix(live-log): tool overlay must access props.node inline (not via createMemo) for live chunk rendering
- feat(live-log): PTY-backed tool streaming + auto-expand inline panel
- feat(agent): install stage Phase α — agent-pane install modal with live npm progress
- feat(openclaw): OAuth login via Codex harness + PTY-backed auth subprocess
- fix(install-modal): add missing SCSS, modal was collapsing to intrinsic size
- feat(errors): error-catalog scaffold (codes + frontend banner) — PR 1 of 3
- feat(errors): migrate CLI resolve + install paths to typed catalog — PR 2 of 3
- feat(errors): migrate auth paths to typed catalog — PR 3 of 3
- fix(install-modal): bind xterm to configured terminal theme
- fix(modal): crossfade chained-modal handoffs via tabModal.replace()
- feat(install-modal): verbose output toggle for npm install
- feat(install-modal): default verbose output to true
- fix(install-modal): copy/paste wiring + unified clipboard spec
- fix(modal): paint-gate entrance animations until content settles
- fix(install-modal): always verbose, drop checkbox
- diag(browser-pane): instrument title/favicon flow end-to-end
- diag(browser-pane): per-instance vmId to detect stale viewmodel refs
- fix(browser-pane): persist viewmodel memos in createRoot (favicon/title stuck on first load)
- fix(browser-pane): reset favicon override on cross-origin navigation


This document tracks the version history of AgentMux (forked from waveterm).

## Latest Version: 0.34.0

**Base:** Upstream waveterm v0.12.0 + extensive custom features

---

## Sizes (CEF portable, Windows x64)

Auto-appended by `scripts/package-cef-portable.sh`. Newest first.

| Version | Date | ZIP (compressed) | Folder (uncompressed) | Note |
|---------|------|------------------|-----------------------|------|
| 0.54.14 | 2026-08-09 | 171.9 MiB | 370.8 MiB | |
| 0.52.2 | 2026-07-09 | 171.6 MiB | 369.5 MiB | |
| 0.52.1 | 2026-07-09 | 171.6 MiB | 369.5 MiB | |
| 0.44.0 | 2026-06-10 | 163.9 MiB | 349.8 MiB | |
| 0.38.13 | 2026-05-26 | 164.8 MiB | 346.2 MiB | |
| 0.38.11 | 2026-05-26 | 164.8 MiB | 346.1 MiB | |
| 0.38.10 | 2026-05-26 | 164.8 MiB | 346.1 MiB | |
| 0.38.6 | 2026-05-26 | 164.8 MiB | 346.1 MiB | |
| 0.37.3 | 2026-05-21 | 164.7 MiB | 345.6 MiB | |
| 0.36.0 | 2026-05-19 | 164.6 MiB | 345.7 MiB | |
| 0.35.0 | 2026-05-19 | 164.6 MiB | 345.6 MiB | |
| 0.33.835 | 2026-05-13 | 164.2 MiB | 344.3 MiB | |
| 0.33.831 | 2026-05-13 | 164.1 MiB | 344.1 MiB | |
| 0.33.827 | 2026-05-12 | 164.1 MiB | 344.0 MiB | |
| 0.33.826 | 2026-05-12 | 164.1 MiB | 344.0 MiB | |
| 0.33.824 | 2026-05-12 | 164.1 MiB | 344.0 MiB | |
| 0.33.823 | 2026-05-12 | 164.1 MiB | 344.0 MiB | |
| 0.33.822 | 2026-05-12 | 164.1 MiB | 343.9 MiB | |
| 0.33.821 | 2026-05-12 | 164.1 MiB | 343.9 MiB | |
| 0.33.814 | 2026-05-12 | 164.1 MiB | 343.9 MiB | |
| 0.33.813 | 2026-05-12 | 164.1 MiB | 343.9 MiB | |
| 0.33.804 | 2026-05-11 | 164.1 MiB | 343.8 MiB | |
| 0.33.799 | 2026-05-11 | 162.4 MiB | 340.2 MiB | |
| 0.33.789 | 2026-05-11 | 162.4 MiB | 340.4 MiB | |
| 0.33.788 | 2026-05-11 | 162.4 MiB | 340.4 MiB | |
| 0.33.787 | 2026-05-11 | 162.4 MiB | 340.4 MiB | |
| 0.33.786 | 2026-05-11 | 162.4 MiB | 340.4 MiB | |
| 0.33.784 | 2026-05-11 | 162.4 MiB | 340.4 MiB | |
| 0.33.733 | 2026-05-08 | 162.3 MiB | 340.3 MiB | |
| 0.33.732 | 2026-05-08 | 162.4 MiB | 340.3 MiB | |
| 0.33.731 | 2026-05-08 | 162.4 MiB | 340.3 MiB | |
| 0.33.726 | 2026-05-08 | 162.3 MiB | 340.3 MiB | |
| 0.33.718 | 2026-05-08 | 162.3 MiB | 340.2 MiB | |
| 0.33.712 | 2026-05-07 | 162.2 MiB | 340.1 MiB | |
| 0.33.706 | 2026-05-07 | 162.2 MiB | 340.1 MiB | |
| 0.33.703 | 2026-05-07 | 162.2 MiB | 340.1 MiB | |
| 0.33.702 | 2026-05-07 | 162.2 MiB | 340.1 MiB | |
| 0.33.701 | 2026-05-07 | 162.2 MiB | 340.1 MiB | |
| 0.33.700 | 2026-05-07 | 162.2 MiB | 340.1 MiB | |
| 0.33.697 | 2026-05-07 | 162.2 MiB | 340.1 MiB | |
| 0.33.696 | 2026-05-06 | 162.2 MiB | 340.1 MiB | |
| 0.33.695 | 2026-05-06 | 162.2 MiB | 340.1 MiB | |
| 0.33.694 | 2026-05-06 | 162.2 MiB | 340.1 MiB | |
| 0.33.693 | 2026-05-06 | 162.2 MiB | 340.1 MiB | |
| 0.33.688 | 2026-05-06 | 162.2 MiB | 340.0 MiB | |
| 0.33.685 | 2026-05-06 | 162.2 MiB | 340.0 MiB | |
| 0.33.680 | 2026-05-06 | 162.2 MiB | 340.0 MiB | |
| 0.33.660 | 2026-05-06 | 162.2 MiB | 340.0 MiB | |
| 0.33.655 | 2026-05-06 | 162.2 MiB | 340.0 MiB | |
| 0.33.650 | 2026-05-06 | 162.2 MiB | 340.0 MiB | |
| 0.33.647 | 2026-05-05 | 162.2 MiB | 340.0 MiB | |
| 0.33.644 | 2026-05-05 | 162.2 MiB | 340.0 MiB | |
| 0.33.643 | 2026-05-05 | 162.2 MiB | 340.0 MiB | |
| 0.33.624 | 2026-05-03 | 161.9 MiB | 339.0 MiB | |
| 0.33.614 | 2026-05-03 | 161.9 MiB | 339.0 MiB | |
| 0.33.592 | 2026-05-02 | 161.9 MiB | 339.0 MiB | |
| 0.33.591 | 2026-05-02 | 161.9 MiB | 339.0 MiB | |
| 0.33.590 | 2026-05-02 | 161.9 MiB | 339.0 MiB | |
| 0.33.589 | 2026-05-02 | 161.9 MiB | 339.0 MiB | |
| 0.33.586 | 2026-05-02 | 161.9 MiB | 339.0 MiB | |
| 0.33.585 | 2026-05-02 | 161.9 MiB | 339.0 MiB | |
| 0.33.560 | 2026-05-01 | 161.0 MiB | 337.2 MiB | |
| 0.33.533 | 2026-04-30 | 160.8 MiB | 336.4 MiB | |
| 0.33.512 | 2026-04-29 | 160.5 MiB | 335.6 MiB | |
| 0.33.511 | 2026-04-29 | 160.5 MiB | 335.5 MiB | |
| 0.33.510 | 2026-04-29 | 160.5 MiB | 335.5 MiB | |
| 0.33.509 | 2026-04-29 | 160.4 MiB | 335.1 MiB | |
| 0.33.508 | 2026-04-29 | 160.4 MiB | 335.1 MiB | |
| 0.33.507 | 2026-04-29 | 160.3 MiB | 334.8 MiB | |
| 0.33.506 | 2026-04-29 | 160.3 MiB | 334.8 MiB | |
| 0.33.505 | 2026-04-29 | 160.3 MiB | 334.8 MiB | |
| 0.33.504 | 2026-04-29 | 160.2 MiB | 334.7 MiB | |
| 0.33.503 | 2026-04-29 | 160.2 MiB | 334.7 MiB | |
| 0.33.502 | 2026-04-29 | 160.2 MiB | 334.7 MiB | |
| 0.33.394 | 2026-04-25 | 159.8 MiB | 333.7 MiB | |
| 0.33.372 | 2026-04-24 | 159.8 MiB | 333.6 MiB | |
| 0.33.356 | 2026-04-24 | 159.8 MiB | 333.6 MiB | |
| 0.33.329 | 2026-04-23 | 159.8 MiB | 333.6 MiB | |
| 0.33.319 | 2026-04-22 | 159.8 MiB | 333.4 MiB | |
| 0.33.317 | 2026-04-22 | 159.8 MiB | 333.4 MiB | |
| 0.33.314 | 2026-04-22 | 159.8 MiB | 333.4 MiB | |
| 0.33.311 | 2026-04-21 | 159.8 MiB | 333.4 MiB | |
| 0.33.298 | 2026-04-20 | 159.7 MiB | 333.1 MiB | |
| 0.33.296 | 2026-04-20 | 159.7 MiB | 333.1 MiB | |
| 0.33.284 | 2026-04-19 | 159.7 MiB | 333.1 MiB | |
| 0.33.245 | 2026-04-17 | 158.6 MiB | 330.9 MiB | |
| 0.33.240 | 2026-04-17 | 158.6 MiB | 330.9 MiB | |
| 0.33.234 | 2026-04-17 | 158.6 MiB | 330.8 MiB | |
| 0.33.233 | 2026-04-17 | 158.6 MiB | 330.9 MiB | |
| 0.33.232 | 2026-04-17 | 158.6 MiB | 330.9 MiB | |
| 0.33.231 | 2026-04-17 | 158.6 MiB | 330.9 MiB | |
| 0.33.230 | 2026-04-17 | 158.6 MiB | 330.9 MiB | |
| 0.33.229 | 2026-04-17 | 158.6 MiB | 330.9 MiB | |
| 0.33.228 | 2026-04-17 | 158.6 MiB | 330.9 MiB | |
| 0.33.227 | 2026-04-17 | 158.6 MiB | 330.9 MiB | |
| 0.33.226 | 2026-04-17 | 158.6 MiB | 330.9 MiB | |
| 0.33.225 | 2026-04-17 | 158.6 MiB | 330.9 MiB | |
| 0.33.224 | 2026-04-17 | 158.6 MiB | 330.9 MiB | |
| 0.33.223 | 2026-04-17 | 158.6 MiB | 330.9 MiB | |
| 0.33.222 | 2026-04-17 | 158.6 MiB | 330.9 MiB | |
| 0.33.221 | 2026-04-17 | 158.6 MiB | 330.8 MiB | |
| 0.33.220 | 2026-04-17 | 158.6 MiB | 330.8 MiB | |
| 0.33.219 | 2026-04-17 | 158.6 MiB | 330.8 MiB | |
| 0.33.214 | 2026-04-16 | 158.6 MiB | 330.8 MiB | |
| 0.33.199 | 2026-04-15 | 158.3 MiB | 330.0 MiB | |
| 0.33.198 | 2026-04-15 | 158.3 MiB | 330.0 MiB | |
| 0.33.197 | 2026-04-15 | 158.3 MiB | 330.0 MiB | |
| 0.33.196 | 2026-04-15 | 158.3 MiB | 330.0 MiB | |
| 0.33.195 | 2026-04-15 | 158.3 MiB | 330.0 MiB | |
| 0.33.194 | 2026-04-15 | 158.3 MiB | 330.0 MiB | |
| 0.33.193 | 2026-04-15 | 158.3 MiB | 330.0 MiB | |
| 0.33.192 | 2026-04-15 | 158.3 MiB | 330.0 MiB | |
| 0.33.191 | 2026-04-15 | 158.3 MiB | 330.0 MiB | |
| 0.33.190 | 2026-04-15 | 158.3 MiB | 330.0 MiB | |
| 0.33.189 | 2026-04-15 | 158.3 MiB | 330.0 MiB | |
| 0.33.188 | 2026-04-15 | 158.3 MiB | 330.0 MiB | |
| 0.33.187 | 2026-04-15 | 158.3 MiB | 330.0 MiB | |
| 0.33.186 | 2026-04-15 | 158.3 MiB | 330.0 MiB | |
| 0.33.185 | 2026-04-15 | 158.3 MiB | 330.0 MiB | |
| 0.33.182 | 2026-04-15 | 158.3 MiB | 330.0 MiB | |
| 0.33.179 | 2026-04-15 | 158.3 MiB | 330.0 MiB | |
| 0.33.177 | 2026-04-15 | 158.3 MiB | 330.0 MiB | |
| 0.33.175 | 2026-04-15 | 158.3 MiB | 330.0 MiB | |
| 0.33.173 | 2026-04-15 | 158.3 MiB | 330.0 MiB | |
| 0.33.171 | 2026-04-15 | 158.3 MiB | 330.0 MiB | |
| 0.33.169 | 2026-04-14 | 158.3 MiB | 330.0 MiB | |
| 0.33.168 | 2026-04-14 | 158.3 MiB | 330.0 MiB | |
| 0.33.166 | 2026-04-14 | 155.9 MiB | 323.7 MiB | |
| 0.33.164 | 2026-04-14 | 155.9 MiB | 323.7 MiB | |
| 0.33.163 | 2026-04-14 | 155.9 MiB | 323.7 MiB | |
| 0.33.155 | 2026-04-14 | 155.0 MiB | 318.8 MiB | |
| 0.33.145 | 2026-04-14 | 155.0 MiB | 318.8 MiB | |
| 0.33.142 | 2026-04-14 | 155.0 MiB | 318.8 MiB | |
| 0.33.122 | 2026-04-13 | 155.5 MiB | 319.9 MiB | |
| 0.33.110 | 2026-04-13 | 155.5 MiB | 319.9 MiB | |
| 0.33.102 | 2026-04-12 | 155.5 MiB | 320.0 MiB | post-ultra-long-sessions |
| 0.33.91 | 2026-04-12 | 151.8 MiB | 320.8 MiB | pre-ultra-long-sessions |
| (pre-ANGLE) | 2026-03-29 | 147.7 MiB | 309.8 MiB | no libEGL/libGLESv2 |

---

## Version History (Latest First)

### v0.32.89 (2026-03-25)
- **Agent:** Claude Sonnet 4.6
- **Changes:**
  - fix: prevent zombie agent processes from causing sustained high CPU — SIGTERM/SIGKILL on stop(), sysinfo dead-PID eviction, delete_block now calls delete_controller to avoid registry leak
  - fix: xterm.js cursor blink rAF loop — cursorBlink: false by default, re-enabled on focus

### v0.32.83 (2026-03-24)
- **Agent:** Claude Sonnet 4.6
- **Changes:**
  - fix: pin macOS window buttons on chrome zoom — use width:100% not calc(100vw/factor)

### v0.32.9-fork (2026-03-17)
- **Agent:** Claude Sonnet 4.6
- **Changes:**
  - fix: Linux AppImage cog icon — replace .DirIcon absolute symlink with real file copy
  - fix: backspace regression on Linux — force xterm.js Canvas renderer on WebKitGTK
  - fix: remove stale versioned .desktop registration (Wayland app_id = binary name)
  - docs: CLAUDE.md — document recurring Linux issues to prevent regressions

### v0.31.42-fork (2026-03-04)
- **Agent:** AgentX
- **Changes:**
  - feat: add bottom status bar (backend health, connections, config errors, update status, version)
  - fix: version-specific bundle identifier (v0-31) for macOS multi-instance coexistence

### v0.31.18-fork (2026-03-02)
- **Agent:** AgentA
- **Changes:**
  - feat: add Copy and Paste to pane right-click context menu
  - Copy reads xterm.js selection for terminals, window.getSelection() for others
  - Paste uses async clipboard read + terminal.paste() for terminal panes

### v0.31.17-fork (2026-03-02)
- **Agent:** AgentA
- **Changes:**
  - fix: correct package:portable:linux build — add missing copy:schema step, fix AppDir path, preserve AppImage output

### v0.31.16-fork (2026-03-01)
- **Agent:** AgentA
- **Changes:**
  - feat: pane right-click context menu — Split Up/Down/Left/Right + Open in VSCode

### v0.31.15-fork (2026-03-01)
- **Agent:** AgentA
- **Changes:**
  - chore: deploy build

### v0.31.14-fork (2026-03-01)
- **Agent:** AgentA
- **Changes:**
  - fix: restore shell integration scripts — deploy bash/zsh/pwsh/fish hooks on terminal start
  - fix: inject AGENTMUX_BLOCKID, AGENTMUX_TABID, TERM_PROGRAM env vars into PTY
  - fix: pane title and color from WAVEMUX_AGENT_ID now works again

### v0.31.13-fork (2026-02-28)
- **Agent:** AgentA
- **Changes:**
  - fix: agent Connect button — capture OAuth URL from PTY and open browser
  - feat: full-screen "Waiting for authorization" overlay during auth flow
  - docs: AGENT_AUTH_STATE_MACHINES.md — state machine reference

### v0.31.12-fork (2026-02-28)
- **Agent:** AgentA
- **Changes:**
  - feat: window instance indicator (1), (2) in title bar
  - docs: updated README, BUILD, CONTRIBUTING for 100% Rust stack

### v0.31.9-fork (2026-02-21)
- **Agent:** AgentA
- **Changes:**
  - perf: Convert Hack Nerd Mono fonts from TTF to WOFF2 (-5 MB)
  - perf: Exclude duplicate Monaco workers and NLS locales from static copy (-11.2 MB)
  - perf: Lazy-load WaveStreamdown to defer shiki (9.4 MB) to on-demand
  - perf: Strip redundant KaTeX TTF/WOFF fonts from build output (-876 KB)

### v0.31.4-fork (2026-02-21)
- **Agent:** AgentA
- **Changes:**
  - Simplified agent view to single Connect button flow
  - Removed debug logs and unused barrel exports from agent widget
  - Fixed #351: add copy:schema task to Taskfile.yml (dist/schema/ missing after clean)
  - Added screenshot patterns to .gitignore
  - Added debugging quick reference to CLAUDE.md

### v0.31.3-fork (2026-02-21)
- **Agent:** AgentA
- **Changes:**
  - Fix CLI auth flow: correct state machine, proper --verbose flag for stream-json
  - Remove hardcoded OAuth URL (was wrong endpoint)
  - Auth status check before session start

### v0.31.2-fork (2026-02-20)
- **Agent:** AgentA
- **Changes:**
  - Multi-provider CLI onboarding, auth management, and session abstraction
  - New providers/ directory with Claude, Codex, Gemini translator stubs
  - SetupWizard component for first-run onboarding
  - Rust backend providers.rs for multi-provider CLI auth checks
  - SPEC_CLAUDE_CLI_INTEGRATION.md design doc

### v0.31.0-fork (2026-02-20)
- **Agent:** AgentA
- **Changes:**
  - 100% Rust release: removed all Go source code (cmd/, pkg/, go.mod, go.sum)
  - wsh rewritten in Rust (wsh-rs crate): 1.1 MB binary vs 11 MB Go (90% size reduction)
  - Added sysinfo data collection to Rust backend (CPU, memory, network graphs)
  - Added getmeta, setmeta, waveinfo RPC handlers to Rust backend
  - Updated build system: all build tasks now use cargo (no Go/CGO dependency)
  - Binary size: agentmuxsrv-rs 4.4 MB + wsh 1.1 MB = 5.5 MB total (vs ~25 MB Go)

### v0.30.8-fork (2026-02-20)
- **Agent:** AgentA
- **Changes:**
  - Tree shake: delete 8 dead Rust modules (wcloud, shellutil, webhookdelivery, suggestion, telemetry, faviconcache, blocklogger, authkey)
  - Suppress 911 compiler warnings with #![allow(dead_code)] on Go-port modules
  - Remove all Electron references from frontend (rename ElectronApi → AppApi, ElectronContextMenuItem → NativeContextMenuItem, etc.)
  - Archive old docs/specs, reorganize debug scripts
  - Net removal of 3,449 lines of dead code

### v0.30.6-fork (2026-02-19)
- **Agent:** AgentA
- **Changes:**
  - Fix grey screen on startup: add 5s RPC timeouts and error recovery
  - showStartupError() renders user-facing error instead of blank screen
  - 30s safety-net timeout forces body visible if still hidden

### v0.30.5-fork (2026-02-19)
- **Agent:** AgentA
- **Changes:**
  - Modularize filestore.rs (1531 lines) into 7 focused files under filestore/ directory
  - No behavior changes — pure mechanical extraction
  - All 34 filestore tests pass

### v0.30.4-fork (2026-02-19)
- **Agent:** AgentA
- **Changes:**
  - Fix widgets, config event, and object CRUD in Rust backend

### v0.30.3-fork (2026-02-19)
- **Agent:** AgentA
- **Changes:**
  - Terminal I/O with real PTY support (portable-pty) in Rust backend
  - Wire controllerresync, controllerinput RPC handlers
  - Wire blockinput, setblocktermsize wscommands
  - Wire eventsub/eventunsub/eventunsuball to WPS Broker
  - Add EventBusBridge for Broker → EventBus → WebSocket event delivery
  - Replace unsafe run_lock pointer with safe Arc<AtomicBool>

### v0.30.0-fork (2026-02-17)
- **Agent:** AgentO
- **Changes:**
  - Rust backend parity fixes: match Go response shapes for all startup RPC calls
  - Fix meta null/empty serialization, otype in GetObject, isnew/pos/winsize defaults
  - Fix ListWorkspaces, GetAllConnStatus, tab naming, pinned tabs
  - Add parity test harness (scripts/parity-test.sh) — 8/8 tests pass
  - Default sidecar to Rust backend (agentmuxsrv-rs)

### v0.29.1-fork (2026-02-17)
- **Agent:** AgentX
- **Changes:**
  - Fix Linux AppImage build: use appimagetool when linuxdeploy crashes
  - Add agentmuxsrv-rs (Rust backend) to package:portable:linux build pipeline
  - Fix icon naming issue in AppDir (AgentMux.png → agentmux.png for desktop file)
  - Add scripts/build-appimage.sh with dynamic version and clear step ordering

### v0.29.0-fork (2026-02-16)
- **Agent:** AgentO
- **Changes:**
  - Wire Rust backend (agentmuxsrv-rs): replace all 501 stubs with real handlers
  - Implement full service dispatch (30+ methods: object, client, window, workspace, block, userinput)
  - Wire file endpoint, 9 reactive endpoints, WebSocket, AI chat SSE streaming, schema/docsite
  - Backend initialization: WaveStore, FileStore, EventBus, Broker, ReactiveHandler, Poller
  - Binary 9x smaller (3.1MB vs 28.5MB), memory 3.6x lower, latency 19-44% faster than Go
  - All 1089 unit tests + 4 integration tests pass

### v0.28.20-fork (2026-02-16)
- **Agent:** AgentO
- **Changes:**
  - Harden E2E tests: replace browser.pause() with proper waitUntil waits
  - Add data-testid attributes to UI components for stable test selectors
  - Create macOS-compatible WDIO config with mocked Tauri IPC
  - Add window-controls and layout regression test specs
  - Add byTestId() and waitForZoomChange() test helpers
  - Update SPEC_E2E_TESTING_MACOS.md with implementation details

### v0.28.5-fork (2026-02-15)
- **Agent:** AgentO
- **Changes:**
  - Remove notification bell icon from widget bar (unused dev-only UI)

### v0.28.4-fork (2026-02-15)
- **Agent:** AgentO
- **Changes:**
  - Fix: zsh "no matches found: wsh-*" error in shell integration
  - Use zsh (N) nullglob qualifier for portable wsh detection
  - Prevents zsh nomatch error when no wsh-* files exist in app directory

### v0.28.3-fork (2026-02-15)
- **Agent:** AgentO
- **Changes:**
  - Fix: Deploy wsh binary on macOS for shell integration
  - Set WAVETERM_APP_PATH env var so Go backend can locate wsh
  - Runtime copy of bundled wsh to bin/ with correct versioned name
  - Sync wsh binaries for dev mode in Taskfile.yml

### v0.27.14-fork (2026-02-15)
- **Agent:** AgentO
- **Changes:**
  - Fix: Skip systray on macOS to prevent backend crash (CGO signal fault in getlantern/systray)
  - Resolves blank screen issue on macOS ARM64

### v0.27.11-fork (2026-02-15)
- **Agent:** AgentX
- **Changes:**
  - Feat: Phase 5 - Unified Agent Widget Registration & Integration
  - Fix: Complete state scoping refactor - per-instance atoms to prevent state bleeding
  - Created AgentViewModel for state management and terminal streaming
  - Registered agent widget in block registry and widget config
  - Added AgentViewWrapper to bridge ViewModel and component interfaces
  - Enhanced stream parser with parseEvent() method
  - Users can now create and use unified agent widgets from UI
  - Completes Phases 1-5 of unified agent widget implementation

### v0.27.10-fork (2026-02-15)
- **Agent:** AgentX
- **Changes:**
  - Feat: Robust shell integration with self-healing
  - Add version guard to detect stale shell integration files
  - Implement multi-strategy wsh binary discovery (portable > installed > PATH)
  - Add defensive execution with graceful degradation
  - Wrap all wsh calls in Test-WshAvailable checks
  - Use -ErrorAction SilentlyContinue on all cleanup operations
  - Add template versioning support (AGENTMUX_VERSION, TIMESTAMP)

### v0.27.9-fork (2026-02-14)
- **Agent:** AgentX
- **Changes:**
  - Feat: Add `package:macos` task for platform-specific macOS builds
  - Creates .app and .dmg bundles on macOS
  - Documented CGO code signing limitations and workarounds
  - Fixed ExpectedVersion constant synchronization

### v0.26.0 (2026-02-12)
- **Agent:** AgentClaude
- **Changes:**
  - Feat: Display AgentMux version in tabbar (centered, clickable to copy)
  - Feat: Enable window dragging from entire tabbar area
  - Feat: Add right-click context menu to toggle widget visibility
  - Fix: Add macOS-specific version bump script (bump-version-osx.sh)

### v0.16.7 (2026-01-16)
- **Agent:** AgentA
- **Changes:**
  - Feat: Auto-load agentmux config from file on startup
  - Add LoadAgentMuxConfigFile() to load ~/.waveterm/agentmux.json
  - Add SaveAgentMuxConfigFile() to persist runtime config changes
  - ReconfigureGlobalPoller() now saves config to file automatically
  - No pre-configuration needed - just place agentmux.json and restart
  - Priority: config file < env vars (env vars override file config)

### v0.16.6 (2026-01-16)
- **Agent:** AgentA
- **Changes:**
  - Feat: Runtime agentmux config via wsh agentmux command
  - Add ReconfigureGlobalPoller() for runtime poller updates
  - Add HTTP endpoints: /wave/reactive/poller/config, /status
  - Add OSC 16162 "X" command for agentmux config
  - New wsh commands: `wsh agentmux config`, `wsh agentmux status`
  - Allows configuring AgentMux without restarting AgentMux

### v0.16.5 (2026-01-16)
- **Agent:** AgentA
- **Changes:**
  - Fix: Revert to synchronous Enter key for reactive injection
  - Add rate limiter (10 req/sec) for DoS protection
  - Docs: Add REACTIVE_INJECTION_REGRESSION_REPORT.md

### v0.16.4 (2026-01-16)
- **Agent:** AgentA
- **Changes:**
  - Fix: Enter key retry with 3 attempts (still broken)
  - Added documentation for the issue

### v0.16.3 (2026-01-16)
- **Agent:** AgentA
- **Changes:**
  - Fix: Enter key timing for reactive injection (300ms delay, CRLF)
  - Added retry after 700ms (still broken)

### v0.16.2 (2026-01-16)
- **Agent:** AgentA
- **Changes:**
  - Feat: Made Enter key async to prevent DoS (breaking change)
  - This change broke message/Enter coordination

### v0.16.1 (2026-01-16)
- **Agent:** AgentA
- **Changes:**
  - Feat: Cross-host reactive messaging poller (#144)
  - AgentMux polls AgentMux for pending injections from remote agents
  - New endpoint: /wave/reactive/poller/stats for monitoring
  - Configurable via AGENTMUX_URL, AGENTMUX_TOKEN env vars
  - Enables agent-to-agent messaging across different machines

### v0.16.0 (2026-01-16)
- **Agent:** AgentA
- **Changes:**
  - Feat: Reactive agent-to-agent messaging (#140, #141)
  - Inject messages directly into running Claude Code instances
  - New HTTP API: /wave/reactive/inject, /agents, /register, /unregister, /audit
  - Frontend auto-registers agents via OSC 16162 WAVEMUX_AGENT_ID
  - Message sanitization and audit logging
  - AgentMux inject_terminal MCP tool (agentmux#69)

### v0.15.15 (2026-01-16)
- **Agent:** AgentX
- **Changes:**
  - Feat: add WAVEMUX_AGENT_TEXT_COLOR support for pane header text (#137)
  - Customizable text color for agent pane headers
  - Smart defaults: white text on dark backgrounds, black on light

### v0.15.14 (2026-01-16)
- **Agent:** AgentA
- **Changes:**
  - Refactor: remove AGENTMUX_AGENT_ID coupling (#135)
  - AgentMux now only uses WAVEMUX_AGENT_ID for agent identity
  - Shell integration scripts cleaned of AGENTMUX fallbacks

### v0.15.13 (2026-01-15)
- **Agent:** AgentA
- **Changes:**
  - Fix: prevent duplicate title display in pane header and titlebar (#134)
  - Fix: decouple system hostname from agent detection (#132)

### v0.15.12 (2026-01-15)
- **Agent:** AgentA
- **Changes:**
  - Docs: update VERSION_HISTORY.md to reflect current state (#130)

### v0.15.9 - v0.15.11 (2026-01-15)
- **Agent:** AgentA
- **Changes:**
  - Fix: disable hostname-based agent detection for local terminals (#127)
  - Local terminals no longer auto-detect agent from hostname patterns
  - Explicit `agent-workspaces` directory pattern still works
  - Env vars (WAVEMUX_AGENT_ID) take highest priority

### v0.15.5 - v0.15.8 (2026-01-14)
- **Agent:** AgentX
- **Changes:**
  - Fix: Claude activity display - no duplicate, bold in header (#126)
  - Fix: per-pane agent identification + build system fixes (#125)
  - Fix: re-enable hardware acceleration by default (#123)

### v0.15.4 (2026-01-13)
- **Agent:** AgentX
- **Changes:**
  - Feat: add AgentY to default agent colors (#122)
  - Feat: Display Claude activity summaries in pane title bar (#121)
  - Feat: per-pane agent colors via shell environment variables (#120)
  - Fix: improve agent detection path matching with trailing slash (#119)

### v0.15.0 - v0.15.3 (2026-01-12)
- **Agent:** AgentX
- **Changes:**
  - Feat: Add agent colors to terminal pane headers (#103)
  - Feat: environment variable-based agent detection (#102)
  - Disable Dependabot - causing too many blockers (#118)
  - Sync missing aiprompts files from upstream waveterm

### v0.14.0 (2026-01-09)
- **Changes:**
  - Removed Storybook (unused dev tool, ~36MB savings)
  - Removed Storybook references from Dependabot config
  - Fixed remote desktop startup failures (reverted to simple 1-terminal layout)
  - Disabled hardware acceleration for Windows Sandbox/RDP compatibility
  - Added console window with verbose startup logging
  - Multiple dependency updates (xterm, monaco, react-hook-form, etc.)

### v0.13.3 - v0.13.6 (2026-01-08)
- **Changes:**
  - Various hardware acceleration and startup fixes
  - Window size calculation debugging
  - Layout fixes for remote desktop

### v0.12.14-fork (2025-10-20)

- **Branch:** `feature/high-contrast-terminal-borders`
- **Agent:** agentx
- **Changes:**
  - **P0 FIX:** Cross-platform wsh binary exclusions (breaks macOS/Linux builds)
  - **P1 FIX:** Updater IPC handler crash when auto-update disabled
  - Added RELEASE_CHECKLIST.md with comprehensive workflow guide
  - Enhanced bump-version.sh to prevent releasing old code
  - Documented correct release workflow to prevent v0.12.13 issue recurrence

### v0.12.13-fork (2025-10-20)

- **Branch:** `feature/high-contrast-terminal-borders`
- **Agent:** agentx
- **Changes:**
  - Fix title bar instance number parsing bug (was showing "undefined")
  - Add comprehensive app name and instance tests
  - **NOTE:** This version was released BEFORE instance parsing fix was committed
  - **ISSUE:** Users downloaded old code under new version number
  - **RESOLUTION:** v0.12.14 includes all fixes with corrected workflow

### v0.12.12-fork (2025-10-20)

- **Branch:** `feature/high-contrast-terminal-borders`
- **Changes:**
  - Package verification and version consistency fixes

### v0.12.11-fork (2025-10-20)
- **Changes:**
  - Version management improvements and documentation

### v0.12.10-fork (2025-10-19)

- **Branch:** `feature/high-contrast-terminal-borders`
- **Changes:**
  - Fix waveConfigDirName undefined error
  - Add smoke tests for configuration

### v0.12.9-fork (2025-10-19)
- **Changes:**
  - Fix waveDirName undefined error
  - Add more configuration tests

### v0.12.8-fork (2025-10-19)
- **Changes:**
  - Implement portable multi-instance mode with persistent settings

### v0.12.7-fork (2025-10-19)
- **Changes:**
  - UI improvements: hard corners, better borders
  - Fix settings persistence issues
  - Optimize build size: remove heavy artifacts

### v0.12.6-fork (2025-10-19)
- **Changes:**
  - Add comprehensive crash reporting system

### v0.12.3-fork (2025-10-19)

- **Agent:** agentx
- **Branch:** `agentx/merge-upstream-v0.12.0`
- **Changes:**
  - Add high-contrast white borders to unselected terminal blocks
  - Fix electron-builder packaging bug (upgrade to v26.1.0)
  - Document critical electron-builder files configuration bug
  - Add build investigation spec and artifact verification
  - Added multi-instance development support
  - Added comprehensive documentation (BUILD.md, CLAUDE.md)
  - **Added version management scripts (bump-version.sh/ps1) and this VERSION_HISTORY.md**

### v0.12.2-fork
- Multi-instance support improvements
- Multi-instance dialog

### v0.12.1-fork
- Inherit main install profile
- Initial multi-instance support with shared config

### v0.12.0-fork
- Initial merge from upstream v0.12.0

---

## Upstream

- **Upstream:** https://github.com/wavetermdev/waveterm (base v0.12.0)
- **Fork:** https://github.com/agentmuxai/agentmux

## Version Bumps

Always use `@a5af/bump-cli` — never edit version numbers manually.

```bash
bump patch -m "Description" --commit
bump verify
```

See `.bump.json` for config and [BUILD.md](./BUILD.md) for the full workflow.
