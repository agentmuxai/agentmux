# RCA: the QR reader read one code of five in a screenshot

**Status:** analysis — the cause, how it shipped, and what now stops it; the reader was rebuilt in the same change. Verified 2026-12-14.

Marks: **measured** = run on made-up images built for this report; **code** = read in the source; **inferred** = a conclusion from what was measured, not checked inside the library.

## Summary

The "Add one-time code" panel claims that a screen with several QR codes is read in one go. It was not: given one screenshot with the five codes of an authenticator export, it read one of them. The reader found codes by asking a single decoder for the first code in the whole picture and covering what it found with white, and it stops when the decoder answers "none". With several codes in the picture the decoder often answers "none" at the first look, so nothing is covered and nothing more is found. The claim shipped because no test ever ran the reader on a picture: the panel's tests replace the reader with a stub, and the reader itself, which needs a canvas, could not run in the test environment as it was written.

The reader now finds each code on its own (as a blob of dark squares kept apart by its quiet zone), reads each alone, and the panel names the export codes still missing. Tests now draw generated codes into screenshot-sized images and read them.

## 1. Root cause

- **code:** `readQrCodes` read the whole picture with the decoder (jsQR), covered the code it found with white, and looked again, up to a limit, stopping at the first "none".
- **measured:** on pictures with five made-up export codes (each of five accounts, about 170 to 255 pixels wide) laid out in a row at 1920x1080, 1920x1080 with larger squares, 2560x1440 and 1600x900, the whole-picture look found **none** in all four. The same decoder reads each of those codes alone, cut out, in every case. Twelve codes in one picture: none at 2560x1440 and none at 1920x1080. A picture with one code is read as before.
- **inferred:** the decoder looks for the three corner marks of a code in the whole picture and, with several codes, has many more marks than one code has; it does not recover and answers "none". The white fill is not the cause (it runs only after a find); the first look is.
- **measured:** moving a window over the picture instead (windows of a quarter to a half of its height, half-overlapping) read some of the codes and not others, and the result changed with the layout: a window that holds part of a neighbour holds some of its corner marks too. Locating each code first removed that dependence.

## 2. Why it shipped claiming several codes per image

- **code:** the panel's tests replace `readQrCodes` with a stub that returns the texts to be shown, so they prove what the panel does with texts and nothing about reading.
- **code:** the reader had no test of its own. It was a single function that drew the image on a canvas and read the pixels back, and the test environment has no canvas, so it could not be run there without a change of shape.
- The help text ("a screen with several QR codes is read in one go") described the loop's design. No picture with more than one code was ever put through it before release, so the claim was never checked, and a picture with one code, the case a hand test covers, passes.

## 3. What now prevents it

- The reading is a pure function over pixels (`vault-qr-scan.ts`), so it runs in the unit tests; only the step that draws the image to get its pixels is left in `vault-qr.ts`.
- `vault-qr-scan.test.ts` draws generated codes (made-up keys, built in the test) and reads them back: five export codes in a 1920x1080 picture; twelve in 2560x1440; codes of different sizes in one picture; five codes turned by up to 30 degrees; a dark page, also with codes on light tiles whose quiet zone is one square wide (found as light blobs, because on a dark page the dark squares join the page); a complete export beside other codes (every pass still runs); codes with their quiet zones touching; one code; none. The picture of five reproduces this failure with the old reader (none read) and reads all five with the new one.
- An export is cut into several codes, each carrying the export's size and its own number. `vault-qr-export.ts` reads those three numbers, and the panel says "Read 1 of 5 export codes: add 2, 3, 4, 5." while any are missing and "All 5 export codes were read." when none are. A code that was missed is therefore named, not silent. The scan also stops early once an export is whole.
- The rule that follows: a claim of "N per image" in the product's text needs a test with N in one image, in the shape of the real case (screenshot-sized, dense codes, more than one size).

## 4. What is not covered

- It was not run on a real screenshot of an authenticator's export. The pictures are drawn from generated codes; real screens add scaling, colour and compression.
- Only an authenticator's export says how many codes it has. For a grid of unrelated codes the panel says how many it read, and cannot say that one was missed.
- A code smaller than about 60 pixels across, drawn with squares under 2 pixels, or with no quiet zone at all is not located. The reader gives up after a few seconds on a very large, busy picture, and says what it read.
- The first code of an export is assumed to be numbered 0 (an export with a code numbered as its size is counted from 1). That is how the format is understood here; it was not checked against a real export.
