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

4. Add `--send --interface ADDRESS` to the same command to send. ADDRESS is this computer's IPv4 address on the isolated network. If multicast does not arrive, or to keep it to one receiver, also add `--unicast ADDRESS` with the address of the Depence computer. On the same computer, `--interface 127.0.0.1 --unicast 127.0.0.1` keeps everything off the network.
5. Press Enter for the next cue. Stop with `q`, which ends the sACN streams. Ctrl-C does not: the light goes on, see below.

`cues.json` holds the test cues. Each cue has its own times, in microseconds:

- `timing`: `up_us` for rising values, `down_us` for falling ones, and optionally `delay_us` and `curve` (`linear`, `ease-in`, `ease-out`, `ease-in-out` or `snap`). A cue without it uses `--fade`.
- `follow_us`: the next cue starts by itself this long after this one started. Pausing holds it. After `b`, nothing follows until the next `g` or `c`.

| Cue | Time | Expected |
|---|---|---|
| 1 | 2 s, and cue 2 starts by itself 6 s after cue 1 | All units open to full, white, pointing at their centre position |
| 2 | 4 s | All units fade to cyan |
| 3 | 1 s delay, then 5 s with a soft start and stop | Pan fans out to 45 degrees on each side, tilt moves 45 degrees |
| 4 | 3 s | All units fade to dark |

Check that all 24 units react, and in particular units 9, 10, 18 and 19 at the universe boundaries.

## Build your own show
Add `--cues shows/my-show.json` to the command. A new file starts as an empty show. Git ignores `shows/`, so updates do not touch it. The test cues above are an example and are never overwritten.

| Command | Does |
|---|---|
| `f 1 thru 12`, `f 1 5 9`, `f all` | Select units |
| `dimmer 100`, `cyan 50` | Set percent on the selected units |
| `pan 40 thru 60` | Spread the values over the selected units, in the order they were selected |
| `pan 45deg`, `zoom 20deg`, `cto 4000K` | Set degrees or kelvin. Pan and tilt are 0 in the middle. `pan -30 thru 30deg` spreads them. Each type gets the value that is right for it |
| `offset pan 10deg`, `offset dimmer -20` | Lay something on top of the value, wherever that goes. `offset pan -5 thru 5` spreads it. Store it in cues and presets like all else. Offsets of several cue lists are added together, and one set by hand replaces them while it is held |
| `offset pan off`, `offset off` | Take offsets away on the selected units |
| `programmer 2`, `programmer new Blue`, `programmer copy 1 Warm` | Work in another version of what is set by hand. Each holds its own values and editing selection. Changing the editing target does not change the light; `clear` and `store` are for the one that is worked in. `programmers` lists them |
| `programmer only 2 3` | Show this version and pause the others, with a fade of 3 seconds. `programmer pause 2` and `programmer on 2` do it for one |
| `programmer priority 2 7` | Where several are on and set the same, the highest priority wins, then a local desk programmer, then the most recently activated one; `programmer on 2` explicitly promotes it |
| `freeze`, `freeze off` | On: no cue takes what you set by hand. Off: a cue that sets the same as you takes it. It does not come back when the cue lets go, only when you set it again |
| `dimmer by -10`, `pan by 10deg` | Change each unit once, from what it is now |
| `colour_wheel_1 dmx 43` | Set the DMX value from Robe's chart, for wheels and the shutter |
| `attributes` | List the names that can be set |
| `clear` | Empty the programmer, so the cues show again |
| `store 1` | Save the programmer in cue 1, new or existing |
| `name 1 First verse` | Name a cue. `name 1` removes the name |
| `time 1 3`, `time 1 3 5 1` | Fade up, and optionally down and delay, in seconds |
| `time 1 colour 1`, `time 1 position 5 5 0.5` | Own time for a part of cue 1: `dimmer`, `position`, `colour`, `beam` or one attribute such as `zoom` |
| `time 1 colour off` | Colour follows the time of the cue again |
| `follow 1 10`, `follow 1 off` | Start the next cue by itself 10 seconds after cue 1 |
| `group left` | Name the selected units. `f left` selects them again |
| `preset blue` | Name the new values in the programmer |
| `use blue` | Put the preset on the selected units |
| `groups`, `presets` | List them |
| `delete cue 2`, `delete group left`, `delete preset blue` | Delete. The other cues keep their look |
| `renumber 2 5` | Give a cue another number |
| `colour cue 2 4` | Mark a cue with a colour from 1 to 6, or `off` |
| `note cue 2 Wait for the singer` | Something to remember, or `off`. `note cue 2` shows it. Also for `group`, `preset` and `list` |
| `tag cue 2 ballad, act one` | Tags to find things by. `untag cue 2 ballad` takes one off, and `tags` shows what has which |
| `uses preset 3` | The cues that a preset is in. `uses cue 2` shows the presets in a cue |
| `help`, `help store` | All that can be done, or more about one command. **Find** at the top of the page (Ctrl or Cmd and K) finds the same, and everything in the show by name, number, tag or note |
| `record`, `macro 1 Intro`, `run Intro` | Record what you do, save it as a macro, and do it all again. `record off` stops and keeps nothing |
| `macros`, `add 1 c 2`, `cut 1 3` | The macros and their steps, one more step for macro 1, and its third step out |
| `wait 2`, `add 1 wait 4 beats`, `insert 1 3 wait 2` | Wait in a macro: while it is recorded, last in macro 1, or before its third step |
| `why 3`, `why 3 dimmer` | Why unit 3 looks as it does: what sets each value, what that covers, and what is sent. On the page, hold a unit down, press it with the other mouse button, or use Why? above the units |
| `apps`, `app claude look` | Other programs and AI that are let in, and let one in. See [API.md](../../API.md) |
| `halt`, `halt 1` | Stop the macros that wait, or only macro 1 |
| `key F5 c 2`, `key F5 off` | Give a key something to do, or take it away. In Find, Set key does the same. F5 stays with that cue when it gets another number |
| `keys` | What the keys do. Also under Settings |
| `deleted` | What was deleted and can be brought back, newest first. Also under File |
| `restore`, `restore 3` | Bring back the last thing that was deleted, or number 3 from `deleted` |
| `renumber list 2 5`, `name list 5 Song`, `colour list 5 3` | Another number, name or colour for a cue list. Buttons for it go on working |
| `list`, `undo`, `redo` | Show the cues, take back a change, do it again. Undo also works after `save` and after a restart |
| `history` | What was changed, when, by whom and from where. Also under File, Changes |
| `save`, `save shows/other.json` | Save the show. With a new name, you go on in the copy |
| `open shows/other.json` | Go over to another show |
| `new shows/other.json`, `new with lamps shows/other.json` | Begin an empty show, or one with the patch and groups of this one |
| `earlier` | List the earlier versions of the show, the latest first |
| `earlier 2 shows/before.json` | Open number 2 as a copy with that name |

