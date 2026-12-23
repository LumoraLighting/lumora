# 24 Robe iForte LTX WB, mode 1
Test rig for Depence on an isolated network. Each unit uses 54 channels, so nine fit in a universe (channels 1 to 486). The maintainer confirmed that the units are patched back to back from 1.1. That each full universe continues at address 1 of the next is an assumption. Confirm it in Depence before sending.

| Universe | Units | Start addresses |
|---|---|---|
| 1 | 1 to 9 | 1, 55, 109, 163, 217, 271, 325, 379, 433 |
| 2 | 10 to 18 | 1, 55, 109, 163, 217, 271, 325, 379, 433 |
| 3 | 19 to 24 | 1, 55, 109, 163, 217, 271 |

The profile is `profiles/robe-iforte-ltx-mode-1.json`, from Robe's "Robin iForte LTX WB/FS DMX protocol", version 1.7. Defaults are Robe's: shutter open, dimmer at zero.

## Test in Depence
Use an isolated network, or run Depence and Lumora on the same computer. Make sure no real fixtures can receive the signal.

1. Install Rust from https://rustup.rs and get this repository.
2. In Depence, patch 24 iForte LTX WB in mode 1 with the addresses above, and turn on sACN input for universes 1 to 3.
3. Do a dry run first. It sends nothing:

   ```bash
   cargo run --release --locked --bin lumora-play -- --rig rigs/iforte-ltx-24 --profile profiles/robe-iforte-ltx-mode-1.json
   ```

4. Add `--send --interface ADDRESS` to the same command to send. ADDRESS is this computer's IPv4 address on the isolated network. If multicast does not arrive, also add `--unicast ADDRESS` with the address of the Depence computer. On the same computer, `--interface 127.0.0.1 --unicast 127.0.0.1` keeps everything off the network.
5. Press Enter for the next cue. Stop with `q`, which ends the sACN streams. Ctrl-C does not, so receivers wait for their own timeout.

`cues.json` holds the test cues. Every cue fades over 3 seconds unless `--fade` says otherwise.

| Cue | Expected |
|---|---|
| 1 | All units open to full, white, pointing at their centre position |
| 2 | All units fade to cyan |
| 3 | Pan fans out to 45 degrees on each side, tilt moves 45 degrees |
| 4 | All units fade to dark |

Check that all 24 units react, and in particular units 9, 10, 18 and 19 at the universe boundaries.
