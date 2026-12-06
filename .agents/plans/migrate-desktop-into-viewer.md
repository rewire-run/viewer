# Migrate Rewire Desktop into the viewer

Move the desktop app's UI (`bridge/apps/desktop`, binary `rewire-app`) into `rewire-viewer`. The bridge
runtime stays in the `rewire` process, and the viewer drives it over `rewire.v3.BridgeService` gRPC. When
this is done there is one window: you choose bridges, send them control signals, and edit topic
selection, setup and the log, all next to the Rerun views of the data they produce.

**The viewer attaches to bridges. It never starts them.** Bridges are started outside the viewer (CLI,
systemd, launch files). The viewer finds them, attaches, and controls them.

## Decision

**The UI moves. The runtime does not.**

The desktop app runs the bridge in its own process: `backend/actor.rs` joins the ROS graph and opens the
recorder. Linking that into the viewer would:

- **break the browser build.** `app.rewire.run` is built from the same crate. `discovery`, `qos`,
  `runtime`, `player`, `recorder`, `bag`, `mapper` and `iris` do not build for `wasm32`.
- **tie the viewer to the robot.** An in-process bridge only works on the same ROS graph. Today the
  bridge can run on the robot and the viewer on a laptop. A viewer crash would also kill a recording.
- **need crates the viewer can't get.** Every bridge crate is a workspace path dependency with
  `publish = false`. The viewer is a standalone Apache-2.0 repo.

The UI migrates cleanly because the desktop app already separates it from the runtime. The `Backend`
trait (`apps/desktop/src/backend/mod.rs`) is fire-and-forget: it sends requests and picks up answers in
`poll_events()`. A gRPC implementation of it can replace `LiveBackend` without changing the views.

## Implementation status (2026-12-05)

Phases 1–4 are implemented locally, uncommitted, on three branches: extras `feat/bridge-control`, bridge
`feat/viewer-bridge-control`, viewer `feat/bridge-control`. The bridge and the viewer build against the
sibling extras checkout through a `[patch]` table marked local-only; tag extras, bump both pins and drop
the patches before any of it merges. Phase 5 (web) is not started.

### Revised model: the CLI starts, the viewer controls

A first build followed the phases below: an idle `rewire bridge` the viewer started, stopped, rejoined
and played bags through. On review that made the viewer the thing that starts bridges, in all but name.
Decided instead:

- **`rewire record` starts every bridge.** Its command line decides how it joins the graph, where
  the output goes, the rate caps, and the topics it starts with (`--topics`, `--exclude`, config).
- **It streams to the viewer it finds**, which then controls it. `RecorderConfig::init` now asks the
  viewer's control port (9878) whether a rewire-viewer is running before spawning one; one that is
  gets the embedded relay and no second window. (The bridge docs described this probe; the code did
  not have it.)
- **The viewer selects and deselects topics live.** The filter only seeds the selection: a topic
  deselected in the viewer stays off even when the filter matches it, and one selected in the viewer
  streams even when the filter does not.
- **The viewer never stops a bridge.** It pauses and resumes the output, and rotates the recording.
  Ctrl+C is the only way to end a bridge.
- **`rewire bridge` is deleted**, with the idle actor, rejoin, start/stop and bag replay.

### What was built

- **Protocol (extras).** `GetBridgeInfo`, `WatchBridge` (one snapshot stream: state Streaming/Paused,
  joined spec, output spec, caps, topic rows with rates and activity, recording id), `WatchLogs`,
  `SetSelection`, `PauseOutput`, `ResumeOutput`. Joined spec, output and caps are in the snapshot to be
  shown, not changed. `control_endpoint` was **not** added to heartbeats: `control` binds loopback,
  so it would always be empty.