You can also open, begin and save shows in the menu **File** on the control page. It lists the shows in the folder of the one that is open.
- Lumora keeps sending. Cues that are on fade out in the time for release of their list, and the new show is dark until you press go. Values in the programmer go out at once, and so do lamps that are not in the patch of the new show.
- The master and blackout stay as they are.
- Each time you save, the version before goes to the folder `my-show.json.earlier` next to the show. The last 20 can be opened, under **Earlier versions** in **File**. They are on the same disk, so also keep a copy of your shows somewhere else.
- If there are changes that are not saved, Lumora asks first. In the terminal, `open!` and `new!` throw them away.
- A new show sends its universes to the same places as the one before. A show that you open sends to its own.

What you set by hand lies over the cues until a cue sets the same, or until `clear`. What a cue has taken comes back only when you set it again, but `store` still takes it. Use `clear` after each `store`, or the same values also go into the next cue. Values track: a cue keeps what earlier cues set until it is changed.

An example with two cues:

```text
f all
dimmer 100
store 1
clear
f 1 thru 12
cyan 100
store 2
clear
time 2 4
save
c 1
```

### Own times in a cue
With `time 2 4`, `time 2 colour 1` and `time 2 position 5`, the colour of cue 2 changes in 1 second, the lamps move in 5, and the rest takes 4. On the control page the fields are under **Own times** in **Cue times**; press **Save**.

- `beam` is everything that is not dimmer, position or colour: zoom, focus, gobos, blades and so on.
- An attribute goes before its group: with `time 2 zoom 7`, zoom takes 7 seconds whatever `beam` says.
- An own time replaces the whole time of the cue, also its delay. Without a delay in the command it starts at once.
- An effect fades in the time of the attribute it moves. Wheels do not fade, but wait for the delay.
- Release uses the default fade, not the times of a cue.
- An older Lumora opens the show, but plays without the own times and loses them when it saves.

### Units one after another
A shift lets the units in a cue start one by one. Select them in the order you want and type `shift 2 3`: the last one starts 3 seconds after the first, and the others are spread evenly between. On the control page it is **Shift** in **Cue times**.

| Command | Does |
|---|---|
| `shift 2 3 reverse` | The last unit starts first. `middle` goes from the middle out, and `ends` from the ends in |
| `shift 2 position 3` | Only for position. `dimmer`, `colour`, `beam` and single attributes work too, and go before the shift of the whole cue |
| `shift 2 off` | All together again |

- Without a selection, the units that the shift had stay, or it takes all units by number.
- A shift comes on top of the delay. Cells can be shifted like units: `f 25`, `cells`, `shift 2 3`.
- To shift other units, select them and press **Shift the selected units instead**, or type the command again.
- **Next cue after** still counts from the start of the cue. Release is not shifted.

### Move in black
With `mib 4 on`, lamps that are dark before cue 4 move to their place in it as soon as they are dark, so you do not see them travel when they open. On the control page it is **Move in black** in **Cue times**. `mib all on` is for all cues that the list has now.

- It is for the cue where the lamp opens again, also if there are dark cues in between. Only that cue needs it.
- Pan, tilt, colour, zoom, gobos and everything else but the dimmer get ready, in 2 seconds. If the cue comes sooner, the rest of the movement is seen.
- Dark means that the dimmer is at 0 in the cue and on stage. Blackout and master do not count.
- A lamp that another cue list holds is left alone. So is a lamp without a dimmer.
- If you open a dark lamp by hand, it may already be in its next place.
- Leave it off when you want to see the lamp move while it opens.
- Before the first cue nothing gets ready, since no cue is playing.

