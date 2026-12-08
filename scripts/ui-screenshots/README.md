# Docs screenshots and recordings

The images in agentmux-docs are taken by these scripts, so they can be
retaken when the UI changes. The design and the reasons behind it are in
[`docs/specs/SPEC_UI_MANUAL_SCREENSHOT_TOOLING_2026_09_19.md`](../../docs/specs/SPEC_UI_MANUAL_SCREENSHOT_TOOLING_2026_09_19.md) (§8 onward).

## When the UI has changed

1. **Build a portable** (`task package`) and start it isolated, with an empty
   data folder and a CDP port:

   ```bash
   AGENTMUX_HOME_OVERRIDE=<empty folder> AGENTMUX_CDP_PORT=9333 <portable>/agentmux.exe
   ```

   Strip any `AGENTMUX_*` variables the shell inherited from another
   instance. The data folder must not be your own `~/.agentmux`.

   Run the scripts from the release's own tag when you can: the agent and
   landing suites install the stand-in Claude where the running app looks.
   That version is read from the app's srv. When it cannot be read, the run
   stops and names the pin in this checkout. A `--version` on
   `install-fake-claude.mjs` sets the pin itself.

2. **Point it at the demo project** (once):

   ```bash
   node scripts/ui-screenshots/demo-env.mjs --home <that folder> --demo D:/demo/acme-web
   ```

   The Terminal widget is drawn with WebGL, which a CDP screenshot does not capture (the pane comes out blank): set
   `"term:disablewebgl": true` in the capture instance's `settings.json` (restart it once) before the capture. Run a
   capture on a host with plenty of free disk: the status bar shows the disk, and a low-disk warning must not end up
   in the docs.

3. **Retake everything and publish it into agentmux-docs and agentmux-landing clones:**

   ```bash
   AGENTMUX_HOME_OVERRIDE=<that folder> node scripts/ui-screenshots/refresh.mjs \
       --port 9333 --docs <agentmux-docs clone> --landing <agentmux-landing clone> --ffmpeg <ffmpeg> \
       --redact "<that folder>=C:\Users\demo\.agentmux" --redact "<its parent folder's name>=demo" \
       --redact "<the build's channel>=stable"
   ```

   This runs every suite (widgets, chrome, agent, memory, landing) and every
   recording, then replaces each image the docs already use. Nothing is
   added to the docs: images they don't use yet are listed. For the landing
   site it encodes each file its `public/screenshots/manifest.json` lists
   (WebP for a shot, MP4 plus a WebP poster for a clip), and writes nothing
   else. Either option can be left out.

4. **Review before you commit.** Open every changed image (`git diff --stat`
   in each clone, then look at each one) for correctness and for anything
   from your machine. Then commit with a changeset and open a PR.

## Pieces

| Script | What it does |
|---|---|
| `capture.mjs --suite <name>` | Takes one suite's screenshots: `widgets`, `chrome`, `agent`, `memory` (and `manual`, the first run). `landing` holds shots only agentmux.ai uses. `sysinfo` takes every plot of the Sysinfo pane for the docs' System Metrics page: it starts a little local load, waits two minutes for the plots to fill, and drops the AppImage mount points from the Advanced Disk plot's volume list. |
| `record.mjs` | Records the clips in `recordings.mjs` from frames captured at twice the page's size: an H.264 file as large as the capture (or its crop) at 30 fps, plus a WebP poster of the last frame (`--formats mp4,poster`; `gif` and `webp` are opt-in, capped at 1440 px and 15 fps unless `--width` says otherwise). A clip under 1080 lines, or one that would have to be enlarged, fails instead of being written. Needs ffmpeg. |
| `check-crisp.mjs --run <dir>` / `--dir <folder>` | Fails a screenshot or clip that is not crisp: captured under scale 2, not its CSS size times the scale, a video under 1080 lines, or an image under twice its slot's width. |
| `publish.mjs --docs <clone> --from <run>...` | Copies a run's images over the docs' files of the same name. `--dry-run` shows what would change. |
| `publish.mjs --landing <clone> --from <run>...` | Encodes the files the landing site's manifest lists (`publish-landing.mjs`). Each entry names its source: `{ "file": "ui-agent.webp", "shot": "agent-conversation", "width": 960 }`, with `size` for a shot taken at several sizes, or `{ "file": "x.mp4", "clip": "<id>", "poster": "x-poster.webp" }`. |
| `refresh.mjs` | All of the above, in order. |
| `demo-env.mjs` | The made-up `acme-web` project the widgets open. |
| `install-fake-claude.mjs` | The scripted stand-in for Claude Code the agent suite uses (no account, model or network). The suites install it at the version the running app pins, read from that app's srv, not the version this checkout pins. |

Retake one shot or clip with `--only <id>` on `capture.mjs` or `record.mjs`. When a shot fails, `capture.mjs` saves what was on screen as `FAILED-<id>-attempt<n>.png` next to the manifest, before the shot is cleaned up.

