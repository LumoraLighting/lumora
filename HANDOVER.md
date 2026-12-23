# Lumora • Engineering handover • 2026-12-23

## Resume without chat history
Read AGENTS.md, CONTRIBUTING.md and REQUIREMENTS.md. Run bash test.sh (Python 3.9+ and stable Rust). No production console exists. Separate project [Coordinator](https://github.com/LumoraLighting/coordinator) handles task routing.

### Status
- Claude dispatch works through .github/workflows/claude.yml, verified by live runs. Subscription OAuth only, no paid fallback. A run stops after 25 turns and loses its work: LUM-021 failed that way. Split larger tasks or do them in a local session.
- LUM-001 to LUM-006 and LUM-008 to LUM-014 are merged. All modules under lumora/ are offline Python reference implementations: fixtures (stable IDs), patch, link (patch against registry), engine (frames from a patch), selection (selections and groups), eventlog (undo and redo), merge (priority, HTP, LTP, lowest, programmer), cues (tracking, block, Cue Only), fade, profile (attributes to channels, frames from values), sacn and artnet (packet encoding). tests/test_profile.py covers the path from cue to frame.
- sACN and Art-Net packets matched the PyPI packages sacn 1.11.0 and stupidArtnet byte for byte on random input. They were not checked against the published standards or real devices.
- LUM-015 to LUM-019 are merged. The Rust crate engine/ has every module that the Python reference has, except lumora/engine.py, which profiles replace. Shared vectors in vectors/ check Rust against Python. Known differences are listed in the pull requests ([36](https://github.com/LumoraLighting/lumora/pull/36), [37](https://github.com/LumoraLighting/lumora/pull/37), [38](https://github.com/LumoraLighting/lumora/pull/38), [39](https://github.com/LumoraLighting/lumora/pull/39), [40](https://github.com/LumoraLighting/lumora/pull/40)).
- LUM-020 cue playback is merged ([PR 44](https://github.com/LumoraLighting/lumora/pull/44)), Rust only: go, back, goto, pause, resume and release with fades, programmer on top, frames out. The caller supplies the time.
- LUM-007 sACN output is merged ([PR 41](https://github.com/LumoraLighting/lumora/pull/41)), Rust only. Output is off until enabled and needs an explicit interface. It has only been tested over loopback, never on a network or with Depence.
- Main requires a pull request and green verify, but zero approvals, since the project has a single maintainer. Never merge without the maintainer's explicit approval.

### Dispatch a task
1. Use an open, unassigned issue with satisfied dependencies and a clear scope. As tinkaandersen add ai-ready first, then ai:claude in a separate step. Adding both at once can start two runs.
2. Check Actions, then review the resulting PR and its tests. Retry with the exact comment @claude start while both labels remain. Do not also dispatch the same issue locally.
3. After merge close the issue as completed. Pull requests use "Refs", so issues do not close themselves, and Coordinator only unblocks dependants of completed issues.

### Known gaps and next steps
- Decided by the maintainer on 2026-12-23: the engine is written in Rust. The Python modules and their tests stay as the reference that the Rust version must match.
- LUM-022 adds the program lumora-play (desk/src/bin, logic in desk/src/runner.rs). It plays a cue list from the keyboard at a fixed rate and sends sACN only with both --send and --interface. On 2026-12-23 the maintainer received its multicast sACN in grandMA3, sent from a Mac. The Depence test of the 24 units in rigs/iforte-ltx-24/README.md is not confirmed yet.
- LUM-023 gives cues their own fade times and a follow time to the next cue, in Python and Rust. Playing them is in engine/src/stage.rs. Hang, wait, parts and per-attribute times are not built. The event log is not used by any module yet.
- merge defaults to HTP for attributes without a mode. Set LTP explicitly for attributes such as pan and tilt.
- Universes count from 1 as in sACN. artnet.universe_to_port_address converts to Art-Net port addresses.
- LUM-024 adds programming to lumora-play: select units, set values, store and time cues, undo and save (desk/src/editor.rs). LUM-025 adds groups, presets that cues follow, and deleting and renumbering cues. A show file holds cues, groups and presets (desk/src/show.rs); links from cues to presets are in the cue list in both Python and Rust. Releasing a value from a cue is not available as a command yet. The maintainer reported on 2026-12-23 that cue times and follow work on a Mac.
- LUM-026 adds a control page to lumora-play, with --ui PORT (desk/src/web.rs, desk/ui). It is a first step and can be replaced: it only sends text commands and reads one JSON state (Runner::view). It listens on loopback only, checks Host and Origin, and has no login, so do not open it to a network without one.
- The maintainer reported on 2026-12-23 that the control page works on a Mac.
- LUM-027 adds effects (engine/src/effects.rs). An effect is a set of ordinary values such as dimmer.amount and dimmer.speed, so cues, tracking, presets and undo need no special cases. The numbers of the forms are stored in shows and must not change. There is no Python reference for it.
- The maintainer reported on 2026-12-23 that effects work on a Mac.
- LUM-028 adds cue names (in the cue list, in both Python and Rust) and a tempo that effects can follow (Beat in engine/src/effects.rs). The tempo is live: it is saved with the show, but it is not an undo step and does not make the show unsaved.
- The maintainer decided on 2026-12-23 that access from an iPad or phone is for much later. Do not propose it as the next task.
- The maintainer reported on 2026-12-23 that cue names and tap tempo work on a Mac.
- LUM-029 adds master, blackout (last step in Playback::output, on the attribute dimmer) and autosave (desk/src/autosave.rs). The autosave exists only while there are unsaved changes, and is written from its own thread so that it cannot delay frames.
- The maintainer reported on 2026-12-23 that master, blackout and autosave work on a Mac.
- LUM-030 adds several fixture types and a patch in the show (engine/src/rig.rs). A show without "patch" uses --rig. RGB fixtures have the attributes cyan, magenta and yellow, inverted at the output, so colours work across types. `dimmed` in a profile makes a dimmer for fixtures without one. The Python reference has both.
- The maintainer reported on 2026-12-23 that the patch and the new types work on a Mac.
- LUM-031 imports types from GDTF files on the control page (desk/src/gdtf.rs). Files are read in the connection's thread, and only the finished type goes to the main loop. Types are stored in profiles/imported, which Git ignores. Do not commit GDTF files or profiles from manufacturers. Tested with made-up files and the nine BlenderDMX files of open-stage, not with a file from a manufacturer.
- LUM-032 adds cells (engine/src/cells.rs). A value of cell 3 is a value of the unit called cyan.3, so cues, fades and effects do not know about cells. The editor sends cyan to all cells when the unit has it only there. A selection or group holds a cell as "unit id#3". A cell in `dimmed` gets its own dimmer, full by default. The Python reference has the profile part.
- Playback no longer uses the merger (engine/src/merge.rs), because it has one source. Reading and rendering 1200 cells with two effects was too slow with it.
- LUM-033 adds a tempo to cues (in the cue list, in both Python and Rust), set when the cue starts, and `one`, which makes the current beat the first (Beat::restart). Tempo is not tracked: a cue without one leaves the live tempo alone.
- LUM-034 adds fixtures with several start addresses. A profile lists the channels at each in `parts`, and its offsets go on from one to the next. The patch has a row per part in both Python and Rust, and a unit in a show has the other addresses in `more`. Only the last step of rendering knows about parts, so cues, effects and cells do not.
- The maintainer reported on 2026-12-23 that LED bars, tempo in cues and several addresses work on a Mac.
- LUM-035 separates the engine from the desk. engine/ plays and sends (Stage in engine/src/stage.rs, the program in engine/src/server.rs) and does not depend on desk/. The desk knows it only through the messages in engine/src/wire.rs: one JSON value per line over loopback TCP, with a version and a random key that is in ~/.lumora/engine.json (or LUMORA_HOME). Change wire::VERSION when old and new would misunderstand each other. lumora-play starts itself again with --engine. An engine that sends goes on without its desk; one in a dry run ends with it.
- The maintainer decided on 2026-12-23 that the engine comes before plugins. If the engine itself crashes, nothing takes over.
- LUM-036 lets plugins connect beside the one desk (Door in engine/src/server.rs, wire version 2). The desk admits each with a key of its own and rights: play, values, master, or only look. The key is in plugins/NAME.json beside engine.json. Values of plugins lie over the cues and under the programmer, the latest wins among plugins, and they go when the connection ends. Requests from plugins wait in a queue that gets a quarter of the time between frames, after the desk.
- Plugins are not installed or started by Lumora, not remembered after the engine stops, and not sandboxed. They ask for changes themselves: there are no subscriptions yet.
- The test rig is 24 Robe iForte LTX WB units in mode 1, patched back to back from universe 1 address 1 (maintainer, 2026-12-23). The profile in profiles/ follows Robe's DMX protocol version 1.7. The patch is in rigs/iforte-ltx-24. Confirm in Depence that units 10 and 19 start at 2.1 and 3.1. All other profiles are synthetic.
- Each profile attribute is `fade` (default), `snap` or `locked` (LUM-021). Snap attributes change after the cue delay without passing through other functions. Locked ones, special_functions and max_light_intensity on the iForte LTX, always render the default, and cues and the programmer cannot set them.
- Test with Depence on an isolated network first. Never transmit to a live rig by default.

## Proposed architecture and milestones
Rust deterministic headless engine with separate clients, persisted event log and snapshots, versioned public commands and subscriptions. Evaluate SQLite, protobuf/gRPC, WebSocket, Tauri/React/TypeScript, wgpu, Lua and sandboxed Wasm. These are candidates, not fixed requirements. Validate on macOS, Linux and Windows. Keep core independent of GUI, AI, network services and vendors. Plugins cannot block output. Prototype failure behaviour and timing before scaling.

0.1 patch and offline frames then sACN. 0.2 programmers, selection, groups, presets. 0.3 tracking, cues, playback. 0.4 SDK and MCP. 0.5 UI and hardware. 0.6 multiuser failover. 0.7 effects. 0.8 spatial, Spectra and pixels. 0.9 media, AI and load tests. 1.0 after field validation. Design stable IDs, extension boundaries, replication and reproducibility from day one. Versions are planning suggestions only.

Record decisions, test commands, blockers and next action on issues. Preserve links to pushed commits. No reliance on a specific AI chat.