An older Lumora opens a show with shifts or move in black, but plays without them and loses them when it saves.

### Presets
A cue stored with `use blue` follows the preset. To change it everywhere, set a new value and save the preset again:

```text
f 1
cyan 60
preset blue
clear
```

- Colours and other attributes with one common value work on every unit, also those the preset was not made with.
- Pan and tilt are kept per unit, so changing one unit moves only that one.
- `preset` takes only values you have set yourself, not those that came from another preset.
- Shows saved with groups and presets cannot be opened by older versions. Old shows still open.

### Effects
An effect moves an attribute on the selected units until you stop it. It is stored in cues and presets like other values, and fades in and out with the cue.

| Command | Does |
|---|---|
| `wave dimmer 0` | Glide between the value now and 0 %, as a wave over the units |
| `chase dimmer 100` | One unit at a time goes to 100 %. Set `dimmer 0` first |
| `step`, `ramp` | Half the time on and half off, or a slide that starts over |
| `circle 20`, `wave pan 20` | Move around the position now. The size is a percentage of the range |
| `speed 30` | 30 BPM, that is 30 cycles per minute. From 0.1 to 300 |
| `beats 4` | One cycle takes 4 beats of the tempo, from 1 to 64. `speed` gives the effect its own speed again |
| `spread 100` | One wave over the selected units. 0 is all together, 200 is two waves |
| `stop` | End the effects on the selected units. Store it to end them in a cue |

- `speed`, `spread` and `stop` work on all effects of the selected units, or on one: `speed pan 5`.
- Only attributes that fade can have effects, so not wheels or the shutter.
- Effects track: they go on in later cues until a cue stops them. Pause holds them too.
- A circle is even in DMX values. How round it looks on stage depends on where the unit points.
- Fast steps and chases flash. Flashing light can trigger epileptic seizures.

### Tempo
Type `tap` on the beat, or `tempo 128`. The second tap sets the tempo, and more taps make it more precise. All effects with `beats` follow, also those in cues that are playing.

- Effects with the same number of beats are always together. A new tempo does not make them jump.
- One tap alone, after a pause of 3 seconds, only moves the beat to the tap.
- Lumora does not know which beat is the first in a bar.
- `tempo 3 128` makes cue 3 set the tempo to 128 when it starts, and `tempo 3 off` takes it away again. On the control page it is in **Cue times**.
- A cue without a tempo leaves the tempo as it is, also when you jump to it. So your taps stay until a cue with a tempo starts.
- Type `one` on the first beat of the bar. All effects with `beats` then start their cycle there. They move to it during one beat, so that they do not jump. On the control page it is **Beat 1**, or Shift and T. The button lights up on the first beat of the bar.
- A cue with a tempo does not move the beat. Tap or mark beat 1 for that.
- `save` keeps the tempo in the show, but a new tempo alone does not count as unsaved.
- Pause holds the beat too, so tap again afterwards.

### Change a cue without loading it
The **Track sheet** on the control page has a row for each cue and a column for each unit, for one kind of value at a time. Press **Edit** on the canvas and add it under Cues.

- What a cue sets itself is bright. What goes on from a cue before is dimmed. A line under it means that it comes from a preset, and – that the cue lets go of it.
- It has the units that are selected, or without any all that the list sets.
- Press a value, or drag over several, write a new one and press Enter. The values below that turn blue are where the change goes on. The up and down arrows go to the next cue.
- **As before** takes the value out of the cue, so that it goes on as in the cue before. **Release** lets go of it from that cue on.

The same with commands, also in macros:

| Command | Does |
|---|---|
| `in 2 dimmer 50 for 1 thru 4` | Units 1 to 4 have the dimmer at 50 in cue 2, and on until a cue sets it again. The reply says how far that is |
| `in 2 dimmer 20 thru 80` | The selected units, spread. `45deg`, `4000K` and `dmx 128` work too |
| `in 2 dimmer off for 1` | Cue 2 says nothing about it, so it is as in the cue before |
| `in 2 dimmer release for 1` | Cue 2 lets go of it |

It is for the cue list that you work with, and changes neither the programmer nor the selection. If the change is in what is on stage, the light follows. Effects and offsets are not in the sheet yet.

### How far a change goes on
A change in a cue goes on to the cues after it, until one of them sets the same. That can be another way for one change, or always for a list. The light in all other cues stays as it was.

| Command | Does |
|---|---|
| `store 2 only`, `in 2 dimmer 50 only for 1` | Changes cue 2 alone |
| `store 105 to 125`, `in 105 dimmer 50 to 125 for 1` | Goes on to cue 125 at most. A cue between them that sets the same still stops it |
| `tracking off`, `tracking off 2` | Changes in this list, or in list 2, are for one cue only from now on |
| `store 2 track` | Goes on, this one time |
| `block 5` | Nothing goes on into cue 5. It sets all it has itself |
| `block 5 colour`, `block 5 dimmer for 1 thru 4` | The same for a part, and for some units. What other units get later still goes on into it |
| `unblock 5`, `unblock 5 colour` | Takes out of cue 5 what is the same in the cue before. The light does not change |
| `assert 5 on` | What goes on into cue 5 starts as if the cue set it: with its times, and over what other lists have taken |

