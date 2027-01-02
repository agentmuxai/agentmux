# Competitive benchmark harness

Measures memory and load time of AgentMux and of the products people compare it with, on Windows, macOS and Linux, once a
month, with a method a third party can repeat. The method, the fairness rules and the reasons are in
[`SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md`](../../../docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md);
this file says what is here and how to extend it.

It is a lab: it takes the screen of the machine it runs on. It runs on a testbed host under a lab card, never on a person's own
machine, and only against products whose terms have been read: `core/config.mjs` refuses to run a product whose terms are
`unread` or `restricted`, and to publish one whose `publish` flag a person has not set (the spec's section 7).

## What is here

| Folder | What it holds | State |
|---|---|---|
| `core/` | statistics and the claim rule (`stats.mjs`), the result-file checker (`schema.mjs`), when a run counts (`validity.mjs`), the result store and monthly summary (`results.mjs`), the configuration loader and the terms gate (`config.mjs`), the adapter contract (`adapter.mjs`), which processes belong to a product (`tree.mjs`), memory sampling (`memory.mjs`), one run of a product: launch markers, memory states and growth (`runner.mjs`), the monthly report's tables, claims, trend and flags (`report.mjs`) | built, tested against fakes |
| `schema/` | `run.schema.json`, `summary.schema.json` | built |
| `config/` | `products.json` with each product's terms record, `profiles.json`, `hosts.example.json` (the real hosts file is kept private with the results) | built |
| `platform/` | `driver.mjs` is the interface every operating system's driver implements; `watcher.mjs` is what the drivers share (the screen watcher's waiting, the tree's process list for it, ending a tree deepest first); `index.mjs` picks the driver by the hosts file's `os`; one driver per system | the interface, the Windows driver (`windows.mjs`, with its `windows/probe.ps1` helper) the macOS driver (`macos.mjs`, with its `macos/probe.swift` helper, compiled on the host on first use) and the Linux driver (`linux.mjs`, with its `linux/probe.py` helper) |
| `adapters/` | one file per product; see its README for adding one | the contract and the AgentMux adapter (`agentmux.mjs`: launch, settings, process tree; its agent-ready marker and sessions wait for the mock model); other adapters later |
| `mock-model/` | the local model server the products are pointed at: the Anthropic messages API, the OpenAI chat and responses APIs and a local-model chat endpoint, one recorded reply at a fixed pace (workload W1) | built, tested over real loopback requests; W2 (tool calls) is added per product with its adapter |

## Mock model

`mock-model/server.mjs` answers every request with the same recorded reply (about 8,000 words, streamed over one minute: workload W1),
in the protocol the request used, so a product pointed at it spends no tokens and has no network in its timing. It listens on the
loopback only. A "token" is one word and its space; the usage numbers it reports are an estimate (a quarter of the request's characters in,
the word count out), not a tokenizer's. It records each request and whether the client read the reply to the end.

```
node scripts/perf/competitive/mock-model/server.mjs [--port 0] [--tokens 8000] [--seconds 60]   # prints {"url","port"} and serves until stopped
```

In code: `createMockServer({ tokens, durationMs, seed })` returns `listen()`, `close()`, `stats()` and `reset()`.

## Self-check

`selfcheck.mjs` is the one-run check of a host: AgentMux launched from a production build for a first launch, a warm launch and a
memory pass with no agent, to prove the driver, adapter and runner work together there. It takes the screen and keyboard of the
host, so it runs only under a lab card, on a testbed host, with the host's custodian told. It saves small pictures of the window at each
step (the first window, while waiting for content, the content, the echo) under `<results folder>/evidence/<run id>/`, so the markers can be
checked by eye, which the spec asks for once per adapter.

```
node scripts/perf/competitive/selfcheck.mjs --portable <build folder> --host <id> --hosts <hosts.json> --out <results folder>
```

### macOS hosts

The macOS driver compiles `platform/macos/probe.swift` once on the host (`xcrun swiftc`, so the Xcode command line tools must be installed), then uses it for the process list (start times to the microsecond), the physical-footprint memory number and the window watcher. It reads another app's window only with the **Screen Recording** permission and types only with the **Accessibility** permission, both granted to the app that starts the run (the terminal); the watcher says which one is missing before it starts. A memory-only run does not type. The quiet-host check fails while any AgentMux or agent CLI process runs, so on a Mac the custodian stops those first (or uses a clean virtual machine). The helper has been checked only by its tests' canned answers and by reading; the first self-check on a real Mac is its real test.

### Linux hosts

The Linux driver reads processes and the proportional set size (PSS, from `smaps_rollup`) straight from /proc, and watches the product's window on an X11 display with `platform/linux/probe.py`, which needs only Python 3 and the system's libX11 and libXtst. A window belongs to the product when its `_NET_WM_PID` is in the tree. The host needs a real X session (a Wayland-only session is a separate run, and the helper says so); typing needs the XTEST extension and a window manager that lets the helper give the window the keyboard focus. The quiet-host check fails while any AgentMux or agent CLI process runs. The helper was checked end to end on a virtual X display with a terminal window (window, content, typed echo, pictures); a real desktop session is the self-check's job.

## Command-line products (not measured)

The benchmark covers desktop apps only, so the products file lists no command-line product and `selfcheck.mjs --product` and `campaign.mjs` refuse one. What follows describes the terminal launch mode and the command-line adapters that were built before that scope was set. They are kept, unused, so a later command-line comparison would start from working code: to use one, give its product a row in `config/products.json` again.

A command-line product has no window, so it is started inside a pseudo-terminal (`platform/pty/ptyrun.py`, macOS and Linux; a Windows terminal is not built yet) and its launch markers are read from the terminal, against the mock model, which answers at once so the numbers are the product's own:

| Marker | In a terminal |
|---|---|
| T1 | the first byte the command writes |
| T2 | the prompt ready: the screen shows the product's input prompt (the adapter says what that looks like) |
| T3 | the first streamed token: the first words of the mock's reply to a test prompt typed at T2 appear |
| T4 | the reply complete: its last words appear |

Text is compared with all white space removed (a terminal draws a space as a cursor move). A picture of a terminal cannot be taken, so the text on it at each marker is saved under `evidence/<run id>/`. The first-run questions of a product (theme, trust, key) cannot be answered without a person, so the adapter answers them in its settings and a first run says so. `adapters/claude-code.mjs` is the first such adapter: it rebuilds the environment from a short allow-list, points the product at the mock with a made-up key, and turns its telemetry and update checks off. `adapters/codex-cli.mjs` is the second: it writes the mock as a model provider into the product's own configuration file (the responses protocol, a made-up key), switches off the features that start background work of their own (a daemon that outlives the terminal, a plugin catalogue fetched with git, browser and computer control), and names a model the product does not know, which it says so in a footer note, because a model it knows would first ask a question that cannot be answered without a person. Its input line is drawn about a second and a half before its session has started, so T2 waits for the model's name to appear below it. It sends the return key 300 ms after the text (a return that follows the text at once is read as part of a paste); that pause is inside every T3, as a person's typing is. It makes two requests to the mock for each prompt (the second names the conversation).
`adapters/hermes-cli.mjs` is the third: it writes the mock as the product's custom provider (the chat protocol) into its home folder and starts its classic command-line mode. It stops the product's lazy installs of optional packages (the first start of a pip install runs `pip` for a speech package, which takes minutes) and writes a fresh "up to date" answer into its update-check cache, so the start asks neither the package index nor git. Its input box is drawn last and only then reads what is typed (text typed earlier is shown and never sent), so T2 waits for the box. It does not end on a hang-up alone: the harness ends the process that is left, and the run says so in its notes. It was checked against a pip install; the installer the product supports (a source checkout with its own runtime) is the one to measure in a campaign, and its start-up differs.
`adapters/grok-build-cli.mjs` is the fourth, and the only one **built from documentation alone and never run**: the product's terms are unread, so the terms gate refuses every run of it, and the program was not installed. It writes the mock as the default custom model (the chat protocol) into the product's own home, and switches its updater off. The text of the product's first screen, whether a custom model starts without a sign-in, whether it asks to trust the work folder, and what it sends over the network are not in its documentation: they are marked "unverified" in the adapter, its first-screen check is a placeholder, and a wrong guess makes a run invalid, never wrong. They are what its first permitted run settles.

```
node scripts/perf/competitive/selfcheck.mjs --product claude-code|codex-cli|hermes-cli|grok-build-cli --exe <path of the program> --host <id> --hosts <hosts.json> --out <results folder>
```

## Window products: Hermes Desktop and the campaign command

`adapters/hermes-desktop.mjs` is Nous Research's desktop app for Hermes Agent (Electron, over a gateway process that keeps running after the app is quit). It is measured like AgentMux's window: first window, first content, first echoed input, and the memory of the whole tree with no agent started; no model is involved at this stage, so the mock is not wired to it yet and its sessions are a later stage. On Windows the app is a signed package (the Microsoft Store or an `.appinstaller` file), which the adapter finds by its package name and starts through its package identity, so the launched process is not the app: its processes are the ones that start afterwards from the package's folders and from the product's data folders (the tree rule takes several). The gateway is counted and is ended when a run ends, so the next launch starts it again. Its first-run questions are answered once by hand before the lab, and a packaged app keeps its data in the profile of the machine, which is restored to a clean snapshot afterwards.
`adapters/emdash.mjs` is Emdash, an open-source Electron app that runs coding agents in work trees. It is measured like the others (first window, first content, first echoed input, whole-tree memory with no agent started). From its source (not run): a per-user installer puts `Emdash.exe` in `%LOCALAPPDATA%\Programs\Emdash` (found there, or given as `--exe`), its profile is `%APPDATA%\emdash`, its first start asks an onboarding (a GitHub sign-in step that can be skipped, then a welcome button) that a person answers once by hand before the lab, telemetry is switched off with `TELEMETRY_ENABLED=false`, a packaged build checks for an update 30 seconds after the start and cannot be told not to (a network check inside every launch), and with its window closed it may stay in the tray, so the run ends the whole tree. Its main program starts about a dozen worker processes of its own executable, which the descendant rule counts. The process list it measured is printed in each memory run's notes: check it against the real tree on the first run.

`adapters/warp.mjs` is Warp, a terminal app written in Rust and drawn on the GPU, with built-in agents. It is measured the same way as Emdash and shares its body (`adapters/installed-app.mjs`). From its documentation (not run): a per-user installer puts `warp.exe` in `%LOCALAPPDATA%\Programs\Warp` (found there, or given as `--exe`), its first start offers a sign-in that a person skips once by hand before the lab, its analytics and crash reports are switched off by hand in Settings, Privacy (it has no environment switch, and the harness does not write its settings file), it takes a single-instance lock, and it checks for an update on its own and cannot be told not to. Its shell and console host are its descendants, which the descendant rule counts, and the run ends the whole tree. Because it draws on the GPU, a machine without one may show no window or a blank one; the result then says so for Warp. The process list it measured is printed in each memory run's notes: check it against the real tree on the first run.

Every memory state now records what the tree held at its last sample ("Hermes.exe x6, python.exe x2") as a note in the run, so the tree rule is checked against the product's real processes at the first run on each host.

**The third marker on Windows is "start screen complete".** Screen tests that type into the product proved unreliable (a looping splash bar can follow keystrokes by chance, live widgets move the time, and a start screen with no input has nothing to answer), so the Windows helper types and clicks nothing. It watches the window for 30 seconds from its first sighting and takes the earliest frame from which the window looked as it does at the end. Cells that changed at least twice in the last 10 seconds (a graph, a counter, a cursor), and their neighbours, are left out; a difference of a few cells is ignored. The window must have looked so for 5 seconds, or the watching goes on up to 60 seconds; if it still changes, or most of it never stops moving, there is no marker and the run's notes say why. It says when the start screen was drawn, not that it took input. A product that stays on its splash would be stamped at the splash, so check the pictures: one is saved each second, and a final one. The helper moves the mouse pointer to the right edge of the screen first. The macOS and Linux helpers still prove the third marker by typing and need this change before their first run. The Windows memory number is the tree's private bytes (committed private memory), because the system trims the working set of an idle process, which would lower a product's number the longer it sat idle; the private working set is recorded beside it, in the run file and its notes.

`campaign.mjs` is the lab's one command for a window product on a host: its first, cold and warm launches and its memory passes in one go, each run written as it ends, stopping when the time cap is reached; the report generator reads what it wrote.

```
node scripts/perf/competitive/campaign.mjs --product agentmux|hermes-desktop|emdash|warp [--portable <build folder> | --exe <program>] --host <id> --hosts <hosts.json> --out <results folder> [--first 1] [--cold 0] [--warm 10] [--memory 1] [--states S0] [--cap-minutes 45]
```

## Results

One JSON file per run, validated against `schema/run.schema.json`, stored as
`results/<yyyy-mm>/<host-id>/<product>/<run-id>.json`; `core/results.mjs` writes the month's `summary.json` from them and
nobody edits it. Results are kept in a private location, not in this repository; what is published from them is a decision
made after the data is in.

## Report

`report.mjs` turns a month of stored results into `report.md` and `report.json`: one table set per platform and kind (load, memory, growth), the sentences the claim rule allows between AgentMux and each other product of the same kind, the trend against the month before, and the flags (a clear rise of AgentMux's own numbers, AgentMux behind a rival, invalid or too few runs, a product or host that went missing, results for a product whose terms bar it). A difference is shown as how many times the larger is the smaller, and only when the claim rule allows it. It reads results and writes one report; it never runs a product.

```
node scripts/perf/competitive/report.mjs --results <results folder> --month 2026-12 [--out <folder>]
```

## Tests

```
npx vitest run scripts/perf/competitive
```

## The repeat after a release

`terminals/rerun.mjs` is one command per computer: first typed letter, memory with 1 and 5 terminals, idle processor use and printing, three runs each for memory and idle use, then one line per row with the change since the last time (`changes.md` in the run folder). A change is called only with at least three runs on each side, ranges that do not overlap and medians that differ by 10% or more.

    node terminals/rerun.mjs --out <new folder> [--last <folder of the last time>] --host <name> --agentmux <app> [--wave <app>] [--warp <app>]

Give each app as a copy of its own, never the one somebody works in. Only the apps given are run, about 25 minutes each. It needs no person after the welcome screens (pass the one that is not answered by the script once by hand, without an account), and a stopped run can be started again with the same command.
