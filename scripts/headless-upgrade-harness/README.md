# Headless upgrade harness

Checks that an AgentMux Headless install upgrades itself with `agentmux update --yes`
(`docs/specs/SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md`, section 9), on Linux, with a direct start (a container has no
`systemd --user`). Everything runs in a temporary `HOME`; nothing outside it is touched.

```
scripts/headless-upgrade-harness/run.sh real 0.60.57 0.60.58      # the published packages, the real signed manifest
scripts/headless-upgrade-harness/build-test-packages.sh /tmp/pk   # then:
scripts/headless-upgrade-harness/run.sh built /tmp/pk             # test builds against a local release server
```

- **`real <from> <to>`**: the published Headless package of `<from>` is unpacked as an install, started, and upgraded to
  the published release `<to>`. It passes when `update --check` finds `<to>`, `update --yes` ends well, the server answers as `<to>`,
  `current` leads to it, the result says `ok` and the previous version is recorded.
- **`built <folder>`**: `build-test-packages.sh` makes two test-only builds (the `test-release-source` feature, which the release
  gate refuses, so they are never published) of the workspace version V and the next patch W, and a key for the run. The cases:
  a package changed after it was signed is refused; a release signed by another key is refused; a program that will not start is
  refused and V keeps running; a new version whose server never answers is rolled back to V (the helper waits several minutes); the
  upgrade to W passes. A refusal leaves the old version answering, `current` where it was and no half-unpacked folder.

## In CI

`.github/workflows/headless-upgrade-check.yml` runs both on a pull request that changes the harness or the workflow, by hand
(`gh workflow run headless-upgrade-check.yml -f to-version=0.60.58`), and can be called after a release publishes. It reports and never
blocks a release; on a pull request a failed case fails the check.

Not covered here (the service managers, which a runner has none of): `systemd --user`, `launchd` and the Windows service are proved on
the test hosts (the spec's section 9, "Service managers").