On the control page it is **Cue only** in **Store** and in **Cue lists**, and **Block** and **Assert** in **Cue times**. In the **Track sheet**, choose beside the units how far the change goes on, and see it in blue before you make it. Block there is for the values you have chosen. A line over a cue shows that all of it is blocked.

### Several cue lists
A show starts with one cue list. Make more when parts of the light should run on their own, for example one for the song, one for light on the audience and one for effects.

```text
list 2 Audience
f all
dimmer 20
store 1
clear
g 1
g 2
r 2
```

| Command | Does |
| --- | --- |
| `list 2 Audience` | Make list 2 and work with it, or give it a new name |
| `list 2` | Work with list 2. Its cues are the ones you store, change and see |
| `lists` | Show the lists |
| `g 2`, `b 2`, `c 5 2`, `r 2` | Go, back, go to cue 5, and release in list 2, whichever list you work with |
| `r all` | Release every list |
| `level 50 2` | Dim what list 2 does to 50 % |
| `priority 9 2` | Give list 2 a priority from 1 to 9. 5 is normal |
| `priority 8 2 colour` | Give only the colours in list 2 another priority. `priority off 2 colour` takes it away |
| `feature gobos gobo_wheel gobo_rotation` | Make a feature group, a part of the values with a name. `feature gobos off` deletes it, and `features` shows them |
| `fadein 4 2` | List 2 fades in for 4 seconds when it starts, whatever its first cue says. `fadein off 2` is as the cue says |
| `curve late 0 0 50 0 100 100` | Make a curve for faders, as points of fader and value in percent. `curve late off` deletes it, and `curves` shows them |
| `fader late 2` | The level of list 2 moves its dimmers by this curve. `fader linear 2 colour` lets it move the colours too, and `fader off 2 colour` stops that |
| `mix highest 2` | How the dimmers of list 2 go together with those of other lists: `latest` (LTP, as they start), `highest` (HTP), `lowest`, `add`, `subtract` or `multiply` |
| `mix blends/screen 2` | List 2 mixes as a plugin says, here `blends`. `mixes` shows the ways there are |
| `release 0 2` | List 2 goes out at once when it is released. `release off 2` takes the time away again |
| `delete list 2` | Delete the list. If it is on stage, its light fades out |

- When two lists want the same thing of a lamp, the one whose cue set it last wins. A cue takes over only what it sets itself, not what stays as it was in its list.
- A list with a higher priority goes before that: it wins whatever is started last. A new priority on stage fades in. It is saved in the show, and Undo takes it back.
- A part of the values is `dimmer`, `position`, `colour`, `beam`, one attribute such as `zoom`, or a feature group of your own. It can have its own priority in a list, and a time or shift in a cue (`time 1 gobos 3`). One attribute goes before its feature group, and that goes before the four. A time or shift is put on what is in the group now, while a priority follows the group when you change it. On the control page there is a part for them, **Feature groups**.
- The level of a list can move several parts of the values at once, each by its own curve. A dimmer is scaled, and other values go from what is under the list to what the list says. A value that does not fade, such as a gobo, changes when its curve passes half. `linear`, `slow`, `fast`, `smooth` and `full` are always there, and `full` stays whatever the level is. On the control page, draw your own in **Fader curves** and choose them in **Cue lists**.
- The time to fade in goes for everything in the cue that starts the list, in place of its own times and shifts. The cues after that are as they say.
- A list that mixes lies over all lists with the same priority that do not, whatever is started last. Only dimmers mix, and all else is as before. With `multiply`, a dimmer at 50 halves what the other lists give. The level of the list is how much it does.
- A way to mix from a plugin is copied into the list when you choose it. The list then goes on in the same way when the plugin is turned off, changed or missing, also on another computer. Choose it again to get a changed one. A show with one cannot be opened with an older Lumora.
- When you store in the cue that is on stage, its list takes over what you stored, so the light stays after `clear`. A list with a higher priority still wins, and the reply then says so.
- Release fades to what the other lists say, and not to dark.
- Go in a list with only one cue starts that cue again, so it can take back what another list took.
- The level works on dimmers. It is not saved in the show. The masters are on top of all levels.
- Pause, tempo, master and blackout are for all lists.
- Groups and presets are shared. A preset that changes does so in all lists.
- A list without a time of its own for release fades out in the time from `--fade`. The time is for release and for deleting the list, not for its cues. A show with such a time cannot be opened with an older Lumora.
- On the control page, make one in **Cue lists**. Each has its own Go, Release and level there, and the priority and the seconds to fade out are for the list you press. Press Edit in that part to give the list another number, name or colour, tags or a note, or to delete it. The part Cues has the same for its cues, and shows the notes. Groups and Presets have a button for each tag, which shows only those with it. Edit also tells where the thing is used. Press a place on the canvas to go there. Buttons in Companion are not shown. The other parts for cues are each for one list, which you choose with Edit.
- Shows from before open as they were, with their cues in list 1. A show with several lists cannot be opened by older versions of Lumora.

