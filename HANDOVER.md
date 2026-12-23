# Lumora • Engineering handover • 2026-12-23

## Resume without chat history
Read AGENTS.md, CONTRIBUTING.md and REQUIREMENTS.md. Run bash test.sh. No production console exists. Separate project [Coordinator](https://github.com/LumoraLighting/coordinator/pull/4) handles task routing.

### Status
- Claude dispatch works through .github/workflows/claude.yml, verified by live runs. Subscription OAuth only, no paid fallback. Usage limits have not been tested.
- LUM-001 to LUM-006 and LUM-008 to LUM-014 are merged. All modules under lumora/ are offline Python reference implementations: fixtures (stable IDs), patch, link (patch against registry), engine (frames from a patch), selection (selections and groups), eventlog (undo and redo), merge (priority, HTP, LTP, lowest, programmer), cues (tracking, block, Cue Only), fade, profile (attributes to channels, frames from values), sacn and artnet (packet encoding). tests/test_profile.py covers the path from cue to frame.
- sACN and Art-Net packets matched the PyPI packages sacn 1.11.0 and stupidArtnet byte for byte on random input. They were not checked against the published standards or real devices.
- LUM-007 sACN output ([issue 13](https://github.com/LumoraLighting/lumora/issues/13)) is not started. It is written in Rust only and depends on LUM-016 and LUM-019.
- Main requires a pull request and green verify, but zero approvals, since the project has a single maintainer. Never merge without the maintainer's explicit approval.

### Dispatch a task
1. Use an open, unassigned issue with satisfied dependencies and a clear scope. As tinkaandersen add ai-ready first, then ai:claude in a separate step. Adding both at once can start two runs.
2. Check Actions, then review the resulting PR and its tests. Retry with the exact comment @claude start while both labels remain. Do not also dispatch the same issue locally.
3. After merge close the issue as completed. Pull requests use "Refs", so issues do not close themselves, and Coordinator only unblocks dependants of completed issues.

### Known gaps and next steps
- Decided by the maintainer on 2026-12-23: the engine is written in Rust. The Python modules and their tests stay as the reference that the Rust version must match.
- Start with LUM-015 (workspace, shared test vectors, fixtures and patch). LUM-016 to LUM-019 port the other modules and can run in parallel once LUM-015 is merged.
- The modules are not connected into a running engine. There is no playback, clock or output loop.
- Fades are not connected to cues, and the event log is not used by any module yet.
- merge defaults to HTP for attributes without a mode. Set LTP explicitly for attributes such as pan and tilt.
- Universes count from 1 as in sACN. artnet.universe_to_port_address converts to Art-Net port addresses.
- Profiles are synthetic. Verify the actual Robe Forte LTX mode and addresses before an isolated Depence test with 24 units. Never transmit to a live rig by default.

## Proposed architecture and milestones
Rust deterministic headless engine with separate clients, persisted event log and snapshots, versioned public commands and subscriptions. Evaluate SQLite, protobuf/gRPC, WebSocket, Tauri/React/TypeScript, wgpu, Lua and sandboxed Wasm. These are candidates, not fixed requirements. Validate on macOS, Linux and Windows. Keep core independent of GUI, AI, network services and vendors. Plugins cannot block output. Prototype failure behaviour and timing before scaling.

0.1 patch and offline frames then sACN. 0.2 programmers, selection, groups, presets. 0.3 tracking, cues, playback. 0.4 SDK and MCP. 0.5 UI and hardware. 0.6 multiuser failover. 0.7 effects. 0.8 spatial, Spectra and pixels. 0.9 media, AI and load tests. 1.0 after field validation. Design stable IDs, extension boundaries, replication and reproducibility from day one. Versions are planning suggestions only.

Record decisions, test commands, blockers and next action on issues. Preserve links to pushed commits. No reliance on a specific AI chat.