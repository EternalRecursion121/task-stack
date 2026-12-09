# task-stack

An always-on, corner-pinned heads-up display for multiplexing parallel work — multiple
Claude Code instances, writing, research. Not a task manager and not a kanban board: it
answers two questions at a glance — *which thread needs me?* and *take me there.*

![task-stack panel pinned over an editor, showing three active tasks with workspace bindings](docs/screenshot.png)

- **One narrow glass panel**, not a board: a collapsible **Active** list with a tucked-away
  **Done** section. Drag to reorder; **defer** (↓) drops a thread to the bottom so whatever
  needs you next rises to the top.
- **Click a task → jump to its target.** Built-in jump providers cover
  [AeroSpace](https://github.com/nikitabobko/AeroSpace) (single workspaces *or* whole
  multi-monitor **scenes**, bound by workspace name so they survive restarts) and `http(s)`
  URLs, behind a `Provider` trait designed for additional window managers and integrations.
- Lives in the **tray** (no dock icon), summoned by a **global hotkey**, pinned to a
  configurable corner of whichever monitor your cursor is on.
- Ships with a **`task-stack` CLI** sharing the same SQLite database; changes made from the
  terminal appear live in the HUD.

## Stack

- **Tauri v2** (Rust) — tiny footprint for an always-on widget.
- **React + Vite + Tailwind v4** frontend; native macOS `hudWindow` vibrancy for the glass.
- **SQLite** (WAL + `busy_timeout`) at `~/.task-stack/state.db` with versioned migrations —
  shared cleanly between the HUD, CLI, and future hooks.
- Window focus is delegated to jump providers (no raw Accessibility code in core).

## Requirements

- **macOS** for the floating `NSPanel` HUD and AeroSpace provider (the core library,
  providers, and CLI build and pass tests on Linux as well).