### More lamps and other types
Open **Patch** on the control page, or use these commands:

| Command | Does |
|---|---|
| `types` | List the types you can patch |
| `patch 25 thru 28 generic-rgbw 4.1` | Add units 25 to 28, one after the other from universe 4, address 1 |
| `patch 25 5.1` | Move a unit. Its cues stay |
| `patch 25 generic-rgb 4.1` | Change the type. Values that the new type does not have go out of the cues |
| `unpatch 25 thru 28` | Remove units, also from cues, groups and presets |
| `patch` | List the patch |

- `undo` works for all of it. Units may not overlap. When a universe is full, the next unit starts at address 1 of the next one.
- With `--send`, a universe is sent as soon as something is patched in it.
- Colours, presets and effects work across types. A command skips the selected units that do not have the attribute, and the reply says how many got it.
- RGB lamps have `cyan`, `magenta` and `yellow` like the others, so `cyan 100` turns red off. The white LED is `white`, and the colour picker does not use it.
- `generic-rgb` and `generic-rgbw` are for lamps without a dimmer channel. Lumora dims the colours. Use `generic-dimmer-rgb` and `generic-dimmer-rgbw` if the first channel is a dimmer.
- The channel order must match the manual of the lamp. Otherwise, import the GDTF file of the lamp.
- The first change to the patch puts the whole patch in the show. From then on the show does not use `--rig`. Older versions of Lumora cannot open it.
- To start with no lamps at all, leave out `--rig` and `--profile` and give only `--cues`.

#### LED bars and other lamps with cells
An LED bar is one unit with cells. Unit 25 is the whole bar, and 25.1 is its first cell.

| Command | Does |
|---|---|
| `patch 25 thru 28 bar-8-rgb 4.1` | Add four bars with 8 RGB cells. There is also `bar-12-rgb`, and GDTF files have their own |
| `f 25` | Select the bar. Colours go to all its cells |
| `f 25.1 thru 25.4` | Select some cells. `f 25.1 thru 26.8` goes on into the next bar |
| `cells` | From the selected units to all their cells, one by one |

- On the control page, select a bar and click its cells in the part **Cells**. Shift-click selects a range. **Select cells one by one** does the same as `cells`.
- Each cell has a dimmer of its own, which is full from the start, below the dimmer of the bar. `f 25`, `dimmer 50` dims the bar, and `f 25.3`, `dimmer 0` turns one cell off.
- For a light that runs along the bars: `f 25 thru 28`, `dimmer 100`, `cells`, `dimmer 0`, `chase dimmer 100`. Colour effects run along the cells without `cells`.
- Groups can hold cells. A preset with the same colour on all cells also works on other lamps, and their colour presets work on bars.
- Older versions of Lumora cannot open a show that uses these types.

#### Lamps with several start addresses
Some lamps are set to more than one address, for example when the dimmer is somewhere else than the colours. In Lumora that is still one unit. Give all the addresses, in the order that `types` lists the channels:

| Command | Does |
|---|---|
| `patch 31 thru 34 rgb-separate-dimmer 5.1 6.1` | Colours from universe 5, address 1, and dimmers from universe 6, address 1. Each part is counted on by itself, so unit 32 is at 5.4 and 6.2 |
| `patch 31 5.101 6.50` | Move a unit. Both addresses are needed |

- On the control page, the address field asks for as many addresses as the type has, with a space between them.
- A GDTF file says which channels belong to which address, in the order of its DMX breaks. Check that order in the manual of the lamp.
- Older versions of Lumora cannot open a show with such units.

#### Import a lamp from a GDTF file
Many manufacturers publish GDTF files, for example on gdtf-share.com.

1. Open **Patch** on the control page and choose the file under "Add a type from a GDTF file".
2. Choose the mode that is set on the lamp and press **Import type**. The type is then chosen for the next units you patch.
3. Read the notes below the button, and try one lamp before you use the type in a show.

- Lumora reads the channels, their defaults and the modes. It does not use the pictures, 3D models, wheel slots or physical values in the file.
- If the file says what the ends of pan, tilt, zoom or CTO are, these can be set in degrees or kelvin. Import a file again to get this for a type from before.
- Pan, tilt, dimmer, zoom, CMY, RGB and the other common attributes get the same names as on the other lamps. Other attributes get the GDTF name, such as `iris_pulse_open`.
- Dimmers and LED colours start at 0. The shutter starts open if the file says where that is. Reset, lamp and control channels are locked at their default.
- LED bars and lamps with several heads get cells, see above. Types with cells that were imported before LUM-032 must be imported again.
- Lamps with more than one start address get an address for each part, see above. Only the first two bytes of a channel are used.
- The types are in `profiles/imported/`, or `imported/` next to the file you give with `--profile`. A show does not contain them, so copy that folder too if you move the show to another computer. Git ignores it.

### Outputs
Each universe is sent as sACN multicast until you say something else. Open **Network** on the control page, or use commands:

