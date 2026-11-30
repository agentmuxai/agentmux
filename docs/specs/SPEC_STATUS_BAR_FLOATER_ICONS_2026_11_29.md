# Spec: Status bar icons for floating panes

**Status:** active. Approved by the operator; built in PR 8583 (task #48848, spec #48847). Author: Jory@narko. Written against origin/main `2a265089` (2026-11-29).

## Requirement

Every floating pane (a pane torn off into its own window over the app; at most 4) has one icon in the status bar, after the network indicators and before the version. The icon and its colour are those of the pane type of the floater's currently selected tab, and follow it when another tab of the floater is selected. Clicking an icon brings that floater to the front. With no floater there is no icon.

## What exists (so the build is small)

- The list: `openFloatingPaneEntriesAtom` (`store/global.ts`, fed by `launcher-event-store.ts`) holds `{ label, windowId }` for every open floater of this instance, whichever window opened it. The Instance panel's "Floating panes" section already lists it (`InstancePanelSections.tsx`).
- The raise: `getApi().focusWindow(label)` restores a minimized floater, raises it and moves it onto a display when it is off every one (`FocusWindowResult`). The Instance panel rows already call it.
- The selected tab: a floater's window has a workspace whose active tab holds the floater's blocks; `floaterPanes(tabId)` (`workspace/floater-panes.ts`) gives its panes and each pane's `activeBlockId`. `resolveFloatingName` (`statusbar/instance-floating-name.ts`) reads `blockids[0]` instead, so it names a floater after its first tab, not the selected one; the build fixes that with the same helper (the Instance panel row follows).
- Icon and colour: `paneTabIconFor(view)` (`store/pane-tab-registry.ts`) for the type's icon; `resolvePaneIdentity(meta)` (`block/pane-identity.ts`) for the colour (the pane's own pick, else its agent's colour, else the type's colour, user `pane:colors` first), and `computeBlockIdentityColor(meta, isLight)` (`block/blockframe.tsx`) for it at the strength that clears 3:1 on the theme's surface, as the tab strip's underline does.

## Decisions (each with a recommendation)

1. **Place and narrow bar.** One built-in right-hand slot `floaters`, registered between `muxbus` and `version-skew` in `registerBuiltinStatusBarItems` (`StatusBar.tsx`), holding up to 4 icon buttons (about 18 px each at 100%, scaled by chrome zoom like every item). In a narrow bar the slot goes at fit tier 3, with the other mid-priority items (`DROP_AT`), before the network indicators (tier 4); it is not kept for any state (the Instance panel still lists every floater). No overflow menu: 4 icons at most. Tooltip: the floater's name (its window title) and its selected tab's title, as two lines.
2. **Icon and colour.** The type's icon from `paneTabIconFor(view)` of the selected tab's block, coloured by `computeBlockIdentityColor` of that block (so a pane the person coloured, or an agent's pane, shows that colour; otherwise the type's). No colour at all: the bar's normal icon colour. **For an agent pane:** the type's icon with the pane's identity colour, not the agent's own avatar: the icon says what kind of pane it is, the colour says whose, as the tab pill does. Open question for the person: do they want the agent's own icon instead?
3. **States.** A floater is shown in every window's status bar (the list is the instance's), as the Instance panel does. Minimized or always-on-top: no different drawing in the first build (the renderer has no cheap source for them; the click restores and raises). Several tabs in the floater's pane: a small count badge (2 to 9, then 9+) on the icon; the tooltip lists the tab titles. Several panes in one floater: the icon is the first pane's selected tab, the badge counts all tabs. Activity (an agent working, needing the person): not in the first build; the Summary item already holds anything waiting on the person, and a floater's activity would need the tab strip's per-block cues read across windows, which is its own piece of work.
4. **Click and keyboard.** A click calls `focusWindow(label)`: restore, raise, no keyboard focus is requested beyond what the click gives. A second click does the same (raising a floater already in front is a no-op; this is not a toggle and never sends it back; Redock and minimize stay in the floater's own header). Each icon is a `button` in the tab order (Enter and Space), with `aria-label` "Bring floating pane to the front: <name>, <tab title>"; tooltips use the bar's existing `data-tip`.
5. **Machinery.** The app's built-in slot, not `contributes.statusItems` (that is for widgets, sandboxed and permissioned, and carries no per-instance list). One slot, so one fit participation, with the icons as a `For` inside it.
6. **Out of scope.** Dragging an icon, reordering, a context menu, a window modal.
7. **Cost and zoom.** No layout read: icons have fixed CSS sizes, nothing measures; the bar keeps its single fit callback (PR 8528) and re-fits through its own observer when the slot's width changes. Reads are reactive (the tab and block objects' atoms, `getMuxObjectAtom`), so the slot re-renders only when a floater opens, closes, or changes its selected tab or colour. It follows chrome zoom through the same `zoom: var(--zoomfactor)` the other items use.

## Tests and checks

- Unit: a model that maps an entry to `{ icon, color, title, tabTitle, tabCount }` (selected tab, not the first; a pane with a pick, an agent colour, none; one and several tabs); the slot's drop tier; the count badge.
- Component: N icons for N entries, none for none; a click calls `focusWindow` with the entry's label; `aria-label`; Enter and Space; the icon follows a tab switch in the floater.
- Visual change, so the macOS and Linux look checks (Clare, Maricon): 100% and one other chrome zoom, dark and light, 1 and 4 icons, a narrow bar (the slot goes at tier 3), a coloured pane and an uncoloured one.

## Open questions for the person

1. An agent pane's floater: the type's icon with the agent's colour (recommended), or the agent's own icon?
2. A count badge for a floater with several tabs, or just the tooltip?
3. Minimized floaters: drawn dimmed in a later build, if the host can tell the renderer cheaply?
