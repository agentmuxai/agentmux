# Spec: Vault sync with the person's consent: LAN Vaults appear at once, a cloud sync stage, a change history

**Status:** active — approved 2026-12-15 (LAN first; the cloud stage waits) — task #48347 (spec), built in task #17015. Author: Agent2-6. 2026-11-21; refreshed 2026-12-15 against origin/main `17cc1638c5`: section 10 now says what exists on main and splits the LAN build into slices, and the cloud stage waits (its client seams are kept, section 10.3).
**Amends** `docs/specs/SPEC_VAULT_SHARED_ACROSS_MACHINES_LAN_AND_CLOUD_2026_11_01.md` ("the Vault spec"): its section 8.2 (a machine joins), 7.2 and 7.3 (tiers), 6.7 (Activity) and 10 (approvals). Everything else in it stands. It is the design for the sync layer's S1 (the Vault's membership), S2 (the Vault adapter) and S4 (the Vault pane's views) in `docs/specs/SPEC_USER_DATA_SYNC_LAYER_2026_11_01.md` ("the layer"). The service's side (what it stores, what it can see, how a Vault spreads over its storage) is specified privately and is not repeated here.

## 1. Requirements, restated

1. **Sync happens with the person's consent, never as a side effect.** Two consents exist and are different: the person's own machines sharing a Vault on their network, and a Vault going to AgentMux Cloud.
2. **On the local network** a Vault the person shares appears on their other machines at once, labelled with the name of the machine it came from, and stays current. No per-Vault approval step for that.
3. **For the cloud** the person reaches a stage first. It shows what would go up and what would come down, and offers two choices: sync once, or keep in sync. Turning it off is always possible and says what stays in the cloud.
4. **Each Vault has a change history** that says who changed what, on which machine, when, and what kind of change it was, never a value. It is how the person sees and settles a difference between local and cloud.
5. **Never a silent overwrite and never a silent loss.** Where two copies differ, both are kept until the person chooses.
6. **The service can never read a Vault** and no step needs it to (section 7).
7. **Explanations are part of the feature** (section 6): the words shown at each step are specified here, in plain language, with no claim the build cannot prove.

## 2. Consent on the local network

### 2.1 What makes a machine "the person's"

A machine's Vaults appear on this one at once only when this machine already treats it as the person's own, by either proof:
- **The same account:** both are signed in to the same AgentMux account, and this machine has pinned the other's instance key (the existing LAN pin, checked against the account's key directory), or
- **A pairing as their own machine:** the person paired the two machines (by the LAN pairing code, or by hand) and approved it once on a machine they hold. This is the case for a person with no account, where a first-seen pin alone proves nothing: a machine that merely joined the network would be pinned on first sight. It is the pairing the LAN already has; the Vault adds no second one.

The proof is per pair of machines, made once, not per Vault. **A machine that is only on the same network sees nothing, and is not told a Vault exists.** A machine proven only by the account (not paired) is told a Vault exists, but is given no key until one person says yes on a machine that holds the Vault (a machine that is proven by neither is not queued for a yes at all; it is answered as a stranger is): the pane there shows "<machine> asks to join <Vault>" with **Allow** and **Not now**, and the join is signed only after Allow. A paired machine goes ahead. Every member's history shows a line "machine X joined <Vault>" for a machine that joined after it first looked. (The Kanban is not asked: its automatic join stays as it was.)

### 2.2 What the person chooses, per Vault

A Vault has a tier (the Vault spec's section 7): **This machine**, **LAN** or **Cloud**. A Vault on **This machine** is never offered to another machine. Choosing LAN for a Vault is the person's act, in the Vault pane ("Share with my other machines on this network"), and it needs no further approval per machine. The Vaults a person already has stay on This machine until they choose; an update changes no Vault's tier. An agent can ask for the change (a request card) and never make it: sharing a Vault with another machine shows every value in it to that machine, which is the person's to decide, as a reveal is. Vault sharing as a whole is off on a computer until the person turns it on (the setting `network:vault_sync`, which only the person changes): while it is off no Vault gets a collection or a key, none is offered or taken, the sync operations answer nothing about a Vault's collection, and the Vault pane has no sharing switch.

### 2.3 What appears, and how it is labelled

On a machine the person owns, a Vault shared on the network appears in the Vault pane as a Vault of its own with the originating machine's name: **Work (from maple-laptop)**. When two Vaults share a name (each machine has its own "Personal"), the label always carries the machine, on both: **Personal (this machine)** and **Personal (from maple-laptop)**; they are different Vaults and are never merged on their own. The person can **Move entries** between them (the Vault spec's 5.4) or **Merge**, which moves the entries and removes the empty one, and says which identical entries became one.