| Command | Does |
|---|---|
| `output` | Show where the universes go |
| `output 1 thru 4 artnet 10.0.0.5` | Send universes 1 to 4 as Art-Net to one receiver, and nowhere else |
| `output 1 add artnet 10.0.0.5` | Send universe 1 there too |
| `output 5 artnet 10.0.0.5 0` | Universe 5 here is universe 0 there. Those after it are counted on |
| `output 5 sacn 10.0.0.6` | sACN to one receiver instead of multicast |
| `output 5 off` | Do not send universe 5 |
| `output 5 default` | Treat universe 5 like the rest again |
| `output all artnet 10.0.0.5` | The same for all universes. `output all default` goes back to sACN multicast |

- **It takes effect at once**, also during a show. Outputs are saved in the show, and `undo` works.
- Art-Net counts universes from 0. Without a number, universe 1 is sent as 0, 2 as 1 and so on. If a receiver uses net, subnet and universe, its number is net x 256 + subnet x 16 + universe.
- Art-Net always needs the address of a receiver. Lumora never broadcasts it and does not search for receivers.
- For a program on the same computer, use the address from `--interface`.
- Lumora still sends only with `--send`, and from the one network card you give with `--interface`. The receiver must be on that network.
- `--second ADDRESS` sends everything from a second network card too, with the same sACN source and sequence numbers. A card that fails or is missing is named, does not stop the other and is tried again every second.
- A receiver with another address on the second network is written `output 5 sacn 10.0.0.6,10.1.0.6`, and for `--unicast` in the same way. Without a second address the same one is used on both. A show with a second address cannot be opened by an older Lumora.
- A backup sends on two networks only if it is started with `--second` itself. With one of its cards in trouble it says `BACKUP READY, but its ... network card ... has trouble`.
- `--second` must be on another network card than `--interface`; two addresses of one card are refused.
- On Linux, two networks need kernel 5.7 or newer, so that Lumora can tie each socket to its card. On an older one `--second` is refused, unless lumora-play has `CAP_NET_RAW` (`sudo setcap cap_net_raw+ep lumora-play`).
- On Windows the limits are: two addresses of one card are not refused, a pulled cable is not noticed unless sending fails, and packets stay on their card only as long as Windows is not set up to send them by others (weak host send).
- `--unicast` sends everything to one receiver as sACN and ignores the outputs in the show.
- When Lumora stops, it ends the sACN streams. Art-Net has no such message, so many receivers keep the last light. Fade out or use `blackout` before `q`.
- Older versions of Lumora cannot open a show with outputs of its own.

### During a show
| Command | Does |
|---|---|
| `blackout` | All dimmers to 0 at once, or back on. Cues and effects go on in the dark |
| `master 50` | Dim everything to 50 % of what the cues say |
| `submaster House` | Make a master of your own. It holds back the dimmers of all units until you say something else |
| `master House 30` | Move it, by name or number |
| `holds House colour` | What it holds back: `dimmer`, `colour`, `position`, `beam`, attributes, feature groups or `all`. `effects` is how much effects move, `lists` the level of cue lists, `speed` how fast effects go and `rate` how fast cues go |
| `scope House add group Hall` | Let it be over this group only. Also `unit 1 thru 4` and `tag audience`, or `list 2` for `lists` and `rate`. `remove` takes something away, and `scope House all` is over all again |
| `under House Venue` | Let the master Venue hold this one back too. `under House off` ends that |
| `exempt grand add group Hall` | The grand master leaves these units alone. The same goes for `exempt blackout`, and `exempt grand none` ends it |
| `masters` | Show them all. `delete master House` deletes one |

- Masters come after cues, effects and what is set by hand. Where several are over the same, all of them count.
- A dimmer goes to 0, and other values to what the lamp has as its default, so a master for colour takes these lamps to white. A value that does not fade, such as a gobo, changes at half.
- For house lights with a grand master of their own, make a master over their group and exempt the group from the grand master.
- `speed` and `rate` go to 400 %, where 100 % is as it is. Speed is for effects with a speed of their own, and 0 stops them where they are. Effects in beats follow the tempo, which is for all. Rate goes from 10 %, and counts when a cue starts: its fades, delays, shifts and follow time.
- Masters are saved in the show, but not where their faders are. After a new start they change nothing. An older Lumora cannot open a show with masters.
- On the control page, add the part **Masters** to a page. Press the name of a master to say what it is over, and the name Grand for what the grand master and blackout leave alone.

- Both work while paused, and change nothing in the show. A new start has full light.
- Blackout is not an emergency stop. Lamps still move, and it needs Lumora and the network to work.
- Changes you have not saved are written to `shows/my-show.json.autosave` within about 2 seconds. After a crash they come back at the next start. `save` keeps them and `undo` takes them back one by one.
- The undo steps are in `shows/my-show.json.history`, up to 200. Take that file along if you move a show and want to undo there. Without it, the show works as before, but Undo starts afresh.
- Autosave needs a file, so start with `--cues` or save early. It keeps cues, groups and presets, not values you have not stored, nor which cue was playing.
- `q!` throws the changes away. If the show was written after the autosave, for example because you copied a backup over it, the autosave is set aside as `.autosave.old1` and not used.
- Do not open the same show in two Lumoras at once.

