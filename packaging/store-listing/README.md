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
