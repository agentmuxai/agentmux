# SPEC: A pane being torn off can be carried to another monitor

**Status:** implemented — PR #11646, approved 2026-12-26 with the suggested answers in §10. Built for Windows: pane, pane tab and window
tab (§3 to §6). The window tab release rule in §6 applies on every system; the picture and the choice of monitor on
macOS and Linux are unchanged (§7).
**Scope:** tearing off a pane, a pane tab or a window tab. Windows first.

## 1. What is wanted

In one drag, a person takes a pane out of its window, carries it to any monitor and lets go, and it opens there.
No second drag.

## 2. What happens today

Read in the code, not tried on two monitors.

- A dragged pane's picture is held inside the work area of the monitor the source window is on. The window opens
  where the picture stopped, so it opens on the first monitor although the pointer is on the second.
- This was done on purpose: the picture used to jump to the other monitor the moment its corner passed the edge.
  The jump must not come back.
- A pane tab drag uses the same picture and behaves the same.
- A window tab does cross, but still jumps: its picture is held inside the monitor under its own top-left corner,
  so when that corner passes the edge it moves by about its width at once.

## 3. While dragging

**The picture follows the pointer, held where it was grabbed. It may lie across two monitors, as a window does.**

```
      monitor 1, 100%                     monitor 2, 150%
 +----------------------------+  +------------------------------+
 |  +- AgentMux --+           |  |                              |
 |  |             |        +--|--|---------+                    |
 |  |             |        |  picture    * |  <- pointer        |
 |  +-------------+        +--|--|---------+                    |
 |                            |  |                              |
 +----------------------------+  +------------------------------+
```

- **It stops only at the outside of the whole desktop:** the rectangle around all the monitors' work areas. With one
  monitor that is exactly today's behaviour. Between two monitors nothing stops it. The limit does not change during
  a drag, so nothing can jump.
- **Monitors of different height, or with a gap:** part of the picture may be where no monitor shows it, as with any
  window.
- **Monitors of different scale:** the picture has the size for the monitor **under the pointer**. It changes once,
  as the pointer crosses, in the same paint that places it, and the grabbed spot stays under the pointer. Because
  the pointer decides, not the picture's larger part, it cannot flip back and forth at the edge. Scaled up, it is a
  little soft until the real window opens.
- **A taskbar on the edge between them:** the picture passes under it, as a window does.

## 4. On release

1. The monitor is the one **under the pointer**.
2. The size is the pane's size at that monitor's scale, and no larger than its work area.
3. The place is where the picture is, then moved as little as needed to be whole inside that work area.

```
          held                                  let go
 +-------------+ +-------------+     +-------------+ +-------------+
 |          +--|-|------+      |     |             | |+---------+  |
 |          |  | |   *  |      | ->  |             | ||  pane * |  |
 |          +--|-|------+      |     |             | |+---------+  |
 +-------------+ +-------------+     +-------------+ +-------------+
```

A drag that carries no picture already opens at the release point on any monitor, and stays so.

## 5. Moving the new window at once

**Today (read, not tried):** the window appears at release with a loading picture, and its content follows after
about half a second, longer on a busy computer. The header's drag handling arrives with the content, so a press
before that does nothing and is lost.

**Wanted:** a press anywhere on the loading picture moves the window, and the move carries on when the content
arrives. A move started this way only moves the window; dragging it back into a window works once it has loaded.

## 6. One rule for all three

Pane, pane tab and window tab get the same limit while dragging (§3) and the same choice of monitor, size and place
on release (§4). This also removes the window tab's jump.

A window tab released out of its window tears off on every side, so a monitor above or beside works: below the
strip as before, and above or to the sides past a margin of one tab's height. The picture shows in the same places.
Closer than that, or elsewhere off the strip inside the window, the release does nothing. Native Wayland gives no
position outside a window, so there a release outside it is decided as before this rule, and tears the tab off.

Unchanged: dropping onto another AgentMux window, on either monitor; drop guides and the picture fading over them;
the picture hidden over its own layout; Escape; the place in the layout that shows a tear-off; windows opened by an
agent or kept off screen.

## 7. macOS and Linux

Read in the code; only the window tab release rule of §6 was tried, on Linux. There is no following picture there: the system's own drag image crosses monitors, and
the pane opens at the release point, without being pulled inside a monitor. A second monitor is therefore expected to
work on macOS and on X11. On Wayland the compositor decides where a new window goes. Of this build, only the window
tab release rule of §6 reaches them; each needs its own check with two displays.

## 8. Tests

With monitor layouts given as numbers:

- one monitor: the same limit as today;
- crossing between two monitors moves the picture by exactly the pointer's movement;
- the outside edges still stop it, also with a monitor to the left or above, and with different heights;
- release picks the pointer's monitor even when the picture's corner is on the other one;
- a pane larger than the target monitor is fitted to it;
- the grabbed spot stays under the pointer across a change of scale;
- a window tab: each side just inside and just past the margin, a monitor above with negative coordinates, a
  maximized window, and two monitors of different scale.

The test that holds the picture to one monitor is replaced.

On a computer with two displays at different scales: drag each way; let go across the edge; drop onto a window on the
second display; press Escape there; move the new window at once; drag a window tab across.

## 9. Size of the build

One pull request, roughly 300 to 400 lines with tests.

- The host's picture: the limit, the size change as the pointer crosses, and handing the pointer's place to the
  opening window along with the picture's.
- Opening the window (a pane and a window tab): monitor, scale and fitting are chosen by the pointer. Today they are
  chosen by the window's top-left corner, which would send a straddling picture back to the first monitor.
- The page: the loading picture starts a window move.

## 10. To decide

| question | suggested | the other choice |
|---|---|---|
| Let go while the picture lies across two monitors | it opens whole on the pointer's monitor | it stays across both |
| The outside edges of the desktop | the picture stops there, as today | it goes partly off screen, as a window can |
| Crossing to a different scale | the size changes as the pointer crosses | the size changes on release |
