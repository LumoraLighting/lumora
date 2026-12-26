# Lumora roadmap

Agreed with the maintainer on 2026-12-23, after reading the answers to all 400 product questions again. Numbers in brackets are question numbers, see REQUIREMENTS.md. The answers say what Lumora is to do, and hardly ever when. The order here follows what builds on what, and answer 400: first a small, stable desk that people can use, drawn so that it can grow.

## Five rules

Everything new has to fit these. An issue says which questions it answers and how it follows the rules. If it cannot, it waits.

1. **Everything is an object.** Units, groups, presets, cues, effects, masters and buttons have an id that never changes, and a number, name and colour that can.
2. **Everything that can be done is an action.** Buttons, keys, hardware, plugins, macros and AI use one list of actions.
3. **All light has a source.** Cue lists, programmers, effects, plugins and masters meet in one place, and the desk can explain the result.
4. **Everything on the screen is a part of a plugin.** Our own parts use the same access as those of others.
5. **The light never stops** because of a screen, a plugin, AI or a network.

## Steps

Each step is made of small tasks that the maintainer can try on a Mac. Older shows keep opening (233).

### A. Foundation

1. **Objects** (29, 91, 230, 361–365, 369, 370). Done when everything can be renamed and renumbered without breaking anything, the desk shows where a preset is used, and something deleted can be brought back.
   - LUM-058 groups and presets: id, number, name, colour
   - LUM-059 cue lists and cues in the same way
   - LUM-060 notes and tags for groups, presets, cue lists and cues. Units follow when they have a name of their own
   - LUM-061 where a preset, cue or cue list is used
   - LUM-062 bringing back groups, presets, cues and cue lists that were deleted
2. **Actions** (17, 81, 85, 86, 92, 93, 111–116, 182, 213, 255). Done when every action can be put on a button, a key or a Stream Deck, macros can be recorded, one field finds everything, and undo works after a restart. Each action says who did it. AI tools get the same list (10, 35–37, 261–280).
   - LUM-063 one list of all actions, and one field that finds them and everything in the show
   - LUM-064 keys for actions
   - LUM-065 buttons with actions, for a press, letting go, two presses, holding and Shift
   - LUM-066 macros that are recorded
   - LUM-067 undo after a restart, and who did what when
   - LUM-068 waits in macros
   - LUM-069 the list for other programs and AI
3. **Values and sources** (13–15, 40–45, 104–106, 121–126, 131–137, 366–372). Real units, relative values, several programmers with pause, freeze and masters. Done when three versions of a scene can be compared, and pressing a unit tells why it looks as it does.
   - LUM-070 why a unit looks as it does: every source, what wins, and what is sent (104–106)
   - LUM-071 real units: degrees and kelvin beside percent and DMX (367, 368). Metres and lux wait for step 5, as they need to know where the lamps hang
   - LUM-072 relative values: offsets that lie on top of a value, and a change from what it is now (371, 372)
   - LUM-073 several programmers, with pause, priority and fades between them, saved with the show (13–15, 40–42, 45). Sending one to another user (43) waits for several users in step 8
   - LUM-074 freeze as on grandMA3 (44): a cue takes what it sets from the programmer, unless freeze is on. This replaces answer 13, that the programmer wins until it is cleared
   - LUM-075 more ways to mix the dimmers of cue lists: highest, lowest, add, subtract and multiply (121)
   - LUM-076 priority for a part of the values in a cue list, and feature groups of your own (123, 366)
   - LUM-077 a time to fade in for each list, curves of your own for faders, and one fader for several parts of the values (124–126)
   - LUM-078 any number of masters, for values, effects, cue lists, speed and rate, over what you choose and under each other, and units that the grand master and blackout leave alone (131–137)
   - LUM-079 ways to mix from plugins, as formulas that the engine does the sums of (122)

### B. The first real desk

