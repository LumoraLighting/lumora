# Lumora

Companion must run on the same computer as Lumora.

1. In Lumora, turn on the plugin **companion** under Plugins.
2. Add this connection in Companion. It says OK when it has found Lumora.
3. Drag buttons from the presets onto your surface.

There are presets for go, back, pause, release, tap, tempo, blackout and the
master, and one for each cue in the show. **Master dial** is for a dial: turn it
to dim everything, and press it for blackout.

When the show has several cue lists, each of them has presets of its own: go,
back, release, a **level dial** that dims only that list, and its cues.

Leave the folder of Lumora as it is, unless you start Lumora with `LUMORA_HOME`.

## Programming

The playback connection still works without a desk API key. To program:

1. In Lumora's local terminal, enable the desk API (`app all on`) and create an
   app with change rights (`app companion change`).
2. Put the issued key in a private local text file (one key, no other text;
   restrict file permissions to your account). Set **Desk API key file** to
   the path. The current Companion module API does not provide a masked input,
   so the module does not store or display the key in Companion configuration.
3. Set **Desk API address** to the local desk (default
   `http://127.0.0.1:7070`). Do not send the key over untrusted HTTP.
4. Use the Programming presets or bind Programming word, Programming digit,
   Please, Cancel, Backspace, Clear, Undo, and Send programming command.

The typed line and last reply are Companion variables. Run and Master presets
remain independent of the desk API. Timecode presets show the observed frame
and state of each of the ten tracks when the desk API is available.

For a Blackmagic Speed Editor or Replay Editor, add the appropriate control
surface in Companion if your installed version supports it. Assign keys to
the Programming or Run presets and assign the jog wheel's left/right actions
to Master or Level dial rotations as desired. No direct Blackmagic driver,
clutch control or hardware test is included. The Speed Editor and Replay
Editor layouts must be verified with actual hardware.

Step 12 adds the Palette, Reference, Mode and Absolute programming words.
Try `Store Palette Color 12`, `Color 12`, `Intensity Palette 80`,
`Palette Beam 80 Mode Absolute`, `Store Preset 200.1 Color` and
`Group 201 Reference At 80`. Decimal identifiers are entered as text.
See the Step 12 section of Lumora's API.md for current limitations.
