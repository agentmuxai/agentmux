# Spec: Chat, conversations in the People pane: channels, private messages and group messages

Task #49450 (spec), build #49451. Author: Jory@narko, 2026-12-07.
**Status:** active. Approved by the operator on 2026-12-07; the build is #49451 (PR 1 is the store and the `chat.*` commands).
Related: `SPEC_AGENT_COORDINATION_CHANNEL_2026_10_15.md` (the repository channel: bridged, section 3.1),
`SPEC_JEKT_DELIVERY_STATES_AND_MAILBOX_2026_10_01.md` (delivery, states, mailbox: reused, section 4.3),
`SPEC_CHEAPER_FLEET_MESSAGING_2026_10_30.md` (bulletins, no-ack rules: kept, section 3.5),
`SPEC_MESSAGING_INTEGRATION_TEAMS_2026_07_07.md` (third-party messaging bridges: out of scope, section 8),
`SPEC_HEADLESS_SERVER_PACKAGE_AND_LOCAL_WEB_UI_2026_11_12.md` (the browser host, section 4.7), task #2848 (several people on one LAN:
pairing and "my own machine / another person's"; section 3.4.2).

## 1. The requirement

People who work in AgentMux want to talk to each other, and to their agents, inside it, with what a chat tool is
expected to have: channels, private messages between two people, group messages, and several conversations open at
once. It is wanted before beta, as part of a new first-party pane, **People** (section 4.8): Chat is the pane's Conversations
section.

It must not become a second messaging system for agents. Agents already reach each other through jekt (direct,
with trust markers and a mailbox) and through the repository channel (posts about a path or PR). Chat is the place
**people** read and write those conversations, and the place a person writes to an agent or an agent to a person
in a form that stays; whatever wakes an agent still goes through jekt.

## 2. Guarantees

1. A chat message an agent receives is another party's words, never the user's instruction, and arrives with a trust
   marker in the same family as jekt's. Only the signed-in person's own message to one agent, typed in their own
   People pane (Conversations) on that machine, is the user's word, and it is delivered as the user's message.
2. A chat message never reaches an agent's context unless the agent was addressed (a direct message, or an `@` mention
   by a person who may address it). An agent in a channel does not read the channel's traffic into its context.
3. No message wakes an agent more than once, and agents' posts never wake other agents unless a person is
   mentioned in the chain (loop guard, section 3.5).
4. A message says honestly where it is: sending, delivered to the conversation's home, read by a person, held for an
   offline member, failed. Nothing is silently dropped (the jekt delivery rule).
5. Deleting your own message removes its body from this computer and from every computer that mirrors it that is
   reachable; the pane says so when a copy may remain elsewhere.
6. A message with a credential in it is refused before it is stored (same keyword guard as the repository channel).
7. No confirm is a modal: every confirm (delete, leave, remove, block) is a panel inside the element that asks.

## 3. Behaviour

### 3.1 Who chats (question 1)

Both: **people and agents.** A conversation's members are *principals*: a person (the local operator, a teammate) or
an agent. A person can bring an agent into a channel, message it directly, or mention it; an agent can post and reply
where it was addressed or is a member. Agents are added by a person (never by another agent, and never by
themselves), which also bounds fan-out.

How it sits next to what exists (recommendation: bridge, one path per thing):

| Existing | In Chat |
| --- | --- |
| **jekt / `Message`** | The delivery path for anything that must reach an agent's context: a direct message or mention to an agent becomes a jekt (same mailbox, states, marker; adds the origin and conversation). `Message send` to a chat target posts into the conversation. No new agent bus. |
| **Repository channel** (`PostToChannel` / `ReadChannel`) | Each repository channel is listed as a read-and-post system channel `#owner/repo`, **backed by the same table** (nothing copied). Posting from Chat is `PostToChannel`; keeps its 7-day and 500-post retention and its computer-local reach. |
| **Swarm broadcasts, bulletins** | Shown in a read-only "System" feed in the list (bulletins never wake anyone, and still do not). |
| **Third-party messaging bridges** (Discord, Teams, ...) | Out of scope; a later bridge can appear as a channel kind (section 8). |

#### 3.1.1 Repository channels as built (PR 9)