- **Bridge.**
  - `runtime`: a `held_back` set beside `selection`; the filtered watcher subscribes what the filter
    matches less `held_back`, plus `selection`. A `paused` flag drops messages after the rate meter and
    throttle, before the recorder and the WebSocket tap. `BridgeHandle` exposes selection, pause and
    rotation to a control plane, and nothing that starts or stops the bridge.
  - `host`: shrunk to `HostDriver`, the `control::Driver` `rewire record` serves, polling a snapshot
    every 500 ms and at once after a change.
  - `control`: protocol only, `Driver` trimmed to selection, pause and resume; `RecordDriver` removed.
  - Identity: `--name`, else the hostname with `-2`, `-3`…; a `--name` already taken is refused. Same id
    in the registry and on heartbeats. `logging::LogTap` feeds `WatchLogs`.
  - `apps/desktop`, `crates/ui`, the bundle scripts and the Linux `.desktop` entry are deleted.
    `rewire app` is removed too: `rewire record` opens a viewer when none is running.
- **Viewer.** Native-only `src/bridge/`: `registry`, `link`, `fleet`, `panel`, `sections`, `format`. The
  viewer and the bridge talk only over gRPC and share no code (the viewer is public, the bridge
  private): the viewer hosts `BridgeRegistryService` on loopback port 9879, and each bridge announces
  its control endpoint there as a renewed lease. A first build read the bridge's registry files
  instead; that was replaced. The desktop `Backend` trait, `state/` and `components/` were **not** ported; the UI is
  written from `re_ui` pieces (panel title bar, list items, section headers, property rows, design
  tokens, Rerun icons and notifications). Topic selection lives in the Bridges panel; the Topics
  SpaceView stays a pure view of recorded data. The viewer persists nothing per bridge: the bridge holds
  everything a viewer can change.
- **Follow recording** switches to a recording a bridge rotates to from this viewer, once it arrives.
  Off by default.
- **Focus** returns to a bridge restarted under the same name, unless another was chosen meanwhile.
- **Outcomes** become Rerun notifications, logged under the `rerun::bridges` target, because Rerun's
  notification feed admits only `rerun`/`re_` targets.
- **One bridge at a time.** A dropdown at the top of the panel chooses the bridge; Pause (or Resume,
  whichever applies) and New recording sit right under it, and its sections follow. The first build's
  checkbox targets and fleet-wide signals toolbar were dropped on review as confusing: the original
  "Checkbox = target, row click = focus" design below is superseded.
- **Not done.** Command-palette entries, the `--bridge` flag, keeping bridges that exited in the list
  as "Gone", a bridge column in the log (it shows the focused bridge), `rewire play` under control, and a
  viewer-side `Rewire.app` bundle.

## Current state (before the migration)

| | viewer | desktop |
| --- | --- | --- |
| egui / eframe | 0.38 (rerun 0.45) | 0.35 |
| Topics UI | read-only `TableSpec` view of `/rewire/topics` (`src/views/topics.rs`) | selectable table with rates, filter, context menu, details modal |
| Bridge link | `RelayLink` (data) and `rewire-extras` git tag v0.18.0 | in-process `runtime` |
| Bridges per client | **N**: the relay fans in many bridges; `RelayLink::fleet()` polls `GetHeartbeats` | exactly 1 (it *is* the bridge) |
| Targets | native and wasm | native only, plus a macOS `muda` menu |
| Launch | `rewire-viewer --connect …` | `rewire app` → finds and runs `rewire-app` (`apps/cli/src/commands/app.rs`) |

`BridgeService` in `rewire-extras/proto/rewire/v3/rewire.proto` has three RPCs today: `NewRecording`,
`ListTopics` and `GetGraph`. The bridge's `control` crate serves it on loopback with `tonic-web`, and
announces each bridge in `<runtime_dir>/rewire-<pid>.json` (`crates/instances`, `BridgeRegistry`).

### One viewer, N bridges

A viewer can receive streams from many bridges through one relay. Examples: several robots, or one robot
running a live bridge and a bag replay. The relay already knows each one by `bridge_id`: `GetHeartbeats`
gives its state, and `ListRecordings` gives `bridge_id → (app_id, recording_id)`. The desktop app never
faced this, because it is one bridge. So the migration cannot carry `Box<dyn Backend>` over as a single
global. The rules this plan follows:

- **The viewer holds a set of bridge links keyed by `bridge_id`**, not one backend.
- **The user chooses bridges explicitly** in a Bridges panel (phase 3). Two kinds of choice:
  - **targets**: any number of bridges ticked in the list. Lifecycle **control signals** (start/stop
    output, new recording, rejoin, stop playing) go to every target at once, and each bridge reports
    its own outcome.
  - **focus**: exactly one bridge, the row that was clicked. Per-bridge edits (topic selection,
    throttles, mappings, bag playback) apply to the focused bridge only, because topic sets differ
    between bridges.
