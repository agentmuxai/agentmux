# Spec: an in-app upgrade on Windows never waits on a person

**Status:** active. Approved 2026-12-20; built in #10839.
Author: Rafe. Date: 2026-12-20.
Related: `crates/launcher/src/upgrade_restart.rs` (`installer_script`), `crates/launcher/src/updating_window.rs`,
`crates/srv-core/src/backend/update/handover.rs` (the Headless record and note this reuses), PR #10779 (the root-launcher check).

## 1. The requirement

An in-app upgrade of a Windows desktop install (the `setup.exe` kind) must never stop at something only a person can answer.
A computer nobody sits at has to come back from an upgrade, whatever the upgrade's result was.

Today the hand-off script, when its post-install check fails, shows a window modal ("AgentMux update failed", one OK button) and
the script waits for the click. Two things follow:

- The check can be wrong. In 0.60.88 it reported a failure for an install that had worked (the check could not read the root
  launcher's version), so a good upgrade ended in an error box.
- Whoever is not at the machine is not there to click. In an earlier release the box appeared before the app was started again, and
  an unattended machine stayed offline for hours until someone came by. Since 0.60.88 the app is started first, but the script still
  blocks on the box, and a box nobody closes is a process nobody can see.

A window modal is also against the product's rule for UI: a confirm or a notice is a panel in the thing that asks, not a modal over
the window.

## 2. Behaviour

The hand-off script has three ends, and none of them waits on a person:

| Result of the install and checks | The app that starts | What the person sees |
| --- | --- | --- |
| Good | The new version | Nothing extra: the new version's splash, as today. |
| Failed, the version they had is still whole | The version they had | An in-app notice (section 4) naming the failure. |
| Failed, nothing runnable is left | Nothing can start | The notice, the next time AgentMux starts (the person starts it, or runs the installer again). |

In every row the script's last act is to start the app (or, in the third row, to end), then it exits. It never shows a window of its
own and never calls a function that waits for a click. The `AGENTMUX_UPGRADE_NO_DIALOG` switch, which only tests set, goes away with
the dialog.

## 3. What the Updating window shows

The "Updating to vX" window (`updating_window.rs`) already has a failed phase: it reads the `failed` marker the script leaves, says
"The update was not installed" and "Could not update to vX" for `FAILED_HOLD`, then closes. That stays as it is: it is a window the
launcher draws itself, it needs no click, and it ends by itself. The only change is that it no longer has a modal beside it saying
the same thing. The marker keeps its place and its content (the `result.txt` text).

## 4. The notice, and where the record lives

**The record.** When a check fails, the script writes one record that outlives the temp folder it runs in. Today `result.txt`,
`setup.log` and the `failed` marker are in the hand-off folder under the temp directory, and the next start removes such folders an
hour after their last change (`remove_stale_in`), so a notice read later would find nothing. The launcher gives the script a second, durable path: an `upgrade/` folder in the desktop instance's own folder (its channel's
instance folder, which the launcher already knows and which the person's account can always write; never the install folder, which an
all-users install protects). The records have the shape and names of the Headless ones (`result.json`, the helper log):

- `upgrade/result.json`: `outcome` (`failed`), `from`, `to`, `finished_unix`, `reason` (one line: the installer's exit code, or the
  running-instance line the installer wrote, or which check failed: new host, frontend, root launcher), `starting` (`old` or `none`).
- `upgrade/setup.log`: the last 64 KB of the installer's log, so the line `reason` points to is still readable after the temp folder
  is gone.

`result.txt` and `setup.log` in the hand-off folder stay exactly as they are (the stewards and the release skill read them), and the
folder is not removed before the next start's hour has passed, as now. The durable copy is written first; if it cannot be written,
the script still starts the app (the record is a courtesy, never a precondition).

**The notice.** The server that starts next reads the record at start, the way Headless's `recover` does, and keeps one line for the
version panel and the update chip. It speaks only when the record's `from` is the running version (the person is back on the version
they had) or when nothing has started since (`starting` was `none`). It says:

