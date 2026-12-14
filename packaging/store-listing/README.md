# Microsoft Store listing images

The images the Microsoft Store shows for AgentMux: screenshots, the logo and the hero art that is the page's backdrop. A
release sends the ones in this folder to the Store (`scripts/store-listing.mjs`, run by the `ms-store` job of
`.github/workflows/release-core.yml`). The app's own tiles inside the package are not here: they are in `packaging/msix/assets`.

## Layout

```
packaging/store-listing/<listing language>/<image type>/<file>.png
```

For example `en-us/Screenshot/01-agents.png` or `en-us/PromotionalArt16x9/hero.png`. The language is the Store listing's own
(`en-us`); the Store listing must already have it.

A folder for an image type **replaces** every image of that type in that language: the old ones are removed from the draft and
the files here are added (screenshots in file name order, so number them). A type with no folder is left as the Store has it.
Remove a folder's files and a release does not delete the Store's images by itself: that is done in Partner Center.

## Listing text

```
packaging/store-listing/<listing language>.json
```

For example `en-us.json`, with the fields `description` (the Store's long description, up to 10,000 characters), `shortDescription`
(up to 1,000) and `features` (the bullet list: a JSON list of lines, at most 20, each at most 200 characters). A field in the file replaces the listing's own text; a field left out is left as the Store has it. The script sets
`shortDescription` only when the draft's listing already has that field (the Store API takes it for some product types only) and
says in the run's log when it skipped it. The text is sent the same way as the images and needs no new package.

## Image types and sizes

PNG only, at most 50 MB each. The script checks every file before it sends anything.

| Folder | What it is | Size | How many |
| --- | --- | --- | --- |
| `Screenshot` | Desktop screenshots | 1366x768 up to 3840x2160 | up to 10 |
| `Icon` | The 1:1 tile icon | 300x300 | 1 |
| `StoreLogoSquare` | 1:1 box art | 1080x1080 or 2160x2160 | 1 |
| `StoreLogo9x16` | 2:3 poster art | 720x1080 or 1440x2160 | 1 |
| `PromotionalArt16x9` | 16:9 "super hero" art, the page's backdrop; no title or text in the picture | 1920x1080 or 3840x2160 | 1 |

Other Store image types (Xbox, HoloLens, mobile) and trailers are set in Partner Center.

## When it is sent

- A release sends this folder when a file in it changed since the release before (this README does not count), or when the
  repository variable `MSSTORE_LISTING_FORCE` is `true` (to send it again, or the first time).
- The images go onto the draft submission that the Store job makes for the new package, and the draft is sent to certification
  only if `MSSTORE_COMMIT` is `true`, exactly like the package. Otherwise it stays a draft in Partner Center to check.
- With no `.png` file here, a release leaves the Store listing as it is.

Check files before a release without sending anything: `node scripts/store-listing.mjs --dry-run`.

## Sending new images without a new release

When the art is on `main` and the next release is not near, run the Store job alone, for a release that already exists (use its tag, `vX.Y.Z`):

1. Set the repository variable `MSSTORE_LISTING_ONLY` to that tag.
2. Run `gh workflow run release.yml --ref vX.Y.Z`. The run is for the tag, so the `release-store` environment's tag rule holds. The release's gate and everything that builds, signs or publishes is skipped, and the Store job runs alone: it takes that tag's package from its GitHub Release and **the images and the script from `main`**, leaves a draft, sets the images on it and sends it only if `MSSTORE_COMMIT` is `true`.
3. Clear the variable afterwards. It names one tag, so a later release is never affected by it; a release run for the tag it names would skip its gate and publish nothing.

The Store switch (`MSSTORE_SUBMIT_ENABLED`) must be `true`, as for a release.
