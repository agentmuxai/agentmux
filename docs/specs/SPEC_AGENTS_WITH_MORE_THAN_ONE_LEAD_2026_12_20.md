# Spec: an agent can report to more than one lead

**Status:** active. Approved 2026-12-20; built in three slices, the first in #10852.
Author: Rafe. Date: 2026-12-20.
Builds on: `docs/specs/SPEC_AGENT_SEATS_IN_THE_UI_2026_10_23.md` (seats), `docs/specs/SPEC_ATLAS_AGENT_MAP_2026_11_13.md` (the map).
Scope: seats, the Atlas and authorization only (a freeze exception; nothing else changes).

## 1. The requirement

A seat has one `lead` today, so an agent has one manager. Some agents really work for two: a platform tester on a host takes testing
work from the testing lead and chores from that host's steward. Make one agent able to report to more than one lead, without giving
a second lead the first lead's powers, and without making the org tree ambiguous.

## 2. The shape

A seat keeps `lead` as the **primary lead** and gains `also_leads`: a list of at most 4 further leads, each a local agent (its id; a
slug is accepted and stored as the id) or an agent on another machine (`Name@host`, as `lead` already allows). Everything about
`lead` stays as it is: a seat with no `also_leads` behaves exactly as today.

| | primary lead (`lead`) | also-lead (`also_leads`) |
| --- | --- | --- |
| Appears in Agents list, My Agents, the Swarm, the Atlas | yes, solid line | yes, dashed line |
| Counts as the agent's lead for the org tree and the Atlas layout | yes | no |
| Assigns and unblocks its work, and its messages to the agent are not held as idle (the turn gate) | yes | yes |
| Sees the agent in its own team view | yes | yes |
| Changes the agent's seat, retires or exports it, reads its history, schedules for it, approves what needs a lead's approval | yes | **no** |
| Gets the quiet-watch and "worker stopped or failed" notes | yes | **no** (section 6, question 2) |

A lead on another machine is treated as a remote primary lead already is: it can message and be shown; it holds no power here.

## 3. Rules for the list

- At most 4 entries (`INVALID_ARG` beyond that). Duplicates are refused, and so are the agent itself and its primary lead.
- Each entry is an agent on this machine or a known `Name@host` on the LAN, checked the way `lead` is.
- Also-leads create no cycle problem: the tree is built from the primary lead only, so it is still a forest, and a cycle in the
  primary lead is refused as now. An also-lead may itself report (primary) to the agent it also leads; that is an ordinary two-way
  working relationship and draws two lines.
- **Wire format, three states.** `also_leads` absent in a `set_seat` call means "leave the list as it is"; `[]` clears it; a list
  replaces it. An older client that sends a seat without the field (to change a role or an area) therefore never wipes the list.
  `lead: null` still means "reports to the operator"; it clears the primary only, and the also-leads stay.
- Clearing a seat clears its also-leads with it.

## 4. Who may write it, and who may use it

