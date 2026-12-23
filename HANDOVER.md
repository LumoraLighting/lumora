# Lumora • Engineering handover • 2026-12-23

## Resume without chat history
Read AGENTS.md, CONTRIBUTING.md and REQUIREMENTS.md. Run bash test.sh. No production console exists. Separate project [Coordinator](https://github.com/LumoraLighting/coordinator/pull/4) handles task routing.

### Status
- Claude dispatch works. [PR 5](https://github.com/LumoraLighting/lumora/pull/5) added .github/workflows/claude.yml. The Claude GitHub App and the CLAUDE_CODE_OAUTH_TOKEN Actions secret are verified by live runs on LUM-001 to LUM-004. Subscription OAuth only, no paid fallback. Usage limits have not been tested.
- Merged offline modules: lumora/fixtures.py (LUM-001, stable IDs, [PR 7](https://github.com/LumoraLighting/lumora/pull/7)), lumora/patch.py (LUM-002, virtual patch, [PR 9](https://github.com/LumoraLighting/lumora/pull/9)). LUM-003 added coarse/fine and 24-fixture vectors in tests ([PR 8](https://github.com/LumoraLighting/lumora/pull/8)).
- LUM-004 frame computation is in [PR 10](https://github.com/LumoraLighting/lumora/pull/10). Check whether it is merged and [issue 4](https://github.com/LumoraLighting/lumora/issues/4) closed.
- Main requires a pull request and green verify, but zero approvals, since the project has a single maintainer. Never merge without the maintainer's explicit approval.

### Dispatch a task
1. Use an open, unassigned issue with satisfied dependencies and a clear scope. As tinkaandersen add ai-ready first, then ai:claude in a separate step. Adding both at once can start two runs.
2. Check Actions, then review the resulting PR and its tests. Retry with the exact comment @claude start while both labels remain. Do not also dispatch the same issue locally.
3. After merge close the issue as completed. Pull requests use "Refs", so issues do not close themselves, and Coordinator only unblocks dependants of completed issues.

### Known gaps and next steps
- Patch does not check that fixture IDs exist in FixtureRegistry. The two are not linked yet.
- compute_frames in PR 10 reads Patch._entries. Add a public iterator on Patch.
- Universes count from 1 as in sACN. Convert for Art-Net, which starts at 0.
- Fixture tests use synthetic channel counts. Verify the actual Robe Forte LTX mode and addresses before an isolated Depence test with 24 units. Never transmit to a live rig by default.
- No issues exist yet beyond LUM-004. Next for milestone 0.1 is sACN output on an isolated network.

## Proposed architecture and milestones
Rust deterministic headless engine with separate clients, persisted event log and snapshots, versioned public commands and subscriptions. Evaluate SQLite, protobuf/gRPC, WebSocket, Tauri/React/TypeScript, wgpu, Lua and sandboxed Wasm. These are candidates, not fixed requirements. Validate on macOS, Linux and Windows. Keep core independent of GUI, AI, network services and vendors. Plugins cannot block output. Prototype failure behaviour and timing before scaling.

0.1 patch and offline frames then sACN. 0.2 programmers, selection, groups, presets. 0.3 tracking, cues, playback. 0.4 SDK and MCP. 0.5 UI and hardware. 0.6 multiuser failover. 0.7 effects. 0.8 spatial, Spectra and pixels. 0.9 media, AI and load tests. 1.0 after field validation. Design stable IDs, extension boundaries, replication and reproducibility from day one. Versions are planning suggestions only.

Record decisions, test commands, blockers and next action on issues. Preserve links to pushed commits. No reliance on a specific AI chat.