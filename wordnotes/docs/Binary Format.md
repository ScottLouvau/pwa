# Binary Format

The compact format for one page: its handwriting, and where its images are. `binary.js` writes and reads it.

It's used in two places:

- **Storage:** each page in IndexedDB is these bytes.
- **Compact workbook export:** a ZIP with `page-001.ink`, `page-002.ink` and so on, each holding these bytes.

It keeps everything the SVG export does, without loss. The handwriting sample pages (about 570 lines and 1,300 curves each) take 10.4 to 10.6 KB, compared to about 42 KB as SVG.

## Layout

There's no padding, and nothing after the last line.

| Page | Type |
|---|---|
| `57 4E` ("WN") | 2 bytes |
| Format version, now 1 | 1 byte |
| Number of images | count |
| Images | |
| Number of lines | count |
| Lines | |

| Image | Type |
|---|---|
| Number of lines drawn before it was added | count |
| Image ID | count |
| x, y, width, height, in page units | 4 little-endian 64-bit floats |

| Line | Type |
|---|---|
| Pause before the line, plus 1. 0 means unknown. | count |
| Number of curves. 0 means a dot. | count |
| Start x, y | 2 steps |
| Curves | |

| Curve (cubic Bezier) | Type |
|---|---|
| First handle x, y | 2 steps |
| Second handle x, y | 2 steps |
| End x, y | 2 steps |

Lines and images are in the order they were added. Pauses are in tenths of a second, and the app stops counting at 255.

## Coordinates

The page is 756 x 1188 units. Points in lines are whole numbers of tenths, so 51.7 is 517.

Each point is stored as a step from the point before it, separately for x and y:

- A line's start is measured from the end of the line before. The first line is measured from 0, 0.
- The first handle is measured from the start of the curve, the second handle from the first, and the end from the second handle.
- The next curve starts where this one ended.

SVG paths are different: all three points of a curve are measured from the start of that curve.

## Steps

A step is a signed whole number. The first byte says how long it is.

| First byte | Total size | Value | Range | In page units |
|---|---|---|---|---|
| 0 to 191 | 1 byte | first - 96 | -96 to 95 | -9.6 to 9.5 |
| 192 to 255 | 2 bytes | (first - 192) x 256 + second - 8192 | -8191 to 8191 | -819.1 to 819.1 |
| 192, then 0 | 6 bytes | the next 4 bytes, signed, highest byte first | any 32-bit number | |

By the two-byte rule, 192, 0 would be -8192. It marks the six-byte form instead, which is only needed to jump most of the height of the page.

In the sample pages, 99.4% of curve steps and 78% of line start steps fit in one byte.

| Step | Bytes |
|---|---|
| 0 | `60` |
| 25 (2.5 units) | `79` |
| -96 | `00` |
| 500 | `E1 F4` |
| 9000 | `C0 00 00 00 23 28` |

## Counts

A count is zero or more. Each byte has 7 bits of the number, lowest first. The top bit is set if another byte follows. (This is unsigned LEB128.)

| Count | Bytes |
|---|---|
| 5 | `05` |
| 127 | `7F` |
| 128 | `80 01` |
| 595 | `D3 04` |

## Example

A page with two lines and no images:

- `M50 20c1 2.5 3 4 15 4.5`, 1.7 seconds after the line before
- `M70 24.5h.1`, a dot with an unknown pause

| Bytes | Meaning |
|---|---|
| `57 4E 01` | "WN", version 1 |
| `00` | No images |
| `02` | 2 lines |
| `12 01` | Pause 18 - 1 = 17 tenths, 1 curve |
| `E1 F4` `E0 C8` | Start: 500, 200 |
| `6A 79` | First handle: +10, +25 |
| `74 6F` | Second handle: +20, +15 from the first |
| `E0 78` `65` | End: +120, +5 from the second, so this line ends at 650, 245 |
| `00 00` | Unknown pause, no curves |
| `92 60` | Start: +50, +0 from there, which is 700, 245 |

That's 22 bytes.

## Images

A page only has image IDs. The images themselves are separate, as PNG or SVG files:

- **Storage:** in the `images` store, by ID.
- **Compact export:** `images/1.png` or `images/1.svg`, where 1 is the ID.

Importing a workbook gives its images new IDs.

## Errors

The reader refuses a page that has the wrong first three bytes, ends early, or has bytes left over. There's no checksum, because the ZIP has one for each file.

## Changing the format

Increase the version byte if the layout changes. The reader only accepts version 1, so it will also need a way to read or convert pages that were already saved.