> AgentMux could not update to v`<to>`. You are still on v`<from>`. `<reason>`.

with the actions **Try again** (offers the same update again) and **Dismiss**. Where nothing was able to start, the same line is
shown on the first start after, with the text "AgentMux was not updated" and **Try again** replaced by the installer's own download
link. It is a panel in the update chip's popover and in the version panel (where Headless's note already shows), not a modal. It stays until dismissed, or until an upgrade
to a version at least as new as `to` succeeds, which clears the record.

An upgrade that worked never leaves a record, and a record left by an older failure never shows over a newer success.

One failure is still said when `to` is what runs: setup refused because AgentMux runs from the folder (another channel installed
the version, and a file of it has since gone missing or changed), and the shared launcher then starts that version. The line says
a file differs, names that version's installer and the downloads page, and says to close every AgentMux before running it, with
the download link and **Dismiss**. It ends when setup next finishes in that version's folder (it writes `setup-done.txt` there;
for a folder that was already there, only when the files match setup's list) or a newer version runs.

## 5. Which version carries which behaviour

The script is generated by the launcher that is running, so a change takes effect at the upgrade after the one that installs it:
the first upgrade from a version that has this change is the first one that shows no modal. An upgrade from an older version still
runs its own script (with its own box, if its check fails). The release notes of the version that ships this say so, in one line.
The root-launcher check of #10779 is what keeps a good install from reaching the failed rows at all; this spec covers the rows that
are really failures.

## 6. Tests

- **Script text** (`upgrade_restart.rs` tests): the script contains no `System.Windows.Forms`, no `MessageBox`, no `Read-Host` and
  no call that waits for input; the app start comes after the result is written and the durable record is attempted, in every
  branch; the old dialog test is replaced by one that pins this order.
- **A real script run, Windows CI** (the existing GUI-stub test, extended): a stub installer that exits 7 and a stub root launcher
  with the old version's resource. The test checks that the script ends by itself within a time limit with nothing on screen, that
  `result.txt`, the `failed` marker and `upgrade/result.json` have the failure, that the old app's stub was started, and that no
  process named like a message box is left. A second case where the old frontend is gone: the script ends, nothing is started,
  and the record says `starting=none`.
- **Server** (`srv-core`): a record at start gives the one line only when `from` is the running version; a stale record (older than
  the running version's own install) is dropped; Dismiss and a later success clear it; a corrupt or missing record is nothing.
- **Frontend** (vitest): the notice renders in the chip popover and the version panel with both actions, and never as a modal.
- **A testbed run** before the release that ships it publishes (Windows desktop, from the current release to a build with the change,
  with an installer that fails on purpose): the host is back with the old version, no one clicks, and the notice shows. This is the
  release skill's step 6a, extended with the failing case; the pre-publish rehearsal for Windows (a later slice) takes it over.

## 7. Out of scope

- The macOS `.dmg` hand-off and the Linux AppImage prompt: they have their own scripts and prompts. This spec's rule (never wait on
  a person) is applied to them in a follow-up after their scripts are read for it.
- Making the installer itself quieter about the cases it cannot recover from (a different failure surface).
- A rollback of a good install that was judged failed: the notice is the whole response; the check's accuracy is #10779's job.

## 8. Decided in review

1. The notice's reason names what to close when the cause is the running-instance check, and **Try again** is disabled for a minute
   after a failed try.
2. The desktop record shares the name `upgrade/` and the file names `result.json` and `setup.log` with Headless's. A Headless install
   and a desktop install on one machine never collide: Headless's `upgrade/` is inside its own install folder (the folder the
   install command makes, `headless_base_of` in `update/install.rs`, with the `current` link and the version folders), while the
   desktop's is inside the desktop channel's instance folder; the two paths are different folders and neither is below the other. The
   build adds a test that pins this for the stable channel (whose user state sits in the shared folder, as Headless's does) and for a
   non-stable channel, and each side reads only its own.