## If Lumora crashes
The light comes from an engine, a program of its own that `lumora-play` starts. With `--send` it goes on if `lumora-play` crashes or is stopped with Ctrl-C. Cues that start by themselves still do.

- Start `lumora-play` again with the same command to take over. The cue, the tempo and values that are not cleared are still there. What you had selected is not.
- `q` stops both. To stop an engine that was left without starting Lumora, run this in the same folder:

   ```bash
   cargo run --release --locked --bin lumora-play -- --stop-engine
   ```

- There is only one engine that sends at a time on a computer. Lumora says so if it is playing another show.
- After an update of Lumora, an engine from before it may have to be stopped first.
- If the engine itself crashes, it is started again at once and goes on where it was: cues, fades, effects, levels, master and the values in your programmer. If it hangs, that takes about 3 seconds. What was done in the last tenth of a second can be lost.
- Plugins connect again by themselves. What they had set is gone until they set it again.
- If the engine crashes three times in a row right after its start, it comes back with the show but dark. After six times it is given up, and Lumora says that it does not answer. Your work can still be saved.
- If the computer stops, the light stops. There is no second computer that takes over yet.
- A dry run has an engine of its own, which ends together with it.

## Plugins
A plugin is another program that works beside `lumora-play`. The ones in the folder `plugins` come with Lumora. Your own go in `.lumora/plugins` in your home folder, one folder for each.

Turn them on and off under Plugins on the control page, or with commands:

| Command | Does |
|---|---|
| `plugins` | Show the plugins, what they may do and how they are |
| `plugin breathe on` | Start it, now and every time Lumora starts |
| `plugin breathe off` | Stop it, also the next time |
| `plugin NAME remove` | Remove one that you have installed. Its files are kept |

`breathe` is an example that makes all dimmers breathe slowly. It needs Python 3. Its part for the canvas sets how fast and how deep.

- What a plugin sets lies over the cues. Your own values win over it until `clear`, and no cue takes either of them.
- When it stops, crashes or is turned off, what it has set is gone and the cues show again.
- One that fails is started again after 2 seconds. After three times in a row it is given up, and `plugins` says why. Everything it writes is in `.lumora/plugins/NAME.log`.
- A slow or greedy plugin cannot hold up the light. All of them share a small part of the engine's time.
- Lumora tells you what a plugin asks to do: run cues and tempo, set values, or use master and blackout. If that changes later, it does not start until you turn it on again.
- The limits are for the connection to Lumora. A plugin is still a program that can do anything else on your computer, so only turn on those you trust.

To use a program that you start yourself, let it in with `plugin NAME` and what it may do: `play`, `values`, `master`, or nothing to only look. `plugin NAME off` puts it out. Do that again after each `q`. The messages are described in `engine/src/wire.rs`. A program need not ask all the time: with `Follow` the engine sends what changes by itself.

### Install a plugin
1. Open **Plugins** on the control page and choose the .zip file of the plugin.
2. Read what it is, what it may do and which program it runs. Nothing is installed or started yet.
3. Press **Install and turn on**, or **Cancel**.

- If it is already installed, the new one takes its place. What is new in what it may do is written there. The files of the one before are kept in `.lumora/plugins/NAME.old1`, then `.old2` and so on. You can delete those folders when you do not need them.
- **Remove** is there for your own plugins when they are off, and keeps the files in the same way. Those that come with Lumora can only be turned off.
- Safari may unpack a .zip file by itself when it is downloaded. Then press Compress on the folder in Finder, and choose that file.
- To make such a file, compress the folder with `plugin.json` in it. The name of the folder is the name of the plugin. Links and passwords are not accepted.
- Lumora does not check who made a plugin.

### Parts for the canvas
A plugin can have parts of its own. Turn the plugin on, press **Edit** on the canvas and then an empty place, and find them under Plugins. What you set in them is saved in the show, and a show with that cannot be opened with an older Lumora.

- A part can do no more than its plugin may. It cannot load anything from elsewhere or see the rest of the page.
- When the plugin is off, the part says so and nothing of it runs.
- `cues` comes with Lumora and has three. **Cue button** starts one cue: press **Edit**, press the button, and choose the cue, your own words and a colour just above it. With **Press again to release**, a press while the cue is live releases its cue list, which fades out in its time for release. That suits a cue in a list of its own, such as a blinder. **Cue buttons** has a button for each cue of one list or all. **Now and next** has the live cue and the next one in large letters, for a list that you choose or the one you last pressed in Cue lists.
- What is chosen while the canvas is edited is for that copy of the part only. Undo at the top takes it back, and Copy takes it along.
- A part can see the cues of all lists, and start a certain one if its plugin may run cues. `plugins/cues` shows how.
- To make one, see `plugins/breathe`: `parts` in `plugin.json` has the name, the size and the file, and `breath.html` is the part. `desk/ui/part.js` says what it can do. It gets the colours and buttons of Lumora by itself. Press Edit and Done to see a change in the file.
- Without `run` in `plugin.json`, a plugin can be only a part, such as a large Go button.

### Ways to mix from a plugin
A plugin can have its own ways to mix the dimmers of cue lists. Turn it on, and they are in **Cue lists** beside "Dimmers of" and in `mix`. `blends` comes with Lumora and has four:

