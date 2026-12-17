# Spec: each status-bar part is its own item, with its own panel

**Status:** active — built in PR #10397; the merge remains.
**Area:** status bar

It changes how the parts in [SPEC_STATUS_BAR_COMPACT_SUMMARY_AND_VAULT_REQUESTS_2026_11_15.md](SPEC_STATUS_BAR_COMPACT_SUMMARY_AND_VAULT_REQUESTS_2026_11_15.md) are drawn and opened. Counting once, Vault rows, where a row's button goes, the new-request pulse, and the two-minute ended-asks ring stay as that spec built them.

The sibling notifications spec owns toast history, startup notices, and whether the health notice and the low-disk notice fold into one bell. This spec does not.

## 1. What is wrong

`SummaryStatus` is one status-bar item (`agentmux:summary`). It draws an icon and a count per part, and one click opens one list of every part. The icons do not say which list will open, and the agents icon counts only agents that are running. Its rows are empty.

## 2. One item per part

Each part is its own status-bar item, in the summary's place on the right, in this order:

| Item | Id | Order | Drop | Icon | Shown when |
| --- | --- | --- | --- | --- | --- |
| Agents | `agentmux:summary-agents` | 300 | tier 2 | `robot` | Always, including a count of zero |
| Asks | `agentmux:summary-asks` | 310 | kept while shown | `circle-question` | Count above zero |
| Browser | `agentmux:summary-browser` | 320 | kept while shown | `globe` | Count above zero |
| Vault | `agentmux:summary-vault` | 330 | kept while shown | `vault` | Count above zero |
| Signed out | `agentmux:summary-signedout` | 340 | kept while shown | `right-to-bracket` | Count above zero |
| Quota | `agentmux:summary-quota` | 350 | kept while shown | `hourglass-half` | Count above zero |
| Held messages | `agentmux:summary-held` | 360 | kept while shown | `envelope` | Count above zero |
| Tasks | `agentmux:summary-tasks` | 370 | kept while shown | `list-check` | Count above zero |
| Ended asks | `agentmux:summary-ended` | 380 | tier 2 | `bell-slash` | The two-minute ring is not empty |

Order 290 on the right, drop tier 3, is reserved for the notifications bell in the sibling spec. It sits immediately before the agents item. This spec does not draw it. Chat stays at 400.

Icons stay `PART_ICON`. The tooltip and the accessible name are the existing `partTip` sentence for that part and that count. A zero agents item says there are no agents. No word is drawn beside the number.

A click opens that item's panel and no other part. A second click on the same item closes it. The combined list, the "clicked part first" section order, and the one bell badge that totals `waiting` go away. With nothing waiting, the agents item still opens its panel. It does not jump straight to the Swarm.

`agentmux:summary` is removed. `SUMMARY_ID` in `status-bar-fit.ts` is replaced by the ids above.

## 3. The agents panel

The panel lists every agent `agentruntime.list` returns. A stopped agent is on it. An agent is not omitted because it is not waiting.

Waiting agents come first. An agent is waiting when it has a row in asks, browser, vault, signed out, quota, or held messages. The rest keep the list's own order.

Each row shows:

- the agent's name, in its colour
- its state, in the words the Swarm already uses
- the status line the Swarm card shows for that agent, when it has one
- the Kanban task the Swarm card's held-task chip shows, when it has one
- one Go button

Go reveals the agent's pane when it has a `block_id`, through the same path a summary row uses today. With no pane, Go opens that agent in the Swarm. The panel's footer is Open Swarm, the same action the combined list has today.

A row does not invent a status line or a task. When the Swarm card would show neither, the row shows neither.

The panel opens when the count is zero and says there are no agents.

## 4. The other panels

Each panel is the current attention-list row (`AnchoredPopover`, name, what, how long, one button) for that part only. Button labels and click targets stay `rowButton` and `goToSummaryRow`.

The ended panel is the ended rows only, with no button, for the same two minutes. It is drawn even while another part is waiting. It does not add to `waiting`. Today the bell-slash is hidden while something waits, and those rows sit at the bottom of the combined list. They get their own item instead.

The tasks panel keeps today's single Kanban row. The count stays the Kanban's own count.

The Vault item keeps `data-operator-only` on the item and on its panel. A widget cannot read or click it. No other item carries that mark. The old shared badge, which became operator-only whenever a Vault request was in the total, goes away with the badge.

A new Vault request still pulses that item once, and only when the Animations setting allows motion. No new sound and no new toast.

## 5. A narrow bar

The bar still wraps onto rows before it hides items (`FIT_ORDER` is unchanged). After that, items shed on their own:

- Asks, browser, vault, signed out, quota, held, and tasks are not dropped while their count is above zero. At zero they are not in the bar.
- Agents drop at tier 2, whether or not the count is above zero. A narrow bar keeps the waits and sheds the roster, which is what the agents part does today.
- Ended asks drop at tier 2.

There is no tier-4 badge. A wait that is showing stays an icon and a count. The old rule that latches the whole summary while `waiting > 0` goes, because each wait item latches itself.

## 6. What stays put

Counting once, Vault use and request rows, a countdown that says it goes ahead, where a row's button goes, and a row whose pane has closed: unchanged.

Not these items: the update chip, version skew, connectivity, MuxBus, meters, the browser-pause and multi-input modes, health notices, and the low-disk notice.

The ended item is not a toast history. Startup notices, including a Vault review, belong to the notifications spec. A Vault request that is waiting stays this spec's Vault item.

## 7. Panels, zoom, and confirms

The panel is an `AnchoredPopover` anchored to that item's button, in the status bar's theme scope, so it follows chrome zoom the way the current list does. It is not a window modal, a tab modal, or a pane modal. This change asks no confirm.

No new form field. The agents panel has no filter in this build. A later filter would be a `FilterInput`, not a compact `Field`.

Escape and a click outside close the panel. If a narrow bar hides the anchor, the panel closes, as it does today.

## 8. Tests and looks

Vitest, next to the change:

- a part with count zero is not drawn, and the agents item is drawn at zero
- the agents panel includes a stopped agent, and a waiting agent is listed before one that is not
- a click opens only that part's rows
- the ended item is drawn while an ask is also waiting, and it is not part of `waiting`
- the Vault item is operator-only and the asks item is not
- agents and ended drop at tier 2; a wait whose count is above zero does not drop
- the combined badge is gone

New sentences go in `en.json` only.

Look checks on macOS and Linux, at 100% and 150%, dark and light, on a wide window and a narrow one: the robot, one waiting item, the agents panel (a waiting row above the others, Go, Open Swarm), and one other panel. Those checks are the screenshots. The wand on suggest, skills, animations, and the strong-password action is not part of this change.

## 9. Build

One PR. `summarize` stays the source of counts and of the non-agent rows. The agents part gains rows for the panel (they are empty today). `SummaryStatus` becomes one registered item per part. `SummaryPopover` becomes one part's panel.

## 10. Decisions

The recommendation is first.

- **D1. The agents item is always in the bar, including at zero.** The others are drawn only above zero.
- **D2. A narrow bar sheds the agents item at tier 2, and does not shed a wait while its count is above zero.** The alternative is that the agents item never sheds. The waits matter more than the roster once the bar is out of room, which is the rule the agents part already follows.
- **D3. Ended asks are their own item and stay visible while something else waits.** The alternative is to keep hiding them until nothing waits.
- **D4. There is no combined list and no total badge.**
- **D5. The agents panel lists every runtime, waiting first, with the Swarm card's status line and held task, and Go.**