The arrived Vault is a replica of the same Vault, not a view: this machine becomes a member, holds a copy sealed with its own machine key, and changes made here travel back. **Recommended:** it is editable here. The alternative, use-only until the person says "Make editable here", leaves a second-class copy that cannot be fixed from the machine in front of the person.

### 2.4 Defaults on arrival

- **Agents on this machine cannot use it** until the person allows them (the Vault spec's per-Vault agents setting, which is per machine and not synced; a replica starts at "None"). A card in the pane says so: "Work arrived from maple-laptop. Agents here cannot use it until you allow them." This holds for container agents too. An agent's approval or grant on one machine is never a grant on another; the grants that sync are the person's "Always on this site" for an entry (the Vault spec's 6.6), which name a site, not an agent.
- **The person can stop receiving it here** (**Stop syncing on this machine**): this machine deletes its copy and records that it declined, so the Vault does not appear again by itself. An entry that no other machine is known to have (made or changed here and not yet received by any, or holding a value a conflict kept) is not deleted: it stays, in the Vault, which is no longer shared. The Vault stays where it is on the others, which still list this machine as a member until the person removes it there (2.5). On the machine that turned LAN on, the same choice keeps the Vault and its entries and stops offering it.

### 2.5 What still needs the person

- The proof of 2.1 for a new machine, once per pair, when there is no shared account.
- Choosing LAN for a Vault (2.2) and, for a Cloud Vault, a machine that joins through the cloud (section 3.1), which compares a short code.
- Removing a machine from a Vault: **Remove**, beside the machine in the list the Vault's own form shows, on any machine that is in the Vault and never on itself (that is Stop syncing, which does not cut the machine off from the others). The question says what the machine keeps. The Vault then moves to a new key that the machine is never given, what it sends is refused, and the entries it could read are listed so the person can change the ones that matter. And letting the person's own retirement of an install proceed (the Vault spec's 8.4: unchanged).
- Nothing else: no approval per arriving Vault, and none per change.

## 3. Consent for the cloud: the stage

### 3.1 States

A Vault's cloud state is one of: **Off** (the default; nothing is sent, nothing is read), **Review** (the stage is open and nothing has been applied), **Synced once** (a one-off exchange was done on a date, and the two sides may now differ), **Keeping in sync**, **Paused** (by the person), and **Needs you** (a conflict, a refusal or an error the person can act on). Nothing leaves the machine in Off or Review.

A machine that is not yet a member of a Vault that already exists in the cloud joins first: the person checks the short code on a machine they already hold (or enters the recovery key if they made one), and only then can this machine open what it downloads. The service can add no machine by itself; a membership change that a member did not sign is refused by every client.

### 3.2 The stage

Opened from the Vault pane ("Sync to AgentMux Cloud"), signed in to an account. It reads only the headers of what the cloud holds for this Vault (ids, versions, sizes, times); for a joined machine it opens the records to show labels. It then lists, by label, kind and site, never a value:
- **Going up:** entries here that the cloud lacks or has older.
- **Coming down:** entries the cloud has that this machine lacks or has older.
- **Different on both:** the same entry with different values, shown side by side by time and machine, with **keep both** as the preselected choice.
- **Same:** counted, not listed (identical entries are detected by a keyed fingerprint sealed with the Vault, so no value is compared in the open).
- Removals, in their own list (an entry removed on one side and present on the other).

The choices are **Sync once**, **Keep in sync** (sync once, then continuously in both directions) and **Cancel** (nothing happens). The person can untick a whole direction (do not upload / do not download). **To keep one entry out of the cloud, move it to a Vault that does not sync;** per-entry exclusion is not offered, because a Vault is the unit that shares one key and one history. An agent cannot give this consent; it can ask the person to open the stage.

### 3.3 Staying in sync, and when it does not

While **Keeping in sync** the pane shows one line: "In sync, checked 2 minutes ago", or what is not:
- **Local is ahead by N changes** (not uploaded yet) or **the cloud is ahead by M changes** (not applied here yet), with the reason (offline, paused, service unreachable, signed out, plan lapsed) and **Retry**;
- **Needs you:** K entries are different on both, with **Open conflicts**;
- **Paused**, with **Resume**;
- **Not in sync:** something was refused (and is tried again), or changes that came could not be applied here after a few tries (with how many).
A person can always **Open the stage** again to re-compare. A check for "ahead or behind" reads headers only and sends nothing.

### 3.4 Turning it off

**Stop syncing** is always available, also when the service cannot be reached. It stops at once on this machine and asks one thing: **leave the sealed copy in the cloud** (it stays until removed, and anyone holding a member's key could still open it), or **delete the cloud copy**. A delete is a request to the service: the pane shows "Waiting to delete" until it is confirmed, and says plainly that the deletion is the service's act, which the machine cannot check; what was stored was sealed throughout. Other members keep their copies and are told in the history. The Vault stays on this machine either way.

## 4. The change history

### 4.1 What a row says

One history per Vault, shared by every member (the layer's append-only records, one per machine and sequence: the Vault spec's 6.7, extended). A row has: **who** (the person, or an agent as itself, or the system), **which machine**, **when**, and **what kind**: *added, changed, rotated, removed, moved in/out, used, synced up, synced down, conflict kept both, conflict resolved, machine joined, machine removed, cloud sync turned on/off, stage applied, restored-machine review*. A row names the entry by its id and, for the person's own view, its label (inside the seal). **A row never carries a value, a changed field's old or new content, or an agent's request text.** The rows about machines (*machine joined*, *machine removed*) are shown in a shared Vault's form under its machines: a join with when this machine saw it, a removal with the machine that signed it and no time, since the membership chain carries none. The form also says how this machine stands (*in sync, checked 5 min ago*, *N changes from your other computers are still to come*, or that the others could not be reached, from the last rounds, and nothing when there has been none lately), and when this machine's own writes are held because another machine shows it holds records of this machine that it lacks, how many are missing and which machine shows them, with the way out: remove this machine from the Vault on another machine, after which it can ask to join again. A machine whose writes were held for only as long as the round that took its own records back (it has no key store to keep the mark in, or the peer held them all) says, for an hour after, how many of its own earlier changes it took back and from which machine; a version of one of its own records that the others had let go of is not taken back, and is not counted.

### 4.2 Using it to settle a difference

A *conflict kept both* row has **Keep this** and **Keep that**, which write a *conflict resolved* row. A removal that lost to a later change reads "Removed on A, changed on B: kept". A person looking at "the cloud is ahead" sees which changes, by whom and when, before deciding anything.

### 4.3 Keeping it

Change rows stay while the entry exists and for 90 days after its removal. *Used* rows compact to a count per entry per day after 90 days. The history is part of the Vault's sealed records, so the service sees only that records exist.

## 5. Edge cases

| Case | What happens |
|---|---|
| First sync; both sides hold entries | The stage (3.2). Identical entries are one. The same label with different values is **kept both** and named; nothing is overwritten. |
| Same entry changed on two machines while apart | Conflict: the later version is current, the other is kept as a version that is not pruned, the entry is marked, a history row says which machines (the Vault spec's 6.3). |
| A change racing a rotation | The rotation wins until it ends; the changed record waits as a conflict (the Vault spec's 6.3). |
| Removed on one side, changed on the other | The change wins: the entry stays, and the removal is shown as "Removed on A, changed on B" for the person to settle. A removal never beats a later edit: it removes the versions it had seen and no more, so a change made after the version the removal saw wins over it, on every machine and whichever of the two arrived first. Where a removal does end an entry that still holds a value changed apart from it, a machine that has that value archives the entry instead of deleting it: nothing reads it there, and the person can restore it for 30 days. |
| A removal older than the tombstone horizon (90 days) | A machine whose last round ended longer ago than that looks at every record a member holds before it sends anything, and shows "Only on this computer: keep or delete" for the entries the others had and no longer do; nothing comes back silently. Kept, an entry reaches the others again; deleted, it goes here. One deleted, or moved out of the Vault, in the list instead is no longer asked about: its record ends, and nothing waits for it. Until each is answered it sends nothing of that Vault, gives a member that asks no record (except one that is itself looking), and does not say it is in sync; a member that asks is told so, and says that computer has entries to keep or delete rather than that changes are still to come; Stop syncing keeps those entries. An entry it made and never sent is not asked about. |
| Old values of a changed or removed entry | A version that is no entry's current one stays in a machine's log until every other machine in the Vault has said it holds it, and then it is let go of; a removal's last record goes the same way once it is older than the tombstone horizon. A record the Vault has not taken yet is not let go of. A machine that joins, or is restored, is told what was let go of with the records it takes, and is refused (and the refusal is recorded) if that claims more than it holds or was sent. A machine that is off, or was never removed, therefore keeps old values alive in the other machines' logs until it is back or removed; the pane says so where a machine is removed. |
| A machine offline for weeks | It catches up by version vector. Past the horizon it first does the look above; what the others changed meanwhile is taken as in any round, with both kept where both changed. The stage of 3.2 for such a return comes with the cloud. |
| Clocks disagree | A record whose time is more than 5 minutes ahead is refused, with a history row naming the machine, and the pane says the dates disagree and asks the person to check them. A round that had anything refused is never shown as in sync. A wrong clock cannot win a merge. Once the clock is right the changes go through: the machine that wrote them, told they are ahead and seeing the same by its own clock, writes what they hold again with the time now. Every machine then follows one rule, whatever the time is when it gets them: a record counts for nothing once the machine that wrote it has signed a later one with a lower version, so machines that sync at different times end with the same values. A record that counts for nothing is kept aside, so that machine's sequence stays unbroken; only so many are taken in from a machine whose dates are refused. A machine whose own clock is slow rewrites nothing and takes the records once it is put right. |
| A restore from a backup that brings back old state | A peer holds a higher sequence for that machine than the machine reports. The machine does not push its old records as new: a change to a Vault is always saved in the Vault itself, and only what is written into the sync log waits. It waits when the log holds fewer of the machine's own records than the machine last kept a count of (kept outside the data folder), or when no count is kept yet (the first run, or no such place): then it waits until a round with each of the Vault's members on the network has finished since it started. A machine whose log holds what it kept still waits, after every start, until one round with a member has finished, because a copy of the whole machine brings the count back with the log; a machine with no member reachable keeps saving to the Vault and writes nothing into the log until one is. A Vault with no other machine in it writes at once. The same holds for the board. It holds its writes until it has taken back every record of its own that any peer is known to hold, so it never reuses a sequence its peers hold. A record that arrives for a place the log already holds (the same machine and sequence) with different content is refused and recorded, never taken as a duplicate. It treats itself as rejoining, takes the peers' state, and shows a review of what differs ("this machine looks restored from a backup"). Entries that were removed since the backup are not resurrected. |
| A machine lost or removed | The Vault spec's 8.4: a new key epoch that the machine is never given, the list of entries it could read, an offer to change them. What was written before is not rewritten: the machine already has it. The history shows who removed it (slice c2). It keeps what it had; it receives nothing after, and its pushes are refused. The machine that removed it tells it at once (the membership entries are offered to it, no record is sent), so it reads "removed from this Vault" without having to write first. It is never offered the Vault again; its person presses **Ask to join again** in the Vault's form, which also lifts any Stop syncing mark, and joining again waits for one yes from a person on a machine in the Vault, even when it is still proven to be theirs. What the machine wrote that the remover held when it removed it (named in the removal, beside the machines that remain) stays. What it wrote after, and before it learned of the removal, is kept by the others as records that change nothing; after it is let in it writes those entries again at the new key epoch, on top of the version the others hold, as edits judged like any other (a conflict is flagged only if another machine changed the same entry). Where the removal itself loses its place to a change made apart, what was written in between is never sealed under a key that a machine it took out holds or is given while it is a member: the machine that wrote it keeps it, sends it to nobody and says so, and seals and sends it once that machine is removed again (at once where the machine that signed the removal is the one that wrote it). Every change a machine makes once it knows the removal did not stand waits the same way until then, whether or not it wrote anything in between. Where the machine that signed that removal is itself no longer a member, so nobody signs it again, the pane offers two choices: remove the machine, or keep it and share what waited. Keeping it is the person's own act, never an agent's, and is a line in the Vault's history. Each computer that waits asks its own person; a removal made on any of them holds for all. A machine that only the losing change let in holds the key that stands but is no member: where it was also removed there, what is written waits until the machine that removed it has added it again and removed it in one change, with no key given to it in between, so it never held the key that change starts and it comes back only with a yes. Where no machine that removed it is left, the pane offers Remove only. Where it was not removed, the machines offer it to the person to allow again; where the machine that let it in is no longer a member, it is not offered and the history says it is not in the Vault. A record it signs at an old epoch beyond that end is never taken as a change, and a removed machine's pushes are refused. A key a member delivers is kept only when that member signed it for this machine and, where this machine holds a record at its epoch, it opens that record. The keys a machine is given when it joins are kept only when the machine that offered the Vault signed each one for it, with the key its id is the hash of: with no signature, or another machine's, the Vault does not arrive. |
| Two Vaults with the same name | Labelled with the machine always (2.3). Replicas are editable here (recommended); **Merge** is the person's. |
| An agent's grant on one machine | Does not exist on another unless the person makes it there. A replica starts with agent access None (2.4). |
| Cloud: signed out | Local Vaults are untouched; sync shows "Paused: signed out". On sign-in to the same account it resumes without a review when the difference is only one side being ahead, and opens the stage when both changed. |
| Cloud: a different account | A Vault is bound to the account it was synced with. Signing in to another account does not upload it; syncing it there is a new sync with its own stage, and the first account's copy stays under that account. |
| Cloud: a plan that lapsed | The service refuses new writes; the pane says so and how long the service says it keeps the copy; nothing local is removed. |
| Cloud: a half-written copy (a Vault spread over several stored parts) | The client reads a set only when its manifest matches every part and otherwise retries; it never applies or overwrites from a partial read, and shows "The cloud copy is being updated". |
| Cloud: a Vault outgrows one part | Invisible to the person. The record format carries a chunk list so the store can pack records into parts of about 60 KB (section 7). |
| Cloud: the service unreachable for days | Local use is unaffected. The pane shows the last sync time and the number of changes waiting; at reconnect it catches up, or opens the review past the horizon. |
| Cloud: a recovery key on or off | On: the Vault's key is also sealed to the 24 words the person was shown once. Off: if every machine is lost the Vault is gone, and the stage says so before it is turned on. |
| Backed-by and Mirrored entries | A Backed-by entry syncs its reference, never a value, and reads on each machine with that machine's own identity; where it cannot, the pane says "Not readable on this machine". Mirrored is for our own fleet and is not offered in a Vault that syncs to the cloud; its setting is per machine and never syncs. |
| Container agents | Take no part in sync and are never members; they use entries through their host, with the replica's agent access None until the person allows them. |

## 6. What the person is told

Plain words, shown at the step, not in a help page. No "zero knowledge" or "military grade". Each is a requirement on the text; wording can be improved with the UI kit seat, the facts may not change.

- **The sync stage (opening it):** "Nothing has left this computer. This shows what would go up and what would come down. Values are never shown here. Choose Sync once, or Keep in sync, or Cancel."
- **Turning sync on (cloud):** "Your Vault is locked on this computer before it is stored. AgentMux stores the locked copy and cannot open it, and cannot add another computer to it. AgentMux can see that you have a Vault, how large it is, when it changed and which account it belongs to. It cannot see what is in it, its names or its notes."
- **The recovery key:** "These 24 words can open your Vault if you lose every computer that has it. Write them down and keep them somewhere safe. AgentMux cannot recover your Vault for you: if you lose every computer and these words, the Vault is gone. [Make a recovery key] [Continue without one]"
- **Adding a computer to a cloud Vault:** "Check that this code is the same on both screens: 482 913. If it is not, someone is trying to join; choose Cancel. A computer that is not yours gets every value in this Vault."
- **A hosted workspace or AgentMux Web:** "This Vault cannot be opened here. Opening it would put its key in memory on a computer that is not yours. Use one of your own computers, or ask the owner of this workspace to run it on yours." (The default is refused; see section 7.)
- **A Vault arrived from another computer:** "Work arrived from maple-laptop. Agents on this computer cannot use it until you allow them. [Allow agents] [Stop syncing on this computer]"
- **Stopping sync on this computer:** "This computer deletes its copy of Work and its keys, and does not take it again. An entry that no other computer is known to have stays here, in Work. Your other computers still list this one until you remove it there; removing it there is what cuts it off. [Stop syncing] [Cancel]"
- **Turning sync off:** "Syncing stops now. The locked copy stays in AgentMux Cloud until you delete it, and anyone with a key to this Vault could still open it. [Leave it] [Delete the cloud copy] Deleting is a request to AgentMux; this computer cannot check that it was done."

## 7. Requirements that make the guarantee true

The statement "AgentMux cannot read a Vault" holds only because of these, each with a test where a test is possible:

1. **The key that opens a Vault is made on the person's machine and never reaches the service in any form it can use:** no escrow, no server-side unwrap, no support path. The recovery key is the person's only. *Test (service side): everything the service stores for a Vault, held together, cannot open one record.*
2. **A machine gets a Vault's key only from an existing machine of the person**, after the person checks it: the account and the pin for the local network, a short code on both screens for a machine joined through the cloud, or the recovery key. The service cannot add a machine; every client refuses a membership change that no member signed. *Test (client): an unsigned membership change is refused.*
3. **Labels, kinds, notes and the change history are sealed.** The service sees sizes, times, counts, record and Vault ids, the epoch and the account, and nothing else. The list is stated exactly in the service's own disclosure table, which this spec does not copy.
4. **No readable copy of a user's Vault is kept anywhere AgentMux can open it**, ever.
5. **A Vault is not opened on AgentMux's machines.** In a hosted workspace and in AgentMux Web the default is refused with what the person can do instead (section 6); a key held in memory on our side would end the guarantee.
6. **The storage's own protections are a second layer, not the guarantee.** The guarantee is item 1.
7. **On a computer, a shared Vault's collection key is never kept in the clear:** it is sealed under that computer's own Vault key (the one in the OS keychain) before it is written, so the database file, its write-ahead log and its free pages hold no key that opens the sync log's records. Until this run has read the Vault key a Vault's collection is not served, and a machine that asks is told to come back later, never that it is not a member. A database an earlier build wrote is sealed once, and the clear bytes are overwritten and the file rewritten. *Test: a database file is scanned, with its log and shared-memory files, for a known key before and after.*
8. **Every consent is the person's:** the stage's choice and turning on LAN sharing cannot be given by an agent, which can only ask. Every action is recorded as the one that did it. A refusal says what the caller can do instead.

## 8. What this needs from the others

- **The layer's owner:** `join_policy` `auto_proven` for a Vault on the LAN tier, with the proof of 2.1 (the account, or a pairing) replacing the per-Vault approval, and `approve` with the compared code for a machine that joins through the cloud; the change log's records carry an actor and a kind in the sealed part, so the history (section 4) is a read of it; a **declined** mark per Vault per machine; a rewound-origin check on the round's `hello` (the restore case); the chunk list for a cloud Vault, parts of at most 48 KiB so that every stored part fits about 60 KB, when the cloud stage is built. Settle the membership model with the Vault's author before S1's join PR.
- **The service (its owner):** what it keeps to answer the stage's header read and the history's presence, a manifest so a set of parts is read whole, retention and a deletion request with a confirmation. Never a readable field.
- **The UI kit seat:** the labelled list, the stage, the state line and the history view (S4); the copy in section 6.

## 9. Tests

- A machine that is only on the network, with no pin and no proof, receives no Vault, no name and no count.
- A Vault on This machine is never offered; one on LAN appears on a proven machine without a prompt, labelled with the host; an update changes no Vault's tier.
- An arrived Vault has agent access None and a declined Vault does not reappear.
- With the stage open or in Off, a network spy sees no request carrying a record; a stage lists labels and no value; Cancel changes nothing.
- First sync with the same label and two values keeps both and names both machines; a removal against a later change keeps the entry; a restore from a backup resurrects nothing.
- No history row, log line or message contains a value (a scan over a fixture with known secrets).
- A removed machine's pushes are refused and its row reads "removed"; a half-written set is never applied.
- The service-side and client-side tests of section 7.
- Two in-process installs (slices b1 and b2): turning LAN on for a Vault on one makes it appear on the other with agent access None; an entry added, changed, rotated and removed on one reaches the other with the same result, whatever the order the rounds run in; a machine pinned only by age, with no proof, is given no key and no record for any kind of collection, a Vault included.
- One run on two real machines (slice d), as in 10.2.

## 10. What exists on main, and the build plan

### 10.1 What exists (checked on origin/main `17cc1638c5`, 2026-12-15)

- **The layer's core** (`backend/user_sync`): records with signed headers, the hybrid clock, the append-only log, sealing, the members' chain and its policies, the `hello`, `pull`, `push`, `members`, `join` and `keys` ops, and one sync round between two stores. The Kanban adapter is the one working kind.
- **The LAN loop** (`server/remote_ops/sync_loop.rs`): installed at startup, every 15 seconds it runs a round with each peer it can see for each collection this machine is a member of, gated only by the existing network remote-ops setting. Its `wake()` has no caller yet.
- **The Vault's side** (`backend/vault/sync_*`): the adapter that decides a merge (`VaultAdapter`), the capture of the Vault's rows into sealed records, the taker that applies a record from another machine, the records for grants, links and activity, and the tables they need. Tests drive them against two in-memory stores.
- **What does not exist:**
  1. Nothing in production creates or joins a Vault's collection: no Vault has a sharing tier, and the layer's automatic join accepts only the Kanban kind (`AUTO_JOIN_KINDS`).
  2. The proof a machine gives today is a pin held for ten minutes. That is weaker than 2.1 (the account, or a one-time check) and is not accepted for a Vault.
  3. `sync_capture::capture` and the taker have no caller outside tests, so no real Vault write is captured and no record from another machine is applied; the loop's adapter lookup knows only the Kanban kind, and the Vault's adapter needs the store and the rotation state, which a lookup by kind alone cannot give it.
  4. The loop is never woken by a Vault write.
  5. The Vault pane has no surface for a Vault from another machine: no labelled list, no arrival card, no sharing switch, no history view.
  6. No test runs two real installs against each other.

### 10.2 The build, LAN only, in slices

Each slice is one or two PRs with its own tests (section 9) and a changeset. Slices a to c are checked by tests on CI; d is the first run on two real machines. No cargo runs on a person's own machine.

- **a. Membership and proof (the layer's S1), one PR.**
  - a1: a collection joins automatically only with the proof of 2.1: the same account (the LAN pin checked against the account's key directory) or a pairing as their own machine. This replaces the check on a pin's age for **every** kind, the Kanban's included: a pin's age alone is never enough for any collection. The Vault kind is then added to the automatic join. A **declined** mark per Vault per machine, so a Vault does not reappear after **Stop syncing on this machine**. A rewound-origin check on the round's `hello` (the restore case of section 5): a machine whose peer holds more of its own records than it does is flagged as restored.
- **b. Wiring on real writes.**
  - b1: a Vault's sharing tier and state (This machine or LAN), the creation of its collection with its key when the person turns LAN on, the join on the other machine through the existing ops, and an adapter lookup that can build the Vault's adapter from the store (the lookup takes the context, not only the kind). The Vault lives in the identity store, not the shared store the Kanban uses, and its merge reads the sync log over the Vault's own connection, so the layer's ops and loop serve each collection from the store that holds it. A machine proven to be the person's own asks the others which Vaults they offer (a new op, `sync.offers`, answered only to such a machine), joins the ones it takes, and makes each as a Vault of its own with agent access None. A shared Vault's collection has an id of its own, made at random when LAN is turned on, apart from the Vault's id: Personal has the same id on every machine, and each machine's Personal is a collection of its own, shown on another machine as "Personal (from <machine>)". A machine asks a proven peer what it offers when the peer appears, when the peer says it has something, and every five minutes; the question changes nothing and leaves no audit row, where the joins, membership changes and record pushes are audited. The Vault's own rows, grants, links and activity records travel. Tested with two in-process installs, so CI runs a full exchange.
  - b2: capture and take on the real paths: a change to a shared Vault's entries, grants, links or activity wakes the loop, and a pass over each shared Vault this machine takes part in writes what changed into the log before the rounds run, so they carry it; what a round brings into the log is taken into the Vault by the same pass, in the order it arrived, with what the layer decided about each record (a later version, a change made apart that is kept beside the other, or a delete); a record the Vault cannot take yet (a key that arrives late, a delete that waits a round) is taken again at the first pass after a later round, so a delete waits one round. A change made here is written into the log before a record that arrived is put over the entry, and a record that was taken is not written back as a change made here. A removal, a move and a rotation that waits for the person are handled by the same take and capture. Each machine's own keystore keeps holding the Vault key.
- **c. The Vault pane.**
  - c1 (in two parts: the host operations and what the pane reads, then the pane): the labelled list (2.3), the per-Vault switch **Share with my other machines on this network** (2.2), the arrival card with agent access **None** (2.4), **Stop syncing on this machine**, and the state line for a replica (in sync, behind by N changes, a machine unreachable).
  - c2a: the conflict rows with **Keep this** and **Keep that** (section 4.2). An entry a conflict kept a value for says so, and its earlier values list the kept value first with why it was kept. **Keep that** puts the kept value back and keeps the current one for 7 days; **Keep this** keeps the entry as it is and lets the kept value go, after a question in the row. Both write a *conflict resolved* row. A value kept for a delete holds nothing to put back, so it has **Keep this** only.
  - c2b: the history view (a Vault's machines joined and removed, from the member list and the membership chain), the replica state line (in sync, behind by N changes, unreachable, or held until its own records are back, with the recovery action that asks the person first), and the sharing row's info balloon anchored to its mark.
  Both change how the pane looks, so each gets the macOS and Linux look check before it merges.
- **f7. Remove this machine** (before the setting may be turned on for people): the list of machines in a shared Vault's form, **Remove** for another machine with its question, the removal signed on this machine and the new key epoch, what the others take of it in their next round, the line a removed machine reads, and the sentence in the Stop questions that stopping does not cut the machine off. Changes how the pane looks, so it gets the macOS and Linux look check.
- **d. A real two-machine run.** One scripted checklist, run once on two test machines that are not a person's own: turn LAN on for a Vault on A; it appears on B labelled with A's name within a minute with agents None; an edit on each side while apart, then reconnect (both kept, named); a removal against an edit; **Stop syncing on this machine** on B; a restore case. It records which step passed or failed with the log lines. Time-capped at 30 minutes; nothing sensitive in the Vaults used.

### 10.3 Seams kept for the cloud stage

The cloud stage (section 3) is not built now. The build keeps what it needs: a record's sealed body is opaque bytes to the layer, so a chunk list (parts of at most 48 KiB, so a Vault spreads over several stored parts) can be added to the envelope without changing the layer; each record's header is signed by its origin and readable without opening the record; and the Vault's tier is a field that can say Cloud later. No cloud code is written, and nothing in a LAN build sends anything to AgentMux Cloud.

## 11. Decisions for the approver

1. **An arrived Vault is an editable replica** (recommended) rather than use-only until promoted.
2. **A replica starts with agent access None** on the receiving machine (recommended), rather than the Vault's own setting travelling with it.
3. **Machines with no account are proven by a one-time code per pair** (recommended); the alternative, a first-seen pin, would hand a Vault to any machine that joins the network first.
4. **The stage offers an untick per direction, not per entry** (recommended); a Vault that does not sync is how an entry stays out.
5. **A removal never beats a later edit** (recommended); the alternative, last write wins, loses an edit silently.
6. **Mirrored is not offered in a cloud-synced Vault** (recommended).
7. **A Vault is shared on the network only when the person turns it on for that Vault** (recommended; 2.2), and **Stop syncing on this machine** always undoes it for a replica. The alternative, every Vault shared with the person's proven machines at once, would show every value of every existing Vault to another machine without a step the person took, so it is not the default. The person can ask for it once with a single setting, **Share new Vaults on my network too**, which applies to Vaults made after they turn it on.
