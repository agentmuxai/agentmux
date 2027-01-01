# Headless upgrade harness

Checks that an AgentMux Headless install upgrades itself with `agentmux update --yes`
(`docs/specs/SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md`, section 9), on Linux (and, for the rehearsal, macOS), with a direct start (a container has no
`systemd --user`). Everything runs in a temporary `HOME`; nothing outside it is touched, except as below.

The server starts an upgrade only for a run that is shown to be the person's (`crates/srv/src/server/confirm_peer.rs`). So on Linux
the harness types the command the way a person at another machine does: over ssh, on a terminal. It starts an sshd of its own for
that, with keys made for the run, and logs in to it from a network namespace of its own, joined by a veth pair (the server takes no
ssh session while this computer has one open to itself). Both go at the end. That needs `sudo` (without a password when nobody is
there to type it), `ip`, `ssh` and `sshd`. On macOS the server takes a run for the person's only from Apple's Terminal or from an
ssh login from another computer, so the harness opens the command in Terminal (a `.command` file that writes its output and exit
code to files). That needs a desktop session, which a GitHub-hosted runner has.

```
scripts/headless-upgrade-harness/run.sh real 0.60.58 0.60.59      # the published packages, the real signed manifest
scripts/headless-upgrade-harness/build-test-packages.sh /tmp/pk   # then:
scripts/headless-upgrade-harness/run.sh built /tmp/pk             # test builds against a local release server
```

- **`real <from> <to>`**: the published Headless package of `<from>` is unpacked as an install, started, and upgraded to
  the published release `<to>`. It passes when `update --check` finds `<to>`, `update --yes` ends well, the server answers as `<to>`,
  `current` leads to it, the result says `ok` and the previous version is recorded.
- **`built <folder>`**: `build-test-packages.sh` makes two test-only builds (the `test-release-source` feature, which the release
  gate refuses, so they are never published) of the workspace version V and the next patch W, and a key for the run. The cases:
  an update run as a job of the service manager (`systemd-run`, as a timer would), which nothing shows to be the person's, starts nothing;
  a package changed after it was signed is refused; a release signed by another key is refused; a program that will not start is
  refused and V keeps running; a new version whose server never answers is rolled back to V (the helper waits several minutes); the
  upgrade to W passes. A refusal leaves the old version answering, `current` where it was and no half-unpacked folder.

- **`rehearsal <from> <to> <from package> <release folder>`**: the pre-publish rehearsal
  (`docs/specs/SPEC_PRE_PUBLISH_UPGRADE_REHEARSAL_2026_12_19.md`). The previous release's published package, unmodified, upgrades to the
  real signed candidate whose files are in the folder, which `scripts/test-release/serve.mjs --hosts` serves under GitHub's own host
  names. It is not run by hand: `scripts/upgrade-rehearsal/rehearse.sh` makes the host names and a throwaway CA for them first, and
  changes the machine's trust store and hosts file, so it runs on a disposable (GitHub-hosted) machine only. Its cases: the upgrade
  passes; a changed file is refused and the old version keeps answering; a candidate whose server never answers is rolled back; and,
  on macOS from a previous release of 0.60.98 or newer, a run that nothing shows to be the person's starts nothing.

## In CI

`.github/workflows/headless-upgrade-check.yml` runs both on a pull request that changes the harness or the workflow, by hand
(`gh workflow run headless-upgrade-check.yml -f to-version=0.60.58`), and can be called after a release publishes. It reports and never
blocks a release; on a pull request a failed case fails the check.

The rehearsal is a third and fourth job of the same workflow (`rehearsal`, and `rehearsal-windows` for the Windows Headless package, run by
`scripts/upgrade-rehearsal/rehearse.ps1`) on a pull request or a by-hand run, against the latest published release; the
release itself runs it before publishing, as the `upgrade-rehearsal` job of `release-core.yml`, and a failed rehearsal stops the publish.

To rehearse on macOS against a release that is signed but not published, start the workflow with the id of its release run:
`gh workflow run headless-upgrade-check.yml -f release-run-id=<id>`. Only the macOS rehearsal runs.

Not covered here (the service managers, which a runner has none of): `systemd --user`, `launchd` and the Windows service are proved on
the test hosts (the spec's section 9, "Service managers").