4. **Theatre** (16, 18–21, 25, 57, 336–355). Editing in a cue, track sheet, parts, Hang and Wait, Block and Assert, what a change will affect, and presets across types with the same colour engine. Done when a whole performance can be programmed and run.
   - LUM-080 the track sheet, and changing a value in a cue without the programmer, with how far it goes on (16, 336, 341)
   - LUM-081 cue only for a change or a list, how far a change goes on, Block and Assert (19, 338–340)
   - LUM-082 change a cue by an amount, `in CUE ATTRIBUTE by AMOUNT` (337)
   - LUM-083 change several cues at once, `in FIRST thru LAST` (337)
   - LUM-084 several cues chosen in the track sheet
   - LUM-085 effects and offsets shown in the track sheet, not changed there
   - LUM-086 hang in cue lists, stored in Rust and Python
   - LUM-087 the engine plays a hang from the end of the fades
   - LUM-088 `hang CUE SECONDS|off` on the desk
   - LUM-089 the hang field in the cue times on the page
   - LUM-090 `update` writes values into the cue they come from (342)
   - LUM-091 `update preset` writes values into the presets they come from (342)
   - LUM-092 a preset without layers gives a unit with no value of its own the value of the lowest-numbered unit of its type, or else of its family, never pan or tilt
   - LUM-093 cue parts 1 to 99 in cue lists, stored in Rust and Python
   - LUM-094 the engine plays cue parts with their own times
   - LUM-095 `cuepart` on the desk
   - LUM-096 cue parts table on the page
   - LUM-098 families of lamps with `family TYPE NAME`, Robe T1 and T2 in Robe T from the start
   - LUM-099 the type of each preset kept in the show file
   - LUM-100 shared preset values kept in layers in the show file
   - LUM-101 lamps look through the layers of a preset: own value, then type, family, universal, without borrowing from another lamp
   - LUM-102 the page chooses how a preset is recorded when saved
   - LUM-103 record a preset as selective, global, colour family or universal, `preset NAME as TYPE`

### C. What makes Lumora different

5. **Space** (26, 33, 61–70, 97–99): positions, MVR, XYZ, groups by place, a 3D view for each programmer, also through Depence.
   - LUM-104 where lamps hang, kept in the show file
   - LUM-105 hang and turn lamps from the desk (`place`, `turn`)
   - LUM-106 the sums for aiming
   - LUM-107 aim lamps at a point, `aim UNITS at X Y Z` (not checked on a real lamp)
   - LUM-108 sort a selection by place, `sort x|y|z [down]`
   - LUM-109 targets kept in the show file
   - LUM-110 save targets and aim at them, `target NAME X Y Z` and `aim UNITS at target NAME` (not checked on a real lamp)
   - LUM-111 select lamps by where their beam meets the floor, `select floor X Y RADIUS`
   - LUM-112 read an MVR file
   - LUM-113 get places from an MVR file, in the Patch menu
   - LUM-114 export places as MVR
   - LUM-115 beam directions in the state
   - LUM-116 places on the page
   - LUM-117 the plan from above, on the page
   - LUM-118 the 3D part: floor, lamps, beams and targets
   - LUM-119 one programmer in the 3D part
6. **Effects** (30–34, 100, 373–376): one engine with a simple view and nodes, driven by place, music, variables and faders.
   - LUM-121 steps in the engine: up to four values on any attribute, with fades when steps come and go
   - LUM-122 the `steps` command on the selection, with `smooth`; on attributes that snap only steps run, and they always jump
   - LUM-123 steps on the page: a field for each value, Add step, Remove and Smooth
   - LUM-124 spread an effect by place, `spread PERCENT along x|y|z` or from a point
   - LUM-125 spread by place on the page
   - LUM-126 variables in the engine: 64 levels, `sizeby` and `speedby`, and the Follow form
   - LUM-127 variables in the desk and the show file: `variable NAME PERCENT` and `variable NAME off`
   - LUM-128 size and speed by a variable, and `follow` with a variable
   - LUM-129 variables on the page, with a fader for each
   - LUM-130 Follow the music: the microphone level to a variable, at most 30 times a second
   - LUM-131 a variable calculated from others, `variable NAME = EXPRESSION`
   - LUM-132 effects as nodes: the Nodes part shows running effects as boxes, with the same commands as the effect panel
   - LUM-134 ten speed masters in the engine, and the effect value `master` for an effect that goes by beats
   - LUM-135 speed masters follow hand, midi, link or sound, without a jump (not tried with real equipment)
   - LUM-136 speed masters in the desk: `speedmaster NUMBER BPM|tap|one|name|sync`, kept in the show
   - LUM-137 speed masters on the page, and a choice of speed master for effects that go by beats
   - LUM-138 MIDI clock: the clock of a chosen MIDI input sets the tempo of a speed master (not tried with real equipment)
   - LUM-139 beat of the sound: the microphone finds the tempo and beat for a speed master, with `Half` and `Double` (not tried with real music)
   - LUM-140 Ableton Link plugin in plugins/link, separate from Lumora: it sends Link's tempo and place to the engine (not tried). A DJ app that turns Link on after the plugin is on takes the 120 BPM of the session that the plugin started
   - LUM-141 turn counts and seeded random numbers in the engine, for effects (nothing used them when merged)
   - LUM-142 library effects in the engine, absolute kind: 2 to 50 actions that fade to levels by attribute
   - LUM-143 order, run, seed, grouping and trail for library effects
   - LUM-144 the kinds step (1 to 100 steps) and relative (linear, focus, colour shapes)
   - LUM-145 the kind random: a channel for each attribute, with its own cycle and variances
   - LUM-146 effects in the show, kept as groups and presets are
   - LUM-147 put a library effect on lamps: `effect N`, `effect size`, `effect rate` and `effect off`
   - LUM-148 make and change effects: `effect N new`, `effect N set`, `copy effect N` and `random ATTR LOW HIGH`
   - LUM-149 steps and actions of an effect changed one by one: `effect N action K` and `effect N step K`
   - LUM-150 the effect library in the desk, with a button for each effect
   - LUM-151 the effect editor: name, time or beats, speed master, order, run, random number, grouping, trail and the chart of steps or actions
   - LUM-152 drawings for relative and random effects, `effect N add ATTRIBUTE`, `effect N remove ATTRIBUTE` and `effect N set scale NAME PERCENT`
   - LUM-153 draw a shape: `effect N shape X,Y X,Y ...`, drawn with a finger or the mouse in the editor
   - Later: more than four steps; a time and a curve for each step; steps of phasers that are presets; the other entry and exit modes of Eos; a bitmap generator; a free node editor, after the view of LUM-132 has been tried
