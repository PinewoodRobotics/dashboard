# stick-show

Draws light shows for the two flight sticks: show and time in, linear light for 24 LEDs a stick out.

The same crate runs in the light show studio as WebAssembly and is meant to be linked by the driver dashboard. It is `no_std` with `alloc`, does no input or output, and does not depend on anything outside this folder, so the folder can move to another repository as it is.

The file format, and the rules for a player, are in [`FORMAT.md`](FORMAT.md); the screen clip format is in [`screen-FORMAT.md`](screen-FORMAT.md).

```rust
use stick_show::{Guard, Player, Sticks, light_to_level, read_show};

let read = read_show(&text)?;               // checks, migrates, repairs. read.notes says what was put right
let mut player = Player::new(&read.show, Sticks::Right, Guard::On);
let frame = player.frame(12.5);             // seconds, any order
let levels = frame.right.map(|rgb| rgb.map(light_to_level));
let screen = player.screens(12.5).right;    // Option<[u8; 1024]>. None: the menu of the stick
let videos = player.displays(12.5);         // which video, where in it, how bright, how loud
```

| | |
|---|---|
| `read_show`, `write_show`, `read_pattern`, `write_pattern` | Files. The same show gives the same text |
| `Player` | `frame`, `phase`, `is_guarded`. For a show that changes while it plays: `update`, `set_music`, `set_clip` |
| `Player::screens`, `Player::displays` | What the stick screens and the big displays show at a time. Videos are only timed, never read |
| `Clip` | A packed screen clip. `open` checks all of it, after that `picture` cannot fail |
| `read_manifest`, `write_manifest`, `is_safe_path` | The manifest of a package |
| `displays()` | The big displays and their sizes |
| `catalog()` | Patterns, their controls, 63 presets, 16 palettes, 6 moments |
| `light_to_level` | One channel of light as the stick takes it, 0 to 99 |
| `layout()` | LED table: position, part, mirror image |
| `vary` | A variation of a look |
| `bake` | Feature `export`: frames of levels for testing |
| `keyframes` | Feature `next-f2`: fades for firmware that is designed and not built |

## Levels

`frame` gives linear light, and all blending happens in it. `light_to_level` is the last step of a player: `byte = round(srgb_encode(light) * 255)`, then `level = round(byte * 99 / 255)`. A picked colour gets the levels that the host tool gives it: `#55e600` is (33, 89, 0), `#010101` is (0, 0, 0), `#ffffff` is (99, 99, 99). `bake` and `keyframes` follow the same rule.

`frame` and `screens` take `&mut self` only for a cache. The same time always gives the same picture.

## Data

`data/` is compiled in: `layout.json` (LEDs), `kinds.json` (patterns and controls), `presets.json`, `palettes.json`, `moments.json`, `displays.json`. A preset lists only what differs from the defaults.

## Tests

```sh
cargo test --features export,next-f2
cargo run --example levels -- conformance/solid.lightshow.json 1.0
```

`conformance/` is for every renderer of the format, see FORMAT.md. After a deliberate change of the drawing rules, `FREEZE=1 cargo test --test conformance` writes the expected pictures again. Released looks keep their pictures: a new way of drawing gets a new `rev`.

## Building for the browser

From `sim/`: `pnpm build:engine`. It needs the Rust target `wasm32-unknown-unknown` (`rustup target add wasm32-unknown-unknown`) and nothing else: `wasm/` exports plain C functions. The result in `src/shows/engine/pkg/` is committed, and a test fails when it is older than the sources.

## Licence

MIT, see `LICENSE`. It covers this folder only.
