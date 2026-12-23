# 24 Robe iForte LTX WB, mode 1
Test rig for Depence on an isolated network. Each unit uses 54 channels, so nine fit in a universe (channels 1 to 486). The maintainer confirmed that the units are patched back to back from 1.1. That each full universe continues at address 1 of the next is an assumption. Confirm it in Depence before sending.

| Universe | Units | Start addresses |
|---|---|---|
| 1 | 1 to 9 | 1, 55, 109, 163, 217, 271, 325, 379, 433 |
| 2 | 10 to 18 | 1, 55, 109, 163, 217, 271, 325, 379, 433 |
| 3 | 19 to 24 | 1, 55, 109, 163, 217, 271 |

The profile is `profiles/robe-iforte-ltx-mode-1.json`, from Robe's "Robin iForte LTX WB/FS DMX protocol", version 1.7. Defaults are Robe's: shutter open, dimmer at zero.