- **Following the recording is optional.** A toggle makes focus track the bridge behind the active Rerun
  recording (through `ListRecordings`). It is off by default, so the user's explicit choice is what
  decides where a signal goes.
- **Seen and controllable are different.** The relay lists every bridge, but only some can be dialed:
  `control` binds loopback, and heartbeats carry no endpoint. Bridges that can't be dialed show as
  read-only (state, topics from `/rewire/topics`) with a reason. They can't be ticked as targets and
  never show as broken controls.

## Phases

Each phase ships on its own and leaves both apps working.

### Phase 1 — Control API (`rewire-extras` + bridge `control`)

Extend `BridgeService` until it covers the `Backend` trait. The RPCs map 1:1 to its methods:

| `Backend` method | RPC | Notes |
| --- | --- | --- |
| `topics()` / `poll_events()` | `WatchTopics` (server stream) | snapshot of discovered topics + per-topic rates + active set; replaces polling `ListTopics` |
| `state()` | `WatchState` (server stream) | `Connecting / Idle / Starting / Streaming / Stopping / Failed(reason)` |
| `set_subscribed` | `Subscribe`, `Unsubscribe` | batch; one `SubscribeOutcome { topic, error? }` per topic, matching `runtime::SubscribeOutcome` |
| `start` / `stop` | `StartOutput`, `StopOutput` | `StartOutput` carries the `RecorderConfig` fields: connect URL, save path, `save_session` |
| `reconnect` / `joined()` | `Rejoin`, `GetJoinSpec` | refused while streaming, as in the trait doc |
| throttles | `SetThrottles` | per-topic Hz caps |
| `play` / `stop_playing` | `PlayBag` (server stream of `PlayProgress`, ending in `PlayStats` or an error), `StopPlaying` | path is resolved on the bridge's machine |
| Log tab | `WatchLogs` (server stream) | tracing events from a layer the bridge installs |
| mappings | `ValidateMappings`, `SetMappings` | applied on `Rejoin` |

Work:

1. Add the messages and RPCs to `v3/rewire.proto`. They only add to v3, so no v4 is needed. Tag a new
   `rewire-extras` release.
2. Implement them in `bridge/crates/control/src/service.rs`, delegating to the same `runtime` calls that
   `apps/desktop/src/backend/actor.rs` makes today. Move that logic out of the actor instead of copying
   it.
3. Add a headless way to bring a bridge up idle, joined to the graph with no subscriptions, so there is
   something to attach to. The viewer never starts bridges, so without this the only bridges it can see
   are already recording. Either `rewire record --idle` or a new `rewire bridge` subcommand.
4. **Give every bridge one identity across the relay, the registry and control.** Today the registry
   entry has `pid`, `app_id` and `recording_id` but no `bridge_id`, and heartbeats have `bridge_id` but
   no endpoint. Changes:
   - add `bridge_id` to `RegistryEntry`;
   - add `optional string control_endpoint` to `HeartbeatRequest` and `BridgeHeartbeat`, set only when
     the endpoint is reachable from off the host (absent while `control` is loopback-only);
   - add `GetInfo` to `BridgeService`, returning `bridge_id`, version, host and the current recording,
     so a client can confirm which bridge it dialed.
5. Integration tests in `control/src/server.rs`, next to `control_server_serves_list_topics`, including
   two bridges registered at once.

Exit: a test client can do everything the desktop app does, without any GUI.

### Phase 2 — Bridge client in the viewer (native only)

New module `src/bridge/`, gated on `cfg(not(target_arch = "wasm32"))`:

- `discovery.rs`: read `<runtime_dir>/rewire-*.json`. Either move `RegistryEntry` and the directory rule
  into `rewire-extras` so both sides share them, or reimplement them here (about 50 lines, but a second
  copy that can drift). **Recommended: move them to extras.**
- `client.rs`: `BridgeLink`, one per bridge, built like `connection::RelayLink`. It owns a tonic client
  on the existing tokio runtime, reconnects with backoff, and exposes the latest state through a lock or
  a watch channel.