- **Writing `also_leads` is changing the seat**, with the same rule as every other field of it (#50773): the agent itself, its
  primary lead, a leader, the super seat, or the person. An also-lead cannot add or remove itself or anyone else on another
  agent's seat. Each change, and each refusal, is in the Audit trail as seat changes already are, with the lists before and after.
- **One rule decides every power: a single function** (`lead_relation(actor, target)`: `Primary`, `Also` or `None`), and each place
  that asks "is this agent's lead" says which it means. The sweep (the current uses of a seat's lead, found by reading the code):

  | Where | Today | After |
  | --- | --- | --- |
  | `agent_handlers/seat.rs`, `app_api/agent_seats.rs` (change a seat) | lead | primary |
  | `app_api/agent_retire.rs` (`may_retire_now`), `agent_export.rs`, `agent_handover.rs` | lead | primary |
  | `history_search.rs` (read a past conversation) | lead | primary |
  | `cron_authority.rs` (change a scheduled job of the agent) | lead | primary |
  | `jekt_exchange.rs` (tell the leaders when a pair's exchange is stopped) | lead | primary |
  | `turn_gate_layer.rs`, `turn_gate_send.rs` (a lead's message is not held as idle) | lead | primary or also |
  | `quiet_watch.rs`, `worker_notes.rs`, `quiet_remote.rs` (who is told) | lead | primary |
  | `app_api/agent_lifecycle.rs` (a person acts through the agent's leader) | lead | primary |
  | `app_api/agent_retire.rs` `facts_of` (an agent that leads others is not retired idle) | lead | primary or also |
  | Team view / Agents workers (who is listed as mine) | lead | primary or also |

  A new use of a seat's lead is a build error until it says which it means (the lead is read only through `lead_relation`, and the
  seat's `lead` field is no longer public to callers outside the seat module).
- The last two rows: an agent that someone reports to, in either way, is not retired for being idle; and a person using the
  Agents team view sees the agents they lead either way.

## 5. What each surface shows

- **Agents list (MuxAPI, LAN peers' lists):** `seat.lead` as now, plus `seat.also_leads: [{id, name}]` (a remote one as
  `{name: "Name@host"}`), omitted when empty. An older peer ignores the field, so it shows only the primary lead.
- **My Agents (seat editor):** the existing lead field, and under it "Also reports to": the same agent picker, up to 4, with the
  fields' usual ghost text and an instant hover for the explanation (`ui-form-fields`). The editor never shows a power the also-lead
  does not have.
- **Swarm and seat tags:** the tag shows the primary lead as now; its hover adds "Also reports to: A, B". No new row, no new colour.
- **Atlas:** one more edge kind, `also_lead`, from the agent to each also-lead.
  - The layout uses the primary edges only (regions, leaders above reports, no cycles). Also-lead edges do not move any node; they
    are routed like the cross-machine edges are, behind the nodes, at the same weight as reports-to and 60% of its strength.
  - Solid is reports-to. Spawned lines keep the style they have. Also-lead edges use a **long dash** (about 8 px on, 5 off), so
    they cannot be mistaken for the spawned lines' short dash or for the dotted task lines of the hand-over feature.
  - The Atlas's small key gains one entry, "also reports to". By-seat view: the same edges.
  - The shared Atlas record (`SharedAtlasEdge`, the person's own windows) gains the kind `also_lead`. Its readers outside the app
    must ignore an edge kind they do not know; that is checked before the first release that sends one (the check on the
    receiving side is for the platform lead).

## 6. Compatibility, and questions

- **Stored seat:** `also_leads` is an optional field of the seat on the shared agent definition (`#[serde(default)]`, left out when
  empty), so every existing record reads as it did. Several channels of one machine share definitions: a channel older than this
  change that rewrites the seat does not know the field and drops it. The list is then empty again, which is the safe direction
  (no extra reach), and the next write of it sticks. The release notes say so in one line.
- **Cloud Agents list and mobile** show what the list sends; nothing there needs the field to work.
- **Decided in review:**
  1. *Retire protection (section 4, last rows).* An agent that is anyone's also-lead is kept from an idle retire, like a primary lead.
  2. *Quiet-watch notes to an also-lead.* Notes go to the primary lead only in v1, with no opt-in. An opt-in would need a second
     write rule on another agent's seat; it can be added later if it is missed.
  3. *The example.* Which of the two is primary for a tester that works for the testing lead and the steward is decided per seat by
     whoever sets it; nothing in the build picks one.

## 7. Tests

- **Seat model** (`srv-core`): `also_leads` set and read with two entries; the limit of 4; a duplicate, the agent itself and the
  primary named again are each refused; an entry that is not an agent here or on the LAN is refused with the known list; a stored
  record without the field reads as an empty list and writes back without it.
- **Wire:** absent leaves the list alone, `[]` clears it, a list replaces it; clearing the seat clears the list; `lead: null` leaves
  it.
- **Authority:** the also-lead is refused for a seat change, retire, export, history read, a job change and a sensitive approval,
  each with a reason that names the primary lead; the primary is allowed; it is allowed to message the agent while the agent is idle
  (the turn gate); a stranger is neither. A table-driven test covers every row of section 4 so a new use of a lead cannot pass
  without choosing a relation.
- **Writes:** only the same set as any seat change may write the list (the agent itself, its primary lead, a leader, the super seat,
  the person); an also-lead writing another agent's list is refused and in the Audit trail.
- **Notes:** a quiet-watch and a worker-stopped note reach the primary and not the also-leads.
- **Retire facts:** an agent that is only an also-lead is not proposed for an idle retire.
- **Atlas** (the pure adapter, vitest): a node with a primary and two also-leads gives one `lead` edge and two `also_lead` edges;
  the layout is the same with and without the also-lead edges; an also-lead on another machine draws a cross-region dashed edge; an
  unknown also-lead draws none; the key lists the new kind.
- **Look check** (macOS and Linux, then merged by the visual-change rule): the long-dash line against the spawned line and the
  dotted task line on both themes and at the map's zoom range.
- **Frontend:** the seat editor's second field (limit, duplicates, ghost text), and the hover on the tag.

## 8. Build slices

1. **Seat model and API** (Rust): the field, validation, tri-state wire, Agents list, audit, stored-record tests. Starts after
   #50773 lands, because it edits the same authorization code.
2. **Relations** (Rust): `lead_relation`, the call-site sweep of section 4, the table-driven test.
3. **Surfaces** (frontend): My Agents field, tag hover, Atlas adapter, the dashed edge and its key; macOS and Linux look checks.

Each slice is one PR from current main, with a changeset. The second check of the Rust slices by a Claude agent applies when a
non-Claude agent writes them (seats are on the trust path).
