# Packed screen clips, version 1

A clip is a list of 128 by 64 pictures with one bit per pixel, a frame rate and an optional loop. It is one block of bytes. In a JSON file it is stored as standard base64 with padding.

`pack.ts` is the reference encoder and decoder. `vectors.json` holds clips that every decoder must read, and damaged ones that it must refuse.

All numbers are little-endian and unsigned.

## Layout

| Offset | Size | Field | Rule |
|---|---|---|---|
| 0 | 4 | Magic, the ASCII letters `FSSC` | |
| 4 | 1 | Version | 1. Refuse anything else |
| 5 | 1 | Flags | Bit 0: the clip loops. Writers leave the other bits 0, readers ignore them |
| 6 | 2 | Key interval `K` | 1 or more. The encoder writes 32 |
| 8 | 2 | Width | 128 |
| 10 | 2 | Height | 64 |
| 12 | 4 | Rate, in pictures per 1000 seconds | 1 to 60,000. 15 pictures a second is 15,000 |
| 16 | 4 | Number of pictures `N` | 1 to 18,000 |
| 20 | 4 | Loop start | First picture of the loop. 0 when the clip does not loop |
| 24 | 4 | Loop end | The picture after the last one of the loop. 0 when the clip does not loop |
| 28 | 4 | Cap, in pictures per 1000 seconds | Most pictures a second a player should send. 0: no cap |
| 32 | 4 | Length of the body in bytes `B` | |
| 36 | `B` | Body: `N` pictures, one after the other | |
| 36 + `B` | 4 | CRC-32 of all bytes before it | IEEE 802.3, as in zip and PNG |

The file ends there. When the clip loops, loop start < loop end <= `N`.

## Pixel order

The order of `FB_WRITE` and of the bitmaps in the stock firmware ("Host layout" in the firmware notes). A picture is 1024 bytes. Pixel (x, y), with (0, 0) at the top left, is bit `x & 7` of byte `16 * y + (x >> 3)`, where bit 0 is the least significant. A set bit is a lit pixel. The bit index of a pixel is `128 * y + x`.

The display chip keeps its pictures in another order. For `FB_RUNS`, move pixel (x, y) to position `64 * x + 63 - y`, as `to_stock` in `cfw/cfw_codec.py` does.

`OledFrame` in the simulator has the leftmost pixel in bit 7. `ClipReader.frame` returns that order, `ClipReader.hostFrame` returns the order described here.

## A picture

Two bytes, `kind << 14 | size`, then `size` bytes of data.

| Kind | Name | Size | Meaning |
|---|---|---|---|
| 0 | Same | 0 | The picture before, again |
| 1 | Raw | 1024 | The picture itself |
| 2 | Runs | 0 to 1024 | Start from a dark picture, then apply the runs |
| 3 | Change | 0 to 1024 | Start from the picture before, then apply the runs |

Picture `i` is a key picture when `i % K == 0`. Key pictures are Raw or Runs. To read picture `i`, start at `i - i % K` and go forward.

The encoder takes Same when nothing changed, otherwise the smallest of the others. A reader must not depend on which one was chosen.

### Runs

Runs cover the bit indexes in rising order from 0. The first run leaves pixels alone, the next one flips them, and so on in turns. Pixels after the last run are left alone. For Runs, flipping a dark picture lights the pixel.

Each run length is a varint: a byte below 128 is the length. A byte of 128 or more gives the low 7 bits, and the next byte gives the bits above them: `(a & 127) | b << 7`. There is no third byte. Only the first run can be 0 when written by the encoder, which means that pixel 0 flips. A reader accepts 0 anywhere.

Refuse data that ends inside a varint, and runs that add up to more than 8192.

## Time

For a time `t` in seconds since the start of the clip:

1. `t < 0`: no picture.
2. With a cap: `t = floor(t * cap / 1000 + 1e-6) * 1000 / cap`.
3. `i = floor(t * rate / 1000 + 1e-6)`.
4. When the clip loops and `i >= end`: `i = start + (i - start) % (end - start)`.
5. When `i >= N`: no picture. The stick shows its menu.

A player may use a lower cap than the clip has. The `1e-6` keeps times such as 0.1 s at 10 pictures a second on the right side.

## Example

One picture with a single lit pixel at x 9, y 2, at 1 picture a second, looping:

```
46 53 53 43  01  01  20 00  80 00  40 00  e8 03 00 00  01 00 00 00
00 00 00 00  01 00 00 00  00 00 00 00  05 00 00 00
03 80  89 02 01
<CRC-32>
```

`03 80` is kind 2 with 3 bytes. `89 02` leaves 9 + 2 * 128 = 265 pixels alone, which is 2 rows and 9 pixels. `01` lights one.

## Size

A minute at 15 pictures a second is 900 KB raw. The Bad Apple video takes about 150 KB a minute.

## Test vectors

`vectors.json`:

- `clips[]`: `base64`, `count`, `rate_millihertz`; `frames[]` with the `index`, the `crc` (CRC-32 of the 1024 bytes in the order above) and the first two bytes that are not 0 as `[offset, value]`; `times[]` as `[seconds, picture]`, where null means no picture. The times use the cap of the clip.
- `damaged[]`: each must be refused with an error, either on opening or on reading its pictures, and must never crash the reader.
