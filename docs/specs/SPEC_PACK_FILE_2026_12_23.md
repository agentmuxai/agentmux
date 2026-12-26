# The pack file: read, check, sign and install

**Status:** active — checking, signing, and installing a pack of widgets from a folder ship in the change that adds this file, on the widget packages of #8944 and #8949. Not built: installing a pack's skills and Factory plan, and fetching a pack.

## 1. What a pack is

A folder that carries widgets, skills and a Factory plan together, so that they can be approved and installed as one thing:

```
my-pack/
  pack.yaml                  the manifest (§2)
  pack.sig                   the publisher's signature (§4)
  README.md, LICENSE         optional
  widgets/<publisher.name>/  whole widget packages
  skills/<name>/SKILL.md     skills, with any files they need
  factory.json               a Factory plan
```

## 2. `pack.yaml`

```yaml
manifestVersion: 1
id: acme.starter             # publisher.name, the rule widget ids follow
version: 1.0.0
name: Starter                # up to 60 characters
summary: One line.           # up to 300 characters
icon: rocket                 # optional: a Font Awesome name, never a file
minAgentMux: "0.61.0"        # optional
widgets:                     # optional
  - widgets/acme.panel
skills:                      # optional
  - skills/triage
factory: factory.json        # optional
```

A pack carries at least one of `widgets`, `skills` and `factory`. `x-agentmux` is kept for later versions and ignored.

- **Widgets** follow today's widget rules, are sandboxed, and are the pack's own publisher's. A widget may have the pack's own id.
- **Skills** are folders named with lowercase letters, digits and `-`. `SKILL.md` names the skill as its folder and describes it.
- **The plan** is a Factory plan (`schemaVersion` `0.1`) and passes the check Factory applies.

The YAML is one document of mappings, lists and text. A key set twice, an anchor, an alias, a tag or a second document is refused.

## 3. What is refused

Each refusal names the file or field and has a fixed code. `crates/srv-core/testdata/pack/vectors.json` holds one small pack for each, and `testdata/pack/good` a pack that passes, so that another implementation can be held to the same rules.

| Code | Why |
|---|---|
| `no-manifest`, `manifest-too-large` | No `pack.yaml`, or one over 64 KB |
| `yaml` | Not the YAML of §2 |
| `newer-format`, `needs-newer-app` | A later `manifestVersion`, or `minAgentMux` above this build. Both are read before anything else |
| `unknown-field`, `bad-field` | A field this build does not read, in the manifest or the plan; a field that does not fit |
| `path-escapes` | A listed path that would leave the folder |
| `missing`, `unlisted`, `empty-pack` | A listed item that is not there; a file nothing lists; nothing carried |
| `link`, `not-a-file` | A link, or something that is neither a file nor a folder |
| `bad-name`, `case-clash` | A name some computer cannot hold, or a path over 180 characters; two names that differ only in case |
| `too-large`, `too-many-files` | Over 100 MB or 5,000 files; a widget keeps its own limits |
| `litter` | A system's own file handed to the checker (the folder reader leaves these out) |
| `bad-widget`, `bad-skill`, `bad-plan` | An item that does not pass its own rules |
| `bad-signature` | A signature that does not match the files, or a widget signed by another key than the pack |

Sizes and counts are of what is read. `.DS_Store`, `._*` and `__MACOSX` are left out of the pack and reported as left out.

## 4. Hash and signature

The content hash is the widget package's: each file's SHA-256, then SHA-256 over `path \0 filehash \n` in path order, every file except `pack.sig`. `pack.sig` has the shape of `widget.sig`; its Ed25519 signature is over `agentmux-pack-sig-v1\0<id>\0<version>\0<content-hash>`.

Each file is read once. The bytes that are hashed are the bytes that are checked.

A publisher is one key, for widgets and packs alike. The checker says whether a signature is from the key already kept for the publisher, a new one, another one, or absent. It keeps nothing.

## 5. Checking and signing

```
agentmux-srv pack check <folder>
agentmux-srv pack sign <folder> --key <key-file>
```

`check` says what the pack holds, its hash and who signed it, and lists every file of a skill that is not Markdown; or it says what is wrong. `sign` takes the key file `agentmux-widget keygen` writes and signs only a pack that passes. Both work on the folder alone.

## 6. Installing, updating and removing

A pack is installed from a folder on the person's computer. The person, or an agent running on it, asks; only the person answers, in the app window. A container agent cannot ask.

Asking checks the folder and keeps a copy of the checked files waiting. Nothing is put in place until the person answers, and what is installed is that copy. The question says who signed the pack, each widget and its permissions, what is new or dropped since the installed version, which widgets installed by hand move into the pack, and which leave it. An older version is called a downgrade. A question nobody answers goes after a day.

An answer counts only for the question it was given to. When the installed version, or a widget the pack would take over, changed since the question was made, the answer is refused and the question is asked again.

- A pack with skills or a Factory plan is refused for now, whole.
- A pack that was signed and now comes signed by another key, or unsigned, is not an update and is refused. An unsigned pack that starts to be signed is an update.
- A widget installed by hand moves into a pack of its publisher and keeps its data, unless another maker signed it, in which case the pack is refused. A new version of it still waiting for the person is dropped.
- A widget belongs to one pack. It changes and goes only with its pack.
- Under the name `agentmux` no signature says who made a pack, and no key is kept for that name.

An update that stops part way, for any reason, leaves the old version or the new one, never a mix. One earlier version is kept, and going back to it keeps the data; the older version may not understand what the newer one saved. It is brought back only if its files are still the ones that were installed.

Removing a pack removes its widgets. What they saved is kept for a later pack signed by the same key, unless the person chooses to delete it. For an unsigned pack it is deleted. Data kept for one maker is never given to a widget of another: nothing of it moves until the person approves something at that widget's id, and then, if that is another maker's, it is set aside under the first maker's name.

A removal that stops part way is finished or taken back whole: nothing is deleted for a removal that did not happen. If a stopped change can't be read, what it had moved is kept in the packs folder, the person is told, and packs keep working.

## 7. Not yet

Installing a pack's skills and Factory plan; fetching a pack.
