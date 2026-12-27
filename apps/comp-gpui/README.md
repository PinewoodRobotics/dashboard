# comp-gpui

GPUI port of the competition dashboard. `crates/app` and `crates/dash-core` hold the dashboard;
the crates below are the 3D bridge, which shows views rendered by a separate process inside GPUI
through shared GPU textures: IOSurfaces on macOS, named D3D12 textures on Windows (see
[Windows](#windows)).

## Running the dashboard

```sh
cargo build --release -p app -p renderer      # comp-gpui looks for comp-renderer next to itself
target/release/comp-gpui                      # the robot of the saved connection settings
target/release/comp-gpui --nt-host=HOST       # another robot or simulator
target/release/comp-gpui --fixture=disabled   # one frozen state, names in crates/app/src/mock.rs
target/release/comp-gpui --replay run.wpilog  # a recorded run, see Replay below
```

Without `--fixture`, `--nt-down` or `--replay` the dashboard connects to the robot, so pass `--fixture=NAME`
for any dev or scripted run. `--live` is still accepted and changes nothing.

The heads-up window is the 3D view and nothing over it. `comp-renderer`
starts before GPUI does, on its own threads. Until its first frame the window shows a still of the
parked robot by the same camera, or black while the robot drives. If the renderer crashes it is
started again; if it or the models are missing, only the log says so and the rest works.

- **Robot data** is the robot's `/dash` contract, read in
  `crates/dash-core/src/dash`: the robot's drive state, match clock, pose, rolling path and autos.
  The robot says who drives, FSD included; `--fixture` and `--replay` feed the same model. Autos are
  selected with one `/dash/cmd` per tap, each with a fresh nonce, and shown as confirmed only once
  the robot acknowledges it and reports the auto.
- **Chimes**: two soft notes a whole tone up when an AI takes the robot (autonomous starts, FSD
  engages), and the same first note then a whole tone down when a driver takes it back from the AI. None at launch, on a reconnect or while parked.
  The sound is made in `crates/dash-core/src/chime.rs` and played on its own thread by
  `crates/app/src/chime.rs` (NSSound on macOS, PlaySound on Windows); `--mute` turns it off and
  `cargo run -p dash-core --example chime_wav -- DIR` writes both as WAV files.
- **Models** are not in git. The set is `models/light/robot-close.glb` (parked or near),
  `robot-drive.glb` (camera farther than 2.5 m) and `field.glb`; the robot is the team's 2026 robot
  as it ran at CalGames. A packaged build looks for the same three files in `models` beside the
  executable, or in the app's `Contents/Resources/models`, before `models/light`.
  `PWRUP_ROBOT_GLB`, `PWRUP_ROBOT_DRIVE_GLB` and `PWRUP_FIELD_GLB` name any other file.
- **Displays**: each window covers the display of exactly its size, or the one Settings > Visual's
  HUD Display and Touchscreen Display name. `--hud-display=N` (counting from 1) or
  `--hud-display=NAME` (part of the display's name, e.g. `sidecar` for an iPad) puts the HUD on
  another display for this run without saving it. On a display or window that is not 16:9 the HUD
  keeps its 1920x1080 layout, scaled to fit and centred between black bars; the 3D view renders
  only the 16:9 area, at the display's pixel density, and touches in the bars do nothing. A drag
  turns the view by the same angle per design pixel at any scale.
- **Flightstick LEDs**: one thread (`crates/app/src/sticks.rs`) finds every 10f5:7055 stick in
  PC mode, opens it shared with the Driver Station, and writes nothing until the F2 status pages
  (interface_version 3 or later) have been seen. It runs one `stick_led` engine per stick: the
  stick whose USB serial is `sticks.rotation_serial` in the settings is the rotation stick, any
  other drives. While the robot is not enabled the animation goes out at 30 Hz, and at 20 Hz
  while it drives itself (AUTO, FSD). In HUMAN and the other enabled states a change of state
  plays out at 30 Hz from the tick it happens, without the stick and button highlights, and then
  only the still look goes out, every 500 ms, so the LED traffic costs the driver's input almost
  nothing. Entering HUMAN (enabling, a takeover, AUTO to teleop) sends green in a 0.6 s wave
  from where the stick is pushed, or else the side in front of the driver, across the base and
  up the grip, with the old look going dark just ahead of it. A held drive state does not count
  as enabled once the link is down (at once for no link, after the 1 s grace for a stale one):
  the waiting spinner goes out at 30 Hz, and the connect sequence plays when the link is back.
  The rates are in
  `flightstick::backend::rates`. Frames carry a 2 s TTL and LED_RELEASE goes out on
  quit, so the stock lights return either way. `--no-stick-leds` or the Visual app's Flightstick
  LEDs switch turns it off. `--stick-viewer[=SECONDS]` prints the axes and pressed buttons of
  every stick without writing to it. The protocol and its byte-32 guard are in
  `crates/dash-core/src/flightstick`.
- `--log-3d=SECONDS` prints frame rates, GPU time and frame age of the view, and how many presents
  since launch showed the same 3D frame as the one before (`repeated total`).
- The still has to be drawn again when the parked camera, the look or the robot changes:

```sh
cargo run --release -p renderer --example parked_still -- crates/app/assets/field/parked.png \
  --robot models/light/robot-close.glb --robot-far models/light/robot-drive.glb \
  --field models/light/field.glb
```

On an M1 Pro with both windows open (HUD 1920x1080 at 120 fps, quiet Mac, a simulated lap):

| | light models | originals |
|---|---|---|
| both windows drawn, ms after launch (330 without 3D) | 338 | 345 |
| first live 3D frame, ms after launch | 435 | 941 |
| frames shown per second | 119 | 118 |
| GPU ms per frame, `render_run --timing`, median / p95 | 2.6 / 3.6 | 7.7 / 8.7 |
| memory footprint of `comp-renderer`, MB | 570 to 660 | 1,580 |

SF Symbols are drawn from SVG outlines (`crates/app/assets/sf`), not as SF Pro text, so they
rasterize the same on macOS and Windows. `uv run tools/sf-symbols/export.py` regenerates them and
`crates/app/src/icons/glyphs.rs` from the bundled `SF-Pro-400.ttf` after a code point is added to
the `sf` module in `crates/app/src/icons.rs`. SF Pro stays bundled as a text font for the
placeholder screen.

### Replay

`--replay FILE.wpilog` plays a run recorded by ntcore's NT-to-DataLog logger (the robot's or the
simulator's log) on the same HUD and touchscreen, and never connects to a robot. The `NT:/dash/*`
and `NT:/.schema/struct:Dash*` entries are fed to the same `DashModel` by their timestamps, each
being both the value's server time and its arrival, so staleness, the path and the camera moves
behave as they did live. Other entries are ignored. The touchscreen sends no commands.

- The reader (`crates/dash-core/src/wpilog.rs`) follows allwpilib's `datalog.adoc` 1.0. A file that
  ends inside a record, as when the robot loses power, plays up to its last whole record.
- `crates/dash-core/src/dash/replay.rs` keeps a copy of the model every 2 s of the log, none inside
  gaps and at most about 2048 in all, so a seek (no control offers one now) replays few records: well under a millisecond on a 3
  minute log, and the same model as playing up to that moment.
- A hello or schemas stamped more than 7 days outside the run, as by a logger that mixes the real
  clock with the run's, count as there from its start. Other `/dash` values more than 7 days apart
  are refused with an error.
- It plays once from the start at normal speed, with chimes, and stops at the end. The screens have no
  replay controls and do not say that it is a recording; the F3 overlay does.

`cargo test -p dash-core replay` checks the simulator's sample log when `.specs/pwrdrive/sample_seed1.wpilog`
exists (or `PWRUP_SAMPLE_WPILOG` names another), and a generated 3 minute log either way.

## PathPlanner autos

The robot's PathPlanner files are copied raw into `data/pathplanner/`, and every auto is precomputed
into `data/autos/` (sampled trajectories, event intervals, mechanism timeline) with the official
PathPlannerLib, so the dashboard never generates trajectories itself. `crates/dash-core/build.rs`
compiles the export into the binary, so new autos need a new build.

```sh
../../scripts/sync-pathplanner-from-fir.sh --gpui-only            # dry run, writes nothing
../../scripts/sync-pathplanner-from-fir.sh --gpui-only --apply    # copy from FIR and export
```

It needs `uv`, `rsync` and a checkout of the robot project (`SOURCE_ROOT` names its PathPlanner folder).
Trajectories come from the robot's own Java PathPlannerLib through `tools/pathplanner/run_java_dump.sh`,
which needs the WPILib 2027 JDK (`SIM_JAVA_HOME`, default `~/.wpilib/2027_alpha7/jdk`). Without it the
script keeps the last dump, which is fine while the paths are unchanged.

Command timing models live in `data/auto_commands.json`, display names and descriptions in
`data/auto_meta.json`. A `dash-core` test fails when the raw files change without a re-export, so commit
`data/pathplanner`, `data/autos` and `tools/pathplanner/java_trajectories.json` together. To compare a
preview with a logged autonomous run:

```sh
uv run --script tools/pathplanner/compare_auto_log.py /path/to/akit_log.wpilog
```

On Windows, Git Bash has no `rsync`: take `rsync.exe` and its DLLs from MSYS2 (`pacman -S rsync`) and
put them in Git's `usr\bin`.

## Packaging

```sh
cargo build --release --target aarch64-apple-darwin -p app -p renderer
cargo run -p bundle -- --target aarch64-apple-darwin --models models/light --out dist
```

`crates/bundle` makes `pwrup-dashboard-<version>-<os>-<arch>.zip` from a release build, the version
being `crates/app`'s. For macOS (on a Mac, `aarch64-apple-darwin` or `x86_64-apple-darwin`) it holds
an ad-hoc signed `PWRUP Dashboard.app` with `comp-renderer` and the models inside, and a README.
For Windows (`x86_64-pc-windows-msvc` or `aarch64-pc-windows-msvc`) it holds a `PWRUP Dashboard`
folder with both executables, `models`, a README and, given `--dxc-dir`, `dxcompiler.dll` and `dxil.dll`.
`--bin-dir` points at the binaries when they are not in `target/<triple>/release`; `--help` lists the rest.
The user READMEs are `packaging/*/README.txt`.

A release `comp-gpui.exe` is a GUI program: no console window, and `comp-renderer` starts without one
either. Started from Explorer or Finder (no stderr), the app writes its output and the renderer's to
`%LOCALAPPDATA%\PWRUP Dashboard\logs\comp-gpui.log` or `~/Library/Logs/PWRUP Dashboard/comp-gpui.log`,
keeping the run before as `comp-gpui.previous.log`. Debug builds stay console programs.

The icons come from `packaging/icon.svg` (the dock logo on a plate): `cargo run -p app-icon` renders
`packaging/macos/AppIcon.icns` and `packaging/windows/comp-gpui.ico`, which `crates/app/build.rs`
embeds in `comp-gpui.exe`.

### Releases and CI

`.github/workflows/comp-gpui.yml` runs on pushes and pull requests that touch this app or the
path-overview GIFs:

- **Tests** on macOS and Windows x64: `cargo test` for the workspace, minus `gpui-pre-apple` (its
  own tests include fonts that are not vendored) and `renderer`'s `shared_slots` test (it needs a
  GPU).
- **Builds** of `aarch64-apple-darwin` on `macos-15`, `x86_64-pc-windows-msvc` on `windows-2025`
  and `aarch64-pc-windows-msvc` on `windows-11-arm`, each bundled as above with DXC from Microsoft's
  DirectXShaderCompiler release (version and checksum pinned in the workflow). The zips are
  workflow artifacts for 7 days.
- **Release**: pushes to `main` replace the assets of the
  [comp-gpui-latest](https://github.com/PinewoodRobotics/dashboard/releases/tag/comp-gpui-latest)
  release, move its tag to the pushed commit and mark it as the repo's Latest release. Pushes to
  `gpui-comp-dashboard` publish it as a prerelease, only until `main` has first published it.

CI gets the models from the
[comp-gpui-models-v3](https://github.com/PinewoodRobotics/dashboard/releases/tag/comp-gpui-models-v3)
release (`gh release download comp-gpui-models-v3 -D models/light` fetches them for a checkout).
New models go in a new release, `comp-gpui-models-v4` with the same three file names, and
`MODELS_TAG` in the workflow then names it. The Windows zips are built and packaged in CI but not
run there.

## 3D bridge

| Path | What it is |
|---|---|
| `crates/protocol` | Host <-> Godot messages: newline-delimited JSON over loopback TCP |
| `crates/camera-rig` | Heads-up view camera as pure math: human, AI and parked framings and the moves between them |
| `crates/host` | Library (`Bridge3d`, `View3d`) plus the spike shell binary `host` |
| `crates/godot-bridge` | GDExtension: IOSurface / D3D12 rings, `texture_create_from_extension`, queue fence, socket |
| `crates/godot-launch-hook` | Dylib injected into Godot: no Dock icon, no focus stealing, dies with the host (macOS) |
| `crates/renderer` | `comp-renderer`: headless Bevy process that can stand in for Godot, see [Bevy renderer](#bevy-renderer) |
| `crates/drive-sim` | Simulated mode, pose and planner for the heads-up view, as protocol messages, for the spike shell and the renderer examples; neither the dashboard nor the renderer library depends on it |
| `crates/probes` | Phase 1 IOSurface probe, `win_share_probe` for D3D12 to D3D11 sharing |
| `godot/` | Godot 4.7 project: producer loop, views, and its orbit, CAD lighting and material scripts |
| `vendor/gpui-pre-apple` | gpui-pre-apple 0.3.12 with `vendor/patches/gpui-pre-apple.diff` applied; the diff also drops macOS font-smoothing dilation, so text rasterizes like Chrome with `-webkit-font-smoothing: antialiased`, and builds the shaders once, on a background thread from launch, for all windows |
| `vendor/gpui-pre`, `vendor/gpui-pre-windows` | 0.3.12 with `vendor/patches/gpui-pre.diff` and `gpui-pre-windows.diff`: `surface()` draws named shared textures on Windows; raw `TouchEvent`s reach window listeners, which can claim a touch from GPUI's gesture recognizer, and Windows touches become them (see [Touch input](#touch-input)) |
| `vendor/gpui-pre-macos` | gpui-pre-macos 0.3.12 with `vendor/patches/gpui-pre-macos.diff`: direct touches from touch displays and Sidecar on macOS 27 become `TouchEvent`s, and the platform starts that shader build |
| `vendor/bevy_render` | bevy_render 0.20.1 with `vendor/patches/bevy_render.diff`: on macOS the pipelines a frame needs compile in parallel, on all but three cores, instead of one after another; the frame still waits for them |

### Running

```sh
export PATH=$HOME/.cargo/bin:$PATH
cargo build --release -p host -p godot-bridge -p godot-launch-hook
target/release/host                                    # spike layout: robot view, minimap inset, drawer
target/release/host --kiosk                            # robot view at exactly 1920x515 device px
target/release/host --help                             # all flags
```

The host copies `libgodot_bridge.dylib` and `libgodot_launch_hook.dylib` from its own target
directory (`target/debug` for a debug host, `target/release` for a release one) into
`godot/bin/` before launching Godot, so build them with the same profile as the host. It runs
Godot's import pass when the project's scripts are newer than its class cache.

Models default to `models/light/robot-close.glb` and `../comp/cad-assets/field-2026.glb`, loaded
at runtime with GLTFDocument (the field's staged Fuel nodes are dropped, as in the web minimap).
`PWRUP_ROBOT_GLB` and `PWRUP_FIELD_GLB` point elsewhere. `GODOT_BIN` overrides
`/opt/homebrew/bin/godot`, `PWRUP_GODOT_ARGS` passes extra producer flags such as
`--max-ahead N`, and `GODOT_ARGS` passes engine flags such as `--gpu-validation`.

### How it works

- **One Godot process** renders every view of every window. `Bridge3d` supervises it: spawns
  it with the launch hook, forwards its messages to views, and respawns it when it exits. Each
  `View3d` keeps the CVPixelBuffer it is showing, so after a crash the last frame stays up, and
  views reopen at their current size when the new process connects. Godot sends no frames for a
  view until its models are loaded, so the old frame stays through the reload.
- **Views** (`OpenView`, `Resize`, `SetActive`, `CloseView`) each own a SubViewport and a ring
  of four global IOSurfaces. A Godot tick renders only the active views whose next frame is due,
  so the robot view and the HUD minimap run at independent rates. One `force_draw` renders them,
  each view's `texture_copy` into its ring slot is recorded, a second `force_draw` submits the
  copies, and an empty command buffer's completion sends `Frame`. The host acks the frame it
  paints; the producer never reuses the displayed or previously displayed slot.
- **Resize**: `View3d` measures its element in device pixels every frame. A change is
  debounced 150 ms, then Godot builds a new surface generation at that size. Meanwhile the
  previous generation is drawn cropped to cover the element (aspect kept). Once settled the
  frame is exactly the element's size.
- **Input**: a press on the view element (hit-tested, so GPUI content over it, such as the
  drawer, takes the press) captures the pointer until release. Mouse down/move/up, wheel (as
  Chromium WheelEvent deltaY) and trackpad pinch become `Pointer` messages, which Godot turns
  into InputEvents for the copied `OrbitInput.handle`, driving the copied `OrbitCamera` with its
  OrbitControls damping, presets and idle return. `Pointer` carries `kind` (Mouse/Touch), `id`
  and `phase`, and Godot already maps touches to InputEventScreenTouch/Drag; the host does not
  produce touches yet. Each Pointer carries a host stamp that `Frame` echoes back.
- **Timing at present**: the vendored renderer adds `set_surface_present_observer`, called from
  each drawable's presented handler with the surfaces it drew and `presentedTime`. Frame age is
  measured from Godot's fence to that present, and input latency from the host stamp to it.

### Measurements

MacBook Pro M1 Pro (Metal, Apple7 GPU), Godot 4.7.2, release build, `--kiosk` (robot view
1920x515 device px, MSAA 2x, driver robot view camera), HUD minimap view 716x436 px at 30 fps
when on, scripted drag and wheel input during the run (`--demo-input`). Values are medians of
the overlay over the last two thirds of 34 s runs.

| Models | Views | Robot fps produced / shown | Godot CPU ms | Tick wall ms | GPU ms | Frame age at present ms | Input to present ms | Host fps |
|---|---|---|---|---|---|---|---|---|
| none (empty scene) | robot @120 | 120 / 95 | 0.4 | 1.8 | 1.7 | 19 | 26 | 120 |
| raw GLTFDocument | robot @120 | 77 / 73 | 2.2 | 12.6 | 10.8 | 46 | 65 | 78 |
| raw GLTFDocument | robot @120 + minimap @30 | 40 / 40 | 5.6 | 24.1 | 18.7 | 46 | 80 | 41 |
| merged | robot @120 | 82 / 50 | 1.0 | 11.4 | 10.8 | 26 | 58 | 83 |
| merged | robot @120 + minimap @30 | 51 / 51 | 1.7 | 19.1 | 17.8 | 46 | 75 | 51 |
| merged | robot @60 | 60 / 48 | 1.1 | 11.7 | 10.8 | 43 | 58 | 60 |
| merged | robot @60 + minimap @30 | 52 / 51 | 1.1 | 16.9 | 16.2 | 46 | 72 | 59 |

With the minimap on it held 30 / 30 fps in every run, at 46 ms frame age; its GPU ms read
20 to 23 because a tick that draws both views fences both.

- *raw*: the earlier robot's `Robot-Full.glb`, decoded from Draco (2929 mesh instances, 3221 surfaces,
  13.0 M triangles) and `field-2026.glb` (2473 instances, 2511 surfaces, 4.0 M triangles after
  dropping Fuel). *merged*: the same triangles joined per rig node and material
  (robot 7 instances / 127 surfaces, field 1 / 27).
- **Godot CPU ms** is the CPU time of Godot's main thread during the tick
  (`CLOCK_THREAD_CPUTIME_ID`). **Tick wall ms** is the same tick in wall time; the difference
  is RenderingDevice waiting for the previous frame's GPU work. **GPU ms** is from the tick's
  submit to the fence after the copies. Godot's own viewport GPU timestamps read 0 on Metal.
- The scene is GPU bound on triangles: 13 M robot triangles cost about 10.8 ms at this size,
  and the minimap draws the robot again. Merging meshes only saves CPU (draw calls), not GPU.
  Robot LODs, or a decimated robot in the minimap, are the lever.
- Frame age has a floor of about 19 ms even for an empty scene (the frame waits for GPUI's next
  display-link frame, then for the present after it, at 120 Hz). When Godot keeps the GPU busy,
  GPUI's frame queues behind Godot's work and age rises to about 45 ms.
- Shown fps is below produced fps when Godot and GPUI run at similar unsynchronized rates and
  two frames land between GPUI frames. Capping frames ahead (`--max-ahead 1`, Godot waits for
  each ack) made it worse in a merged robot @120 run: 46 to 55 fps at 43 to 46 ms frame age,
  against 86 to 88 fps at 9 ms ring-limited, so the default stays ring-limited.
- Models load in about 3 s (merged robot) and 0.8 s (merged field), 3 to 7 s each raw. After
  `kill -9` of Godot the host kept showing the last frames (overlay: `godot pid -`,
  `restarts 1 (last exit: signal: 9 (SIGKILL))`), a new Godot started at once and resumed the
  views after its models loaded, about 4 s later. `kill -9` of the host makes Godot exit
  within 0.6 s.

### Bevy renderer

```sh
cargo build --release -p host -p renderer
export PWRUP_ROBOT_GLB=$PWD/models/light/robot-close.glb
export PWRUP_FIELD_GLB=$PWD/models/light/field.glb
target/release/host --renderer bevy                    # Godot stays the default
cargo test --release -p renderer                       # shared slots, colors, resize; needs a GPU
cargo run --release -p renderer --example fake_host -- robot 1920x515 120 8 robot.png \
  --robot $PWRUP_ROBOT_GLB --field $PWRUP_FIELD_GLB    # no window: one frame as PNG, and rates
```

`comp-renderer` speaks the same protocol and fills the same IOSurface rings, so `Bridge3d` and
`View3d` do not know which one runs (the overlay and log still say "godot"). `PWRUP_GODOT_ARGS`
reaches it too: `--max-ahead N`, `--gpu-frames N` (frames queued on the GPU, default 2),
`--color-bars` (test chart instead of the robot) and `--log-stats`.

Frames are timed to the host's paints. Each `Ack` says how long the frame waited before it was
painted and the display's refresh interval, and the renderer moves its next frames, by at most
0.5 ms each, until they are ready 5.2 ms before the paint that shows them (`pace.rs`), or half a
refresh on a display that refreshes faster. It draws no more often than the display refreshes, and
learns the display's true rate from the paints, since Windows says 59 Hz of a 59.94 Hz display.
When it misses two paints within a second, on a busy computer, it draws two frames for every refresh
of a 60 Hz display for 5 s, so that a late one has another to stand in for it.
Once nothing in the scene has changed for 2 s it draws only every 0.5 s, until something does, which
it draws at once. Its clock is not the display's: without this the two drifted against each other,
and while frames landed near a paint they alternately missed it and doubled up, so one frame was
shown twice and the next never. On the M1 Pro with the heads-up window at 120 Hz, traced at every present over 50 to
90 s runs (2026-12-20), that showed the same frame twice 0 to 1,070 times a minute depending on
where the two clocks happened to sit, median 180, with a simulated lap and with a fake robot alike.
Timed to the paints it was 0 to 11 a minute, and 0 in both final runs.

Its robot view, which the dashboard does not use, is a prototype. The camera is fixed at the Overview
preset: pointer stamps are echoed, but input moves nothing. Materials are Bevy's standard ones, not the Godot project's CAD shader. GLB
files must be uncompressed (no Draco).

On Windows it draws with Direct3D 12 into named shared textures, as the Godot bridge does. Extra
pieces there:

- `--debug-layer` (through `PWRUP_GODOT_ARGS` with the host) turns on Direct3D 12's own checks and
  prints what they find. It needs the Graphics Tools optional feature and says so if that is missing.
- `dxcompiler.dll` and `dxil.dll` of the same architecture beside the exe make shaders compile with
  DXC, otherwise Windows' slower FXC is used. The choice is printed; `WGPU_DX12_COMPILER=fxc` forces it.
- `fake_host robot 1920x1080 60 600 out.png --compare` reads every frame back and saves each one
  that differs from the first, which catches flicker without anyone watching.

It has run in the dashboard on the team's Snapdragon laptop (see [Tried on the laptop](#tried-on-the-laptop)).
The tests have run on x64 Windows 11 with the software GPU (WARP) only: `cargo test --release -p renderer`
gives the right pixels there, but two of the tests also ask for frame rates WARP cannot reach.

Same machine, models and settings as above, both renderers measured on 2026-12-19. Each value is the
median of three runs' medians, renderers alternating, with other CPU work on the machine (load
average 6 to 13).

| Renderer | Views | Robot fps produced / shown | Main thread CPU ms | Tick wall ms | GPU ms | Frame age at present ms | Input to present ms | Host fps |
|---|---|---|---|---|---|---|---|---|
| Bevy | robot @120 | 120 / 110 | 1.7 | 1.8 | 7.4 | 12 | 21 | 114 |
| Godot | robot @120 | 87 / 46 | 0.5 | 11.1 | 10.9 | 2 | 23 | 87 |
| Bevy | robot @120 + minimap @30 | 110 / 77 | 2.0 | 2.3 | 6.7 | 10 | 29 | 108 |
| Godot | robot @120 + minimap @30 | 54 / 53 | 0.7 | 18.1 | 17.8 | 46 | 73 | 54 |

- Shown fps and frame age here predate a fix to the overlay. Above roughly 60 fps it read shown fps
  too low and frame age far too low: it showed 4 to 15 ms where a trace of the heads-up view gave 46.
- The minimap held 30 / 30 fps with both, at 46 to 48 ms frame age.
- Bevy's GPU ms leaves out time spent queued behind its own previous frame. Godot's camera orbits
  during the scripted input and Bevy's does not, so the two draw different angles.
- Load, robot / field: Bevy 0.6 / 0.2 s (slowest 1.4 / 0.5), Godot 2.8 / 0.7 s (slowest 3.4 / 1.1).
  Peak memory footprint: Bevy 1.8 to 1.9 GB, Godot 3.8 to 3.9 GB.
- After `kill -9` the last frame stays up and new ones arrive 1.2 to 1.4 s later (Godot: 3.9 s).
  The process has no window and no LaunchServices entry, so no Dock icon and no activation.
- The host sometimes settles at 60 fps with a 43 ms frame age while Bevy produces 120. It held for
  one whole run before the schedules moved to one thread, and for 2 of 69 samples since.
  `--gpu-frames 1` did not show it, but produces 89 fps instead of 110 with the minimap on.

#### Heads-up scene

```sh
# with the two model variables above
target/release/host --renderer bevy --heads-up --demo-drive    # 1920x1080, simulated run, looped
cargo run --release -p renderer --example render_run -- OUT_DIR --stills 5,11 \
  --robot $PWRUP_ROBOT_GLB --field $PWRUP_FIELD_GLB            # offscreen MP4 and PNGs; --red for red
cargo run --release -p renderer --example driving_look -- OUT_DIR \
  --robot $PWRUP_ROBOT_GLB --field $PWRUP_FIELD_GLB            # the four poses the look was designed at
```

`render_run --timing` prints the GPU and CPU time per frame instead, and `--renderer PATH` runs
another build of `comp-renderer`.

Field and robot in one view, with `camera-rig` choosing the camera, the field fade and the path
color. It is drawn from two messages, `Drive` (mode, alliance, pose) and `PlannedPath`, which the
host sends with `Bridge3d::set_drive` and `set_planned_path`. `drive-sim` feeds them in the spike
shell, `crates/app/src/robot3d.rs` in the dashboard.

- The look is matte clay: `look.wesl` lights every surface with one strong, high key light from the
  side of the field, a dimmer sky and a faint light from the far side, adds it up linear and rolls
  bright highlights off to white, so a color in the code is close to that color on the screen.
  Across the carpet beyond 8 m from the camera everything fades into the pure black behind the
  field, so far walls recede. The carpet ends under the guardrails and the driver station walls, and
  the floor beyond, with the tape on it, is pure black. `look.rs` holds the palette: light warm
  grays for structures, quieter gray guardrails, team colors, and the robot's driving colors: its
  own CAD colors at 60% chroma between a dark and a light end, and the bumper in the display brand
  green #70CD35, which shows exactly on its lit top. Parked, the robot wears its CAD colors under the
  same light, and its clear sheets cover 20% of what is behind them. Other robots are near-black
  pucks with bumpers in a red and blue a little stronger than the field's. One that is less than 50%
  sure is a see-through pane with a wider bumper: it writes no depth, so it hides nothing behind it.
  50% decides for a new track only. After that a solid one stays solid down to 40% and a pane turns
  solid from 60%, or tracks that hover around 50% would flicker.
  Tracks can stand in one another. Which top is over the other then never depends on the camera
  or on depth, whose values are the same: unsure ones go over solid ones, newer ones over older
  ones, and two that touch keep their order until they part (`painted` in `others.rs`).
  `camera-rig`'s settings hold the cameras and the path colors, which `path_line.wesl` calms a
  little.
- A hub, tower or wall does not change at all while the robot is in view, and a trench never does
  (`sight.rs`). Once one hides more than a quarter of the robot and stands clear of it, it clears
  where it covers the robot, down to 15%, judged per pixel against the robot's box with soft edges
  (`clearing` in `field.wesl`), the more the farther it is from the robot. It fades out as a whole
  only while it hides the robot and the camera is within 0.5 m of it, gone at 0.15 m. What can hide
  the robot is the body of the hub and the foot and beam of a trench, not poles or signs
  (`bodies_of` in `field_parts.rs`); of a structure other than a trench, whatever comes within
  0.25 m of the camera gives way to it. All of it follows where the camera and robot are, without
  timers, so nothing pops while the camera turns around the robot. Where a structure that is drawn
  mostly solid hides the robot, it draws the robot's bumper outline over itself, a
  thin bumper-green rounded rectangle with a faint fill that fades out upward (`outline` in
  `field.wesl`). A cleared surface, the rest of the field, another robot and the robot itself never
  show it. The
  path is hidden behind structures like the carpet is. A faded structure
  takes the color behind it instead of its own, and clear panels draw only their front surface, so
  neither shows as a pale sheet. `field_parts.rs` finds them by position (`field_places.rs`), so it fits the
  2026 field only. `field_holes.rs` fills bolt holes and drops bolt heads on flat panels as the field
  loads, which would otherwise show as rows of dark specks, and the sections of the guardrails are
  drawn on until they meet (`RAIL_ENDS_M`).
- `field-light.png` and `field-light-floor.png` hold how much sky and key light reaches each place
  on the field, which gives the soft shade beside and under structures. For the carpet they also
  hold the light without the structure that shades it most, named in `field-light-floor-caster.png`,
  so the shade of a structure fades out with it. The robot takes its light from the carpet under it
  with every structure in place, so it stays in the shade of a structure that has faded.
  They are baked from the 2026 field by
  `cargo run --release -p renderer --example bake_field_light -- models/light/field.glb` in about a
  minute and a half, and have to be baked again when the field model or the key light changes.
- The path is 0.70 m wide and narrows as it fades out at its far end.
  It starts where the robot covers both corners of its square end, and narrower if the robot is
  beside it. A rolling path (`PlannedPath { rolling: true }`) bends into the next within 0.1 s
  near the robot; from 1 m to 3 m out it shifts to following the average of the last few, which
  steadies predictions that swing out for one update. It is always drawn to its end: fading it out
  where predictions disagree made that end pump in and out. Where bending would sweep it over
  ground that neither path crosses, as when the next one goes around the other side of a hub or
  turns back, its far end pulls back to where the two part within 0.08 s and the next grows from
  there within 0.16 s (`path_line/change.rs`). A whole route fades out before the next fades in,
  as does a path that starts more than 1.5 m away, so only one path is ever drawn.
- What it shows (`robot3d.rs`): while AUTO, FSD or a person on a robot that offers FSD drives,
  the robot's own `/dash/path`; in AUTO, if the robot has sent none, the next 3 s of the selected auto,
  cut from it where the robot is (`dash-core/src/path_ahead.rs`); while the touchscreen previews an
  auto before the match, its whole route; nothing while parked, holding, faulted or stopped. In the spike shell's
  `--demo-drive` and in `render_run` the simulated planner predicts 3 s ahead ten times a second:
  gray while the person drives, what it would do if engaged, blue once it drives, with a new goal
  and a takeover as replans.
- On a bump the robot is raised and tilted until its bumper clears the ground. That comes from its
  pose alone (`ground.rs`), and the camera does not follow it. The bumps are the 2026 field's.
- A pose the robot cannot have driven to is a jump: 1.5 m or 30 degrees from the last sample, or
  0.3 m while only the robot shows or the view changes, when 10 degrees is enough too. The robot
  cuts there, the camera keeps the speed it had and makes what turn is left once, the short way. A
  robot back in contact within 1.5 m glides there with the camera in 0.5 s, so it keeps its place
  in the picture; farther away it cuts.
- One finger or the left mouse button turns the view around the robot, two fingers, the wheel or a
  trackpad pinch zoom it. It holds while a finger is down, and goes home 1 s after the last one
  lifts. The glide and return are the Electron dashboard's (`camera-rig/src/peek.rs`). Every
  view turns all the way round. If the mode or alliance changes while a finger is down, the camera
  moves to the new view once the last one lifts.
- `--demo-peek` with `--demo-drive` plays scripted touches through the window (`render_run --peek`
  does so offscreen), and `PWRUP_GODOT_ARGS=--log-camera` prints the camera's angles every frame.

GPU ms per frame over the simulated run at 1920x1080, drawn back to back, median / p95 (M1 Pro,
2026-12-20): 10.6 / 11.6 before this look, 7.7 / 8.6 with it. The table below is from before it.

M1 Pro, 120 Hz display, MSAA 2x, merged models, window in front, 2026-12-20. Two 37 s runs each on a
quiet machine, from a trace of every presented frame. GPU use comes from two further runs:

| Setting | Shown fps (mean) | Slowest 0.5 s | Gap between shown frames, median / p95 | Robot pose to display | GPU ms | GPU use |
|---|---|---|---|---|---|---|
| `--fps 120` (default) | 97 to 101 | 76 | 8 / 17 ms | 58 ms | 10 | 98% |
| `--fps 60` | 59 to 60 | 54 | 17 / 17 to 25 ms | 56 to 60 ms | 12 to 13 | 68 to 80% |

- About 41 ms of the latency is macOS showing the window's drawable, the same at either rate.
- At 60 the producer's clock is not tied to the display's, so some frames arrive right at a refresh
  and are shown one refresh early or late, or replaced.
- With a second renderer drawing the robot at 30 fps, `--fps 120` showed 91 fps, with the pose 66 ms
  old. The other renderer kept its 30 fps, but its frames took 12.4 ms on the GPU instead of 7.4.
  Use `--fps 60` where the GPU is needed elsewhere or the machine is on battery.

The robot's 13.0 M triangles are most of the GPU time: 7.4 to 8.0 ms alone, nearly the same at
480x270. Other GPU work on the machine took the scene down to 10 to 30 fps.

### Phase 1 issues, resolved

- **Respawn**: see above.
- **Fixed 1280x720 view stretched to fill**: views render at their element's device-pixel size.
  A scripted resize from 2136x1274 to 2616x1464 showed generation 1 cropped while the window
  moved, then one new generation (2) at exactly 2616x1464.
- **Bridge path hardcoded to the release build**: the host copies the bridge from its own
  profile directory. A debug host ran with the debug bridge (same md5 in `godot/bin`).
- **30 fps when inactive**: GPUI throttles it. `WindowOptions::inactive_frame_interval` defaults
  to 33.3 ms in gpui-pre's platform-independent `window.rs`, so Windows has it too. A host
  started from a terminal is also never activated (macOS cooperative activation), so it ran at
  30 fps from the start. It matters on the kiosk: the FRC Driver Station keeps focus through a
  match, leaving the dashboard inactive. The host sets `inactive_frame_interval` and
  `low_power_frame_interval` to `None`. Measured at a 60 fps robot view: 30 host fps with
  GPUI's default whether or not Finder was in front, 58 to 60 with the fix in both cases.
  `PWRUP_GPUI_INACTIVE_THROTTLE=1` restores the default.
- **Frame age measured at frame build**: now measured at present (above); the overlay falls
  back to paint time only when the renderer has reported no present.
- **Dock icon flash**: Godot's OS constructor sets the Regular activation policy before any
  GDExtension loads, and showing its main window runs an activation hack that makes the process
  a foreground app again. `godot-launch-hook`, loaded with `DYLD_INSERT_LIBRARIES` (Godot.app
  allows DYLD variables), turns Regular into Accessory and makes
  `-[GodotApplication activateApplication]` a no-op before Godot's `main` runs. `lsappinfo`
  sampled every 50 ms reads `Foreground` for the whole run without it and `UIElement` for the
  whole run with it.

### Known limits

- A window entirely covered by another gets no display-link frames, so it stops acking and
  Godot stops rendering its views until it is uncovered. The second window opens offset from the
  first for that reason.
- The robot view's camera uses the DRIVER preset, which has pan off, so a two-finger
  pan reaches Godot but only its pinch part moves the camera, as on the web driver view.
- With Godot, Windows has run only in a Windows 11 ARM64 VM without a GPU; see below for what still
  needs the laptop.

## Touch input

Platforms report touches as GPUI `TouchEvent`s (id, phase, position). The patched core hands
every one to window listeners (`window.on_mouse_event(|e: &TouchEvent, ..|)`) before its own
gesture recognizer, and a listener that calls `prevent_default()` on `Started` claims that touch,
so GPUI synthesizes no taps, scrolls or long presses from it.

- **macOS 27**: AppKit delivers direct touches (touch displays, Sidecar iPads on iPadOS 27) only
  to gesture recognizers; `NSResponder`'s `touches*WithEvent:` never see them. When
  `isOperatingSystemAtLeastVersion(27)` holds, `vendor/gpui-pre-macos` adds a
  `GPUIDirectTouchRecognizer` (an `NSGestureRecognizer` with `allowedTouchTypes =
  NSTouchTypeMaskDirect`) to the window's view. It maps each `NSTouch.identity` (compared with
  `isEqual:`) to a fresh `TouchId`, converts `locationInView:` (view points, which are GPUI
  pixels, so no backing scale applies) to top-left coordinates, and cancels whatever is still down
  when AppKit resets it. It must not call `coalescedTouchesForTouch:`, which raises for direct
  touch events and aborts the app. The recognizer begins on the first touch, which claims the
  touches from AppKit, and while any touch is down the view drops mouse, scroll-wheel, magnify,
  swipe and pressure events so promoted input cannot act twice. Older macOS installs nothing and
  behaves as before.
  Pressure and predicted positions are not reported (AppKit has neither for direct touches).
- **Windows**: `vendor/gpui-pre-windows` turns the `WM_POINTERDOWN`, `UPDATE` and `UP` messages of
  `PT_TOUCH` pointers into the same events and keeps them from `DefWindowProc`, so Windows makes no
  mouse clicks, pans or press-and-hold right clicks from them. Pen, trackpad and mouse take their
  old paths, but while a finger is down the window ignores the mouse and trackpad, as on macOS.
  Positions come from the unpredicted physical pixel, so negative virtual-screen coordinates and
  per-display scaling work, and coalesced samples become moves. A touch is cancelled when Windows
  cancels it or takes its capture, and when the window is minimized or the display or its scale
  changes. Title bars still get mouse input from touches.
- **Dashboard** (`crates/app/src/input.rs`): the root of each window claims every touch. Presses,
  captures and fingers are kept per window, so the touchscreen and the HUD work at the same time,
  and closing or re-tiling a window cancels only its own touches. Per window, the first
  finger down while none are is primary (the web's `isPrimary`) and is replayed as left-button
  mouse down/move/up with `Source::Touch`, so taps, drags, swipe dismissal, drag scrolling with
  fling, sliders, selectors, the dock's long-press drag gate and text fields behave exactly as
  under `--mouse-as-touch`. A cancelled primary sends `Phase::Cancel` (a swipe snaps back).
  Other fingers do nothing, and none becomes primary until all are up, as in the Electron
  dashboard. The touch test (`--touch-test`) shows every finger on both displays, numbered like
  Godot's indices; a ring on the other display means the touch went to the wrong window.
- **Multi-touch areas**: `input::finger_area(id, |finger, window, cx| ..)` fills its parent and gets
  every finger that starts on it, with its id, until it lifts or is cancelled. Those fingers never
  become mouse events, so the rest of the window still taps and scrolls with one finger meanwhile.
- **3D host** (`crates/host/src/view3d.rs`): a touch that starts on a view is claimed and sent to
  Godot as `Pointer { kind: Touch, id, phase }`; OrbitInput rotates with one finger and
  pinch-zooms and pans with two.

`--mouse-as-touch` still tags mouse input as touch on machines without a touchscreen.

### Checking without a touchscreen

```sh
cargo test -p gpui-pre-macos --lib direct_touch   # NSTouch translation against mock touches
cargo test -p touch-inject --test pointer_touch   # WM_POINTER tracking and coordinates, any platform
cargo test -p app --bin comp-gpui input::         # primary-touch routing, both windows, finger areas
target/debug/comp-gpui --fixture=teleop --screen=touch --windowed --design-size \
  --script="touch-tap 316,1868; wait 600; touch-drag 360,300 360,1000 200; pinch 360,900 100 300"
target/debug/host --demo-touch --no-idle-return   # one-finger rotate, pinch, two-finger pan
```

Script touch steps (design pixels): `touch-down|touch-move|touch-up|touch-cancel ID x,y`,
`touch-tap x,y`, `touch-drag a b [ms]`, `pinch x,y FROM TO [ms]`, `pan2 a b [ms]`. With both
windows open, steps go to the touchscreen until `on hud`, and back after `on touch`. Use
`--settings=PATH` and `PWRUP_SHARED_SETTINGS_PATH` scratch files so runs leave the real settings
alone. Nothing here exercises AppKit's own delivery: that needs a touch display or a Sidecar iPad
on iPadOS 27 (AppKit has no public way to inject direct touches).

### Injecting touch on Windows

`tools/touch-inject` builds `touch-inject`, which plays scripted gestures through a synthetic
touchscreen (`CreateSyntheticPointerDevice` + `InjectSyntheticPointerInput`, so apps receive
genuine `WM_POINTER` `PT_TOUCH` multi-touch), and `touch-oracle`, a topmost window that logs
every pointer message it gets (and, with `--promote-default`, the mouse and `WM_GESTURE`
messages Windows promotes unhandled touch to). No admin rights are needed, but injection only
works from the interactive desktop session: from an SSH session it fails with Access denied.
Windows drops 3+ contacts that land in the same frame, so fingers of one gesture land 25 ms apart
(`--stagger-ms`, minimum 20), then move together. `touch-inject` with no arguments lists the steps.

```powershell
cargo build --release -p touch-inject
target\release\touch-inject.exe --list-monitors
target\release\touch-inject.exe --monitor 1 tap 360 960 pinch 360 960 100 400 300
target\release\touch-inject.exe --report-foreground tap 600 400   # foreground window before/after
```

From the Mac, `tools/touch-inject/run-in-vm.sh NAME ORACLE_ARGS|none INJECT_ARGS` runs both in
the Windows VM's desktop session through a scheduled task and copies the logs to
`target/touch-inject-logs`, for example
`tools/touch-inject/run-in-vm.sh pinch "--seconds 4" "pinch 900 600 100 400 300"`.
Coordinates are physical pixels on the virtual screen (or on `--monitor N`), whatever the scaling
and also where the virtual screen is negative.

The VM has three monitors, standing in for the laptop panel and the two touch displays (set up with
Virtual Display Driver, see the VM's README): monitor 0 is the main 2880x1800 display at (0,0),
monitor 1 a portrait 720x1920 at (2880,0) and monitor 2 a 1920x1080 at (3600,0). Taps and two-finger
pinches with `--monitor 1` and `--monitor 2` reach a `touch-oracle --monitor N` window on that
monitor at the expected screen coordinates. The virtual monitors attach a minute or so after
logon, and their `\\.\DISPLAYn` names can change between runs, so pick monitors by index or position.

#### Windows gestures that take touches away

Two Windows features grab touches before any window sees them. Both are on by default, so turn them
off on the competition laptop:

- Three- and four-finger gestures: with three fingers on one window it gets none of them. Settings >
  Bluetooth & devices > Touch, or `TouchGestureSetting` = 0 (DWORD) in `HKCU\Control Panel\Desktop`.
- Edge swipes: a swipe in from the left edge opened Widgets and the window saw nothing.
  `AllowEdgeSwipe` = 0 (DWORD) in `HKLM\SOFTWARE\Policies\Microsoft\Windows\EdgeUI`.

The dashboard also sets `System.EdgeGesture.DisableTouchWhenFullscreen` on its windows
(`crates/app/src/edge_swipes.rs`). It only works while a window is fullscreen and active, so the
policy is still needed whenever another app has focus. Microsoft documents it up to Windows 10
1703, and it is untested here on Windows 11. Microsoft documents no per-window switch for the
three- and four-finger gestures.

Restart afterwards. The translucent dot Windows may draw under a finger (Settings >
Accessibility > Mouse pointer and touch) does not affect input and is left alone.

### Touch display checklist (macOS 27)

1. Run `comp-gpui --fixture=teleop --touch-test` on the touch displays. Rings sit under each fingertip, also in the
   corners and while dragging (an offset means the coordinate flip is wrong; a 2x error means a
   scale was applied). Three fingers show #0 #1 #2; lifting #0 and touching again reuses #0.
   Then press both displays at once: each keeps its own rings, numbered from #0.
2. Tap the apps button in the dock once: the tray opens once, the mouse cursor does not jump to
   the finger and nothing flashes a hover or a second click (mouse promotion suppressed).
3. Drag the Render Scale slider in Settings > Visual, scroll that page with a flick (it keeps
   gliding), swipe an open app down to dismiss it.
4. With the tray open, a quick drag on an icon does nothing; hold about half a second, then drag
   it onto the dock.
5. Tap the NT Port field: it focuses and the hardware keyboard types into it.
6. Put two fingers on the dashboard and move them: only the first acts; after lifting both, a
   new single tap works normally.
7. Touch with the trackpad or mouse at the same time as a finger is down: the mouse is ignored
   until the finger lifts, then works as before.
8. Trigger a system gesture mid-drag (Notification Center from the edge, Mission Control): the
   drag cancels cleanly (slider settles, swipe snaps back) and the next touch works.
9. In `host`, one finger rotates the robot, two fingers spread and pinch to zoom; drags that start
   on the drawer do not move the camera.
10. Mouse and trackpad clicks, drags, scrolling and pinch behave exactly as before.

## Windows

Written on macOS, then built and run in a Windows 11 Pro ARM64 VM (UTM on an M-series Mac, debug
builds, D3D11 and D3D12 on Microsoft's software renderer WARP, 100% display scaling). See
[Verified in the VM](#verified-in-the-vm), [Tried on the laptop](#tried-on-the-laptop) and [Still needs the laptop](#still-needs-the-laptop);
the checklist below is for the laptop and isolates one layer per step.

### Verified in the VM

- **Build and tests**: `cargo build --workspace` (debug) and
  `cargo test --workspace --exclude gpui-pre-apple` pass. A refused loopback connect takes about
  2 s on Windows (it retries the SYN), so the ws transport test allows that.
- **Probe**: `win_share_probe` prints `pixel=ff0000ff`, both LUIDs match, `format=28`. With
  `--debug-layer`: no D3D11 messages; D3D12 reports two warnings, both benign: the probe's
  clear has no optimized clear value, and `CreateCommittedResource` ignores the `RENDER_TARGET`
  initial state because simultaneous-access resources always start in `COMMON`. So the
  legacy-barrier path below starts in `COMMON` in practice too.
- **Dashboard**: every HUD fixture and touch tab (in the earlier landscape touch layout), at
  `--windowed --design-size`, matches the macOS screenshots except for glyph antialiasing
  (DirectWrite against Core Text): layout, Inter weights, Roboto Mono, SF Symbol SVGs, lucide
  icons, images and the minimap raster all agree. The Visual tab's
  diagnostics read `DirectX 11, GPUI` and the adapter name. Settings fields take Windows
  shortcuts: Ctrl+A, Home, Shift+End, Ctrl+C/X/V (through the Windows clipboard), Ctrl+Left,
  Ctrl+Shift+Left, Ctrl+Backspace, Tab between fields. A click on an inactive dashboard window
  acts on the first click. Borderless dashboard windows still show their titles in the taskbar.
- **3D host**: `--test-pattern` draws through GPUI's `OpenSharedResourceByName` path, drawer
  toggling over it works. Godot connects, its D3D12 driver reports enhanced barriers (slots start
  in `COMMON`), frames reach GPUI through the named shared textures with correct colors and
  orientation, the view fills its element exactly, a live resize (`--demo-resize`) settles on a
  new generation at the element's size, and `--second-window` gets its own view. Killing Godot
  from outside keeps the last frame up, counts a restart and resumes; closing the host (Alt+F4)
  ends Godot too. With `GODOT_ARGS=--gpu-validation` (D3D12SDKLayers loaded in Godot) and the
  debug host (D3D11_3SDKLayers loaded), neither layer reported anything over about 1000 frames
  and a resize; the only debug output was Godot failing to load an Agility SDK `D3D12Core.dll`,
  after which it uses the system one.
- **Godot's window**: never visible and never in the taskbar, sampled every 20 ms across seven
  launches and respawns. Hiding it only from the script left a 64x64 window with a taskbar button
  on screen for about 1.3 s per launch in the VM, hence the hook described below.
- **What WARP could not show**: WARP crashes (`d3d10warp.dll`, access violation) as soon as
  Godot 4.7.2's D3D12 renderer draws any 3D mesh, Forward+ or Mobile, even a lone `BoxMesh` in an
  empty project without the bridge. Empty scenes and 2D canvas items render, so the VM runs used
  a VM-only 2D overlay inside each SubViewport. The robot (13.0 M triangles) and field load, but
  their pixels, orbit input and the minimap camera were not seen on Windows.

### Tried on the laptop

The packaged ARM64 dashboard, whose 3D view is `comp-renderer` and not Godot, was tried by hand on the
team's Snapdragon laptop on 2026-12-20: touch, 3D and performance all worked. No frame rates, startup
times or display setup were recorded, and the checklist below has no recorded run there.

### Keyboard focus

The dashboard's windows are normal windows on Windows: they take focus when they open, and a click
or touch activates them. The Driver Station only sees its keys (Enter disables, space e-stops)
while it has focus, so click it after using the dashboard if you need them. App shortcuts (Ctrl+Q,
Ctrl+Shift+F, F3) work once a dashboard window is active.

A touch activates the window through `WM_POINTERACTIVATE`, which the vendored GPUI answers with
`PA_ACTIVATE` for touches, and the same touch still arrives as a touch. Touch
worked on the laptop, but this was not checked on its own.

### Touchscreen to display mapping

Windows maps each touchscreen to a display with its Tablet PC wizard (`MultiDigiMon.exe -touch`).
The dashboard opens it from a "Map Touchscreens" button in Settings > Visual and from a system-wide
hotkey, Ctrl+Alt+Shift+T (`RegisterHotKey` on its own thread, so it works whichever app has
focus; it avoids the Driver Station's Enter, space, `[ ] \` and F-keys and Windows' own
shortcuts). The wizard requires administrator, so a standard user gets a UAC prompt. Both are
Windows only. In the VM the hotkey launched MultiDigiMon (the dashboard logs
`opened the touch mapping wizard`), but it exits at once there: the VM then had one display and no
HID touch digitizer (a synthetic pointer device does not count), so the wizard UI itself needs
the laptop.

### How it fits together

- `godot-bridge/src/win.rs`: each ring slot is a committed `R8G8B8A8_UNORM` texture created on
  Godot's own `ID3D12Device` with `D3D12_HEAP_FLAG_SHARED` and
  `ALLOW_RENDER_TARGET | ALLOW_SIMULTANEOUS_ACCESS`, given a named NT handle
  `Local\pwrup-p{godot pid}-v{view}-g{generation}-s{slot}` and imported with
  `RenderingDevice.texture_create_from_extension`. Each tick Godot `texture_copy`s its viewport
  into a free slot; the bridge signals an `ID3D12Fence` on Godot's main queue and a waiter
  thread sends the `Frame` message after `SetEventOnCompletion` fires.
- Godot 4.7.2's D3D12 driver records an imported texture as being in `RENDER_TARGET` state. With
  legacy barriers it transitions from there, so the slot asks for `RENDER_TARGET`, though D3D12
  creates every simultaneous-access resource in `COMMON` regardless (the debug layer says so).
  With enhanced barriers (`D3D12_OPTIONS12.EnhancedBarriersSupported`) Godot skips barriers on
  simultaneous-access textures entirely, so the slot is created in `COMMON` and relies on
  implicit promotion. The VM took the enhanced path; which path ran is the first thing to check if
  the debug layer complains on the laptop.
- The name carries Godot's pid (not just view/generation/slot as first planned) because a
  respawned Godot restarts generations at 1 and GPUI caches opened textures by name.
- `vendor/gpui-pre` + `vendor/gpui-pre-windows` (`vendor/patches/gpui-pre*.diff`):
  `surface(SharedTexture { name, size, opaque })` paints a `PaintSurface` carrying the name.
  `draw_surfaces` opens it once with `ID3D11Device1::OpenSharedResourceByName` on GPUI's D3D11
  device, caches texture + SRV by name (evicted after 60 frames unused), and draws it through the
  polychrome sprite pipeline. `opaque` forces alpha to 1 in the shader because Godot leaves alpha 0
  on background pixels.
- `host`: `View3d` is shared with macOS; on Windows its slots are `SharedTexture`s named from
  the connected Godot's pid, painted with `Window::paint_shared_texture`. `host/src/win/` holds
  the test pattern (a host-owned D3D11 texture shared by name, so `--test-pattern` goes through
  the same GPUI path) and a logger that routes GPUI's `log` output to stderr.
- Godot's window never shows: the bridge initializes at the Core level and installs a
  thread-local CBT hook that subclasses the `Engine` window as Godot creates it and strips
  `SWP_SHOWWINDOW` from every position change, then removes the hook at the Scene level and
  restores the window procedure before unloading. The script's `hide_window` still applies
  `SW_HIDE` and `WS_EX_TOOLWINDOW` as a backstop. Rendering does not depend on the window: the
  render loop is off and the script calls `RenderingServer.force_draw`.
- Vulkan fallback: not built. If Godot's D3D12 driver turns out unusable on the laptop, the
  equivalent is a `VkImage` with `VK_KHR_external_memory_win32` exported as an NT handle,
  imported by GPUI's D3D11 with `OpenSharedResource1`, plus a `VK_KHR_external_semaphore_win32`
  or a CPU wait on `vkWaitForFences` before sending `Frame`. `project.godot` currently pins
  `rendering_device/driver.windows="d3d12"` with fallbacks off, and the bridge reports
  "RenderingDevice is not D3D12" if that changes.

### Prerequisites

- Rust with the MSVC toolchain (`rustup default stable-msvc`), plus Visual Studio 2022 Build
  Tools with "Desktop development with C++" and a Windows 11 SDK. The SDK provides `rc.exe` (GPUI
  embeds a manifest) and `fxc.exe` (a release build of GPUI compiles its HLSL with it; debug
  builds compile the shaders at runtime instead).
- Godot 4.7.2 for Windows on ARM64 (or x86_64 on an Intel/AMD machine). Put `godot.exe` on
  `PATH` or set `$env:GODOT_BIN = "C:\path\to\Godot_v4.7.2-stable_windows_arm64.exe"`.
  Use the console build (`*_console.exe`) if you want Godot's output in the terminal.
- For the debug layers: the "Graphics Tools" optional feature
  (`dism /online /add-capability /capabilityname:Tools.Graphics.DirectX~~~~0.0.1.0`, admin).
- Optional: Sysinternals DebugView, to see D3D11 debug-layer output from GPUI debug builds
  (GPUI enables the D3D11 debug device in debug builds when Graphics Tools is installed, and that
  output goes to `OutputDebugString`).

All commands run in PowerShell from `apps\comp-gpui`.

### Checklist

1. **Cross-process sharing on this GPU.**

   ```powershell
   cargo run -p probes --bin win_share_probe
   ```

   Expected (names, pid and LUID vary):

   ```text
   producer adapter=Qualcomm(R) Adreno(TM) ... luid=00000000:0000abcd
   producer fence=1 completed=1
   producer shared name=Local\pwrup-p1234-v0-g1-s0
   consumer adapter=Qualcomm(R) Adreno(TM) ... luid=00000000:0000abcd
   consumer opened 64x64 format=28 misc=0x...
   pixel=ff0000ff
   ```

   Exit code 0. Look for: the two LUIDs match (D3D12 picks the default adapter, GPUI the first
   `EnumAdapters` entry; a mismatch means sharing will fail or be slow); `format=28` is
   `DXGI_FORMAT_R8G8B8A8_UNORM`. `pixel=00000000` means the clear never reached the texture;
   an `OpenSharedResourceByName` error means the driver cannot share D3D12 textures with D3D11.

   Then with both debug layers:

   ```powershell
   cargo run -p probes --bin win_share_probe -- --debug-layer
   ```

   Expect `producer d3d12 debug messages=0` and `consumer d3d11 debug messages=0`, or only
   `[D3D12_MESSAGE_SEVERITY_INFO]` lines. Any `CORRUPTION`, `ERROR` or `WARNING` about resource
   state, `ALLOW_SIMULTANEOUS_ACCESS` or shared handles must be fixed before going further: the
   probe creates the texture exactly like the bridge's legacy-barrier path.

2. **Build.**

   ```powershell
   cargo build --release -p godot-bridge -p host
   ```

   Expect `target\release\godot_bridge.dll` and `target\release\host.exe`. If the host build
   fails in `gpui-pre-windows`'s build script, `fxc.exe` was not found: install the Windows SDK
   (a debug `cargo build -p host` skips fxc). The host copies `godot_bridge.dll` from its own
   profile directory into `godot\bin\`, which `bridge.gdextension` loads for both arm64 and
   x86_64. Godot locks that copy while it runs, so close the host before starting a rebuilt one.
   The launch hook is macOS only and is not needed here.

3. **GPUI side alone.**

   ```powershell
   cargo run --release -p host -- --test-pattern
   ```

   Expect a window with a red/green gradient and a moving white bar, rounded corners, the
   drawer sliding over it when toggled, and the overlay reading
   `source test pattern (host D3D11 shared texture)` with host fps near the display refresh.
   A blank viewport means GPUI could not open the texture: errors go to stderr as
   `[ERROR ...] opening shared texture Local\pwrup-host-test-<pid>: ...` (set
   `$env:RUST_LOG="debug"` for more).

4. **Godot views.**

   ```powershell
   gh release download comp-gpui-models-v3 -D models\light
   cargo run --release -p host
   ```

   The models are the same as on macOS (see [Running](#running)). The first run does a
   `godot --headless --import` pass (it writes `godot\.godot`; delete that directory if the import
   ran before `godot_bridge.dll` existed). Expect "waiting for Godot..." until the models load,
   then the robot under the drawer and the field minimap inset, overlay `producer fps` near 120,
   `godot cpu ms` (from `GetThreadTimes`) and `gpu ms (submit to fence)`, and
   `frame age at paint ms` (there is no present observer on Windows). Drag and scroll on the
   robot view should orbit and zoom it. Look for: no Godot window and no
   Godot taskbar button at any point (each launch logs
   `bridge: Godot's window is kept hidden from creation`), the host keeps
   focus, `Get-Process godot*` shows one process, and it exits when the host closes.

5. **D3D12 debug layer on the imported textures.**

   ```powershell
   $env:GODOT_ARGS = "--gpu-validation --verbose"
   cargo run --release -p host
   Remove-Item Env:GODOT_ARGS
   ```

   `--gpu-validation` turns on Godot's D3D12 debug layer; with the console Godot build its
   messages print in this terminal. The bridge prints
   `bridge: d3d12 enhanced_barriers=<true|false> slots start in <COMMON|RENDER_TARGET>` once per
   ring. Look for errors naming a `RESOURCE_STATE`, `BARRIER_LAYOUT`, `CopyTextureRegion` or
   `ResourceBarrier` on the shared slots: those mean the slot's state does not match what
   Godot's driver assumed (see "How it fits together"). Asking for a different initial state
   changes nothing, because D3D12 starts simultaneous-access textures in `COMMON` regardless; on
   the legacy path the bridge would instead have to transition each new slot to `RENDER_TARGET`
   on Godot's queue before importing it.
   Also run the debug host (`cargo run -p host`) with DebugView open to catch D3D11 messages
   from GPUI sampling the textures.

6. **Real load and displays.** Move the window between the laptop panel and the external
   display, resize it, and note fps and frame age at 1920x1080 and at 1920x515 (the driver
   station strip; `--kiosk` sizes the window to exactly 1920x515 device px). Then end Godot from
   Task Manager: the host should keep showing the last frame (GPUI keeps the opened texture while
   it is painted), the overlay should count a restart, and the views should resume once the new
   Godot has loaded its models. The new process names its textures with its own pid, so GPUI
   opens fresh ones. Also try `--second-window`.

### Still needs the laptop

- **Godot on a real GPU**: 3D meshes through Godot's D3D12 renderer (the robot, field and minimap), orbit
  and pinch input moving the camera, frame rates, frame age and GPU ms (VM numbers are WARP's and
  meaningless), and the Adreno driver's own behavior: whether it offers enhanced barriers, and
  the debug layers on real shared textures (checklist steps 1 and 5).
- **Release builds of `host`**: only debug builds ran; a release build compiles the HLSL with `fxc.exe`.
- **Touch details**: touch worked on the laptop, but step-by-step checks used injected fingers only, in a Windows 11 x64 VM
  (three displays, mixed scales, negative coordinates), while the windows still refused focus. A
  first tap that also activates the window, palm rejection and display mapping have no recorded check.
- **Two physical displays**: the VM now has two virtual monitors next to its main display, but
  fullscreen placement on the panel and the external display, re-tiling and moving windows
  between displays have no recorded check there or on the laptop.
- **Godot's startup time**: a cold Godot in the VM sometimes needed more than the 30 s connect timeout,
  so the supervisor killed it and retried; check first-launch time on the laptop.

### Known gaps

- Cross-compiling from macOS: a cross `cargo check --release` stops in `gpui-pre-windows`
  because its build script only compiles the HLSL with `fxc.exe` when the build machine is
  Windows (`couldn't find file .../out/shaders_bytes.rs`), and a cross check of `gpui-pre` needs a
  stand-in for `llvm-rc` (on Windows it uses the SDK's `rc.exe`).
- `host.exe` and debug builds of `comp-gpui.exe` are console programs, so starting them from
  Explorer or a shortcut also opens a console window.
- Closing a host window logs a few `Invalid window handle` errors from GPUI's own window
  teardown (`RevokeDragDrop` and `DestroyWindow` on a window that is already gone); harmless.
- In the host shell, a click on the drawer button of an inactive window activated it without
  toggling the drawer in the VM (synthesized input); the dashboard acts on the first click.
- No present observer: frame age and input latency are measured at paint, not at present.
- No launch hook: Godot quits when the host's socket closes, but one whose script failed to
  load, or that is still loading models, does not notice and can outlive a crashed host. A Job
  object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` would close that gap.
- The test pattern is written from the host's own D3D11 device with no keyed mutex, so it can
  tear. Godot frames are fenced before the host sees them and need no cross-device sync.