7. **Concerts** (118–120, 127–130, 138–150, 177, 178, 325–331): pages, snapshots, colour matrix, setlists, recording, MIDI and OSC. MIDI and OSC also drive variables (maintainer, 2026-12-25).
   - LUM-154 a fader part for one thing
   - LUM-155 pinned parts in the show
   - LUM-156 pinned parts on the canvas
   - LUM-157 snapshots in the show
   - LUM-158 save and use snapshots
   - LUM-159 snapshots on the page
   - LUM-160 catch what the lamps do (`capture`)
   - LUM-161 colour matrix
   - LUM-162 busking page, with New page
   - LUM-163 the setlist in the show
   - LUM-164 make and change the setlist (`song add`, `name`, `do`, `move`, `off`)
   - LUM-165 go through the setlist (`song go`, `song next`, `song back`)
   - LUM-166 setlist part
   - LUM-167 what controls do, in the show
   - LUM-168 map an input (`map`)
   - LUM-169 apply an input; inputs cannot undo or redo
   - LUM-170 read OSC messages
   - LUM-171 listen for OSC (`osc on PORT`)
   - LUM-172 read MIDI from the computer (tried on a Mac with a virtual device, not with a physical controller or on Windows)
   - LUM-173 use MIDI inputs (`midi NAME on`)
   - LUM-174 controls part for MIDI and OSC
   - LUM-175 document step 7
   - LUM-176 MIDI clock (`midi clock NAME`, `speedmaster NUMBER sync midi`; tried on a Mac with a virtual device, not with a physical controller)
8. **Several people and backup** (7, 151–170, 201–215).
   - LUM-177 the beat of the sound in Rust
   - LUM-178 sound inputs without a browser
   - LUM-179 choose the input for the beat
   - LUM-180 half and double the beat
   - LUM-181 follow the music from the input
   - LUM-182 the page chooses the sound input
   - LUM-183 users and their roles
   - LUM-184 the page on the network
   - LUM-185 each user has a selection and a programmer
   - LUM-186 the history says who
   - LUM-187 see who is there
   - LUM-188 give a programmer to another user
   - LUM-189 a part for users
   - LUM-190 choose the sACN priority
   - LUM-191 an engine takes over another's state while it runs
   - LUM-192 the main computer offers its state
   - LUM-193 run as a backup
   - LUM-194 take over by hand, and see the backup
   - LUM-195 check that the backup is in step
   - LUM-196 document step 8
   - LUM-197 take back one step
   - LUM-198 undo and redo for each user
   - LUM-199 the main computer waits when it comes back
   - LUM-200 limits for users
   - LUM-201 limits take effect
   - LUM-202 locks
   - LUM-203 limits and locks on the page
   - LUM-204 two networks
   - LUM-205 both computers on two networks
   - LUM-206 see and try the two networks
   - Later: discovery, moving an engine, compute nodes, distributed universes and automatic balancing (152, 154–160), interfaces for roles (168), internal messages and tasks, and roaming settings

### D. Extensions

9. **Colour, time and pixels** (71–75, 281–320): Spectra, timecode, timeline, sound, video, pixel mapping.
10. **Community** (46–49, 236–250, 381–397): libraries, association, releases, test shows.

## Until steps 1 to 3 are done

No new canvas parts, plugins, fixture types or effect forms, except where a step needs them. Faults are still put right at once.

## Later decisions that go before the answers

- The UI is a free canvas, not docked windows (78).
- iPad and phone are for much later (80, 357).
- Node editor (31) and 3D in the engine (61) were wanted from the start. They come in steps 6 and 5, on top of the foundation.

## To be asked before step 8

The answers were spoken and can be read in more than one way.

- 162: whether a backup calculates all the light all the time. Taking over in the middle of a fade (166) speaks for it.
- 197–200: one "no" was given after four questions. Whether it was for all of them, also the separate administration page.