- `backend.rs`: `GrpcBackend` implements the desktop's `Backend` trait over one `BridgeLink`. Bring the
  trait and its types (`BridgeState`, `BackendEvent`, `BackendError`) across unchanged, so the views
  port without edits to their logic. The trait stays per-bridge; plurality lives one level up.
- `fleet.rs`: `Bridges`, a `BTreeMap<BridgeId, BridgeEntry>` where `BridgeEntry` holds either a
  `GrpcBackend` (controllable) or a `ReadOnly { reason }`. It merges two sources:
  - the local registry (endpoints, loopback reachable);
  - the relay's `GetHeartbeats` and `ListRecordings`, which `RelayLink` already polls (every bridge,
    its state and its recording, plus `control_endpoint` once phase 1 adds it).

  It also resolves `recording_id → bridge_id`, for the follow-recording toggle.
  `poll_events()` fans out across all entries and tags every event with its `bridge_id`.
  Discovery is continuous: bridges that appear while the viewer runs are attached, and bridges that
  exit go to `Gone` (kept in the list for a while, with their last state) instead of disappearing.
- `signal.rs`: `ControlSignal { Start, Stop, NewRecording, Rejoin, StopPlaying }` and
  `Bridges::send(targets: &[BridgeId], signal) -> SignalId`. It calls the matching `Backend` method on
  each target with that bridge's own `Session`, and collects one `SignalOutcome { bridge_id, result }`
  per target into a `SignalReport` the UI can render. Sending to read-only bridges is a type error, not
  a runtime refusal: the `targets` slice is built only from controllable entries.
- CLI: `--bridge <endpoint>`, repeatable, next to `--connect`. With no flag, attach to every bridge in
  the local registry and show the relay's other bridges read-only. The viewer never spawns a bridge
  process.
- Status bar: keep "N bridges" from the relay. Clicking it opens the Bridges panel (phase 3).
  *Superseded:* the status bar was removed. The Bridges dropdown lists every bridge, the relay
  connection is a dot in the panel's title bar, and the Rewire glyph at the top-left toggles the
  panel.

Exit: with two local bridges running, the viewer lists both, sends a signal to both from a test or a
debug command, and logs each outcome separately. No new UI yet.

### Phase 3 — Bridges panel and the ported UI

#### Bridges panel (new)

This is the only UI that doesn't come from the desktop app, so build it first. Everything else hangs
off the focus it sets. It's a left side panel, collapsible, outside Rerun's blueprint area.

```
┌ Bridges ─────────────────────────────── [◎ follow recording] ┐
│ ☑  ● robot-1     Streaming   rec 3f2a…   12 topics   local    │  ← focused (highlighted)
│ ☑  ● robot-2     Idle        —           0 topics    local    │
│ ☐  ○ lab-replay  Playing     rec 91c0…   4 topics    local    │
│ ─  ○ robot-3     Streaming   rec 77de…   —           read-only│  (via relay; control is loopback-only)
├───────────────────────────────────────────────────────────────┤
│ 2 selected:  [▶ Start] [■ Stop] [⟳ New recording] [↻ Rejoin]  │
│              [⏹ Stop playing]                                 │
└───────────────────────────────────────────────────────────────┘
```

- **Rows** show bridge id, state badge, current recording, active topic count, and reachability
  (local, remote, read-only with the reason in a tooltip). The source is `Bridges`, so every bridge the
  relay or the registry knows about appears.
- **Checkbox = target, row click = focus.** Clicking a row focuses it and leaves the checkboxes alone.
  Header checkbox: select all controllable. `Cmd+click` toggles the target set, as in a file list.
- **Signal buttons** act on the target set. Each is enabled only if at least one target can take it
  (`BridgeState::can_start` / `can_stop`). The tooltip names which targets will skip it and why, which
  covers FEATURES.md "why is this disabled?".
- **Confirmation** for `Stop`, `Rejoin` and `New recording` when they would interrupt a stream. It lists
  the bridges by name ("Stop streaming on robot-1 and robot-2?").
- **Outcomes** come back as one toast per signal, summarizing ("Start: 1 ok, 1 refused"), with a
  per-bridge result shown inline in each row until the next signal. Failures stay until dismissed.