| Way | Does |
|---|---|
| `blends/screen` | Both lists give light, but never more than full: 50 and 50 become 75 |
| `blends/power` | Added as power: 50 and 50 become 71 |
| `blends/average` | Halfway between the two. Alone, the list is as it is |
| `blends/difference` | How far they are from each other: 50 and 50 become 0 |

To make one, write a formula in `plugin.json`. No program is needed:

```json
{ "about": "My ways to mix.", "may": [],
  "mixes": { "screen": { "name": "Screen", "formula": "1 - (1 - under) * (1 - own)" } } }
```

- `under` is what the other lists give and `own` is what this one says, both from 0 to 1. `there` is 1 where another list holds the dimmer and 0 where none does.
- It can use `+ - * /`, parentheses, numbers, `min(a, b)`, `max(a, b)`, `abs(a)` and `sqrt(a)`. What comes out is cut off at 0 and 1, and dividing by 0 gives 0.
- The engine does the sums itself, so a plugin cannot delay the light. A formula that makes no sense is refused with the reason.

### Stream Deck with Bitfocus Companion
Companion 4.0 or later, on the same computer as Lumora, can run the show from a Stream Deck or anything else that it supports.

1. Turn on `companion` under Plugins on the control page, or with `plugin companion on`. It says that it waits for its program.
2. In Companion, open Modules, choose Import module package, and take `plugins/companion/lumora.tgz`.
3. Add a connection to Lumora under Connections. It says OK when it has found Lumora.
4. On the Buttons page, open Presets and Lumora, and drag the buttons you want onto your surface.

- There are buttons for go, back, pause, release, tap, blackout and the master, and one for each cue. Go shows the next cue. The cue on stage is green. Pause, blackout and a master button that has dimmed the light are yellow.
- When the show has several cue lists, each has its own group of presets with go, back, release, its cues, and a level dial that dims only that list. The other buttons are for list 1.
- `Master dial` is for a Stream Deck with dials: turn it to dim everything, and press it for blackout.
- The buttons are dark while Lumora is not there. They work again by themselves when it comes back.
- After an update of Lumora, import `lumora.tgz` again and choose the new version on the connection. Buttons that you have placed go on working, also with the old version, which knows only list 1.
- Buttons that you make yourself can use the same actions, and variables such as `$(lumora:cue_name)`.

## Control page
Add `--ui 7070` to the command and open http://127.0.0.1:7070/ in a browser on the same computer. The terminal must stay open, and its commands still work. Only this computer can open the page, and closing it does not stop the lights.

The page is a free canvas, where you build your own screens.

- A show begins with two pages, **Show** and **Program**. Change them as you like. They are saved in the show.
- Drag the background to move around. Zoom with two fingers, or with Ctrl or Cmd and the wheel. **See all** shows the whole page.
- An area is a place with a name and coloured corners. A jump button leads to a page, to an area, or back to where you were.
- A Button does what you choose for it when it is pressed, let go, pressed twice, held, or pressed with Shift, each with one or more actions. Press `Add an action` and look it up as in Find. For light only while it is held: Press starts a cue, and Let go releases its list. A button lights up while its cue is on.
- Drag up or down on the ring at the top to change the master, or press it for a fader. Blackout is beside it.
- **Patch**, **Network** and **Plugins** are menus at the top. A menu stays open while you work in it, until you press beside it or Esc.
- Press a cue to go to it.
- **Cue times** has the times, shift, follow, tempo and name of the cue you choose there. Nothing changes until you press **Save**.
- **Cue lists** starts and levels every list. The list you press is the one that commands without a list are for.
- Click units to select them. Shift-click selects a range. The beams show dimmer, colour, zoom and where the lamp points. They are a drawing, not a simulation of the stage. A dashed ring means that a colour wheel is in use. Gobos and shutter are not drawn.
- Values you set are pink until you press Clear. Then the cues show again. One drag of a fader is one step for Undo.
- Choose what to move under **Effects** and start it. Each running effect gets its own faders, which show the first selected unit.
- Tap with the button or the T key. The button lights up on the beat.
- The line at the top says when a plugin sets values over the cues.
- The command line takes the same commands as the terminal, except that an empty line does nothing and `q` works only in the terminal.
- **Store** without a number makes a new cue after the others. It never writes over one unless you type its number.
- Under **Settings** you can hold the canvas still, so that a hand that slips does not move it during a show. This is for each screen.

To build:
1. Press **Edit**. The lights go on, but the buttons on the canvas do nothing until you press **Done**. Master and Blackout at the top still work.
2. Press an empty place and choose a part. Parts for cues ask which cue list they are for.
3. Drag a part to move it, and its corner to change the size. Drag an area by its name, and what is in it comes along.
4. **Undo** at the top is for the canvas. The one on a page is for the light. Neither changes what the other does.

If two screens change the pages at the same time, the last change is refused and the page shows what the other one did.

A show with changed pages cannot be opened with an older Lumora. Make a copy of the file first if you may need that.

All colours, fonts, sizes and distances are in `desk/ui/theme.css`, and all symbols in `desk/ui/symbols.js`. Build Lumora again after a change.
