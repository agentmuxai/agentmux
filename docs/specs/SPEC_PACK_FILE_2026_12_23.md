# The pack file: read, check, hash and sign

**Status:** first version. A pack can be checked and signed; nothing installs one yet.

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

## 6. Not yet

Installing, updating and removing a pack; fetching one.