- **Empty state.** With no bridges found: "No bridges running. Start one with `rewire bridge`." plus the
  registry dir and relay address searched. No start button, since the viewer doesn't start bridges.
- **Command palette** entries: "Focus bridge…", "Start on selected", "Stop on selected", and so on.

#### Ported views

Copy the desktop app's modules into the viewer, then port them to egui 0.38:

| desktop | viewer destination | notes |
| --- | --- | --- |
| `state/` (session, mappings, throttles, topic, replay, bag, log) | `src/bridge/state/` | pure data; mostly a straight move |
| `components/` (accordion, badge, code_block, kbd, marked, palette, toast) | `src/ui/components/` | check each against `re_ui` first and drop any that `re_ui` already provides |
| `views/topics_panel.rs`, `details_modal.rs` | merge into `src/views/topics.rs` | one Topics view. Without a bridge it stays read-only from `/rewire/topics`; with one it adds a selection column, rates, filter and the context menu |
| `views/setup_view.rs` | side panel or Rerun view "Setup" | connection, streaming, throttles, mappings |
| `views/log_view.rs` | bottom panel tab | fed by `WatchLogs` |
| `views/replay_bar.rs` | along the bottom, shown only in bag mode | follows FEATURES.md: live and replay are separate modes |
| `command.rs`, `shortcuts.rs` | `src/bridge/command.rs` | register with Rerun's command palette if the 0.45 API allows it; otherwise keep `Cmd+K` and rebind it so it doesn't clash |
| `views/menu_bar.rs`, `menu/native.rs`, `theme.rs`, `traffic_light_inset` | **dropped** | the viewer uses Rerun's window chrome, menu and theme |
| `logging.rs` | **dropped** | the bridge owns its logs now; the viewer keeps `re_log` |

Wire it into `RewireApp` (`src/app.rs`): extra panels, plus `bridges.poll_events()` once per
`logic()`. Keep the panels out of the main area so Rerun's own blueprint layout is left alone.

Multi-bridge rules for the ported UI:

- **Focus and targets.** `RewireApp` holds `focus: Option<BridgeId>`, `targets: BTreeSet<BridgeId>`
  and `follow_recording: bool`, all set from the Bridges panel. With `follow_recording` on, focus tracks
  `rerun_app.recording_db()` → recording id → `Bridges` lookup. Setup, Topics selection, the replay bar
  and the details modal act on `focus`, and each shows the focused bridge's id in its header, so it's
  always clear which robot an edit goes to. The desktop's own Start/Stop buttons in Setup become "Start
  on robot-1": `Bridges::send(&[focus], …)`, the same path the panel uses.
- **Topics.** `/rewire/topics` is already per recording, so the read-only table is scoped correctly as
  it is. The selection column and rates come from the focused bridge's `WatchTopics`. The same topic name
  on two bridges (`/scan` on two robots) never collides, because the table never mixes bridges.
- **Session state per bridge.** `Session` (selection, throttles, mappings) is keyed by `bridge_id` in
  storage (`session/<bridge_id>`). Switching focus doesn't carry one robot's selection over to another.
  Fall back to a `session/default` template for a bridge seen for the first time.
- **Log.** One log view, with a bridge column and a filter that defaults to the target set (or to the
  focused bridge when there are no targets).
