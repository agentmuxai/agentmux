# Spec: One LAN pairing that carries a list of what the other computer may do

**Status:** active — part 1 (watching) is in PR #11683; parts 2 to 6 are not started. Approved 2026-12-26 with D1 to D7 as recommended. Written against agentmux `main` at `9b2265aa30`.
**Builds on:** `SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md` (the pairing, "my own" and "another person's", the gate) and `SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md` (watching and driving).

## 0. Summary

A person pairs two computers once. That pairing carries a short list of what the other computer may do **here**. Each computer's person sets their own list, sees it, and can change it later. Nothing on the list needs a second pairing, a pasted link or a second code. Computers signed in to the same account, which never pair, get the same list. An upgrade turns nothing on.

Today messages and remote operations follow from the pairing or the account, while watching agents and seeing processes need a second pairing with a pasted link, each behind its own machine-wide switch. A person with several computers on one account finds that they can run work on each other and cannot watch each other.

## 1. Decisions

| # | Decision | Decided |
|---|---|---|
| D1 | At a new pairing of "my own computer", **Messages**, **Run things here** and **Watch my agents** start ticked; **Drive my agents** and everything else start unticked. | Yes. All are on the pairing screen, so nothing is granted unseen. |
| D2 | For computers already paired or on the account, the upgrade turns nothing on. **One** card lists them all, a row each; **Watch** and **Drive** are unticked. | Yes. A pre-ticked box on a card people dismiss quickly would be close to turning it on by itself. |
| D3 | Computers on the same account need no code for any item: the account proves which computer is asking, and the person at each computer ticks. | Yes. The account already lets these computers run work on each other. |
| D4 | A computer's list is changed only by a person at that computer (its window, or for Headless its page or their terminal). Never from the other computer, never by an agent. | Yes (section 6.1). With several computers this is one visit to each, once. |
| D5 | Another person's computer gets messages with shared agents only, as today. No watching in this version. | Yes. Sharing one agent's pane with another person is a separate feature. |
| D6 | Phones keep their own pairing (scan a code). | Yes. A phone is not an AgentMux install and has no account-or-code identity of the same kind. |
| D7 | "Copy link" between two computers goes away once both are new enough; it stays for one release for older ones. | Yes. |

## 2. The set

"Today" is what the code does at the commit above. "New" is a new pairing of my own computer; "Upgrade" is a computer already paired or on the account.

| What the other computer may do here | Today | In the list | New (own) | Upgrade | Another person's |
|---|---|---|---|---|---|
| **Messages.** Its agents see mine and message them, files included; Chat rooms | pairing or account | yes, always on while paired | on | as today | shared agents only, as today |
| **Run things here.** Start, stop and update agents, add tasks, move an agent, switch or sign in an account, shared memory, logs, health, upgrade, disk, zoom, jobs | on for my own computers unless remote operations are off | yes | on | as today | never |
| **Watch my agents.** Their panes, live, with history and attachments | a machine-wide switch, then a second pairing by pasted link | yes | on | off | never |
| **Drive my agents.** Type to them, answer their questions, stop them | "Can drive", per paired device | yes, needs Watch | off | off; an existing "Can drive" stays | never |
| **Watch my terminals** | a machine-wide switch and a paired device | yes, under More | off | off | never |
| **See this computer's processes** (Tower) | a machine-wide switch and a pairing by pasted link | yes, under More | off | off | never |
| **See my Audit** | a machine-wide switch | yes, under More | off | as today | never |
| Vaults | a machine-wide switch, then each Vault approved on its own | **no** | | | never |

Not in the list, and unchanged: the one-line summaries switch (it is for the whole network, not one computer); AgentMux Away and anything through AgentMux Cloud; phones; SSH connections. There is no file browsing between computers and this spec adds none.

Vaults stay out on purpose: a pairing tick must never be a new way to a secret.

The list is per computer. Which agents a watching computer sees stays as today: all of them except those hidden from paired devices.

## 3. The moment of pairing

The steps of the pairing spec are unchanged up to "my own or another person's". For "my own", each person then sees one screen on their own computer:

```
  What may study-pc do here?

  [x] Message my agents                        (always, while paired)
  [x] Run things here        start and stop agents, add tasks, update AgentMux
  [x] Watch my agents        see their panes, as they are
  [ ] Drive my agents        type to them; an agent running on this computer runs commands here
  > More: terminals, processes, Audit

                                                   [ Done ]
```

Each computer grants what it offers. No screen asks for anything on the other computer. After both press Done, each shows one line: "study-pc lets you: message, run things, watch." For "another person's" there is no list; the screen stays as today.

Closing the panel without Done leaves only Messages.

## 4. Computers already paired, and on the account