- [**Rust toolchain**](https://rustup.rs) (`rustup`) and **Xcode Command Line Tools**
  (`xcode-select --install`).
- **Node 20.19+ or 22.12+** (Vite 7 requirement) and [**pnpm 10**](https://pnpm.io) (`npm i -g pnpm@10`).
- [**AeroSpace**](https://github.com/nikitabobko/AeroSpace) for workspace jumps, with its
  server enabled: `aerospace enable on` (the app also shows an **Enable server** button when
  the server is off). `aerospace` must be on your `PATH` or in a standard Homebrew location
  (`/opt/homebrew/bin` or `/usr/local/bin`) — the provider looks there directly, so jumps work
  even from a bundled `.app` that doesn't inherit your shell `PATH`.

## Run / build

```bash
pnpm install
pnpm tauri dev      # hot-reloading dev build
pnpm tauri build    # packaged .app + .dmg under target/release/bundle/

cargo test          # unit + integration tests for core, providers, and cli
```

## CLI

The `task-stack` CLI (`crates/cli`) reads and writes the same `~/.task-stack/state.db`
(override with `--db <path>` or `TASK_STACK_DB`). The running HUD watches SQLite's
`PRAGMA data_version` and refreshes automatically.

```bash
cargo run -p task-stack-cli -- ls
cargo run -p task-stack-cli -- add "Review PR #core" --url https://github.com/...
cargo run -p task-stack-cli -- add --capture scene
cargo run -p task-stack-cli -- defer <id-prefix>
cargo run -p task-stack-cli -- done <id-prefix>
cargo run -p task-stack-cli -- jump <id-prefix>
cargo run -p task-stack-cli -- providers
```

Pass `--json` to `ls`, `add`, `providers`, or `settings` for machine-readable output.

## Hotkeys

Fresh installs ship with non-colliding defaults chosen to avoid macOS Spotlight (`⌘Space`),
Finder search (`⌘⌥Space`), Input Sources (`⌃Space`), Emoji picker (`⌘⌃Space`), and default
AeroSpace Option-only chords. Upgrading from an earlier database preserves your existing
bindings automatically.

| Action                          | Default (new installs) | Notes                                                       |
| ------------------------------- | ---------------------- | ----------------------------------------------------------- |
| Summon / hide the panel         | ⌘⇧Space                | `CmdOrCtrl+Shift+Space`                                     |
| Capture scene (all monitors)    | ⌘⌥⇧Space               | `CmdOrCtrl+Alt+Shift+Space` — every monitor's visible space |
| Capture focused workspace       | ⌥⇧Space                | `Alt+Shift+Space` — focused monitor's workspace only        |
| Snap the panel between corners  | ⌘← ⌘→ ⌘↑ ⌘↓            | only while the panel is focused                             |

All of these are configurable in **Settings** (clear a capture field to disable that hotkey).
If macOS or another app already claims a shortcut, Settings surfaces the registration error
instead of silently accepting it. A capture hotkey summons the panel and drops a new,
bound task straight into rename mode so you can name the thread without touching the mouse.

**Conflicts to know about** — task-stack can't override shortcuts another app grabs first:

- **⌘ + arrows** are commonly claimed by window managers / launchers (e.g. Raycast's window
  management). A system-level grab beats task-stack's handler, so if corner-snapping does
  nothing, clear that binding in the other app. Avoid Option-only chords — AeroSpace owns
  those.
- If you prefer **⌘Space** for summon, free it first in System Settings → Keyboard → Keyboard
  Shortcuts → Spotlight → uncheck *Show Spotlight search*, then rebind it in Settings.

## Usage

- **Add a task:** type in the field, `#tag` sets the project chip, Enter to add.
- **Triage:** hover a row → **↓** defers it to the bottom of the active queue; **✓** completes
  it (drops into the collapsed **Done** section, recoverable with **↺**). Drag rows to reorder.
- **Bind a jump target:** hover → **◎** captures the current arrangement across **all**
  monitors (a *scene*, shown on the row as **⧉ N**); **⌥-click ◎** captures just the focused
  monitor's workspace (shown as **▭**). Or use the capture hotkeys above to do it hands-free.
  Click the row to jump back to its target.
- **Jump mode (Settings → "Click jumps by"):** *focus* switches to the bound workspace in
  place; *pull here* summons its windows onto your current monitor instead.
- **Move the panel:** ⌘+arrow keys snap it between corners while it's focused (⌘← / ⌘→ pick the
  side, ⌘↑ / ⌘↓ pick top/bottom), or set the corner in Settings.

## Tiling window managers

The widget is a non-activating macOS `NSPanel`, so tiling WMs like AeroSpace ignore it
automatically — no config needed, and summoning it never steals focus from the app underneath.
If you ever do see it get tiled, add a float rule to `~/.aerospace.toml` and
`aerospace reload-config` (match by name — the dev build reports a null bundle id):

```toml
[[on-window-detected]]
if.app-name-regex-substring = 'task-stack'    # never tile the corner widget
run = 'layout floating'
```

## Layout

```
crates/
  core/               task-stack-core — model, typed Targets, Settings, Provider trait,
                      SQLite Store, and PRAGMA user_version migrations (Tauri-free)
  providers/          task-stack-providers — AeroSpace and validated http(s) URL providers
  cli/                task-stack-cli — `task-stack` terminal client over core + providers
src/                  React UI — provider-agnostic HUD (App, TaskRow, Settings)
src-tauri/src/        Thin Tauri shell:
  lib.rs              plugin/app wiring
  commands.rs         thin IPC over Store + ProviderRegistry
  window.rs           monitor detection, corner pinning, corner stepping
  hotkeys.rs          data-driven global shortcut registration
  tray.rs             tray icon & menu
  watcher.rs          PRAGMA data_version poller -> `tasks-changed` event
  platform/           macos.rs (NSPanel + NSEvent key monitor) & fallback.rs
```

## Roadmap (next)

- Additional jump providers behind the `Provider` trait (native macOS app/Spaces focus so
  AeroSpace isn't required, yabai, tmux panes, editor windows).
- **Claude Code hooks** calling the `task-stack` CLI with separate agent-status columns
  (permission prompt → needs you; Stop → idle/done; long tool runs → running) without
  overwriting user task state.