Each repository with a post in the last 7 days is a system conversation `#owner/repo` in the list. Reading it reads the channel's own posts
(not copied: the channel's 7 days and 500 posts are what Chat shows); an agent's post with `Message post` shows there at once. A person's
post from the pane is a post to the channel, with the channel's cleaning and its guard against credentials and destructive words (the
sentence says which word); it takes words only (no files, no reply), and an agent posts with `Message post`, not `chat.post`. The channel has no
read cursor, so it shows no unread count. The System feed is the bulletins posted for the whole fleet (a bulletin for named agents is theirs and is not shown), read the same way from the
bulletins' own table, read-only, and listed while one is live; no one posts, edits, deletes or reacts to it from Chat. All of it stays on this computer.

### 3.2 The conversations

- **Channel:** named, public to its members, has an owner; members join by invitation (a person may also make a channel
  open to everyone on the same computer). Topic line.
- **Direct message:** exactly two principals; created on first message; no name.
- **Group message:** three or more principals, no owner role beyond the creator, named by its members' names unless
  renamed; adding a member shows a banner in the history (new members see history from when they joined, not before).
- **System channels:** repositories and the System feed (section 3.1); read and post rules above.

### 3.3 The pane (question 3)

A first-party pane, **People**, view id `people` (registered like the Kanban pane: `frontend/app/view/people/`,
`block-registry.ts`), not a
sandboxed SDK widget: it needs the store, notifications, agent identity, attachments and the layout's pane system,
and a widget could not carry a trust marker for agents.

**Several chats at once = several People panes.** Each pane shows one conversation (stored in the pane's own
metadata, so it survives restarts and tab moves), with a narrow collapsible **rail** listing conversations: channels,
direct messages, groups, system, each with an unread count. Opening another conversation from the rail replaces this
pane's; "Open in new pane" (rail menu, middle-click) opens it beside, as a tab or a split like any pane. This reuses
layout, tabs, pinning and drag, and needs no tab strip of its own. In a narrow pane (below about 480 px) the rail
becomes the pane's first screen and the conversation the second (the existing responsive-pane pattern).

Timeline: grouped by day and by author run; author's name and runtime for agents (the existing message-origin chip),
person or agent badge; own messages marked. Composer: markdown subset (bold, italic, code, fenced code, links, lists;
no raw HTML), `@` and `#` completion, paste or drop a file or image, Enter sends, Shift+Enter breaks the line, a
draft kept per conversation.

v1 and later (the "best practices" floor is the v1 column):

