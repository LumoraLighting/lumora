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

9. **Colour** (71–75): Spectra.
   - LUM-207 Emitter data for a lamp type
   - LUM-208 Colour sums
   - LUM-209 Gel books
   - LUM-210 Bring in curves as CSV
   - LUM-211 Find the mix
   - LUM-212 The library of data and books
   - LUM-213 Emitter curves from GDTF
   - LUM-214 The command gel
   - LUM-215 The fader after Apply
   - LUM-216 The Gels part, find a filter
   - LUM-217 The Gels part, score, Apply and fader
   - LUM-218 Raw
   - LUM-219 A colour of your own in a book
   - LUM-220 document Spectra
   - LUM-221 Bring in your own files from the desk
   - LUM-222 Typical emitters
   - LUM-223 A guess for CMY lamps
10. **Calendar, timecode and timeline** (281–290).
   - LUM-224 Dates, times and repeats
   - LUM-225 Sunrise and sunset
   - LUM-226 Calendar entries in the show
   - LUM-227 Calendar commands
   - LUM-228 The calendar runs
   - LUM-229 The Calendar part
   - LUM-230 Read iCalendar
   - LUM-231 An outside calendar from a file
   - LUM-232 An outside calendar from a link
   - LUM-233 Timecode and frame rates
   - LUM-234 MTC in
   - LUM-235 Timelines in the show
   - LUM-236 A timeline plays
   - LUM-237 Record into a timeline
   - LUM-238 Timeline part
   - LUM-239 Step 10 documentation
   - LUM-240 Outside calendars on the page
   - LUM-241 Ten timecode tracks
   - LUM-242 LTC decoder
   - LUM-243 LTC from a sound input
   - LUM-244 Art-Net timecode in
   - LUM-245 Timecode part

### E. Later steps agreed on 2026-12-26

Keep the existing order of work. These steps refine the operator workflow after the current roadmap; reuse the actions, programmers, tracking, user roles and plugins already built rather than making a second engine. Where the data model needs preparation earlier, record the dependency. These decisions refine earlier requirements about presets, groups and programmers. Allocate issue numbers when tasks are opened.

11. **The programming desk.** Done when a theatre programmer can make and update a whole cue with both hands on a keyboard, without a mouse.
   - A command language with the familiar selection and store workflow of MA and the keyboard coverage of Eos. Fixture, Group, Thru, Plus, Minus, At, Intensity, Position, Color, Beam, Preset, Effect, Store, Update, Clear, Undo, Fade, Delay and Please. Example: `Fixture 101 Thru 110 At 80`, `Color 12`, `Store Cue 15 Fade 3`. Final grammar to be checked against existing commands.
   - A virtual programming keyboard, with direct keys for frequent actions and a clearly labelled Shift layer. Touch, encoders and physical keys use the same actions.
   - Build on the existing Companion, MIDI and OSC connections. Companion exposes actions, state feedback, variables and encoder controls, with example layouts for programming, playback and timecode. Try Blackmagic Speed Editor and Replay Editor through Companion, including the jog wheel; hardware support must be tested. Direct keyboard control and playback do not depend on Companion.
   - MIDI Show Control: receive first, then send (maintainer, 2026-12-26)
   - LUM-246 selection words, ranges, ordered union/subtraction and Next/Last
   - LUM-247 value words, fanned intensities and partial preset recall
   - LUM-248 Store Cue, independent Fade/Delay, tracking scope and Please
   - LUM-249 compound commands, existing rights, undo and saved commands
   - LUM-250 virtual Keyboard part and Shift layer
   - LUM-251 physical Program keys, F12 and ordinary text-field behaviour
   - LUM-252 Companion operator commands via the authenticated desk API
   - LUM-253 Companion variables, rotations and programming/playback/timecode presets
   - LUM-254 bounded MIDI Show Control decoder/encoder
   - LUM-255 opt-in, local and rate-limited MSC input; Load not implemented
   - LUM-256 bounded MSC output worker and test command
   - LUM-257 MSC cue start and observed follow feedback without input echo
   - LUM-258 documentation and verification (real MSC and Blackmagic hardware still to test)
