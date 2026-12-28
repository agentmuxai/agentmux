# Spec: Fleet rows, one wrapping line for the icon, name and every tag

**Status:** implemented in PR #11651 — approved, and built in the same change as this spec.

## 1. Requirement

A Fleet row reads in this order: checkbox, Supervisor, then the icon, the name and all the tags as one line that wraps like text. The status stays at the top right. A tag added later joins that line by itself. Under the line come the activity line, the Kanban task and the call in flight, as today.

## 2. Layout

| Part | Rule |
|---|---|
| Collapse chevron | Hangs in the row's left margin. A row with nothing to collapse keeps no gap for it, and every checkbox still lines up. |
| Checkbox | A fixed cell. A row without one keeps the cell, so icons line up. |
| Supervisor | A fixed cell right of the checkbox: the icon button alone, its colour the state. Its words (mode, progress, initiatives) are a tag on the line, in the warning colour when a pause, a stuck turn or a slipped initiative asks for the person. |
| Status | Floats at the top right. Only the first line or two keep clear of it; later lines use the whole width. How long a resting agent has been quiet sits beside it ("idle 11h"); nothing while working. The dot or spinner and the state's word are one piece: above 100 px of list they are never split; below that, where the two cannot fit side by side, the mark goes above the word. "Out of quota" and "Signed out" take at most 60% of the line. |
| Line | Icon, name, tags. Every item is one inline box, 22 px line height. |
| Under lines | Start on the same left edge as the wrapped tags. |

**Wrapped lines start under the icon (decided).** The other candidate was under the name. Under the icon gives about 22 px more on every wrapped line, so rows wrap less, and the icon reads as the first word of the line. A fixed status column on the right was considered and not built: it takes its width from every line of the row, not only the first.

**One switch for thin panes, at 280 px and below.** At 280 px the column under the icon is under 210 px, too little for a role and a model side by side, and today's row already moves them to a line of their own there. From there down:

- the leading cells take the first line only, and every later line (tags, activity, task) starts at the row's left margin;
- a name moves below the status as a whole before it would break inside a word;
- every row's icon moves with its name, so neither is left on a line without the other while a line can hold both;
- a stopped agent's Start and Open take a line of their own.

It is one rule in the stylesheet, not a list of cases.

**No tag is wider than its row.** Every tag stays on one line and is cut with an ellipsis, and a cut tag's tooltip begins with its full words. The row head does this for all tags, so a new one has it.

**Order of tags.** What it is (seat, model), how it runs (Supervisor words, No pane, MuxAPI only, privacy), what may need the person (unseen turns, unread messages, registration warning, held messages, tools down, build slot, spend), then what changes often (long-running call, quiet note, context size, hidden-row count). A changing number never moves a tag before it.

## 3. Inventory

| Mark | Today | New place |
|---|---|---|
| Collapse chevron | between checkbox and icon | left margin |
| Select checkbox | first | first |
| Supervisor button, mode, progress, initiatives | end of the row | button right of the checkbox; words on the line |
| Provider icon | before the name | first item of the line |
| Name | chip group, cut with an ellipsis when narrow | on the line, never cut |
| Seat (and Steward) | chip group | line |
| Model | chip group, wraps | line |
| No pane | header, hidden when narrow | line |
| MuxAPI only / Marked | header | line |
| Privacy ("Limited") | a line of its own under the activity line | line, as "Privacy: limited" wherever the tag is drawn |
| Unseen-turns dot | header | line |
| Unread messages (a number) | header | line, with a message icon before the number |
| Registration warning | header | line |
| Held messages, tools down | header | line |
| Build slot | header | line |
| Spend | a line of its own under the activity line | line |
| Long-running call | header | line |
| Quiet note | after the status | line |
| Context size | header, hidden when narrow | line, as "64k context" |
| Age | header, hidden when narrow | beside a resting status |
| Hidden-row count (collapsed) | header | last on the line, as "4 hidden" |
| Status, or "Out of quota" / "Signed out" with "Check now" | near the end of the header | top right |
| Activity line, Kanban task, call in flight, initiatives panel, child rows | under the header | unchanged, except that the task loses its left padding to share the activity line's edge |

Other rows use the same structure:

- **Another computer's agent:** checkbox, empty Supervisor cell, icon, name (still the link that opens it), seat, "seen ...", status top right. Under its computer's heading the row has no computer name, no "LAN" and no platform tag: the heading shows the name, with "LAN" and the platform as the same tags, which wrap under the name in a narrow pane. A row with no heading keeps them. The line under it and the pairing panel are unchanged.
- **Stopped agent:** two empty cells, icon, name, seat, held messages; "stopped" at the top right, then Start and Open together at the row's end, on a line of their own where the name would otherwise be squeezed (at 300 px). No checkbox: a selection feeds Broadcast, Stop and Mode, which act on agents that run here or on another computer, and a stopped agent's two actions are already on its row. A box that nothing can act on would mislead. The cell stays empty so names line up.

## 4. One place for tags

`swarm-row-head.tsx` draws the head of all three row kinds: the three leading cells, then the line, with the status first inside it, then a stopped agent's buttons. Whatever a row passes as children is on the line, and the line's own rules give every child its box, gap, width limit and ellipsis, so a new tag needs no layout rule.

A test (`swarm-row-tags.render.test.tsx`) draws each row kind with every mark on and fails if one is drawn in the card outside the line. The privacy and spend chips are plain tags: they no longer bring a line of their own.