There is no pairing moment for these, so **one card** is that moment. It lists every such computer, a row each with its ticks, and has one **Done**:

```
  What may your other computers do here?

                        Message  Run  Watch  Drive  More
  study-pc   paired      [x]     [x]   [ ]    [ ]    >
  attic-pc   account     [x]     [x]   [ ]    [ ]    >
  attic-pc   account     [x]     [x]   [ ]    [ ]    >    same name as another: 3f9a 21c4

                                        [ Not now ]   [ Done ]
```

- Each row starts from what that computer can do here **today**; everything new is unticked. The upgrade turns nothing on, and until **Done** nothing changes.
- The card appears in the network panel, once after the upgrade, and again when a computer that is new to the list appears on the account (with only that row unanswered).
- A row shows a short fingerprint of the computer's install key and, for an account computer, when it was first seen on the account, and it says so when its name equals one already known. A list belongs to an install id and key, never to a name.
- **Devices paired by link before this** are kept as they are, listed below the computers, with their own "Can drive". When one of them is the same computer as a row, a tick in the row replaces the link pairing, which is revoked. The watching computer replaces its own entry for it when the connection by list is made and the certificate is the one the link pinned (never by name or address); an entry that can't be shown to be the same computer stays, and the list's is used first.
- A list ends when its computer is unpaired here, or the account revokes it. One the account merely stops listing (switched off, signed out) keeps its list: its views close and it is refused until it is listed again. A reinstalled computer has a new install key: it is a new computer with an empty list.

## 5. One pairing over both channels

Messages and remote operations use the LAN channel, where each request is signed with the sender's install key. Watching, driving, terminals and processes use the viewer channel: HTTPS with a certificate the viewing computer pins, a per-device token and a per-device key.

The pairing (or the account) already proves each computer's install key. The key used is the one the trust rule accepts (the pairing's, or the account directory's), never a key only seen on the network. It sets up the second channel, with no code and no link:

1. When the person ticks an item that needs the viewer channel, this computer sends the other a signed **offer** over the LAN channel. The signature covers a purpose label of its own, both install ids, the listener's port, its certificate's fingerprint, the items granted, the time, and a counter that only rises. An older or repeated offer is refused, so an old certificate cannot be brought back.
2. The other computer checks the offer against the install key it knows and connects to the listener, accepting only that certificate. Its proof signs a fresh challenge from the listener, the listener's certificate fingerprint and its own device key, so the proof cannot be passed on to another listener. It then receives its token.
3. The listener accepts this only from an install that has such an item ticked. Every later request is checked against the current list, not against what was true when the token was made.

**What is sent.** Only an untick sends a withdrawal (an offer with nothing granted). A computer that is ticked but blocked, or not known to be one of mine now, is sent nothing, and is offered to once that changes. A computer that was away at an untick is not told later: it keeps its entry, is refused, and reads "Access ended by <computer>".

**Changes.** A new port or certificate is taken from a newly signed offer of the same install, and writes an Audit row on the computer that takes it. For these pairings only, this replaces the line of the remote-panes spec (5.1) by which a changed certificate is refused and the pane asks to pair again; pairings made by link keep that line. A changed **install** key is never taken this way. A connect that fails is tried again by the watching computer, with growing waits, while that offer is the newest from the other; it stops when the other says this computer is not ticked, which it says only when it has read its list. Each try, and an open view coming back, tries every address the network has for that computer now, and accepts only the pinned certificate there. The watched computer counts an offer as delivered only once the other has used its pairing, and until then offers again with growing waits. A view that is open goes on by itself with the new address: a refused token alone does not end it. The watching computer asks the other whether it still lets it in, and reads "Access ended by <computer>" only when the answer is no.

**Asked again.** When the person opens an agent of a computer of their own that the watching computer keeps no pairing for (it was forgotten there, or no connection was ever made), it asks that computer for the offer, in a signed message of the same kind. The answer says only what that computer's list says of the asker, and the offer follows, at most once in 10 s. The row then says what stands in the way if no pairing comes of it: not ticked, blocked, or no connection.

**Trust is checked while it is used.** It is checked again at each feed open and while a feed is open. A revoked install, or one that leaves the account, has its views closed. When the account directory cannot be reached, a computer known only through the account keeps an open view, and may open a new one, for at most ten minutes after the last answer that listed it (the time the gate already keeps that answer); after that its views close and say why. A computer also paired by code is not affected.

**A closed agent.** An agent that runs nowhere on the watched computer for 30 s has its views closed there, so a restart or a move within that keeps them; the view says the computer doesn't show that agent any more. While the agent is missing, the view waits and offers no Drive, and a send that finds it gone does the same at once.