12. **Palettes, presets and travelling shows.** Done when the same cue can contain fixed fixtures and a festival group that changes every day.
   - Four palette pools: Intensity, Position, Color and Beam. One common preset pool, containing absolute attribute values and/or palette references. Cues can contain absolute values, palettes and presets. Preserve the existing cross-type value layers where applicable.
   - Palette and preset numbers support integers and decimals, e.g. 200 and 200.1, with exact identifiers rather than floating point, numeric ordering, stable object IDs and normal copy, move and update actions. Decimal precision is three fractional places.
   - Each palette has an Apply Mode: Reference or Absolute. Absolute copies only resolved values into the programmer; Reference keeps the link. Changing the setting affects future applications, not existing stored data. A zoom palette at 80 can therefore be used without storing a palette reference in a preset.
   - Group selection normally expands to individual fixtures. A visible reference mode instead stores the group itself. Both kinds of data may coexist in one programmer, preset or cue. Effects follow the group's order and distribution when its membership changes. Fixed touring fixtures remain unchanged when the local rig is remapped. Explicit fixture data overrides group data per attribute; overlapping group values use recorded order.
   - Store only a chosen selection and attribute family from a programmer into a palette or preset, leaving the other data untouched. When storing a reference-mode palette, replace the stored subset with its reference without changing the output.
   - LUM-259 exact decimal preset and palette identifiers, canonical comparison and stable IDs (merged via #508).
   - LUM-260 four independent palette registers and value families (merged via #508).
   - LUM-261 direct and indirect stable palette value references (merged via #508).
   - LUM-262 Reference and Absolute apply modes (merged via #508).
   - LUM-263 selected-family store, propagation, palette marks, whole-reference-group palette store, cue/list and unused recipe preset trash/restore (merged via #508).
   - LUM-264–266 authored group rules, mixed fixture/group presets and cues, remap, normal and bounded tracking, overlapping group shields, whole blocks and cue parts, and fixed-to-group preview/convert (merged with documented limitations; see API.md).
   - LUM-267 effect and spatial redistribution, library grouping/index/count, chase and four-to-six fixture remap (merged via #508).
   - LUM-268 operator commands, saved and partially bound action migration and shared actions (merged with documented limitations).
   - LUM-269 canvas palettes with explicit storage layer and Apply Mode, keyboard and Companion 0.5; API view test and browser smoke script (merged via #508).
   - LUM-270 integrated two-group touring, live-cue remap, format, scope, recovery and loopback backup takeover tests (merged via #508).
   - LUM-271 API/handover documentation (merged via #508).
13. **Sheets.** Done when a programmer can find and change the relevant data in a 500-cue show without reading hundreds of identical cells.
   - Fixture Sheet with fixtures down and attributes across; Group Sheet for dynamic group data; MA2-inspired Tracking Sheet with cues down and fixtures/groups across. All keyboard accessible, also usable with mouse and touch.
   - Show actual values, palette/preset names and the source of each value, including effects and tracked data.
   - Tracking Sheet filters: all cues, changes only (hide cues with no changes for the selected fixtures and attributes), stored only (including explicit unchanged values), selected fixtures and attribute family. Combine filters. Edit selected cells and cue ranges with explicit tracking scope or cue-only behaviour, extending LUM-080–085.
   - Compact View in the sheets combines fixtures with identical displayed data even if their numbers are not consecutive. Example: fixtures 1–25 are green at position A; fixture 20 becomes blue at position B. Show two entries, `1 Thru 19 + 21 Thru 25` and `20`. Expand to individual fixtures, select all fixtures in a compact entry, and merge entries again when their data matches. Only displayed attributes determine grouping; retain source distinctions when source display is selected. This is a view, never a conversion into a group reference.
   - LUM-272–278 (#509 / merged PR #510): typed source and fixture/cell identities, paged Fixture and Group Sheets, group intent and compiled override inspection, paged fixture/group Tracking Sheet with single-attribute or full-family columns, cue filters and compact fixture histories. Stable range edits expand only the explicitly displayed fixture columns of one editable attribute; logical group columns and effect parameters are inspection-only, with their normal programmer commands available separately. Group membership expands without combining distinct reference identities. CI passed and merged; remaining: physical/show-scale acceptance; see API.md for display boundaries and unsupported direct edits.
14. **Programmers and the lighting designer.** Done when two programmers can work while a designer follows both and adjusts an assigned colour without interrupting either.
   - Extend LUM-073 and LUM-183–203: several independent named programmers per user (at least ten in the acceptance scenario), each with its own selection, values and state. Switching the editing target must not change stage output. Activate, pause, clear, store and merge independently; show which sources win.
   - Programming groups combine the live view of several operators without merging their programmers. A Lighting Designer View shows selected fixtures, values, palettes, presets, unsaved changes, cue, output and timing, with individual or combined views and Compact View. Show overlapping sources and the winner.
   - Designer access is read-only unless control is explicitly granted. Later collaboration may include sending selections, suggestions, cue notes and 3D selections.
   - Delegate is an action and command, e.g. `Group 201 Color Delegate Please`. Bind the request to the originating user and programmer ID, target designer, selection and allowed attributes. Open the relevant designer tool: Spectra (filters and raw colour channels), effect editor (speed, size, phase, waveform and distribution), or position, intensity, beam or timing controls. Permit only the assigned scope; support independent concurrent requests and reject conflicting ownership.
   - The designer adjusts live through the existing source mixer. Done returns the edited data to the originating programmer and releases control atomically, without an output jump or an automatic cue store. Cancel/revoke restores the prior state of the delegated scope without touching unrelated edits. Define disconnect and conflict behaviour before enabling live delegation; keep the light running.
   - First increment (#511): independent editing contexts and network ownership, mix precedence independent of selection, operator status and mix-winner counts. Session-local selections and list context; permission-tested named programmers. Second increment (merged PR #512, CI/browser passed): combined paged Designer View with compact rows and per-browser named viewing groups, scoped live fixed-attribute/gel preview including look-only recipients, concurrent assignments, permission/conflict checks, Done/Cancel, and same-operator fixed programmer merge. Automated acceptance exercises Group 201 Color, an independent position programmer, a second simultaneous assignment, rejection of unauthorized users, preview/save isolation, unchanged output on handover, and storing the returned color in a palette. Remaining under #511: the dedicated effect editor, timing beyond cue part times, richer Spectra integration, shared persisted viewing groups, and physical/show-scale acceptance. See API.md for the precise scope and disconnect rules.
   - Acceptance test: from programmer 1 delegate Group 201 Color, switch to programmer 2 and edit position. Designer finishes; colour returns only to programmer 1, programmer 2 remains unchanged, and output does not jump. Store just the returned colour in a palette or preset before storing a cue. Show pending, returned and unsaved states. Repeat with several operators and delegations.
   - LUM-279 after a restart, each programmer keeps its own values and no preview is left; one undo takes back what the owner got back
   - LUM-280 what uses a preset or palette follows when its families change: cues, presets and group references
   - LUM-281 MIDI Show Control messages are not dropped without a word, and the warnings of a store with a fade are kept
   - LUM-282 the sheets do not hold up GO or typed commands, and the Tracking Sheet shows the dimmers of single cells
   - LUM-283 the designer can start, change and stop effects on what was given, and Cancel leaves the light to the cues
   - LUM-284 the designer can propose fade and delay times for part of a cue; the owner takes them with Done
   - LUM-285 a selection of group references can be given to a designer; a changed group is refused at Done
   - LUM-286 the designer's tools open with the assignment: gels, values, effects and times, with large Done and Cancel buttons
   - LUM-287 the names of Eos and grandMA3 for today's commands, in a table in desk/src/words.rs
   - LUM-288 home, sneak, select last and select active
   - LUM-289 highlight and remdim, next and last through the selection, and select all of them
   - LUM-290 copy cues with their look to free numbers or to another cue list, as one undo step
   - LUM-291 keyboard layouts Lumora, Eos and MA3, chosen by each user
   - LUM-292 the documentation of step 14 in API.md, HANDOVER.md and this roadmap
   - Later: Blind and Preview, Park, Solo in cues, Query, Trace, Make Null, Recall From, At filters, Assign and Align (choice 5 of #511). Viewing groups stay in each user's browser

For these steps add small engine and UI tests, including show-file round trips, tracking filters, mixed fixed/reference cues after a rig change, and delegated-control permissions and handover. No real DMX transmission during automated tests.

### F. The new interface

Before step 15, so that the pages for sound are made in the new look from the start (maintainer, 2026-12-30). The steps are done in the order that they stand here, not by number.

16. **The new interface** (78, #590). Done when a whole evening can be patched, programmed, run and busked on ready-made pages at 1440 × 900, with only a mouse or only a keyboard, and nothing cut off.
   - Dense parts on the free canvas in the look of ETC Eos, for mouse and keyboard first: fixtures by feature group with their presets, values, cues, playbacks and patch.
   - Effects of key frames, with curves, layers, overlap and Quick build.

20. **Fixes after the new interface** (#631). Done when the small faults that were left while step 16 was built are gone, with a test for each.
   - A line that begins with a group no longer saves over it, the marks for up and down, the fixture table with several types of lamp, and the missing tests of the keyboard layouts.
   - What the maintainer finds while trying the new interface is added before the list is approved.

18. **Ready for a real show** (#598). Done when a tour show can be taken to a venue with other lamps, put right there and run, with what a desk needs for that.
   - What a show needs first: lamps that hang the other way, park, gobos and colours by name, another type of lamp and clone without losing the show, blind, and paper.
   - Then house and tour: DMX in, parts of other shows, versions for venues, finding where lamps hang, followspots and RDM. Boxes for DMX over USB are left out (maintainer, 2026-12-30).

19. **An app for the Mac** (#608). Done when someone who has never used a terminal can download Lumora, open it, make a show and turn sending on.
   - LUM-368 Find supplied resources and keep operator additions outside the app.
   - LUM-369 Run a single local desk without terminal input and keep bounded logs.
   - LUM-370 Create, reopen, import and recover shows from the start page.
   - LUM-371 Confirm network cards and switch output without interrupting cues.
   - LUM-372 Show output status and review destinations from the page.
   - LUM-373 Run plugins with isolated Python and the bundled video tools.
   - LUM-374 Verify pinned Python and FFmpeg sources and collect licence notices.
   - LUM-375 Package the menu bar and desk in an ad hoc signed Apple silicon app.
   - LUM-376 Build a versioned disk image with instructions and a checksum.
   - LUM-377 Test the copied app on GitHub and leave tagged releases in draft.
   - LUM-378 Offer optional release notices and preserve older shows before saving.
   - LUM-379 Document installation, first use, updates, removal and support.
   - Later: Windows, Macs with Intel, and signing with an Apple Developer account.

### G. Sound, video and pixels

15. **Sound playback, video and pixel mapping** (291–320, #513).
   - First increment: `reference-media` Look-only browser plugin for user-selected local multitrack audio and one reference video, approximate waveforms, offsets, gain/mute, seek/speed, independent transport or read-only follow of exact timeline frame/rational seconds. Missing/stale clock pauses playback; files remain local and are not saved. Explicit arrangement save/load retains track metadata, timeline choice and rehearsal marks; no automatic playback.
   - `pixelmap` Values plugin: fixed stable fixture/cell identities, normalized XYZ strips and serpentine grids, reverse/rotation/mirror, 16-bit RGB/RGBW including additive inverted CMY profile mapping, deterministic layers (solid/gradient/checker/band/static sampled RGBA raster), masks and blend modes, gamma and fixture-kind normalized output cap. Bounded preview and explicit process/mapping/rig-session arm, no persistent arm. Existing patch/routing/mixer owns all physical output.
   - Second increment: trim/source in-out and draggable clip offsets, explicit local bounded FFT and onset candidates with seek, arrangement persistence of trim. Pixel mapping snapshots selected existing show/MVR fixture locations using stable IDs and uniform 3D normalization, draws and resamples polylines, imports bounded SVG line/polyline geometry, offers top/front/side projection, text raster and animated translating masks. No automatic re-map or live input.
   - Third increment: low-resolution local video source (≤16×16, ≤4 Hz) with a single bounded publisher lease, fresh-frame/explicit arm requirement, release on loss, and no persistence or autosave/guard updates for session frames. Explicit single-device Web Audio prepared mode, shared audio clock and source-channel routing for bounded local decoded audio while detached; metadata-only OTIO JSON exchange for one clip per track plus optional gap, local file matching and no external fetch. See plugin README files for supported subsets/limits.
   - Fourth increment: fixed-world whole-fixture placement following (up to 24 targets, independently leased session updates and no automatic refit), coexistence with static strips and local video, release/rearm on loss. Offline Spectra-based per-kind linear RGB-to-additive-emitter calibration export from verified matching profile and non-estimated spectral data, opt-in import, bounded multi-channel output and gamut flags; no unmeasured spectral guesses.
   - Fifth increment: acknowledged mapping Apply before source start/arm; local explicit UDP position adapter bound to external marker IDs (mixed desk/external/static source support, complete snapshots, independent lease and release/close on loss). Conservative local constant-tempo review candidate from observed onset times, rejects coarse or ambiguous estimates, no automatic cue or clock control.
   - Sixth increment: direct receive-only PSN v2 data adapter, explicit IPv4 interface/selected sender and multicast or unicast, numeric marker bindings, bounded complete-frame assembly/validity-aware release, saved signed-axis/offset transform and synthetic binary loopback integration. No PSN transmission or physical validation.
   - Seventh increment: explicit optional WebGPU procedural RGBW compositor (CPU mask/binary decisions and existing CPU fixture encoding; persistent WGSL pipeline), saved renderer selection and visible CPU fallback. Runtime failure/timeout releases and requires new arm, no change in safety bounds. Synthetic parity tests and 512-pixel/16-layer benchmark; physical GPU throughput and acceptance still required.
   - Eighth increment: GPU static RGBA raster and leased video layers with CPU-exact nearest texel decisions, alpha/linear-sRGB shader sampling, one bounded stream upload slot cleared on loss, and shared CPU fixture encoding. Scale to 1,024 pixels/4,096 keys subject to atomic wire budget; preview sampled to 512 points. Add 1,024-pixel mixed-media software-GPU benchmark and eight-universe dry engine acceptance test. No full-resolution decode, distributed render or physical acceptance yet.
   - Ninth increment: explicit local TCP raw RGBA media bridge (LMP1, up to 256×256, binary bounded framing, one session-token-bound publisher, latest complete frame, decoder/receiver/lease rejection and release on loss). Persist only browser/native input choice; UI explicit start/stop, local reference sender for synthetic data or user-provided decoded RGBA, larger GPU upload slot and high-resolution parity benchmark. No external network media protocol, full-resolution decode or physical acceptance.
   - Tenth increment: real render-only CPU/optional WebGPU worker processes, explicit pinned TLS IPv4 pairing and bounded frame protocol. The coordinator splits one mapping into 2–8 balanced shards, shares a frame timestamp and optional cached RGBA snapshot, and validates all results before central fixture encoding and one atomic Set. A failed, late or disconnected shard releases the entire contribution and invalidates pairing/arm; no partial frame or silent live fallback. Up to 2,048 pixels/8,192 keys subject to the existing wire budget. Separate-process CPU/media parity and failure tests, mixed GPU/CPU parity in software-Vulkan CI, and a 16-universe dry engine scale test. Physical separate-machine latency, throughput and larger-scale output remain open.
   - Eleventh increment: bounded wire v40 staged atomic plugin SetBatch (Begin/ordered Chunk/Commit/Abort, max 32,768 rows and 2 MiB staged for two seconds outside the mixer); no partially applied chunks. Pixel coordinator selects SetBatch when a full frame/release exceeds the existing line cap. Increase distributed mapping to 4,096 pixels/16,384 output keys, minimum four workers at that scale. Separate-process CPU parity, batch reconstruction and dry atomicity/rights/disconnect tests. Real show-scale throughput and larger engine acceptance remain open.
   - Remaining: persisted media assets and advanced multi-clip timeline editing, native sample-accurate/multi-device routing and external timecode lock, full-length/variable-tempo beat tracking, capture and richer timeline annotations, full OTIO/editor interoperability and external media plugins; full MVR/cell geometry, native PSN transmit, hardware/multicast acceptance, NatNet/OSC tracking adapters and moving fixture zones, full-resolution image/video/network/live camera inputs and node/shader sources, full per-color Spectra optimization and physical calibration, full-resolution GPU media and wider node/shader rendering, larger-scale distributed rendering (beyond the bounded batch ceiling) and real multi-host/show-scale/physical acceptance. The reference plugins are deliberately bounded; see their README files and API.md.

### H. Community

17. **Community** (46–49, 236–250, 381–397): libraries, association, releases, test shows.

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