A cut tag's tooltip is filled in by one listener per window (`swarm-row-cut-tips.ts`), before the shared tooltip reads the label. It leaves a tag's screen-reader word out, and adds nothing to a tooltip that already starts with the words. The held and tools notes have a popup of their own, which starts with their words.

The Supervisor button draws its icon only; `SupervisorWords` draws its words as a tag.

The row's card is labelled with the name and then the status, and described by the line and the lines under it.

## 5. Edge cases

| Case | What happens |
|---|---|
| A 32-letter name | Shown whole. It wraps at hyphens and spaces, and inside a word only if the word is longer than a whole line. |
| No tags | One line, 36 px minimum. |
| Every tag at once | The row grows: about 180 px tall at 520, more when narrower, with the lines under it. Nothing is hidden. |
| Narrowing from 300 px | A stopped agent's Start and Open stay side by side, on the next line when they do not fit, and one under the other where the row is narrower than the two. At 160 px and below its row drops the empty checkbox and Supervisor cells. Nothing runs past the row. The status word is not cut. |
| 128 px, the narrowest a pane goes | Rows take 2 to 7 tag lines, and long tags are cut ("Leader · modul..."). A long status may start under the checkbox and the Supervisor button. |
| 128 px at 200% zoom (56 px of list) | The row gives up most of its side margin, the checkbox and the Supervisor button may stack, the status takes a line of its own, and tags take one line each. |
| Wide | Most rows are one line plus the lines under it. |
| Zoom | Zoom narrows the pane in CSS px, so the width rule applies. |
| Long status against a long name | An unavailable state (out of quota, signed out, route out of credits, provider busy) takes at most 60% and is cut; the full words are in its tooltip and the activity line. "Check now" is its icon alone below 620 px. |
| A state with something after its word (the age, a question's countdown, "paused") in a narrow pane | It stays on one line wherever a line holds it. Below 160 px a status that does not fit beside the leading controls goes under them. From 160 px it stays at the top right, and what follows the word takes the line under it. Nothing is cut and nothing reaches the leading controls. |
| Status changes width | It keeps at least 9ch, so "working" and "idle" do not move tags. A longer status ("question 23s", "question · paused") can move the last tag of the first line. |
| Tags that come and go, or count each second | Numbers are tabular and changing items come last. A row still gains or loses a line when a note appears or leaves; space is not reserved for absent notes. |
| Row with children | Chevron in the margin, hidden-row count last, children indented as today. |
| Selected, hovered, active | The card outline is unchanged. |
| Stale (another computer) | Dimmed as today, with no status chip. |
| Keyboard | Checkbox, Supervisor, "Check now", a stopped agent's Start and Open. The chevron takes no focus, as today. |
| Screen reader order | The status comes first in the line's markup so it can float; the card is labelled with the name and then the status. |
| Dark and light | Looked at. |
| Forced colours | The layout sets no new colours. |
| Filter highlight on the name | Its code is unchanged. |
| A cut tag's tooltip | Its full words, then the tooltip it had. |

## 6. What other lists do

| Source | Take | Leave |
|---|---|---|
| [Primer ActionList](https://primer.style/product/components/action-list/guidelines/) puts trailing status text at the right of an item | status at the right | its actions that appear on hover |
| [Carbon tags](https://carbondesignsystem.com/components/tag/usage/) keep a tag's words on one line, cut with an ellipsis and a tooltip, and advise against groups past five lines | one line per tag, cut with an ellipsis | the five-line limit: our fullest row passes it, and hiding a warning is worse |
| [PatternFly label groups](https://www.patternfly.org/components/label/design-guidelines) collect what does not fit behind an overflow label | nothing | the overflow label: every mark is meant to be seen |
| WCAG [Reflow](https://www.w3.org/WAI/WCAG22/Understanding/reflow.html) and [Meaningful Sequence](https://www.w3.org/WAI/WCAG22/Understanding/meaningful-sequence.html) | no sideways scrolling, and a markup order that matches what is read | |

## 7. Choices

Decided:

1. Wrapped lines start under the icon.
2. At 280 px and below, later lines use the whole width.
3. A resting agent's age sits beside its status, not on the line.
4. Rows under a computer's heading carry no computer name, "LAN" or platform tag; the heading carries all three.
5. The privacy tag reads "Privacy: limited". The setting's own level keeps its name.
6. No bare numbers: a message icon before unread messages, "4 hidden" for collapsed rows, "64k context" for context size.

## 8. Tests

| File | What it holds |
|---|---|
| `swarm-row.layout.test.ts` | Rewritten, in a real browser: never wider than the pane, names whole, the status word whole at the top right, the Supervisor button at every width, one line when there is room, no tag cut where a line can hold it, the wrap edge on each side of 280 px, a stopped agent's buttons together. |
| `swarm-row-not-judged.layout.test.ts` | "not judged" is a tag now; its words are read and nothing runs past the row. |
| `swarm-row-tags.render.test.tsx` | New: every mark is on the line. |
| `swarm-row-cut-tips.test.tsx` | New: a cut tag's tooltip. |
| `swarm-row-give-way-order.test.ts` | Removed with the old width rules: nothing gives way in order now. |

## 9. Order with other work

Pull request 11391 makes Fleet show stopped and not-signed-in agents as they are, and touches the same rows. Its changes are to status values more than to structure.

## 10. Build

One pull request with this spec: the shared row head, the styles (in place of the old width rules), the tests above, then look checks on Windows and Linux.
