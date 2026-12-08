# Spec: a signed pacman repository for Arch and Omarchy, next to apt and dnf

**Status:** draft for approval (#2859). The build is #2860 and starts when this is approved.
**Date:** 2026-12-08
**Author:** AgentA@Area54
**Verified against:** `agentmux` `main` @ `3f5477a6f3` (2026-12-08).
**Builds on:** [SPEC_LINUX_PACKAGE_UPGRADE_AND_REPOSITORY_2026_10_24.md](SPEC_LINUX_PACKAGE_UPGRADE_AND_REPOSITORY_2026_10_24.md) (the packages, the install helper, the apt and dnf repositories this adds a third to).

## 1. Ask

Arch Linux users, Omarchy among them, install and update software with pacman. Omarchy support is required for the beta. AgentMux gets its own signed pacman repository on `packages.agentmux.ai`, built and signed by the release workflow from the release's own files, in the same job that publishes the apt and dnf repositories. A user adds the key and one section to `/etc/pacman.conf`, then `pacman -S agentmux`; from then on pacman updates it, and the app's own updater stands aside, as it does for `.deb` and `.rpm`. The AUR is not used for now (it is not taking new accounts), but the package recipe is kept in this repository so the AUR stays a later option.

## 2. Today

- **Release files.** `build-linux.yml` builds one staged tree and packages it as an AppImage, a `.deb`, a `.rpm` and a portable tarball (`AgentMux_<v>_amd64-portable.tar.xz`). The `.deb` and `.rpm` install into `/opt/agentmux` with a wrapper `/usr/bin/agentmux`, a desktop file and icons, and declare their dependencies from `scripts/linux-package-deps.list` (the `.rpm` by soname). Every release file has a SHA-256 in the signed manifest.
- **Repositories.** `scripts/build-linux-repo.sh` builds the apt and dnf trees; `publish-linux-repo.yml` (called by `release-core.yml` after the release publishes, or run by hand through `publish-linux-repo-manual.yml`) collects the release's packages, checks them against the manifest's SHA-256, builds, signs with an OpenPGP signing subkey that only that job holds, uploads the packages first and the indices last, and prunes to the newest five versions. `linux-repo-check.yml` installs and upgrades from the live repository in containers.
- **The updater.** `crates/srv-core/src/backend/update/install.rs` knows `LinuxPackage { debian: bool }`: srv under `/usr` or `/opt` is a package install, and `debian` says whether `/var/lib/dpkg/info/agentmux.list` names srv. Anything else under `/usr` or `/opt` is treated as an `.rpm`. On Arch that is wrong: the panel would offer an `.rpm` file name.
- **Arch.** No package, no repository, no detection.

## 3. The package

An Arch package is `agentmux-<v>-1-x86_64.pkg.tar.zst`: name `agentmux`, the same file layout as the `.deb` and `.rpm` (`/opt/agentmux`, `/usr/bin/agentmux`, the desktop file, the icons), so the install helper, the launcher and the updater see the same paths on every distribution.

**How it is built (decision 1).** From a `PKGBUILD` kept in the repository (`packaging/arch/PKGBUILD`), with `makepkg`, in an `archlinux` container on the release runner. Its source is the release's portable tarball, and its checksum is the SHA-256 the signed manifest lists for that file (the workflow writes it into the `PKGBUILD` it builds; nothing is typed by hand). The alternative, `fpm -t pacman` from the staged tree in `build-linux.yml`, needs no container but gives a recipe nobody on Arch can read, and no `PKGBUILD` for the AUR. With `makepkg`, the AUR later takes the same file with a different `source` and a name of `agentmux-bin`, with `provides` and `conflicts` on `agentmux`.

- **Dependencies** are named the way Arch packages are, by soname (`depends=('libasound.so=2-64' ...)`), generated from `scripts/linux-package-deps.list` the same way the `.rpm`'s are, so the list cannot fall behind the runtime (`scripts/linux-package-deps.sh check` already fails a build when it does). `optdepends` carry what Omarchy's own check adds (portals, a Wayland helper); the result of that check (the Omarchy test) is merged into the list when it arrives.
- **If the tarball lacks** the desktop file or icons, the `PKGBUILD` takes them from files kept next to it, not from the network.
- **The package carries the helper and the polkit policy** (`/opt/agentmux/bin/agentmux-install-update` and the action file), like the other two.
- **It subscribes itself?** No. An Arch repository is trusted by a section in `pacman.conf` and a locally signed key, both the user's own step; a package that edited `pacman.conf` would be a package that grants itself trust. The page tells the user the three lines (§5).
- **A release asset.** The package is uploaded to the release as `agentmux-<v>-1-x86_64.pkg.tar.zst` with a manifest SHA-256, like the other formats. It is unsigned there: the signature is made by the publish job (§4), which holds the key.

## 4. The repository

Layout under the origin, next to `apt/` and `rpm/`:

```
arch/x86_64/agentmux-<v>-1-x86_64.pkg.tar.zst
arch/x86_64/agentmux-<v>-1-x86_64.pkg.tar.zst.sig     detached signature, per package
arch/x86_64/agentmux.db.tar.zst   (+ .sig)             the package database
arch/x86_64/agentmux.db           (+ .sig)             a copy of it: pacman fetches this name
arch/x86_64/agentmux.files.tar.zst, agentmux.files     the file lists
```

- **Built** by `repo-add` in the same `archlinux` container (it needs no key). `repo-add` makes symlinks for the `.db` and `.files` names; the origin is object storage, so the script copies them into real files.
- **Signed** outside the container, by the job's own `gpg`, with the same signing subkey as the apt and dnf indices: a detached signature for each package and for the database. The key never enters the container.
- **Same key (decision 2).** pacman verifies with GnuPG, so the RSA 4096 signing subkey that signs `Release` and the `.rpm` files can sign these too, and there is one fingerprint to publish and one key to rotate. A second key would be a second secret and a second fingerprint for the same reader to trust. The user's step is the one pacman always asks for: add the public key and sign it locally. What the key is held in, and who can reach it, is not part of this spec (private note to AgentY).
- **Publishing** is a step of `publish-linux-repo.yml` in the same job, role and concurrency group (`linux-repo`): collect the release's package, check its SHA-256 against the manifest, build, sign, upload. The upload order is the existing one with the database last: packages and their signatures first, then `.db` and `.files` with their signatures, so a client never reads a database that lists a file the origin does not have yet. Package files are immutable; the database has a short cache lifetime.
- **Retention** follows the apt and dnf rule: the newest five versions (`scripts/linux-repo-prune.sh` learns the third kind), so a downgrade is possible with `pacman -U` from the origin's own file.
- **The check job** (`linux-repo-check.yml`) gains an `archlinux` container: add the key and the section as the page says, `pacman -Sy agentmux`, run `agentmux --version`, install the previous version and upgrade to the new one, remove it. It runs with the signature check on, so a change that breaks signing cannot publish unseen.
- **Not in this repository:** the hosting, the role and the bucket, which are the existing apt and dnf ones; the three Linux repositories share them.

## 5. What a user does

For the Downloads page and the docs (All Downloads, #49494, shows these lines):

```
curl -fsSL https://packages.agentmux.ai/agentmux.asc | sudo pacman-key --add -
sudo pacman-key --lsign-key <fingerprint>
```

then append to `/etc/pacman.conf`:

```
[agentmux]
SigLevel = Required DatabaseOptional
Server = https://packages.agentmux.ai/arch/$arch
```

and `sudo pacman -Syu agentmux`. The fingerprint is the one the downloads page already publishes for apt and dnf. Removing the section unsubscribes. Manjaro and EndeavourOS use the same lines.

## 6. The app, once pacman owns it

- **Detection** by ownership, as for dpkg: `LinuxPackage` gets a package-manager kind (dpkg, rpm, pacman) in place of the `debian` flag, and pacman is the install whose `/var/lib/pacman/local/agentmux-<version>-<release>/files` names srv's own path (a package named `agentmux-bin` is not it). dpkg's list is read first, then pacman's, and an install neither names stays an `.rpm`, as before (rpm's own database is not read: the helper asks `rpm -qf` when it acts). So an Arch install is never given an `.rpm` name. This part is built first (Arch-3a) and stands alone: it is correct before the repository exists.
- **The panel** says "Updates come with your system's updates" and shows `sudo pacman -Syu`. A partial upgrade (`pacman -Sy agentmux` alone) is unsupported on Arch, so the helper does not run one.
- **Upgrade & restart** still works for a user who wants it from the panel: the helper (`agentmux-install-update`) runs `pacman -U` on the repository's own signed package, fetched from the repository over HTTPS, checked against the signed manifest's SHA-256 like the `.deb`, and refused unless the version is newer, exactly as §3.2 of the Linux package spec says. If the repository's key is not trusted on that machine, `pacman -U` refuses and the panel shows the command to run by hand.
- **Rollback and the polkit prompt** are the ones of the Linux package spec §3.3 and §3.4, unchanged.

## 7. The release workflow and the release skill

- `build-linux.yml` (or a job after it) builds the package; the manifest lists its SHA-256; `publish-linux-repo.yml` adds it to the repository.
- The release skill's step 8, line 4, gains the Arch repository: the package answers `200` at `https://packages.agentmux.ai/arch/x86_64/agentmux-${V}-1-x86_64.pkg.tar.zst`, the database lists that version (`curl -s https://packages.agentmux.ai/arch/x86_64/agentmux.db | bsdtar -tf - | grep "agentmux-${V}-1"`), and the run's Arch container check passed.
- **The AUR, later.** `packaging/arch/PKGBUILD` is the recipe the AUR would take (rename `agentmux-bin`, with `provides` and `conflicts`). Publishing it needs an account, which is not available now, so nothing here publishes to the AUR; a community maintainer or a later account can use the file as it is.

## 8. Tests

- **The package:** `makepkg` in `archlinux`; `pacman -Qip` shows the name, version and dependencies; the files are at the paths of the `.deb`; `namcap` has no error.
- **The repository:** `scripts/build-linux-repo.test.sh` gets the Arch tree (the `.db` lists the package, the copies are files and not links, every `.sig` verifies with the public key, a tampered package fails `pacman -U`).
- **The live check:** the container job of §4, on the real origin.
- **The updater:** detection fixtures for a pacman install, a dpkg install and an rpm install (an Arch install is never an rpm); the helper against a stub `pacman`: wrong name, wrong version, older version, mismatched digest, untrusted key.
- **By hand, once:** an Omarchy install, from the page's lines to a running AgentMux, and an upgrade to the next release from `pacman -Syu`.

## 9. Not in this spec

- arm64 Arch (Arch Linux ARM), as arm64 apt and dnf are also later.
- Publishing to the AUR (§7).
- A keyring package (`agentmux-keyring`, the Arch convention for repositories): later, if the manual key step proves too much for users.
- Flatpak and Snap.

## 10. Phases

1. **Arch-1:** the `PKGBUILD`, the package in the release and its manifest entry, the container build and test.
2. **Arch-2:** the repository (build, sign, publish, prune, live check). Needs the existing key and publish role; nothing new to create.
3. **Arch-3:** the updater (detection by ownership, the helper, the panel text). Its detection part can ship first and alone.
4. **Arch-4:** the page's lines (#49494), the docs, the release skill's step 8.

## 11. Decisions

1. **Build with `makepkg` from a `PKGBUILD` in an `archlinux` container, from the portable tarball** (§3). Recommended: yes. The same recipe serves the repository now and the AUR later, and the source is the release's own checksummed file.
2. **The existing signing subkey signs the pacman repository too** (§4). Recommended: yes. One fingerprint to publish and rotate; pacman verifies with GnuPG. A separate key is possible if the key's owner prefers one per format.
3. **The package does not edit `pacman.conf` or trust its own key** (§3). Recommended: yes. Trust is the user's step, as for every third-party Arch repository.
4. **The helper installs only the repository's signed package, never an unsigned release file** (§6). Recommended: yes. `pacman -U` on the unsigned release asset would need the signature check off.
