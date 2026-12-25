# PWRUP dashboards

pnpm workspace for FRC team PWRUP's driver station and pit software.

| Path | What it is |
|---|---|
| `apps/comp-gpui` | Native competition dashboard (Rust, GPUI and Bevy): match HUD and touchscreen in one process, NetworkTables 4, live 3D robot and field, auto previews. See [its README](apps/comp-gpui/README.md). |
| `apps/comp` | The Electron/Next.js competition dashboard. |
| `apps/admin` | Admin panel (Next.js + Electron). |
| `packages/shared-core` | NetworkTables connection layer shared by the web apps. |
| `packages/shared-proto` | Generated protobuf types for coprocessor messages (web apps only). |
| `packages/shared-ui` | Shared React UI components. |

## Web apps

Requires Node 20+ and pnpm.

```sh
pnpm install
pnpm dev:admin        # admin panel in Electron
pnpm dev:comp         # web comp dashboard in Electron
pnpm renderer:comp    # web comp dashboard renderer only, http://127.0.0.1:3001
pnpm build:admin      # Windows x64 unpacked build
pnpm dist:comp        # Windows x64 installer
```

## Native comp dashboard

Models, build, launch flags, tests, packaging and releases are in
[apps/comp-gpui/README.md](apps/comp-gpui/README.md).

## PathPlanner autos

Both comp dashboards read autos synced from the robot repo
(`~/Developer/FIR/src/2026Rebuilt` by default):

```sh
pnpm sync:pathplanner:dry   # show what would change
pnpm sync:pathplanner       # copy paths and autos
```

This also precomputes the trajectories the native dashboard builds in; see
[PathPlanner autos](apps/comp-gpui/README.md#pathplanner-autos) in its README.