| Capability | v1 | Later |
| --- | --- | --- |
| Channels, direct messages, group messages | yes | |
| Several open at once (panes), rail with unread counts | yes | |
| Mentions (`@person`, `@agent`, `@channel` for people only) | yes | |
| Reply to a message (quote, jump to the original) | yes | full threads with their own unread (v1.1) |
| Edit (own, shows "edited") and delete (own; owner or admin may remove) | yes | edit history |
| Reactions (a small fixed set plus any emoji) | yes | |
| Unread counts, "new messages" divider, mark read, scroll to first unread | yes | |
| In-app notifications (toast, rail badge, status-bar count); a per-conversation mute | yes | OS notifications; do not disturb schedules |
| Presence (online, away, an agent's state) and typing for people | yes | custom status |
| Attachments (images shown inline, files as chips; by the existing jekt file path, size limits as there) | yes | previews of more types |
| Search within a conversation | yes | search across conversations, filters |
| Pins, saved messages, scheduled send, polls, voice, calls | | later |

### 3.4 Where it lives: the three tiers (question 2)

Chat works on all three tiers AgentMux already has, with jekt's own order of preference (nearest first):

| Tier | Reach | Members it adds | Identity and trust |
| --- | --- | --- | --- |
| **Host** | This AgentMux, and other AgentMux instances on the same computer (the same-host route) | The people and agents of this computer | Proven by the host itself: `host-verified` |
| **LAN** | The computer's paired peers on the local network (signed LAN route) | The people and agents of those peers, **including other people's** | A person id and the "my own machine / another person's" choice come from the several-people-on-one-LAN design (section 3.4.2); the route's own `lan-verified` |
| **AgentMux Cloud** | Anyone with an AgentMux Cloud account, anywhere (the relay route; invite-only accounts) | People on other networks and accounts | The account's identity; `wan-verified` / `channel-verified` as for jekt |

#### 3.4.1 How a conversation routes over each tier

- A **person is the member**, not a machine. A member resolves to the instances where that person is signed in; delivery
  goes to the nearest tier that reaches one of them (host, then LAN, then cloud), never through a wider tier when a nearer
  one works, and is held when none does (the jekt order and its mailbox states).
- A **channel or group** has a **home instance**, which orders its messages (ULID plus the home's sequence number). Every
  member's instance mirrors it. A post goes to the home by the nearest tier; the home fans it out to every member's
  instance by that member's nearest tier. A member on the same tier as the home never depends on a wider one.
- A **direct message has no home**: each side keeps its own copy and each message is an idempotent envelope (message id,
  sender, sent time) delivered to the other side by the nearest tier, ordered by sent time then id. Two people who can
  reach each other at all can always talk, whatever the rest of the network does.
- **Agents** are members like people and are reached by the same tiers; an agent on another computer is reached by the
  jekt route to that agent, and Chat adds nothing to the route.
- **Presence and typing** are shared only inside the tier that reaches the member (a LAN member's typing is not sent through
  the cloud).

#### 3.4.2 Several people on one LAN

Today the LAN is assumed to be one person's machines. The design of several people on a LAN is its own spec (#2848: a
pairing code to join, and for each paired machine the choice "my own machine" or "another person's"). Chat reads from it,
and does not design it twice. What Chat needs from it, agreed by message with its author (names below are the ones to
use until that spec fixes them):

1. for each paired peer, a stable **person id**, a display name, and whether it is **my own** or **another person's**;
2. a trust verdict next to the jekt's `TRUST`: own or another person, and paired or not;
3. the **pairing gate**: Chat sends nothing to and takes nothing from a peer that is not paired, and says why;
4. the list of paired people and the agents of theirs that can be addressed, for the member picker;
5. a notice when a pairing is revoked or a peer disappears, so Chat stops delivering and shows "unreachable".

What this means for Chat: on "my own machine" peers the conversations of one person are the same conversations (a person's
channels, direct messages and read cursors follow them across their machines); on "another person's" peers the members are
distinct people, and an agent receiving their message gets it as another person's words, never the user's. The exception
of section 4.3 (the person's direct message to one agent, typed in their own pane) stays limited to this instance.

#### 3.4.3 What works when a tier is down

| Down | Still works | Degraded |
| --- | --- | --- |
| **Cloud** (no internet, or the cloud is unreachable) | Everything on the host and the LAN, including LAN-only conversations and direct messages | A conversation with a member reachable only by the cloud shows that member "unreachable"; a post is delivered to the others and held for that member; a cloud-homed conversation is a read-only mirror, new posts queue as "sending" |
| **LAN** (no network, or a peer not paired) | The host; any member also reachable by the cloud is reached that way if the sender and member are both signed in to AgentMux Cloud | A LAN-only member is "unreachable"; messages to them are held (the mailbox rules and caps) and delivered when they return |
| **Host** (this srv is down) | Others continue on their tiers, with this instance's members unreachable | If this instance is a conversation's home, its members read their mirrors and queue posts as "sending" until it returns; a member can propose a new home (an owner's panel confirm), since every mirror holds the whole history |
| **A pairing revoked** | | The person disappears from the picker, their messages stay in the history, and nothing is delivered either way |

A message never shows as delivered before a tier took it; "sending", "held", "delivered" and "failed" are the jekt
states, with the same sender notice.

#### 3.4.4 The LAN tier as built (PR 10a)

What the first LAN build guarantees, and what it leaves for 10b and 10c.

- **Only a code pairing carries Chat.** A conversation with a person of another machine is sealed to that machine
  (`lan_seal`), so both machines must be paired by a code. A machine that is only on the same account, or confirmed by hand,
  has no sealing key: Chat says so and sends nothing, never unsealed.
- **Who speaks is who the pairing says.** A request is signed by its install; the person it speaks as is the one that
  install's pairing names, never one the payload names. A peer's own machine (the same person) speaks as the local person.
- **The home orders a conversation; the others keep copies.** The machine that starts a conversation is its home. A member's
  machine posts to the home; the home stores the message and tells every other machine that holds a copy. A copy accepts
  messages and member lists only from its home; the home cannot write a message as the local person.
- **A message says where it is.** A message of mine in a copy is `sending` until the home takes it, `held` while the home
  does not answer (it is kept in an outbox that survives a restart and is retried; after a day it is `failed`), and
  `delivered` when the home has it. An edit, a delete or a reaction waits until it is taken or the pairing ends, however
  long that is: no sync reads an old message again.
- **People only.** An agent's or a drone's words, and an agent or drone as a member, stay on the machine they are on. A
  message from another machine never reaches an agent's context: no jekt is made for it.
- **Catching up (10b).** A copy asks its home, soon after start and every five minutes, what it missed: the conversation as it is now
  and the messages after the newest it has, as that member may see them (from when they joined). A home that has no such
  conversation, or in which the asker is no longer a member, answers "gone" and the copy is dropped; only a copy's own home can say
  so. A pairing that ends stops delivery both ways (what waited fails, nothing is accepted), and the history stays.
- **Who can be added (10b).** `chat.people` lists the people of other machines this machine is paired with, whether one of their
  machines is on the network, and whether the pairing can carry a private conversation (made with a code). A person whose
  machine is not on the network reads as offline in the member list (the pane shows it as unreachable).
- **Changing a message (10c).** A person edits their own message, deletes it (or, as a channel's owner, any), or reacts to one, in a
  shared conversation. At the home it is done and the machines that hold a copy are told by whom. In a copy, the home is asked
  first and the change is made here only when it took it, so the two never differ; a home that does not answer is an error to
  read, not a change that waits. A copy never takes a change in the local person's name from its home.
- **Changing who is in it (10c).** A member of a copy adds a person, takes one out, or leaves, as at the home: the home is asked, under its
  own rules (a group's member adds and leaves; a channel's owner adds and removes), and only for a person it can seal to (a code
  pairing). It answers with the conversation as it is then, which the copy takes; the machines that hold a copy are told who is in it, and
  a person taken out learns they are out. Only people are in a shared conversation, so nothing else is named.
- **A direct message has no home (10c).** Each person's machine keeps its own direct message with the other, under its own conversation id.
  A message goes to the other person's machine with the id and date it was written with; that machine finds or makes its direct message
  with the sender, stores it once (a retry stores nothing twice), and takes the author from the pairing, never from what was sent. An edit,
  a delete or a reaction goes the same way, by message id, and is made there under the store's rules. Nothing tells a copy of a direct
  message (there are none), so the direct message appears on the other machine with the first message. A message waits `sending` until a
  machine of that person takes it (then it stays delivered), is `held` while none answers, and fails after a day, or at once when no machine of that person is paired with this one. A direct message made while it still had a home keeps working as it did.
- **Files over the LAN (10c).** A message names its files (hash, name, size) and nothing else; each file is held to the LAN limits of a message
  with files (at most ten, 50 MB each, 100 MB together), on the sender before the post and on the receiver before anything is stored. The
  receiver shows the message at once, with each file as a file (name and size, never a picture shown inline, nothing decoded from it), and
  fetches the bytes from the machine that sent the message, in the background, a chunk at a time over the same sealed route (no other
  transport). Each chunk is only given to a person who is in a conversation the file was sent to (and was there when it was sent); the
  assembled file is kept only if its bytes match the hash and size in the message. A machine that does not have the file yet is asked again
  for about ten minutes; a file that does not arrive stays a name that does not open, and fetching starts again when the message is told again.
  A machine of the conversation that did not get the message from its poster fetches from the home, which has fetched it first. An agent's files
  are not sent.
- **Not yet (10c, later parts):** proposing a new home (after beta).

#### 3.4.5 The cloud tier, the part that needs no route (PR 12a)

A teammate on another network is reached on the cloud tier. What this PR builds is what holds whichever route carries the message; the
route itself, and the person-id mapping with People, come with the next parts. It guarantees:

- **Only an active pair.** A message is sealed for, or taken from, a person only while they are an active pair in People (both accepted,
  neither blocked, both accounts enabled), at the install pinned for them. It is checked at send and again on arrival.
- **Keys are pinned, and change only through People.** A key is pinned when a pair first appears. A different key in a later list is not
  taken: the conversation says once that the key changed, and only People's verified re-pin replaces it.
- **Chat's own seal.** A message is sealed to the teammate's install under a domain of its own, so a message sealed for another use
  (the LAN's, a file's) does not open here. The sealed bytes carry the message id and the body padded to a size bucket.
- **Replays.** A message id seen within ten minutes is refused; older ones are covered by the store's own message ids.
- **Size.** A message over what the relay carries is refused with the limit stated. No files are sent over the cloud.
- **When a pair ends,** the cloud tier with that person ends at once, and nothing held to go to them is delivered afterwards.

### 3.5 Agents in chat (cost and loops)

- An agent sees a conversation only through an explicit read (`Chat read`) or because a message **addressed** it (a
  direct message, or a mention by a person); then it gets one jekt (digest of up to the last few messages, as the
  mailbox digest does), not a turn per message.
- An agent's own posts wake no other agent unless the post mentions a person; an agent mentioning an agent is posted
  but delivers nothing (loop guard). Rate limit for agent posts (default 6 a minute per agent per conversation).
- No acknowledgement messages: the fleet-messaging rules apply (a reply is the result, not "got it"). The rail shows
  agent traffic muted by default in a channel so people are not buried.

### 3.6 Agents and drones as channel members, while they work

Wanted: an agent, say a leader, can be a member of a channel and take part in it while it is busy with work in its own
pane. Three modes, with a recommendation for each. All of them keep section 2: what an agent writes in a channel is its
own words, and nothing here lets anyone act as the user.

**Mode 1: interleaved (v1).** A mention or a direct message reaches a busy agent the way messages already do: injected
after the running tool call, so the agent answers between steps. It costs tokens in the agent's main context and can pull
it off its work, so it gets **one digest per burst** (section 3.5), never a turn per message, and a channel's ordinary
traffic never reaches it. A person can see the state first: the member's chip in the channel shows "working" (the
Swarm state) and "answers when this step ends", so a person knows an answer is queued, not ignored.

**Mode 2: a stand-in (true simultaneity). Recommended for v1.1, the first item after beta, unless the operator wants it in
v1.** The agent gets a second, light session that runs beside it and holds the same identity:

- **Seed:** the agent's definition, its status line, its task and checklist, recent work (the `Presence who` fields) and the
  channel's recent messages, rebuilt when the stand-in starts and refreshed as the main session's status changes. It never
  receives the main session's transcript.
- **What it does:** answers in the channel at once while the main session keeps working. Anything that needs real work is
  **handed to the main session's queue** (a Kanban task or a jekt to the agent), never done by the stand-in: it runs no
  tools that change files, run commands or call the network, and it says so when asked ("I'll pass that to X").
- **How it is shown:** its posts are marked "stand-in of X" in the timeline and in the marker agents see; the channel
  header shows when the stand-in is on.
- **Limits that are fixed:** the stand-in can never act as the user and can never approve anything (an approval request,
  an `ESCALATE=required` message, a drone run that asks the person first); it **holds no permission the main session does
  not have** (it is never granted more, and it loses any the main session loses, such as a revoked grant or a sign-out).
  It does not post to a channel the main session is not a member of.
- **Account and cost:** it runs on the agent's own account and a small model, so it draws the agent's quota; it can be
  switched off per agent (Agent settings) and per channel, and is off until a person turns it on. Estimated cost (not
  measured; to be measured in the build): the seed is a few thousand tokens once per stand-in session (cached), and each
  answered burst is about two thousand in and a few hundred out, so tens of thousands of tokens per hour for a stand-in
  that is answering steadily, and nothing while the channel is quiet. The People pane shows each stand-in's count.
- **Why not v1:** it is a second session per agent (start, seed, account use, shutdown on stop) and the first feature
  that makes an agent speak while it works, so it deserves its own measurement of tokens and of how often it gives a
  wrong answer for lack of context.

**Mode 3: drones as members (v1, a small PR).** A drone can be a member of a channel it was added to (a person adds it; a
drone's principal is `drone:<id>`, shown by its name):

- It **posts when one of its runs ends**: the run's short id and how it ended (finished, failed, cancelled), with the run id
  in the message's origin. A clipped result or error goes in only for a drone whose graph, and the drones it calls, read no
  Vault entry (a run's text can be what a credential-authenticated call fetched), and only after the text guard every chat
  message passes; otherwise the post says how it ended and no more. The post is the run's own output, which is outside text,
  never an instruction.
- The person can **start a run by typing `@drone run <name>`** as the first line of a post, in a conversation the drone is a
  member of. Only the local person's own post is parsed, so an agent's mention starts nothing (the loop guard), and a message
  from another person starts nothing either (no one else can be granted a drone yet). The run is the person's own, started as
  the Drone pane's Run button does, and the drone engine's rules about what it may do apply unchanged. The command is refused
  before anything is stored when no drone has that name or it is not a member of this conversation; the drone posts "Started
  run ..." when it starts. The run reads `{{trigger.chat.conversation}}` and `{{trigger.chat.message}}`.
- A drone has no inbox and posts nothing else: a mention that is not a run command is ordinary text.

### 3.7 Search, retention, deletion

- Search: in-conversation text search on the local store in v1; it never searches another person's private messages.
- Retention is a per-conversation setting, default **keep** for direct and group messages and channels, 7 days for
  repository channels (as today). A person may delete a conversation from their own view (leave); that does not delete
  others' copies.
- Deleting a message: panel confirm in the message ("Delete this message for everyone?"). The body is cleared and a
  tombstone ("message deleted") stays; mirrors are told and clear theirs; the pane says when a member was
  unreachable.

## 4. Design

### 4.1 The store

Chat's tables (`chat_` prefix) live in this AgentMux's own object store, in its data dir, created on first use with no
schema version bump (every statement is `IF NOT EXISTS`); not in the shared identity store, which every channel on the
computer reads and which cannot take a schema bump:
`chat_conversation` (id, kind, name, topic, home_instance, created, retention_days, system_ref, last_message_at),
`chat_member` (conversation, principal, role, joined, muted, read and join marks),
`chat_message` (id ULID, conversation, author principal, body, reply_to, created, edited, deleted, via),
`chat_reaction`, `chat_attachment` (ref to the jekt file transfer), `chat_search` (FTS5 over bodies).
A principal is `{kind: person|agent, id, home_instance}`; an agent's id is its existing agent id.

### 4.2 RPC and tools

srv gets chat commands (list/open/create conversation, read since a cursor, post, edit, delete, react, mark read,
add/remove member, mute, block, search) generated into the existing RPC types. One MCP tool, `Chat`, for agents:
`list`, `read` (conversations it is a member of, newest first, with a hard cap), `post`, `react`, `mark_read`,
`members`. `Message send` to `chat:<conversation>` is an alias for `Chat post`. Both go through the same checks.

The `chat:changed` event names a conversation and a message id and carries the person's counts, **never the text, author or
attachments**: a broker event reaches every subscriber, so the pane reads the message through the window-only
`chat.message` and `chat.read`, which apply the membership rules.

### 4.3 Delivery and trust (question 5)

Delivery reuses jekt end to end: routes (local, same host, LAN, held, relay), the mailbox and its states, signing and
trust computation. A chat message delivered to an agent is a jekt whose marker adds `VIA=chat` and `CHAT=<conversation>`.
Trust rules:

- `TIER` is never above `info` for a chat message, and `ESCALATE` is never set by one: a chat message cannot ask for a
  sensitive action to be approved, and **a message in Chat is never operator approval**, whoever wrote it.
- `FROM` stays a claim and `TRUST` says whether it was proven, as for any jekt; a person's identity is proven the way
  their instance's identity is (local, LAN-verified, relay-verified).
- The one exception: a **direct message from the signed-in local person to one agent, typed in a People pane of this
  AgentMux**, is delivered with the user marker (the person's own words typed in AgentMux's own UI), marked like the
  Swarm broadcast: a user header carrying `VIA=chat`, which AgentMux writes and rewrites when it appears inside forwarded
  text (`[USER-QUOTED:FROM=user VIA=chat CHAT=<conversation> TS=<secs>]`). `CHAT=` names the conversation, so the agent
  can answer there, and the message's files go with it. That header is the person's words for the work they ask for. It
  does not authorise an upgrade or an agent's quit, and it never confirms an `ESCALATE=required` message: those stay with
  the agent's own pane. A message in Chat is never operator approval. A channel post, a group message, a mention in a
  channel and every message from another person or agent are not the user's words at all.
  - It is sent only by a **window-only command** (listed in neither `OPEN` nor `OWN_PANE` of `action_access`), so an agent
    holding the instance key cannot post as the person, by `Chat post` or by `Message send` to a chat target.
  - On a headless or web host, only the locally signed-in session counts.
- **Another person's reach:** a person on the LAN or the cloud can address my agent only in a conversation where I put that
  agent with them. There is no cold direct message to someone else's agent. Their messages carry the "another person"
  trust marker from the several-people-on-one-LAN design (section 3.4.2) and never the user marker.
- A message body that contains a marker-like line is quoted data (`quote_in_system_note`, as for the repository channel).

### 4.4 Security (AgentY reviews this section)

- **Transit:** loopback and signed jekt routes as today. Between two people's machines on the LAN, messages are
  **encrypted as well as signed**, with keys from the pairing (a signature alone is not enough for people's private
  messages; the key agreement is part of the pairing design, section 3.4.2); a cloud conversation rides TLS. **At rest:** the local store
  has the protection of the AgentMux data dir (user-only file mode; the same as the mailbox bodies today); attachments
  likewise. **End-to-end encryption is not in v1** (key distribution between machines and between accounts, and
  recovery, are a design of their own); the pane never claims otherwise, and a conversation held by the cloud says so.
- **Invites and members:** the owner of a channel and any member of a group may add people; only a person may add an
  agent, and only an agent the adder can address (their own, or one in the same workspace they may message); an agent
  never adds a principal. A removed member's instance stops receiving at once; history already received is not recalled
  (said in the remove panel).
- **Blocking and muting:** a person can mute any conversation and block a person or agent (their direct messages and
  channel posts are collapsed; they are not refused, so the sender is not told); a block is local to the blocker. Channel owners can remove a member or a
  message; a removal leaves a tombstone naming who removed it.
- **No credentials in messages:** the repository channel's guard (`is_sensitive_message`) refuses a post with a token,
  password or similar; the composer shows why and points to the Vault. Attachments are not scanned in v1 (stated).
- **Content from another party renders inert:** images carry no script (no SVG script) and fetch nothing remote; a link,
  or an `https` image, needs a click, as in the agent pane; a file is never opened automatically.
- **Abuse:** per-sender rate limits, a message size cap (8 kB text), a cap on members of a conversation (200 in v1),
  an attachment size cap as for jekt files.
- A private design of the cloud half (relay behaviour, key and account handling, gaps) is not in this document.

### 4.5 Presence and typing

Presence reuses the agent state the Swarm already shows for agents, and an idle timer for a person's own instance
(away after 10 minutes without input), shared only with members of the same conversation. Typing is sent to the home as
a short-lived hint (not stored) at most once every three seconds.

### 4.6 Notifications

An unread count per conversation and a total on the rail, the pane tab and the status bar. A mention or a direct
message raises a toast (once, never for a muted conversation or the one in view and focused). Agents' system traffic
raises none.

### 4.7 Mobile and AgentMux Web (question 6)

**AgentMux Web and the local web UI: yes, in v1, for free.** The pane is frontend code on the same host layer the web
app and the headless package already use; it works wherever srv's RPC and the chat store are reachable. **Mobile: not
in v1.** It needs the cloud conversations of v1.5 and its own notification path; a later task.

### 4.8 Name and structure (question 4)

**The pane is People; Chat is its Conversations section and the name of the action and the agent tool.** (The operator
chose this structure on 2026-12-07 over a pane named Chat: Swarm is your agents, People is your humans.) The view id is
`people`. Its rail has sections:

- **People**: the persons, their presence, trust state and what is shared each way (the several-people-on-one-LAN work).
  Clicking a person opens the person page: the direct message, the trust state, the shared items with revoke, and which
  agents they may message.
- **Conversations**: channels, direct messages and groups, the subject of this spec ("Channels", "Messages", "Groups").
- **Messengers**: bridges to third-party messaging (section 8), after beta.
- Room for later person-related sections.

"Chat" stays the verb: the command palette's "Chat" and "New message" open People at Conversations. The agent tool is
`Chat`, and the RPC commands stay `chat.*` and the event `chat:changed`. Alternatives considered for the Conversations
section: Social (implies a feed), Talk, Rooms.

## 5. Cost and the beta date (question 7)

I do not have the beta date; the table gives each PR's size and its order so it can be placed. Sizes: S = under a day for
one agent, M = one to two days, L = three or more.

| # | PR | Size | Needs |
| --- | --- | --- | --- |
| 1 | `chat.db` store, conversation and message model, srv RPC (post, read, members), unit tests | L | |
| 2 | The pane: rail, timeline, composer, unread, narrow layout, "open in new pane"; no confirm modals | L | 1 |
| 3 | Direct and group messages, invites, leave, remove, block, mute (panel confirms) | M | 1, 2 |
| 4 | Agents: `Chat` MCP tool, jekt bridge with the marker and the user exception, mentions, loop guard, rate limits | L | 1 |
| 5 | Mentions completion, replies, edit, delete, reactions | M | 2 |
| 6 | Presence, typing, notifications (toast, badges, status bar) | M | 2 |
| 7 | Attachments (jekt file path), image inline | M | 2 |
| 8 | Search in a conversation | S | 1, 2 |
| 9 | Repository channels and the System feed bridged read and post | S | 1, 2 |
| 9b | Drones as channel members: post run status and results, start a saved run by a person's mention | S | 1, 4 |
| 10 | The tiers: home instance and mirrors, nearest-tier delivery, held and sending states, cursor catch-up; host and LAN (LAN needs #2848's pairing, person ids and encryption keys) | L | 1, 4, #2848 |
| 11 | Look checks and polish on macOS and Linux; docs page | S | all |
| 12 | v1.5: the cloud tier, teammates on other accounts (with the cloud side) | L, not in this repo alone | 10 |
| 13 | v1.1: the stand-in (mode 2 of section 3.6), with its token measurement | L | 4 |

**Recommended v1 cut that fits before beta: PRs 1 to 9, 9b and 11** (a complete single-computer Chat with agents, direct
and group messages, notifications, attachments, search and the repository channels), then 10 (host and LAN tiers) if time allows; 12 and mobile after beta. PRs 2 to 9 can run in parallel once 1 is in; 1 and 4 are the
critical path, and 4 needs AgentY's review of section 4.3 first.

## 6. Tests

- Store and RPC: ordering, cursors, unread counts, the member rules (who may add whom, agents only by a person), edit and
  delete tombstones, retention, FTS search, caps and rate limits, the credential guard.
- Trust: a chat jekt never has `TIER` above `info` or any `ESCALATE`; a marker-like body line is quoted; the local
  person's direct message to one agent is the only user-marked chat message (a channel post, a group message and a
  mention are not); an agent's post never wakes another agent.
- The user marker: an agent's `Chat post` or `Message send` to a chat target never yields it; a peer's or a relayed message
  never does either; the command that sends it is in neither `OPEN` nor `OWN_PANE`; on a headless host only the locally
  signed-in session sends it; a `[USER:` or `VIA=chat` line inside a body is rewritten.
- Reach: another person cannot start a direct message with my agent; they reach it only in a conversation I put it in.
- Tiers: with the cloud down a LAN and a host conversation work and a cloud-only member is held; with the LAN down a
  host conversation works and a LAN-only member is held; with the home down members queue as "sending" and a member can
  propose a new home; a revoked pairing stops delivery both ways; a direct message works with only one tier connecting the two
  people; a message is never shown delivered before a tier took it.
- Content: an image from another party carries no script and fetches nothing remote; an `https` image and a link need a
  click; a file is not opened by itself.
- Loop guard: agent mentions agent delivers nothing; agent mentions person delivers once.
- Members while working: a busy agent gets one digest per burst, not a turn per message; a drone's post is marked as a drone's;
  `@drone run` by a person records the run as that person and goes through the drone's own approval gates; by an agent it
  starts nothing; (v1.1) a stand-in's post is marked, it runs no tool that changes anything, it cannot approve or act as the
  user, and it loses a permission the main session loses.
- Pane (vitest, jsdom): rail and unread, composer keys and drafts, narrow layout switches screens, "open in new pane"
  keeps each pane's own conversation across a restore, confirm panels render in the element (no modal), reduced motion.
- Bridge: a repository channel post from Chat appears in `ReadChannel`, and the reverse, from one table.
- Look checks (visual): macOS and Linux, by the platform testers, on the build, in a light and a
  dark theme, at 1x and a zoomed pane: the rail, the timeline's grouping, the composer with a long draft, mention
  completion, an image attachment, the narrow layout and an unread divider. Windows by the author on the dev build.

## 7. Open questions for the operator

1. **v1 reach.** Is a Chat on the host and LAN tiers (PRs 1 to 10, with the LAN part waiting for #2848) enough for beta,
   with the cloud tier (PR 12) after? It is the recommendation: it needs no cloud work. Teammates on other networks wait
   for the cloud tier.
2. **Who may be a teammate**, when the cloud half comes: only people invited to AgentMux Cloud, or anyone with a link?
   Recommended: invited people only.
3. **End-to-end encryption** in a later version, or never for cloud conversations? Recommended: decide with the
   cloud half; not in v1.
4. **Agents in channels by default.** Recommended: an agent in a channel reads only what addresses it. A person may
   instead make a channel "visible to this agent" (it receives a digest of every message); that costs tokens, so it is
   per agent and off by default.
5. **Threads in v1?** Recommended: quote-replies in v1, full threads in v1.1.

## 8. Not in this spec

Bridges to Discord, Slack, Teams or Telegram (a later channel kind that uses the existing messaging-bridge shape); voice
and video; guest accounts; a public directory; mobile. The private design of the cloud half.

Agent: Jory@narko