**Older versions.** An older computer sends and takes no offer. Each side keeps exactly what it has today, the row says "Update AgentMux on study-pc to watch it", and the pasted-link pairing still works for one release. The granting computer enforces its list, so an older asker gets nothing more than before.

## 6. Where it is changed, and what happens at once

- **Network panel:** a paired or account computer's row opens a panel inside the row with the same list, and **Unpair** (not for account computers, as today). No modal.
- **Settings › Devices:** the same rows, with phones below them.
- **A tick grants that one computer and nobody else.** For paired and account computers the list decides, item by item. Ticking never changes a machine-wide switch: phones and older link pairings keep exactly the state they had. One machine-wide block, off by default, refuses every computer whatever its list says; its switch is in Settings under Paired devices, and each row shows it. A view cut by the block says why on the watching computer and comes back by itself once it is lifted.
- **Unticking** takes effect at once: watching closes its open views ("Access ended by <computer>"), driving refuses the next send and leaves the view, Run refuses the next operation (one already running is not undone).
- **Unpair** removes the list, revokes the viewer token and closes open views, on top of what unpairing does today. Each side also forgets what it kept to watch the other, so nothing is left to reconnect with.
- The host keeps showing who is watching and who is driving, as the remote-panes spec says. Each change is an Audit row.

### 6.1 Who may change a list

Only a person, as the remote-panes spec decided (its section 5.1, "Only a person decides"): an agent, the super agent and a remote request cannot pair, grant or widen, and it stops a forged consent. This spec keeps that guard for every item and adds no new one.

## 7. Headless computers

The list is part of the Headless page's network panel, set by the confirmed browser, as pairing is. A computer nobody sits at is reached as its page is reached today (an SSH tunnel), or with a command in the person's own terminal on it:

```
  agentmux computers                     the computers and what each may do
  agentmux computers allow study-pc watch
  agentmux computers deny study-pc drive
```

`allow` and `deny` are taken only from a person's own run, by the same test that protects the Headless sign-in: from inside an agent's process tree they are refused. Every `allow` also shows a notice in that computer's window or page and writes an Audit row. A computer with no one to answer its card keeps what it has today.

## 8. Words

- "Pair a computer" stays. "Pair a mobile device" means phones and tablets only, and the hints that send a person to it to watch another computer are removed.
- The list is "What <name> may do here"; items are named by what happens: **Message**, **Run things**, **Watch**, **Drive**.
- A row that cannot be watched yet says why in one line: "Its person has not let this computer watch", or "Update AgentMux there".

## 9. Build order

The pairing screen, the card and the row panel were drawn with this spec inside the app's own panel; the build matches those pictures.

1. **Watch, end to end** (the smallest useful slice): the per-computer record of the list, person-only; the Watch and Drive items in the row panel; the signed offer and the viewer pairing without a link; account computers included.
2. The pairing screen and the card for existing and account computers.
3. Run things as a per-computer item, checked on every remote operation.
4. Terminals, processes and Audit items; the old link hints removed.
5. Headless: the page's panel and the command.
6. User docs.

A small step follows part 1 on its own: a link to an agent that runs on a paired computer opens its remote view when Watch is allowed there, and when it isn't, says which computer the agent is on and leads to that computer's row. After the one pairing with Watch ticked, nothing else has to be set up.

Each is its own pull request with a changeset. Parts 1, 3 and 5 are on trust paths and are tried in the running app on two computers before they merge.

## 10. Tests

- **Upgrade:** with pins, pairings, account installs and paired devices from before, no item that was off is on afterwards, for every item in section 2.
- **Who may change a list:** an agent's connection, an agent's process, and a request from another computer are each refused, for every item and every door (window, Headless page, command).
- **One computer only:** with a phone, an older link-paired computer and a second account computer present, ticking each item for one computer changes nothing for those three.
- **Each item, both ways:** ticked allows and unticked refuses at the route that serves it; unticking closes open views and refuses the next request.
- **The offer:** a signature that does not check, another install's key, another purpose, an older or repeated counter, a changed certificate without a new offer, a proof made for another listener, and an install with nothing ticked are each refused, and no token is made. A changed certificate taken from a new offer writes its Audit row.
- **While in use:** revoking, leaving the account and an unreachable directory past ten minutes each close an account computer's views.
- **Relation:** a `paired-person` computer is refused every item but Messages, whatever a stored list says.
- **Older peer:** nothing changes on either side; the row says to update.
- **Unpair and leaving the account:** the list and the token are gone, and a later request is refused.
- **Screens:** component tests for the pairing step, the one card (same-name rows included) and the row panel; look checks on macOS and Linux.

## 11. Out of scope

Computers on different networks (through AgentMux Cloud); watching by another person; new things a computer can do to another; changes to what Vaults share; phones.