## Adding a shot or a clip

- **A shot** goes in its suite file (`chrome-shots.mjs`, `agent-shots.mjs`,
  …): an `id`, what to do first (`prep`), what must be on screen (`verify`),
  what to crop to (`selector`), and what to undo (`cleanup`).
- **A clip** goes in `recordings.mjs`: `prep` (not recorded) returns the crop,
  and `run` is recorded. Move the drawn cursor with `cursor.clickSelector()`.
- **Name the docs image after the id** (`<id>.png`, `<id>-<size>.png` or
  `<id>.gif`), so `publish.mjs` can find it next time. **On the landing site**,
  add an entry to its `public/screenshots/manifest.json` instead.

## Landing scenes (whole workspaces by mode of work)

`capture.mjs --suite landing-scenes` takes one whole-window shot per mode of work for agentmux.ai: development, research,
security and migration (`landing-scenes/scenes.mjs`). Each has several scripted agents working at once (`agents.mjs`, played
by fake-claude from one merged script, each agent picked by its own prompt) and the panes that work would have open: a browser
on made-up pages served from 127.0.0.1 (`site.mjs`), an editor, a terminal, Swarm, Kanban, Audit, Connectors, Files (the host's own figures, a Memory pane's token counts and the status bar are never in a frame: they would show real data).
Everything is invented (`acme-*`, `.example`, localhost) and `landing-scenes.test.mjs` checks that no host, address or path in
it is real.

```bash
AGENTMUX_HOME_OVERRIDE=<that folder> DEMO_DIR=<demo folder>/acme-web LANDING_CHROME_ZOOM=0.85 \
    node scripts/ui-screenshots/capture.mjs --suite landing-scenes --port 9333 [--only landing-scene-security]
```

`DEMO_DIR` is the `acme-web` folder `demo-env.mjs` made; the scene projects (`acme-orders`, `acme-ledger`) are written beside it.
The tool paths and the terminal prompt in a frame show this folder, so give it a short name that reads as invented and sits outside
the home folder (`C:/acme/acme-web`, `/opt/acme/acme-web`): a path such as `C:/Users/Public/scenes12345/demo/acme-web` ends up in the picture.
The scenes open only panes that are drawn in the app's own page: a Browser pane's page is a native view that a CDP screenshot does not
include (it would come out blank), so the scenes show the project's Files pane and Markdown documents in editor panes instead. Set
`"term:disablewebgl": true` in the instance's `settings.json` before launching it (the runner also sets it at run time), or a terminal comes
out empty. `shots.mjs` writes the acme-web project into `DEMO_DIR` itself, and a shot fails if any pane says it couldn't open its file.
`LANDING_CHROME_ZOOM` is the chrome zoom factor, so six to eight panes read. The runner turns the "waiting for you" toast off
and hides the "will start a new conversation" notice (the scripted agents have no saved session behind them) for the capture. A scene is captured once; the landing's
`public/screenshots/manifest.json` then crops the details it needs out of that one capture with a `crop` rectangle (fractions
of the image: `{ "x": 0.5, "y": 0, "width": 0.5, "height": 0.6 }`), and `publish.mjs --landing` encodes each crop at its
`width`. Look at every frame before publishing it, as for any shot.

### tutorial-steps

`capture.mjs --suite tutorial-steps` takes one shot per step of a pattern tutorial (the blog's `patterns` series), set in one of the
landing scenes above: the same made-up workspace, but as it stands at each step, not as the finished window
(`tutorial-steps/tutorials.mjs`: the scene, the cards, and for each frame whether the cards are on the board, whether the agents
have their prompts (all of them, or a list so the others stay idle), and how long they run; a tutorial can also leave out a pane
of the scene that a later frame opens itself, such as the board). It uses that suite's setup, demo folder and scripted agents, and every frame is a
capture of its own that brings the scene up to that step, so a frame never depends on the one before it. Same command and
environment as above with `--suite tutorial-steps`; `--only tutorial-<tutorial>-<frame>` takes one frame. Shot ids are
`tutorial-<tutorial id>-<frame id>`.


### feature-highlights

`capture.mjs --suite feature-highlights` takes one whole-window shot per feature that agentmux.ai's home page shows
(`feature-highlights/features.mjs`): Atlas (every agent on a map), Drone (a saved drone's graph) and the Omarchy look (the same
workspace in a dark and a light palette). Each is a window tab of its own with a few of the landing scenes' scripted agents working
and the feature's pane beside them, so the pictures have the same made-up work as the scenes. It uses the landing-scenes setup,
demo folder and scripted agents; a shot that sets a theme puts the default back when it is done. Same command and environment as
above with `--suite feature-highlights`; `--only feature-<id>` takes one shot. The landing's manifest crops the detail each section
needs, as for the scenes.
