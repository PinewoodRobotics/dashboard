# Flight stick light shows: file format and player rules

Show version 2, package version 1. For anyone who writes a player, first of all the driver dashboard.

**The short way:** do not write a renderer. Link the Rust crate in `sim/show-engine/`, call `read_show`, `Player::new` and `Player::frame`, and follow [Playing a show](#playing-a-show). The crate is `no_std`, has no clock, no threads, no files and no sound. `src/shows/player/index.ts` is a complete player in under 300 lines that follows every rule and can be ported line by line. The rest of this document is for reading files without the crate, and for checking.

1. [Files](#files)
2. [The show](#the-show)
3. [LEDs](#leds)
4. [How a show becomes light](#how-a-show-becomes-light)
5. [The patterns](#the-patterns)
6. [Flash guard](#flash-guard)
7. [Stick screens](#stick-screens)
8. [Scenes and images](#scenes-and-images)
9. [Big displays](#big-displays)
10. [Package](#package)
11. [Playing a show](#playing-a-show)
12. [Baked frames](#baked-frames)
13. [Keyframes](#keyframes)
14. [Checking a player](#checking-a-player)

**Where the code is:** the crate, the reference player and `showBudget` do all of this document. `src/shows/files` reads and writes packages, `src/shows/displays` shows the videos, `src/shows/screen` turns films into clips, `src/shows/graphics` makes the scenes, and `src/shows/ui` is the editor around them.

## Files

| File | What it is | Use it for |
|---|---|---|
| `NAME.lightshow.json` | The editable show as readable JSON, with its screen clips, but without song, videos and original images | The source of truth. A show with lights only is small enough for version control |
| `NAME.lightshow` | A [package](#package): a zip with the show and everything it needs | Giving a show to someone else, and to the dashboard |
| `NAME.lightpattern.json` | One pattern with its target and link, without a place in time | Sharing a pattern |
| `NAME.frames` | Baked levels, see [below](#baked-frames) | Testing. A last resort for a player that cannot link the crate |
| `NAME.keyframes.json` | Fades for the next firmware, see [below](#keyframes) | Nothing yet: that firmware is designed and not built |

Tell files apart by content, not by name: a zip starts with `50 4B 03 04`, a JSON file has `format`.

**Never in a file:** USB serials, absolute paths, names of people. A show talks about a `left` and a `right` stick; which stick is which belongs to the player's own settings.

## The show

All times are seconds from the start of the show, stored to the millisecond. Colours are `#rrggbb`, sRGB, lower case. TypeScript declarations are in `src/shows/engine/types.gen.ts`, generated from `show-engine/src/model.rs`.

```jsonc
{
  "format": "flightstick-show",
  "version": 2,
  "id": "0b8f0e0e-...",                 // UUID
  "title": "Night drive",               // up to 80 characters
  "length": 184.2,                      // 1 to 1800
  "layout": "flightstick-1",            // the LED table it was made for
  "brightness": 1,                      // 0 to 1, linear light, over everything
  "flashGuard": true,
  "link": "match",                      // for blocks whose own link is null
  "theme": [{ "at": 0, "color": "#55e600" }],   // 1 to 6 colour stops, "at" 0 to 1
  "grid": {
    "anchors": [{ "at": 0.12, "beat": 0 }],     // one or more, both rising
    "bpm": 128,                         // 20 to 400, the tempo when there is one anchor
    "beatsPerBar": 4                    // 2 to 7
  },
  "music": null,
  "tracks": [],                         // the lights: 1 to 8 layers, bottom first
  "screens": { "fpsCap": null, "tracks": [], "clips": [], "scenes": [], "images": [] },   // see Stick screens
  "displays": [],                       // see Big displays
  "media": [],                          // files the show needs, see Big displays
  "posterAt": 0                         // for a still picture
}
```

**Grid.** The beat at time `t` runs in straight lines between anchors. Before the first and after the last anchor the nearest tempo goes on; with one anchor it is `bpm`. Beat 0 is the first beat of a bar. Between two anchors there are at most 20 beats a second.

### Track and block

```jsonc
{
  "id": "k3v9x0qa",                     // 8 characters, a-z and 0-9, unique in the file
  "name": "Base",
  "muted": false,
  "solo": false,                        // if any track is solo, only solo tracks play
  "blocks": [
    {
      "id": "p0w2c7ub",
      "start": 0, "end": 15,            // plays while start <= t < end, at least 0.05 s long
      "look": { },                      // the pattern, below
      "lookRight": null,                // the right stick's own pattern, only with link "separate"
      "on": "both",                     // both, left, right
      "link": null,                     // match, mirror, opposite, separate, travel, or null: as the show
      "target": { "kind": "all" },
      "blend": "over",                  // over, add, max, shade
      "fadeIn": 0, "fadeOut": 0.5,      // seconds
      "snapped": true,                  // for the editor: keeps its beats when the grid changes
      "auto": false                     // for the editor: made by "Make me a show" and not touched
    }
  ]
}
```

A show holds at most 2000 blocks, those of screens and displays included. At most two blocks of a track overlap; the overlap is a crossfade.

| Target | Lights |
|---|---|
| `{ "kind": "all" }` | The whole stick |
| `{ "kind": "parts", "parts": [...], "each": false }` | `grip`, `ring`, `leftKeys`, `rightKeys`, `leftHalf`, `rightHalf`. With `each`, every part runs its own copy of the pattern |
| `{ "kind": "leds", "leds": [0, 7, 12] }` | Any lights, by index, rising |

### Look

A block holds a full copy of its pattern. Presets are only a starting point: changing the library never changes a saved show.

```jsonc
{
  "kind": "sweep",                      // one of the eleven patterns below
  "rev": 1,                             // the drawing rules it was made with
  "name": "Comet",
  "preset": "comet",                    // where it came from, or null. For names and pictures only
  "rate": { "per": "beats", "n": 4 },   // one cycle takes 4 beats, or n "seconds"
  "colors": {
    "stops": [{ "at": 0, "color": "#4a00ff" }],   // 1 to 6, or null: the theme of the show
    "by": "level",                      // place, time, level, turn
    "drift": 0                          // palette lengths per cycle, -1 to 1
  },
  "controls": { "trail": 0.8 },         // by id. A missing one has its default
  "moves": {},                          // controls that move
  "paint": null,                        // only with kind "paint": 1 to 32 pictures of 24 colours or null
  "seed": 1                             // for everything random
}
```

`rate.n` is 0.0625 to 1024 beats or 0.05 to 600 seconds. All controls with range, default and meaning are in `show-engine/data/kinds.json`, all presets in `presets.json`.

### Moves

The key is a control id, or `rate`. The control goes from `from` to `to`, driven by one of two things:

```jsonc
{ "by": "shape", "shape": "up", "from": 0, "to": 1, "points": null, "every": null }
{ "by": "music", "band": "bass", "from": 0.3, "to": 1, "smooth": 0.05 }
```

- `shape`: `up`, `down`, `swell` (up and down), `dip` (down and up), `steps` (four), or `own` with 2 to 8 `points` `{ "at", "value" }`, both 0 to 1. It runs once over the block, or again every `every` beats.
- `music`: `bass`, `mid`, `treble` or `level` (loudness), averaged over the last `smooth` seconds.
- `rate` is a factor on the speed, 0.05 to 16, and only takes a shape.

### Music

```jsonc
{
  "file": { "name": "Night Drive.mp3", "sha256": "64 hex digits", "duration": 184.2, "bundled": false },
  "offset_ms": 0,                       // position in the song = show time * 1000 + offset_ms
  "sections": [{ "start": 0, "kind": "intro", "name": "Intro", "letter": "a", "energy": 0.3 }],
  "envelopes": { "rate": 50, "level": "...", "bass": "...", "mid": "...", "treble": "..." },
  "hits": { "bass": [500, 100, 1000, 85], "mid": [], "treble": [] },
  "confidence": { "tempo": 0.98, "downbeat": 0.8, "sections": 0.7 }
}
```

- `envelopes`: base64, one byte a sample, 50 samples a second, 0 to 255, in song time.
- `hits`: a flat list of pairs, milliseconds in song time and strength 0 to 100.
- `sections`: show time. `kind` is `intro`, `verse`, `build`, `drop`, `chorus`, `break` or `outro`. Only for the editor.

Everything the lights need from the song is in the file. **A show plays in full without the song**, only silently. With `"music": null`, patterns that listen hear a stand-in made from the beat: bass falls from 1 to 0 over the first half of each beat, treble from 0.6 over the first half of each half beat, mids stay at 0.4, loudness is the mean of the three. Bass hits come on every beat, treble hits on every half beat, mid hits on beats 2 and 4.

### Reading and compatibility

- `version` above 2: refuse, and say that the file is from a newer version. Older versions are brought up step by step. Version 1 had no `screens`, `displays` and `media`; they are empty then.
- An id that points to a clip, image or file that is not in the show stays, and is noted. Nothing plays there.
- Not JSON, another `format`, or a value of the wrong type: refuse, and name the place, for example `tracks[0].blocks[2].start should be a number`.
- A number out of range is limited. An unknown field, control, target or choice is left out or replaced by its default. A missing optional field gets its default. Each is reported as a note, and the show plays.
- An unknown `kind` stays in the file and draws nothing.
- The drawing of a `rev` never changes. A better one gets a new `rev`, and the old one stays in the crate.
- The text is at most 32 MB.

The writer always gives the same text for the same show: fixed key order, two spaces, short objects on one line. So shows compare well in version control.

## LEDs

Every stick has 24. The index is the one of `LED_SET`. Directions are those of the driver: x to the right, y away, z up.

| Index | Where |
|---|---|
| 0 to 7 | Light strip in the grip. 0 right, 1 and 2 near side low, 3 left, 4 left high, 5 and 6 far edge, 7 right high |
| 8 to 11 | Left keys B1 to B4, from far to near |
| 12 to 19 | Ring in the base, clockwise from above. 12 and 13 are on either side of the far point |
| 20 to 23 | Right keys B5 to B8, from far to near |

Millimetres and bearings are in `show-engine/data/layout.json`, with the mirror image: LED i on one side is LED `mirror[i]` on the other,

`3 2 1 0 7 6 5 4 20 21 22 23 13 12 19 18 17 16 15 14 8 9 10 11`

LEDs 5 and 6 have not been seen lit through the strip; shows send their real values.

## How a show becomes light

**A picture depends on the show and the time, and on nothing else.** Not on the picture before, not on the frame rate. Jumping to a time gives exactly what playing to it gives. So a player may start anywhere, skip pictures and run at any rate.

The result is 24 x RGB for each stick in **linear light**, 0 to 1. `#rrggbb` is decoded with the sRGB curve. Time is computed in f64, light in f32.

For each block that plays at `t`, from the bottom track up, and each light:

1. **Clock.** `cycle = (beat(t) - q) / n` with `q = round(4 * beat(start)) / 4`, so patterns sit on the grid when a block starts a few milliseconds off. In seconds: `(t - start) / n`. With a move on `rate`, the integral of the factor, in 256 steps a repeat. Then `+ startAt`.
2. **Place.** Each light has a place `x` on the path of the pattern, 0 to 1:

   | `path` | Order |
   |---|---|
   | `around` | Bearing from above. The ring and the strip each make their own loop. A target that does not close a loop starts after its widest gap |
   | `across` | Left to right |
   | `away` | Near to far |
   | `up` | Keys and ring from near to far, 0 to 0.4, then up the grip and over its top, by y + z, 0.5 to 1 |
   | `out` | Distance from a part |

   Only lights of the target count. They are sorted, every gap above 24 mm (45 degrees) is shortened to that, and the whole is scaled to 0 to 1. Without this a sweep would be in the dark for most of its way.
3. **Two sticks.** What the right stick shows:

   | `link` | |
   |---|---|
   | `match` | The same |
   | `mirror` | Its mirror image, by the table above |
   | `opposite` | The same, half a cycle later |
   | `separate` | `lookRight`. The same if that is null |
   | `travel` | The pattern runs over both: x is 0 to 1 on the left stick and goes on to about 2 on the right. On a loop it is a figure of eight. One cycle is the whole way. Patterns without a place run a quarter cycle later |

   `symmetry` does the same with the two halves of one stick: `mirror`, or `opposite` for half a cycle later.
4. **Pattern.** Gives a brightness `a`, see below. `a = smallest + (1 - smallest) * a`.
5. **Colour.** `by: place` takes the palette at `x`, `time` at the cycle, `level` at the brightness the eye sees, `turn` counts through the stops. `drift * cycle` is added. Between stops colours mix in OKLab with 70 percent of the chroma that would be lost given back. On loops, over time and with drift the last stop leads back to the first.
6. **Fades.** `f = smooth(since start / fadeIn) * smooth(until end / fadeOut)`, `smooth(v) = v * v * (3 - 2v)`.
7. **Layers.** With `rgb` the colour times the control `brightness`:

   | `blend` | |
   |---|---|
   | `over` | `below * (1 - f * a) + rgb * a * f`. With the control `hide`: `below * (1 - f) + rgb * a * f` |
   | `add` | `below + rgb * a * f` |
   | `max` | The brighter of the two, per channel |
   | `shade` | `below * (1 - f * (1 - a * brightness))` |

   Two overlapping blocks of one track are each drawn over what is below; the two results are mixed with a smooth step over the overlap. A block that lies inside another covers it, with its own fades.
8. **End.** Times the show's `brightness`. If a channel is above 1, all three are divided by the largest, which keeps the hue. Then the [flash guard](#flash-guard).

Before 0 and from `length` on, everything is dark.

**When only one stick is there** (`Sticks::Left` or `Sticks::Right`) it shows every block, also those for the other one. `travel` becomes the plain pattern and `opposite` loses its delay.

## The patterns

`x` is the place, `c` the cycle. The exact arithmetic is `show-engine/src/patterns.rs`, in one function a pattern. Two rules hold for all: edges in space are at least 1.4 light distances wide, so that a moving shape keeps its total brightness between two lights. Fades in time and trails are squared, which the eye sees as even.

| `kind` | What it does |
|---|---|
| `glow` | All lights breathe: `soft`, `heart` or `ramp`. `spread` makes the far end follow later |
| `sweep` | 1 to 4 heads run along the path, with a trail. Round, there and back, or once |
| `ripple` | Rings run outwards or inwards, every cycle, once, or on hits of the song |
| `wave` | 1 to 4 bands flow along the path |
| `fill` | Light fills up, empties, does both, or stacks up from falling pieces |
| `pulse` | 16 steps a cycle in `rhythm` (`x` or `.`), or hits of the song. Together, part after part, side by side |
| `sparkle` | Lights sparkle at random. With `travel` the sparks fall or rise |
| `flow` | Smooth noise: fire, water, clouds |
| `turns` | Parts take turns, each with 1 to 4 flashes |
| `meter` | Level of the song as a bar, from the middle, or as brightness |
| `paint` | 1 to 32 painted pictures a cycle, one after the other |

Pulses, ripples and meters look a fixed time back into the file, never at an earlier picture. Random numbers come from an integer hash of the seed, the light and the step.

## Flash guard

Fast flashing of large bright areas can cause seizures. The guard uses the limits of the web accessibility guideline: at most three flashes in any second, a flash being two opposing changes of at least a tenth of full brightness, the darker one below 80 percent, and the same for saturated red. It is a sensible limit, not a medical promise.

It looks at the unguarded show from one second before to one second after the time: mean light and mean red, of the whole stick, its halves, its grip and its base. Where it finds more than three flashes in a second, it moves the picture towards the average of the surrounding second until the swings stay under a tenth. It eases in and out. A strobe becomes a steady light with a shimmer, never dark.

`flashGuard: false` turns it off for the studio. **A player in public uses `Guard::On`, which ignores that.** Of the 63 presets, only Strobe is changed by it at 120 beats a minute.

## Stick screens

Each stick has a screen of 128 by 64 pixels, on or off. Where no block plays, the stick shows its own menu.

`Player::screens(t)` in the crate gives the picture of each stick as 1024 bytes in the order of `FB_WRITE`, or nothing for the menu. The rest of this section is for doing it without the crate.

```jsonc
"screens": {
  "fpsCap": 12,                         // most pictures a second for clips without their own cap, 1 to 60, or null
  "tracks": [{                          // up to 4, bottom first
    "id": "s0t1a2b3", "name": "Screens", "muted": false,
    "blocks": [{                        // in order of time, never two at once on a track
      "id": "s0b1c2d3", "start": 0, "end": 6,
      "on": "both",                     // both, left, right
      "clip": "c0l1i2p3",
      "clipRight": null,                // what the right stick shows instead, or null: the same
      "from": 0.2, "to": 0.7,           // the part of the clip, in seconds of the clip. "to" null: to its end
      "after": "loop",                  // when that part is over: loop, hold (last picture), stop (menu)
      "fromRight": null,                // the same two for clipRight, or null: as on the left
      "afterRight": null,
      "snapped": true, "auto": false
    }]
  }],
  "clips": [{                           // up to 256
    "id": "c0l1i2p3", "name": "Bars",
    "data": "RlNTQwEA...",              // base64 of a packed clip, see screen/FORMAT.md
    "fpsCap": null,                     // null: as screens.fpsCap
    "made": null                        // how to make it again, for the editor
  }],
  "scenes": [], "images": []            // for the editor, see below
}
```

**The loop and the cap in the header of a packed clip do not count in a show.** The block and `fpsCap` decide.

What a stick shows at the time `t`, for `0 <= t < length`:

1. **Block.** From the highest track down, leaving out muted ones: the first with a block for this stick where `start <= t < end`. There is no mixing. A block hides what is below it even when its clip is over or cannot be read. When only one stick is there, it looks for blocks of its own side in all tracks first, and then for those of the other side.
2. **Clip.** `clipRight` for the right stick when there is one, otherwise `clip`. With `clipRight`, `fromRight` and `afterRight` take the place of `from` and `after` below when they are not null. Without it they do not count.
3. **Time in the block.** `u = t - start`. With a cap: `u = floor(u * cap + 1e-6) / cap`. The cap is the one of the clip, or else the one of the show.
4. **Picture.** With `N` pictures at `r` a second: `first = min(round(from * r), N - 1)`, `last = min(max(round(to * r), first + 1), N)` or `N` without `to`, `n = floor(u * r + 1e-6)`. While `n < last - first` it is `first + n`. After that, `loop` gives `first + n % (last - first)`, `hold` gives `last - 1`, and `stop` gives the menu.

A player may use a lower cap than the show asks for.

A clip that is damaged, or that is not in the show, gives the menu, and never an error while playing. `read_show` checks every picture of every clip and notes the damaged ones.

`made` is `{ "by": "file", ... }`, `{ "by": "built-in", ... }`, `{ "by": "scene", ... }` or null. Players ignore it.

## Scenes and images

A scene is a layout that the editor turns into one or two clips. **A player never draws a scene:** the finished pictures are in `clips`. So it may skip `scenes` and `images`.

```jsonc
{
  "id": "s0c1e2n3", "name": "Rocket", "seconds": 4, "fps": 15,
  "stage": "same",                      // same, separate (left and right by "on"), wide (256 x 64, left stick first)
  "invert": false,
  "items": [{                           // up to 32, bottom first
    "id": "i0t1e2m3",                   // unique in the scene
    "kind": "image",                    // image, text, clip
    "on": "both",
    "image": "i0m1a2g3",                // in screens.images, only with kind "image"
    "x": 64, "y": 32,                   // its middle, in pixels from the top left of the stage
    "scale": 1, "turn": 0,              // degrees clockwise
    "paint": "cover",                   // cover, light, cut, flip
    "start": 0, "end": null,            // seconds of the scene
    "controls": {},                     // text, font, kind of clip. The names belong to src/shows/graphics
    "motions": [{ "kind": "slide", "controls": {} }]   // up to 4 at once
  }],
  "seed": 1
}
```

`paint` says what an item does to the ones behind it. `cover`: its lit and its dark pixels both show. `light`: only its lit pixels show. `cut`: its lit pixels turn dark. `flip`: its lit pixels turn around what is there.

`controls` of an item, all optional:

| Kind | Controls |
|---|---|
| all | `flip`: mirrored |
| `text` | `words`, `size` (`px7`, `px14`, `px21`, `px28`, `px42`, `px56`), `style` (`plain`, `outline`, `shadow`, `box`), `round` |
| `clip` | `clip`: the id of a generated clip of the screen editor (`CLIP_KINDS` in `src/shows/screen/clips`), with the controls of that clip next to it |

Motions, in the order in which they are given. Each works on the result of the one before. Times are in beats of the show, counted from the beat nearest to the start of the item. A control that is missing has its default, a motion that is not known is skipped. The defaults and limits are in `src/shows/graphics/motions.ts`.

| Motion | In the editor | Controls |
|---|---|---|
| `slide` | Fly across | `way`, `every`, `wave`, `face` |
| `patrol` | Back and forth | `way`, `every`, `reach`, `face` |
| `bounce` | Bounce around | `every`, `tilt` |
| `orbit` | Orbit | `every`, `size`, `copies`, `depth` |
| `float` | Float | `every`, `reach` |
| `zoom` | Fly at you | `every`, `copies`, `way` |
| `pulse` | Pulse | `every`, `amount` |
| `hop` | Hop | `every`, `height`, `squash` |
| `waddle` | Waddle | `every`, `tilt` |
| `swing` | Swing | `every`, `tilt`, `hang` |
| `spin` | Spin | `every`, `way`, `style` |
| `coin` | Coin flip | `every`, `way` |
| `shake` | Shake | `every`, `amount` |
| `flash` | Flash | `every`, `share` |
| `music` | Follow music | `what`, `band`, `amount` |
| `parade` | Parade | `way`, `every`, `style`, `gap`, `rows` |
| `rain` | Rain | `copies`, `every`, `way`, `mixed`, `tumble` |
| `rings` | Shock rings | `every`, `reach`, `copies` |
| `trail` | Trail | `copies`, `gap` |
| `mirror` | Mirror | `way` |
| `fly` | Fly in | `from`, `feel`, `takes`, `leave` |
| `wipe` | Wipe | `from`, `takes`, `leave` |
| `pop` | Pop in | `takes`, `spin`, `leave` |
| `dissolve` | Dissolve | `takes`, `grain`, `leave` |
| `type` | Typewriter | `speed`, `cursor`, `leave` |
| `burst` | Burst | `when`, `takes`, `reach` |
| `blink` | Blink | `every`, `twice` |
| `flag` | Flag | `every`, `amount`, `waves` |
| `water` | Under water | `every`, `amount`, `waves` |
| `glitch` | Glitch | `every`, `amount` |

The crate keeps `controls` and the `kind` of items and motions as they are. A clip from a scene has `made: { "by": "scene", "scene": id, "side": "both" | "left" | "right", "at": 12, "key": "..." }`: `at` is the show time of its first picture, because motions that follow the beat are only right there. A `key` that differs from `sceneKey` means that the clip has to be made again.

An image has its finished pixels, so it can be used without the original:

```jsonc
{
  "id": "i0m1a2g3", "name": "Rocket", "media": null,   // the original in media, or null
  "width": 24, "height": 24,            // 1 to 256
  "light": "...",                       // base64, a bit for every lit pixel
  "cover": null,                        // base64, a bit for every pixel that is there. null: all of them
  "controls": {}                        // how it was converted
}
```

`controls` of an image only matter to the editor: the settings of the conversion, `touch` (pixels changed by hand), `builtIn` (the built-in graphic that it is) or `drawnFrom` (the built-in graphic that it was changed from).

Rows go from the top, each filled up to whole bytes, with the leftmost pixel in bit 0.

## Big displays

The displays and their sizes are in `show-engine/data/displays.json` and nowhere else: `touch_main`, `touch_side` and `laptop` today. `refreshKnown: false` means that the refresh rate is assumed.

```jsonc
"displays": [{                          // at most one for each display
  "display": "touch_main", "muted": false,
  "blocks": [{                          // in order of time, never two at once
    "id": "v0i1d2e3", "start": 0, "end": 30,
    "media": "m0e1d2i3",                // in media, of kind video
    "from": 0, "to": null,              // the part of the video, in seconds of the video. "to" null: to its end
    "after": "stop",                    // when that part is over: loop, hold (last picture), stop (black)
    "volume": 0,                        // 0 to 1
    "fit": "whole",                     // whole (black bars) or fill (edges cut off)
    "focus": { "x": 0.5, "y": 0.5 },    // with fill: the part that stays in view
    "fadeIn": 0, "fadeOut": 1,          // from and to black and silence
    "snapped": true
  }]
}],
"media": [{                             // up to 512
  "id": "m0e1d2i3", "kind": "video",    // video, image
  "name": "Tunnel.mp4", "size": 48211034, "sha256": "64 hex digits",
  "video": {                            // null when it could not be read, and for images
    "codec": "h264", "profile": "High", "width": 1920, "height": 1080, "fps": 30, "constantFps": true,
    "bitDepth": 8, "chroma": "4:2:0", "bitrate": 12000000, "duration": 32.4, "sound": true
  }
}]
```

A video is stored byte for byte as it was given and is never changed. In `video`, null means that the file does not say. `codec` is `h264`, `hevc` or another name.

`Player::displays(t)` in the crate says for each display that has a track which video it shows, where in it, how bright and how loud. It never opens a video. What a display shows at the time `t`:

- No track for it, or a muted one: leave the display alone.
- Outside of the show, or no block with `start <= t < end`: black.
- Otherwise, with `u = t - start`, `e = min(to, duration)` and `s = e - from`: while `u < s` the video is at `from + u`. After that, `loop` gives `from + u % s`, `hold` gives `e` as a still picture without sound, and `stop` gives black. A duration of 0 or no `video` counts as endless, and `to` as the end if there is one. With `s <= 0` it is black, and so is a block whose video is not in `media`.
- `opacity = smooth(u / fadeIn) * smooth((end - t) / fadeOut)`, as for lights. The sound is at `volume * opacity`, and silent on a held picture.
- `focus` says which part of the cut goes to which side, like `object-position` in CSS: with `x` 0 only the right edge is cut off, with 0.5 both edges equally, with 1 only the left one. `y` 0 keeps the top. It has no effect on a side where nothing is cut, and none with `whole`.

**Keeping time:** the song is the clock, and the video follows it. `src/shows/displays/follow.ts` changes the speed a little while the video is close, by at most 5% when its sound can be heard, and jumps when it is more than 0.35 s off. Ask `displays(t + 1)` too and get the next video ready in a second decoder, or cuts and loops will have a gap.

**Recommended:** H.264 High, 8 bit, 4:2:0, MP4, a constant 30 or 60 pictures a second, at most 20 Mbit a second, in the size of the display. HEVC Main 8 bit is fine where the system can decode it.

The [flash guard](#flash-guard) looks at the lights only, not at videos or screens.

## Package

`NAME.lightshow` is a zip:

| Path | |
|---|---|
| `manifest.json` | First in the file. Every other file with its hash |
| `show.json` | The same as a `.lightshow.json`, with `music.file.bundled` true when the song is there |
| `audio/NAME` | The song, under its own name |
| `videos/NAME` | Videos, byte for byte |
| `images/NAME` | Original images |

```jsonc
{
  "format": "flightstick-package", "version": 1,
  "files": [
    { "path": "show.json", "role": "show", "media": null, "size": 48211, "sha256": "...", "video": null },
    { "path": "videos/Tunnel.mp4", "role": "video", "media": "m0e1d2i3", "size": 48211034, "sha256": "...", "video": { } }
  ]
}
```

- `role` is `show`, `song`, `video` or `image`. `media` is the id in the show. `video` is the same as in the show, so a player can refuse a video before it opens anything else.
- Two files with the same name: the second one becomes `NAME (2).mp4`. The manifest says which is which, so a reader goes by `media` and not by the name.
- **Everything is stored without compression,** so that a player can seek in it. Names are UTF-8, dates fixed: the same show gives the same bytes. Above 4 GB or 65,535 files it is zip64.
- A reader also takes deflated entries, one folder around everything, and system files next to it (`__MACOSX/`, names starting with a dot), because people unpack and pack packages.
- **Paths:** `/` between folders, at most 240 bytes, no empty part, no part that ends in a dot or space, none of `< > : " \ | ? *` and no control characters. A file with another path, or one that is there twice (capitals do not count), is left out. `is_safe_path` checks one.
- Compare size and SHA-256 with the manifest before using a file. A missing or damaged song, video or image never stops the show: say what is missing and play the rest.
- **A file that broke off** (a download that stopped) has no directory at its end. Its entries can still be read from the front, one after the other, and because the manifest and `show.json` come first, the show opens. Whatever is not complete counts as missing.
- When the manifest cannot be read, go by the names in the folders, and accept a file only when its size and hash match the show.
- A package without a manifest is an older bundle of `show.json` and `audio/NAME`. Compare the song with `music.file.sha256`.

## Playing a show

The rules, in order of importance. "Must" is about safety or about the stick's main job, which is to steer.

1. **A show must only play while the robot cannot move:** disabled, or not linked. The state for this is the same the dashboard already shows.
2. **Enabling, ESTOP, FAULT, the start of a match, losing the link during a match, or a tap on a touchscreen must end the show at once,** in the same tick, with lights, screens, videos and sound: the next picture sent is the status picture. No fade, no last frame. The show does not come back by itself when the robot is disabled again. On the laptop only taps on the show window itself count, because the Driver Station is on the same screen. `stopCause` in `src/shows/player/policy.ts` has these rules.
3. **One process at a time sends to a stick,** lights and screen together. Two senders flicker and cost twice.
4. **At most 30 pictures a second** with today's firmware (kernel 5). Every picture costs about one position report of the stick: 198 a second fall to 172 at 30. Never above 50.
5. **Do not send a picture that equals the last one,** but repeat it every 500 ms. That keeps the time to live fresh and repairs a lost report.
6. **Time to live 2 s,** the default, never "hold". If the player dies, the stick takes its lights back.
7. **`LED_RELEASE` when there is nothing to show.**
8. **The show window must never cover the Driver Station in a match.**
9. **Lights and screen share one link per stick.** About 120 to 130 output reports a second in all is the recommendation for today's firmware. Lights at 30 a second take 90. What is left decides how many screen pictures fit; skip the others, lights go first.
10. **No output report may have the value 1 in byte 32,** counted with the report ID as byte 0. Today's firmware can pass such a report on as stick input. In `LED_SET` it is the red of the tenth light: when that is 1, end the report after nine lights. In `FB_WRITE` it is pixels 196 to 202 of a chunk, when the first is lit and the others are dark: light the second one too, as `sendablePicture` does. `FB_RUNS` can write the same pixels in another way, see `cfw/host/README.md`.

**Levels.** The renderer and all blending work in linear light. The last step, per channel in the order R, G, B:

```
byte  = round(srgb_encode(light) * 255)
level = round(byte * 99 / 255)
```

So a picked colour gets the levels that the host tool gives it: `#55e600` is (33, 89, 0), `#010101` is (0, 0, 0), `#ffffff` is (99, 99, 99). In Rust this is `light_to_level`, in TypeScript `src/leds/levels.ts`. To show levels on a screen, go back with `light = srgb_decode(level / 99)`, which brings back the picked colour.

**A picture** is three `LED_SET` reports of 11, 11 and 2 lights, with "apply" on the last.

**Screens.** For each stick on its own, whenever its link is free. The exception is a block that shows the same clip on both sticks: wait until both are ready and send both the same picture, at the pace of the slower one. Otherwise each stick skips other pictures and the two never match:

1. Ask for the picture a little ahead, by the time it takes to send: `reports * report` of its module, up to 206 ms on today's stick. It then appears when it is due.
2. Send only what differs from the last picture. When that is nothing, send the same one again after 1 s, or the menu comes back after 3 s. If the menu may have been there, send all of the picture.
3. Wait until the stick is ready, and until lights and screen together are back under the limit of rule 9. Skip the pictures that went by meanwhile.
4. Let light reports go between the reports of a picture. A full one takes 36 reports on today's stick, which is longer than six light pictures.

No command brings the menu back at once. When the screen has nothing to show, or the show is stopped, send nothing: the last picture stays for up to 3 s. Sending a dark one instead would cost position reports in the moment the robot starts to move.

`src/shows/screen/stick.ts` counts the reports of a picture and has the times of each module, with how well they are known. `showBudget` works out a whole show from them: for each stick and each stretch the pictures a second that are asked for and that fit, the reports, and the position reports lost. Some built-in clips at 15 a second, with lights that move:

| Clip | Today's screen module | Next screen module, simulated | Next firmware, designed |
|---|---|---|---|
| Radar | 1.6 | 5.6 | 15 |
| Text | 2.7 | 7.3 | 15 |
| Bars | 1.5 | 2.2 | 15 |
| Noise, the worst there is | 1 | 1 | 14 |

With lights that stand still these are 6.7, 9.3, 5 and 3.3 today. Short clips of large, calm shapes are the ones that work now.

**Videos** follow the clock by their time stamps: drop or hold a picture, never drift. One picture of the display is the target, so ask `displays` for every picture of the display, not of the lights.

**Clock.** Without a song: a monotonic clock, started at the cue. With a song: show time = position of the audio **device** - `offset_ms / 1000`, corrected for the delay of the output, and not the time since "play" was pressed. If the song stops being heard, go on with the monotonic clock. A late picture is skipped, never made up for.

**Which stick is which.** The player maps `left` and `right` to devices. A single stick that nobody assigned is `right`. Tell the renderer which sticks exist, so that one stick alone still shows everything.

**Start of an MP3.** Encoders put about 25 ms of silence in front and say so in the first frame. Turn on gapless decoding, which skips it (`enable_gapless` in Symphonia), or the song runs late against the lights. The demo songs of the editor are ordinary MP3 files of this kind in a package.

**Missing song.** Play silently and say so. Do not refuse.

In Rust:

```rust
let read = stick_show::read_show(&text)?;
let mut player = Player::new(&read.show, Sticks::Right, Guard::On);
// 30 times a second, on the thread that owns the LEDs:
if robot.enabled || robot.estop { return send(status_picture) }
let frame = player.frame(clock.seconds());
let levels = frame.right.map(|rgb| rgb.map(light_to_level));
let screen = player.screens(clock.seconds() + sending_time).right;  // None: send nothing
for cue in player.displays(clock.seconds()) { windows.show(cue) }    // cue.video is None for black
```

A frame takes about 0.05 ms, a jump about 4 ms, because the flash guard has to look around first. `Player::update` changes a show while it plays.

## Baked frames

For testing a player, or for a player that cannot render. Little-endian.

| Offset | Size | |
|---|---|---|
| 0 | 4 | `FSF1` |
| 4 | 2 | Version, 1 |
| 6 | 1 | Frames per second |
| 7 | 1 | Sticks: 1 left, 2 right, 3 both |
| 8 | 1 | LEDs, 24 |
| 9 | 1 | Highest level, 99 |
| 10 | 2 | 0 |
| 12 | 4 | Number of frames |
| 16 | 4 | Length of the show in ms |
| 20 | 12 | First 12 bytes of the SHA-256 of the `.lightshow.json` text |
| 32 | | Frames: for each stick, left first, 24 x R, G, B, one level a byte |

Frame n is the show at n / fps. Three minutes for two sticks at 30 a second are 778 kB. `src/shows/player/frames.ts` reads them. All rules of [Playing a show](#playing-a-show) hold here too.

## Keyframes

**Designed, not built.** For firmware with `interface_version` 5, which would fade all 24 lights on its own. It may still change.

```jsonc
{
  "format": "flightstick-keyframes", "version": 1, "showId": "...",
  "sticks": {
    "left": [{ "at": 0, "fadeMs": 0, "easing": 0, "colors": "base64 of 72 bytes" }],
    "right": null
  }
}
```

- `at` is when the fade starts, in seconds. Send it slightly ahead. A fade starts from whatever is shown.
- `easing`: 0 linear, 1 ease in, 2 ease out, 3 smooth step. The exporter uses 0 and 3.
- `colors` are perceptual bytes, `round(255 * sqrt(srgb_encode(light)))`, because that firmware squares them. Where that would miss the [level](#playing-a-show) of today's firmware by one, the byte next to it is used, so both show the same colour.
- The first keyframe has no fade and is the picture at 0. After it, two are at least 40 ms apart. A fade is at most 16.38 s long and stays within 4 of 255 of the show. Where the show moves too fast for that, there is one keyframe every 40 ms with a fade of 50 ms.
- Still stretches have no keyframes. The player still refreshes for the time to live.

## Checking a player

`show-engine/conformance/` holds pairs of `NAME.lightshow.json` and `NAME.expect.json`:

```jsonc
{ "sticks": "both", "samples": [{ "t": 1, "left": [/* 72 numbers, linear light */], "right": null }] }
```

`null` stands for a stick that is not there. The two builds of the crate agree with these within 0.00001. Another renderer passes with one level of 99.

`levels.json` has the levels of all 256 greys and of a few colours, for the last step of a player.

`media` and `one-screen` have screens, displays and files. `NAME.cues.json` says what they show, worked out by hand: `left` and `right` are `[clip, picture]` or null for the menu, and `displays` has the video of every display that is not muted, or null for black. `clip-vectors.json` has packed clips for a decoder of your own, the same as `src/shows/screen/vectors.json`.

`solid`, `fade`, `sum`, `mirror`, `one-stick` and `left-of-two` were worked out by hand. The others were drawn by the crate, looked at, and frozen: `presets` (all 63), `links`, `paths`, `blends`, `moves`, `guard`, `music`, `no-music`. `repair.lightshow.json` is damaged on purpose, and still version 1; `tests/conformance.rs` lists the notes a reader gives.