- **Toasts and outcomes** name the bridge ("robot-2: /camera refused: no converter").
- **Read-only bridges** render Setup disabled, with the reason ("control is loopback-only on
  robot-2.local").

Session settings persist through `eframe::Storage`, under per-bridge keys (`session/<bridge_id>`) and
`logs`. That storage is now the viewer's, so desktop users start fresh once. Say so in the release
notes.

Exit: everything in the desktop README's "Status" list works in the viewer against a live bridge. With
two bridges running, the user can tick both, start them with one click and see each outcome, focus
either one to change its topic selection, and turn on follow-recording to have focus track the active
recording.

### Phase 4 — Retire `rewire-desktop`

1. `rewire app` launches `rewire-viewer` (which attaches to every local bridge) and nothing else. It does
   not start a bridge either; the viewer's empty state says how. Update `BINARY` and the not-found
   message in `apps/cli/src/commands/app.rs`. Alternatively, retire `rewire app` in favour of
   `rewire view`, if that command already launches the viewer.
2. Delete `apps/desktop` and remove `rewire-app` from packaging (conda/pixi recipes, macOS `Rewire.app`
   bundle). The bundle and icon move to the viewer's packaging.
3. Carry the still-relevant entries of `apps/desktop/FEATURES.md` over to the viewer, or to Linear
   (REW-156..159, REW-245).

### Phase 5 (optional) — Web

`control` already serves `tonic-web`. Build `BridgeLink` on `tonic-web-wasm-client` and the browser
viewer could control a bridge too. Bag playback paths are paths on the bridge's machine, which works
naturally in the browser. Blocked on the remote-access question below.

## Decided

- **The viewer attaches only.** It never spawns a bridge, and neither does the `rewire app` path that
  launches it.
- **Bridges are chosen and controlled from the UI.** A Bridges panel lets the user pick target bridges
  and send control signals to them, plus focus one bridge for per-bridge edits.

## Open questions

1. **Remote control.** `control` binds loopback only, so a viewer on a laptop can't control a bridge on a
   robot. Opening that up needs an auth story. *Recommended: phases 1–4 are local-only; remote is its
   own design.*
2. **Look.** The desktop app uses Phosphor icons and its own theme, and avoided `re_ui` icons on purpose
   (README "Design notes"). Inside the viewer, mixing the two looks inconsistent. *Recommended: `re_ui`
   theme throughout. Phosphor only for glyphs `re_ui` lacks, if that's acceptable.*
3. **Bag playback.** It touches no graph, so it could run inside the viewer, but it needs `player` and
   `mapper`. *Recommended: keep it on the bridge (`PlayBag`) to avoid the dependency.*
4. **What is a `bridge_id`?** It must be stable across restarts, or per-bridge sessions are lost every
   time a bridge comes back. Options: hostname + config name, a user-set `--name`, or a generated id
   stored in the bridge's state dir. *Recommended: a user-set name, defaulting to the hostname.* Two
   bridges on one host then need distinct names, which `rewire` should enforce at startup against the
   registry.
5. **Which signals fan out?** The plan sends lifecycle signals (start, stop, new recording, rejoin, stop
   playing) to many targets and keeps topic selection, throttles and mappings per bridge. Pushing one
   topic selection to several robots ("apply this selection to targets") is the natural next step. It
   needs a rule for topics a target doesn't have. *Recommended: out of this migration; the per-bridge
   `Session` keys keep the door open.*

## Risks

- **Proto churn across three repos.** Every RPC change needs an `rewire-extras` tag, then a bump in both
  the bridge and the viewer. Batch phase 1 into one extras release.
- **egui 0.35 → 0.38.** Expect API breaks in `TableBuilder`, `Panel` and `Modal`. The desktop views are
  hand-rolled, so this is mechanical but touches every file.
- **Streams vs `poll_events`.** The stream handlers must not block the frame. Use the same
  channel-and-drain pattern as `RelayLink`.
- **Two Topics sources.** `/rewire/topics` data and `WatchTopics` can disagree. The view must say which
  one it is showing.
- **Editing the wrong robot.** With N bridges, the worst UX failure is a stop or subscribe landing on a
  bridge the user didn't mean. Mitigations: targets are explicit checkboxes, not implied; focus is
  shown in every per-bridge panel header; follow-recording is off by default, so focus never moves
  under the user; and interrupting signals list the bridges by name in their confirmation.
- **Partial fan-out.** A signal to N targets can succeed on some and fail on others. Signals are not
  transactional. Report per bridge and never roll back the ones that succeeded.
- **Stream count.** Each controllable bridge holds 3–4 open server streams. Fine for a handful. Revisit
  if fleets reach dozens: a single multiplexed `WatchBridge` stream per bridge is the fallback.

## Not doing

- Linking any bridge crate into the viewer.
- Starting, restarting or killing bridge processes from the viewer.
- Keeping `rewire-desktop` as a second app after phase 4.
- Rebuilding plots or a raw message inspector in egui (FEATURES.md "Not doing" still applies).
