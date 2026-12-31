# Other programs and AI
Other programs on the same computer can see what Lumora does and use the same commands as you. AI tools do it over the Model Context Protocol (MCP), and everything else over plain HTTP. Lumora does not need any of it, and sends nothing anywhere by itself.

## Let one in
1. Start Lumora with `--ui 7070`, so that the address stays the same.
2. Open **Settings** on the control page. Under **Other programs and AI**, give the program a name, choose what it may do, and press **Let in**.
3. Copy the key. It is shown only once. **New key** makes another one.

| It may | Command | Which means |
|---|---|---|
| See everything | `app NAME look` | Look at the show and at what happens now |
| Run cues and macros | `app NAME play` | Also go, back, release, levels, master, blackout, freeze and macros, whatever the macros do |
| Program the show | `app NAME change` | Also everything else that you can undo |

No program can save, open or make a show, turn on plugins, let others in, or change where the light is sent. `app all off` shuts all of them out at once, also one that is at work.

What a program does happens at once, on the lights that are on.

## AI
The address is `http://127.0.0.1:7070/mcp`, with the header `Authorization: Bearer KEY`. For Claude Code:

```bash
claude mcp add --transport http lumora http://127.0.0.1:7070/mcp --header "Authorization: Bearer KEY"
```

The AI has three tools: `actions` lists the commands, `look` shows the show and what happens now, and `run` does commands. What an AI looks at goes to the company that runs it, unless it runs on your own computer.

## HTTP
Send the same header with each request. The answer is JSON. When something goes wrong it has `error`. A wrong key gives 401.

| Request | Answer |
|---|---|
| `GET /api/me` | The name of the program and what it may do |
| `GET /api/actions` | The commands that it can use |
| `GET /api/look` | Everything: the lamps, lists, groups, presets, what is on, and in `show` the show file |
| `GET /api/look/lists/0/cues` | One part of it. Lists count from 0 |
| `POST /api/run` | Do commands |

```bash
curl -H "Authorization: Bearer KEY" -d '{"lines": ["f 1 thru 4", "dimmer 80", "store 3"], "task": "front light"}' http://127.0.0.1:7070/api/run
```

- The commands are done in order until one fails. Those before it stay done. `done` has the reply to each. If the program may not do one of them, none are done.
- One request is one undo step. Requests after each other with the same `task` are one step together.
- A program has a selection of its own. Values that are set and not cleared are shared with the user.
- At most 500 commands and 256 KB at a time.

`look` can get more parts in later versions, and new commands can come. What is described here stays.

## MIDI and OSC
Controllers and other programs can work what is mapped. Only you can turn MIDI and OSC on and off, and inputs cannot undo or redo.

- `midi` lists the MIDI inputs of this computer. `midi NAME on` uses one, with the name as the list has it, and `midi NAME off` stops using it. The show keeps the names. On macOS and Windows Lumora reads MIDI itself, so no browser is needed. Elsewhere there is no MIDI for controls.
- `osc on 9000` listens for OSC on this computer only, and `osc on 9000 network` on all addresses, so that anyone on the network can work what is mapped. There is no password. `osc` tells which, and `osc off` stops. OSC is off each time Lumora starts.

```
map cc:1:7 master
map note:1:36 do blackout on
map osc:/lumora/master master
```

- `map INPUT master [NAME]` makes a fader set the grand master or another. A MIDI value from 0 to 127 is read as 0 to 1.
- `map INPUT level LIST` makes a fader set the level of a cue list, and `map INPUT variable NAME` a variable that is not calculated.
- `map INPUT do COMMAND` makes a button do a command, and `map INPUT let go COMMAND` what it does when it is let go. A button presses at 0.5 or more: a note on with a velocity of 64 or more, or a control change of 64 or more. `map INPUT off` takes this away.
- A button can also go to a song or a snapshot, as in `map note:1:37 do song next` and `map note:1:38 do snapshot 2`. Songs and snapshots are made with `song add Opening` and `snapshot 1 Blue save`, which saves what is on as snapshot 1 named Blue.
- `speedmaster 1 sync midi` makes a speed master follow the clock of a MIDI input, which `midi clock NAME` chooses. `midi clock off` chooses none.

OSC reads one message in each UDP packet of at most 1472 bytes. The value is that of the first argument, a float or an integer, kept from 0 to 1; `T` and `F` are 1 and 0. A message with no argument presses and lets go of a button. A message whose first argument is of another type, such as a double or a string, is not taken, and arguments after the first are not used. Bundles are not taken. At most 256 paths wait, and when 256 wait a new path is dropped, but a mapped one can take the place of one that is not mapped. At most 200 values a second are done. Of a flood a button keeps its press and its release, and a fader its latest value. Lumora sends nothing back.

MIDI has been tried on a real Mac with a virtual CoreMIDI device. A physical controller, Windows and OSC from a real device have not been tried.

## Sound inputs
`sound` lists the sound inputs of this computer. `sound input NAME` takes the beat of one, with the name as the list has it, such as `sound input Built-in Microphone`, and `sound input off` takes none. The show keeps the name. A speed master follows it with `speedmaster 1 sync sound`. `sound beat half` and `sound beat double` take the tempo at half or twice the speed, and `sound beat normal` takes it as it is. That is not saved. `sound follow VARIABLE all|low|high [GAIN]` sets a variable from the level of the input, and `sound follow off` stops it. Only the person at the computer chooses an input.

## Reference media and pixel mapping (Step 15)

Two optional plugins are included. Install/enable them and add their respective canvas parts; see [reference media](plugins/reference-media/README.md) and [pixel mapping](plugins/pixelmap/README.md) for the controls and precise limits.

- Plugin parts can opt in to read-only timeline summaries with `lumora.on(callback, { timelines: true })`: `opened` is the current show identity, `timelines` lists stable IDs and rates, and `transport` contains active timelines by ID. In addition to formatted `at` and state/waits, transport now has integer `frame` and exact rate-derived `seconds`. This is a best-effort browser reference clock, not a sample-accurate audio transport. It never gives a Look plugin Play rights.
- Plugin parts can opt in to read-only geometry with `lumora.on(callback, { geometry: true })`: placed fixtures have stable `id`, display `number`, `place` (metres) and `selected`. The plugin receives a new snapshot when these change, not per-frame channel values. Pixel mapping uses this to snapshot selected whole-fixture RGB positions (including those from existing MVR import), or explicitly follow desk placement against fixed world bounds. `/state.units` now also includes the stable ID.
- The reserved plugin settings prefix `_session_` is live-only: available to the plugin but filtered from show save/autosave/backup snapshots, recovery/load, saved-state comparisons and engine guard restart snapshots. Changing only live session properties does not increment the show revision or schedule autosave/backup publication. Ordinary settings retain the existing serialization behaviour.
- `Ask: Rig` includes the optional stable `kind` and `inverted` attribute names in addition to the existing fixture ID/number/attributes. Old clients can ignore them; missing fields are empty. This allows pixels to distinguish additive RGB profiles expressed as inverted CMY from physical subtractive CMY.
- `pixelmap` consumes `settings.mapping`, maps up to 1024 pixels/4096 keys (4096/16384 in distributed mode) subject to bounded atomic Set batches, previews at most 512 evenly sampled pixels, and sends only explicit RGB(W) and optionally calibrated additive emitter attribute rows using an atomic `Set` (16-bit), with staged `SetBatch` for larger frames. `shows.arm` is a process/config/rig token, accepted only as `_session_arm`; clearing it releases the plugin's values. Changes or loss of the mapping invalidate it, and stopping the connection restores the underlying mix. No direct Art-Net/sACN, automatic output or new playback resolver. Output remains governed by the existing engine.
- `settings.mapping.renderer` may be `"cpu"` (default when absent), `"gpu"` (optional procedural and RGBA media WebGPU compositor), or `"distributed"` (explicit TLS render workers). `shows.renderer` returns `requested`, `effective`, `reason`, and `pending`; a pending GPU setup cannot arm. Gamma below 1 or unavailable devices explicitly select CPU; GPU runtime failures release owned keys and rotate `shows.arm` before any CPU output can be rearmed. CPU retains the fixture encoding, calibration and source-lease rules.
- Pixel mapping layers may use `kind: "stream"` and `_session_frame: {token,publisher,seq,raster:{width,height,rgba}}` with a current `shows.source.token`, 32 lowercase hex publisher characters, strictly increasing safe integer sequence and base64 RGBA no larger than 16×16. One publisher per lease; source expiry after 1.25 seconds releases all plugin-contributed keys and invalidates arm/source tokens. The browser samples newly presented local video frames at ≤4 Hz; frames never enter saved shows or engine guard restart records. The engine's existing 8 KiB settings limit applies; a stream mapping is limited to 6000 bytes.
- Engine wire v40 adds connection-local `SetBatch` for Values-authorized plugins. Example: `{"SetBatch":{"Begin":{"id":1,"values":2,"gone":0}}}`, then `{"SetBatch":{"Chunk":{"id":1,"sequence":0,"values":[["fixture-a","red",32768]],"gone":[]}}}` and the remaining ordered chunks, then `{"SetBatch":{"Commit":{"id":1}}}`. Begin declares exact totals; IDs must strictly increase on this connection, chunk sequence starts at zero, no duplicate key across values/gone; `Abort` with the current ID discards staged data. All stages get normal Done/Err answers. Bounds: at most 32,768 combined rows, 2 MiB total encoded record bytes, existing 256 KiB line ceiling, 2 s absolute assembly deadline, one pending transaction per authenticated plugin connection. No stage reaches the engine mixer until a complete Commit; the engine validates all target values before applying one Set. Invalid/out-of-order/missing rows, duplicate keys, unrelated requests and expiry discard the batch; on a stalled or disconnected connection its previously accepted values are released by ordinary plugin teardown. No other user's or plugin's batch can be committed. Pixelmap preflights logical messages ≤1800 KiB, sends ordinary Set below 240 KiB and otherwise bounded chunks below 240 KiB including full release. These are allocation bounds, not a 40 Hz throughput claim. The previous plugin wire versions remain accepted for ordinary requests; matching v40 desk and engine are required.
- Distributed mode: `shows.distributed` exposes `required,ready,token,error,workers,frame_ms` (worker status contains endpoint, shard pixel count and backend, never pairing secrets). Set live-only `_session_workers: {token,workers:[{address,port,fingerprint,token},...]}` with the current capability, 2–16 unique explicit IPv4 unicast endpoints (enough for at most 1024 pixels per worker) on ports 1024–65535 and 64-lowercase-hex SHA256 certificate fingerprints and independent pairing secrets. Clearing the setting, changing mapping/rig or a failed shard closes all connections, releases the entire mapping and rotates pairing/arm; explicit reconnection and arm required. No partial output, automatic retry, discovery or fallback to live CPU. The 8 KiB settings budget reserves 2200 bytes for worker descriptors (inline mapping limits 5400 static / 3800 stream / 1000 followed; 16 workers need more than the reserve, so a mapping near its limit must then be in a file). A larger mapping is stored with `pixelmap.py --store-mapping FILE` as `pixelmap-<sha256>.json` (at most 512 KiB) in the folder named by `LUMORA_PIXEL_MEDIA`, and the `mapping` setting is then `{"pixel_file":"<sha256>"}`; a missing or changed file releases the mapping. `shows.file` then gives `pixel_file,renderer,stream_input,loss,sources,axes,offset` for the part; it is `null` for an inline mapping. Render-only workers use pinned TLS 1.2+ and a bounded version-1 protocol: 8-byte big-endian prefix (uint32 JSON header length, uint32 binary body length), UTF-8 header ≤128 KiB and body ≤282 KiB. Authenticated hello/version + configure(job, count, layers) fixes the shard; frame(job, sequence, seconds, count, source) carries ordered big-endian f64 XYZ plus two uint8 inside/linear flags (26 bytes per pixel), optional new tightly packed RGBA8 bytes (width/height ≤256) or explicit same/none source state. The result echoes exact job, sequence and count and contains four big-endian finite f64 RGBW values [0,1] per pixel. All responses must arrive within one 250 ms frame deadline; only the full ordered result is encoded centrally and sent via one atomic Set or SetBatch commit. No fixture identities, engine endpoints, DMX addresses, encoded output or live arm on workers. See the [worker setup](plugins/pixelmap/README.md#distributed-rendering-on-separate-computers).
- For a larger local frame source, persist `mapping.stream_input: "tcp"` (requires a `stream` layer; default `"browser"`). `shows.source` includes `input`, `size`, `port` and `error`. Explicitly set `_session_media_receiver: {token,port}` (current `shows.source.token`, port 1024–65535). The receiver binds exclusively to IPv4 loopback; `_session_frame` is ignored in this mode. The **LMP1** TCP protocol repeats a 48-byte big-endian header per frame: ASCII `LMP1` (4 bytes), token decoded from 32 lowercase hex characters (16 bytes), publisher ID decoded from 32 hex characters (16 bytes), strictly increasing uint64 sequence (8 bytes, maximum 2^53−1), uint16 width and height (2 bytes each, each 1–256), then exactly `width × height × 4` bytes of tightly packed top-row-first RGBA8 (sRGB RGB, straight alpha). TCP fragmentation/coalescing is supported, complete fresh frames only, one authenticated publisher/client, bounded parsing/read and frame burst, most recent complete frame sampled. Invalid authenticated records, disconnect, overflow, the existing 1.25 s lease expiry, explicit stop (`_session_media_receiver: null`) or config/rig change close the listener, invalidate tokens and release output; no automatic reconnect or rearm. The token is a local session capability, not encrypted network authentication. No frame bytes, ports, token or publisher settings persist. `tools/pixelmap-send-rgba.py` is the reference local sender; there is no native external media-server protocol claimed.
- A followed strip is `{"targets":[{"id":"stable-id"}],"follow":{"center":[x,y,z],"span":metres}}`. `shows.geometry` exposes the independent source lease and ordered `ids`; `_session_geometry: {token,publisher,seq,places:[[id,x,y,z],...]}` must include exactly those IDs in order, at most 24. Coordinates in metres are bounded to ±100000 and are transient. Source loss/invalid data releases output; outside authored world bounds samples black. Both video and placement leases must be fresh before arming. Follow mappings are limited to 3000 bytes.
- Pixel mapping Apply sends a new 32-lowercase-hex `_session_config` nonce; the renderer reports it as `shows.configuration` only after validating that mapping/rig. A fresh nonce invalidates the arm even when durable data is unchanged. The part waits for the matching acknowledgement before allowing output or source start.
- Optional `mapping.tracking: {fixtureStableId:"marker-id",...}` binds a subset of followed whole fixtures to unique external IDs (1–48 ASCII letters/digits/underscore/dot/colon/hyphen). Unbound followed fixtures still use the desk placement lease. `shows.tracking` reports ordered external `ids`, independent token/sequence/ready, loopback UDP `port` and receiver error. Explicitly set `_session_tracking: {token,port}` (1024–65535) to listen on IPv4 127.0.0.1 only. A complete UDP UTF-8 JSON datagram ≤4096 bytes has the same `{token,publisher,seq,places:[[id,x,y,z],...]}` format, but the IDs are the ordered **marker** IDs. Expiry, invalid new owner snapshot, receiver overload/error, stop or config/rig change releases the contribution and closes the receiver; no automatic restart or rearm. This is the local JSON adapter protocol; native PSN is described below, not NatNet/OSC compatibility. No receiver settings or samples are saved; only explicit bindings.
- Native receive-only PSN v2: use canonical numeric marker IDs (strings 0–65535), and explicitly set `_session_tracking: {token,protocol:"psn",port,interface:"LOCAL_IPV4",sender:"TRACKER_IPV4",group:"236.10.10.10"}`. Blank group enables unicast bind to the selected interface. Specific sender IP and first valid UDP endpoint are pinned; no network discovery. Chunks/complete frames are bounded (1500-byte datagrams, ≤64 parts, ≤200 ms window). Replayed, partial or older frames do not renew the lease; missing/invalid selected markers in a complete frame release the source. Session status exposes protocol and active endpoint; output still requires separate arm. PSN is unauthenticated, isolated show network recommended. No PSN output or hardware validation.
- Optional durable `mapping.tracking_transform: {axes:[1,-3,2],offset:[x,y,z]}` applies a signed axis permutation then a translation (metres) to all external tracking sources before fixed-world sampling. Identity if omitted.
- Optional per-kind `types.KIND.spectra: {revision:1,matrix:{attribute:[r,g,b],...},reached:[bool,bool,bool]}` is exported by the local `lumora-pixel-calibrate` binary from a matching profile and measured/manufacturer Spectra data. Rows contain nonnegative coefficients summing to at most 1; complete matched additive attributes only, 3–16 rows. Uncalibrated types retain normal RGB(W) behavior; the exported calibration is explicitly applied, fixed with the mapping, and independent of later Spectra library changes.
- Plugin iframe CSP allows `media-src blob:` for files explicitly chosen by the local browser user, but no remote media or network fetch. Reference media receives no lighting rights; explicit Save arrangement stores bounded track metadata (including non-destructive source trims and prepared audio route) and rehearsal marks only, never media bytes, paths, URLs or active playback. Pixel mapping may store a bounded sampled RGBA image layer, added locally and explicitly applied. Physical audio equipment, live video sources, GPU and show-scale output are not verified.

## Calendar
The calendar runs a command at a time of day or by the sun, on the computer that has the light. Each entry runs once for each time. Only the person at the computer, and users on the network who may change, can change it. A macro, song, key, input, plugin or other program cannot, and a change is never kept for later.

```
calendar add House open at 18:00 weekdays friday,saturday until 2027-08-31 do c 5
calendar add Dusk at sunset -30m daily catch up do run Evening
```

The commands, as `help calendar` gives them:

```
calendar
calendar add [FREE] NAME at WHEN do COMMAND
calendar NUMBER at WHEN
calendar NUMBER do COMMAND
calendar NUMBER name NAME
calendar NUMBER on|off
calendar on|off
calendar place LATITUDE LONGITUDE
calendar place off
delete calendar OLD
```

- `calendar` shows the calendar. The Calendar part on the page shows what comes next and what ran, with a form to change the entries. A number before the name in `add` is the number of the new entry, and the command is refused if an entry has that number or name. `delete calendar` takes a number or a name, and `restore` brings it back.
- WHEN is `at TIME|sunrise|sunset [OFFSET] once DATE|daily|weekdays DAY,DAY|weekly DAY|monthly 1-31|yearly MM-DD [until DATE] [skip|catch up]`. TIME is such as 18:00 or 18:00:30, DATE such as 2027-08-31, and OFFSET such as -30m or +1h30m, at most 12 hours. A day is monday or mon.
- `skip` is the default: a time that passed while nothing ran is left out. `catch up` runs it instead. A time that is noticed more than a minute late is missed, and of missed times for the same thing only the latest can be caught up.
- Sunrise and sunset need a place: `calendar place 55.68 12.57`, with LATITUDE from -90 to 90 (north positive) and LONGITUDE from -180 to 180 (east positive). Without a place such an entry does not run, and Lumora says so.
- The calendar holds at most 500 entries. It cannot be undone, redone, locked or unlocked. `calendar on|off` switches all of it, and `calendar NUMBER on|off` one entry.
- An entry runs its command as a song does, with nothing selected. A macro that an entry runs cannot do more than an entry can. A command cannot start with `song` or `calendar`.

## Outside calendars
An outside calendar takes its events from an `.ics` file or an https link, and runs a command for each event with a name that has one. Only the person at the computer chooses the file or the link.

```
outside file events.ics
outside Doors open do run Evening
outside Curtain catch up do c 5
```

The commands, as `help outside` gives them:

```
outside
outside file FILE|off
outside link URL|off
outside NAME [skip] do COMMAND
outside NAME catch up do COMMAND
outside NAME off
```

- FILE is only the name of a file in the folder of the show, such as `events.ics`. `outside` lists the names of the events in it. An event with a name that has no command does nothing, and the text of the file is never run.
- A name that has `do`, `off`, `skip` or `catch` as a word, or has `file` or `link` as its first word, is put in double quotes.
- Names are matched exactly, with spaces counted as one. At most 200 names have a command, and a name is at most 200 characters.
- A file is read again when it changes. While it cannot be read, the last good copy is used, until the program ends.
- Events run as calendar entries, also with `skip`, which is usual, and `catch up`. `calendar off` stops them too.

**The link is a secret.** Whoever has it can read the calendar. The link is typed by itself in the terminal of this computer, as `outside link URL`, or in the link field of the Calendar part on the page of this computer. Such a line is not kept. The link is kept in `links.json` beside the users of this computer, which only the owner can read, and not in the show. The show keeps only that it has a link. `outside link off` forgets it.

- The link is read every 5 minutes, and again after 60 seconds when a read fails. A read takes at most 30 seconds and 8 MiB. It is https only, and a redirect is followed only to https, at most five.
- While the link cannot be read, the last good copy is used, also after a restart. The last copy is kept beside the link, also only for the owner.
- On another computer, such as a backup, the link has to be typed again. Until then the last copy on that computer is used, if it has one, and Lumora says that the link is missing.

## Timecode
A show has ten timecode tracks. Each takes its position from one source, and timelines can follow it. `timecode` lists the tracks with where they are: none, locked, running on, stopped (the source stands still) or lost. The Timecode part on the page shows the tracks and which timelines follow them. At the computer, it also chooses each track's source, and sets its rate, offset and what happens when timecode is lost.

The commands, as `help timecode` gives them:

```
timecode
timecode NUMBER name [NAME]
timecode NUMBER source mtc NAME
timecode NUMBER source ltc NAME
timecode NUMBER source artnet CARD
timecode NUMBER source off
timecode NUMBER rate RATE|received
timecode NUMBER offset OFFSET|off
timecode NUMBER loss stop
timecode NUMBER loss run SECONDS
```

- Only the person at the computer chooses a source. `timecode NUMBER name` without NAME takes the name away.
- `source mtc NAME` takes MIDI timecode from a MIDI input, named as `midi` lists it. Quarter frames are read forwards and backwards, and a full frame puts the track there at once. MTC has no 23.976, and no 29.97 without drop frame: a sender at those rates says 24 or 30.
- `source ltc NAME` takes LTC from a sound input, from its channel 1. `source ltc NAME channel 2` takes channel 2 of the same input.
- `source artnet CARD` takes Art-Net timecode on the network card with that IPv4 address. It is read on UDP port 6454, at 24, 25, 29.97df or 30. Stream 0 comes from any sender. `source artnet 10.0.0.2 stream 1 from 10.0.0.5` takes stream 1 from one sender only. While two send the same stream, the first is followed until it is quiet for a second. Nothing is sent, so a sender has to send to this computer or broadcast. On macOS only one card at a time may be heard.
- `rate` is 23.976, 24, 25, 29.97, 29.97df or 30, or `received` to follow any. A source at another rate is not followed, and the track says so.
- `offset` is added to the position, such as `timecode 2 offset -00:00:10:00`.
- `loss stop` holds the track when timecode is lost. `loss run 5` runs on for up to 5 seconds after it is lost, at most 3600.
- `source off` takes no timecode.

## Timelines
A timeline runs commands at times, on Lumora's clock or on a timecode track. A time is timecode at the rate of the timeline, such as `00:01:30:00`, or `00:01:30;00` at 29.97df. The Timeline part on the page shows where it is, has play, pause, stop and record, and shows its events and markers, with a form to change them.

```
timeline add Song rate 25
timeline 1 at 00:00:10:00 do c 5
timeline 1 marker at 00:01:00:00 Chorus
timeline 1 source clock
timeline 1 start
```

The commands, as `help timeline` gives them:

```
timeline
timeline NUMBER
timeline add [FREE] NAME [rate RATE]
timeline NUMBER at TIME do COMMAND
timeline NUMBER event EVENT off
timeline NUMBER event EVENT at TIME
timeline NUMBER event EVENT do COMMAND
timeline NUMBER event EVENT at TIME do COMMAND
timeline NUMBER marker at TIME NAME
timeline NUMBER marker MARKER off
timeline NUMBER marker MARKER at TIME
timeline NUMBER marker MARKER name NAME
timeline NUMBER quantize COUNT frames|seconds|beats
timeline NUMBER record
timeline NUMBER record off
timeline NUMBER source clock|TRACK
timeline NUMBER offset OFFSET|off
timeline NUMBER name NAME
delete timeline OLD
timeline NUMBER start
timeline NUMBER pause
timeline NUMBER stop
timeline NUMBER go TIME
```

- The rate is 23.976, 24, 25, 29.97, 29.97df or 30, and 30 without `rate`. A show has at most 100 timelines and each has at most 1000 events.
- An event can do what a calendar entry can, but cannot start with `timeline`. Each event runs once as its time passes.
- A marker is a name at a time and does nothing else. A timeline has at most 200 markers, and a marker name is at most 60 characters.
- `source clock` is Lumora's own clock, and is usual. `source 3` follows timecode track 3. `offset` is added to the position of a timecode track only, so a timeline on the clock has no offset from it.
- `start` starts it, `pause` holds it, `start` goes on, and `stop` puts it back at the start. `go TIME` goes to a time, also when it is paused or stopped, but is refused on a timeline that follows a track.
- A jump is more than two seconds forwards, or more than a quarter of a second back. After a jump by `go` or by the timecode, the cue lists are set as if the timeline had played from the start, by their `c`, `g`, `b`, `r` and level events. Macros, snapshots and all else on the way are not run, and Lumora says what was left out.
- On a timecode track, a timeline goes where the track is, but runs nothing until `start`. When timecode is lost it waits, and runs on first if the track is set to.
- Timelines run on the computer that has the light. They are stopped when Lumora starts or another show is opened. A backup that takes over starts those the main computer played that follow a track, from where its own timecode is, without setting the cue lists. It says which of those on the clock it does not start, and if it does not know what was played it starts none.
- Only the person at the computer, and users on the network who may change, can make and change timelines. A macro, song, key, input, plugin or other program cannot.

### Recording
`timeline 1 record` starts the timeline as `start` does, as well as a recording. `timeline 1 record off` ends only the recording: the timeline goes on. Events that already exist run while it records. While it records, each `go`, `back`, go to a cue, `release` and snapshot recall that a person does is kept as an event at the time it has then. That includes what is typed, done from the page, keys, MIDI, OSC, or by a user on the network. A macro or song counts when a person runs it, up to its first wait. The calendar, timelines, programs and plugins do not count, nor what is refused.

- The events are put in when the recording ends, so none of them runs in that pass, and one undo takes them all back.
- A recording ends by `timeline 1 record off`, by pause or stop, by a save, open, new, quit, undo or change of a timeline, when this computer no longer has the light, and at 1000 events.
- On a timecode track, a recording needs a position from the track. Nothing is kept while there is none, or while timecode is lost.
- An unfinished recording is kept only in memory. A program that is killed loses it.

### Quantize
`timeline 1 quantize 1 beats` moves each event to the nearest beat from time 0, at the tempo of speed master 1. `timeline 1 quantize 1 beats speedmaster 2` uses speed master 2, and `0.5 beats` is half a beat. `seconds` and `frames` work the same way. The seconds are real seconds: at 23.976, 29.97 and 29.97df the times drift from whole seconds of the timecode.

## Users and the page on the network
`users` shows the users and their limits. `user add NAME look|play|change` adds one, and the reply has its key, which is not shown again. `look` sees everything, `play` runs cues and macros, and `change` programs the show, as for `app`. `user remove NAME` takes a user away.

- `user NAME units GROUP|all` limits a user to groups, `user NAME attributes FAMILY|all` to the families dimmer, position, colour and beam, and `user NAME lists LIST|all` to cue lists. Groups and lists are by number or name, with commas between them, such as `user Kim units Front, Back wash`. `all` takes the limit away.
- A limit is kept with the user, and the show is not changed. A request that would change anything outside the limits is refused as a whole.
- `programmer new [NAME]` creates a named programmer (also for a network user with change rights); `programmer NUMBER` switches the editing context, and `programmer NUMBER NAME` renames an owned programmer. Each remembers selection order, reference group and chosen list during the session, while the show retains values, names, owners and activation state using the existing show format. On opening a saved show the programmers wait as before.
- Selection does not change the live programmer mix. Higher priority wins; at equal priority the local desk wins over network programmers, then most recently activated wins. `programmer on NUMBER` explicitly activates or promotes a programmer; `programmer pause NUMBER` removes it from the mix without deleting values. `clear` and `store` operate only on the editing programmer. Network operators can select and activate/pause only their own programmers, not change other operators' ownership, priority or delete them.
- `programmer merge PROGRAMMER` copies fixed entries and their preset/palette links from another programmer of the same operator into the current one. Overlapping entries are replaced; the source is not deleted or paused. Group references come along and win over the current programmer's where both are on the same units; a reference of the current programmer whose members all get new values goes. Neither programmer may have pending designer assignments. Activation and priority are unchanged.
- `programmer give PROGRAMMER USER` is the legacy one-shot copy into the user's lowest-numbered programmer, not a designer delegation. It does not follow their editing selection.
- A manual macro that waits and finds a different editing programmer when it resumes is stopped rather than writing into the wrong programmer. Scoped continuation in its original programmer is future Step 14 work.
- `/state` programmers expose `editing` (the current editor for that owner), `mine` (owned by the requester), and `mix_wins` (number of keys won within the active programmer mix, before cue/plugin arbitration). The Programmers part shows owner, editing state and these mix counts. It is read-only for a look user.

### Designer view and scoped assignments (Step 14)

- `GET /sheet/designer/PAGE` (look rights) shows live operator contexts, current list and cue, follow countdown, and 200 fixture/cell attribute rows per page. Each row has all programmer sources, absolute values, linked preset/palette labels, preview flags, programmer-mix winner, cue takeover, and actual engine output. The Lighting Designer canvas part filters operator identities, groups equal visible rows within a page, and saves named viewing groups locally in the browser. Grouping does not combine editable programmers.
- `Group 201 Color Delegate Please` or `Fixture 1 Thru 5 Beam Delegate To USER Please` chooses fixtures and assigns a family to another authenticated user. `delegate request FAMILY [to USER]` uses the current selection. With no recipient, exactly one configured Look user must exist. Color, position, intensity and beam are supported; a selection in reference mode (`Group 201 Reference Color Delegate To USER Please`) and a programmer that holds group references can be given too.
- A grant binds the owner, original programmer number, designer and exact stable fixture/cell attribute keys. It requires an active originating programmer, respects both users' current limits, and refuses overlapping grants, conflicting edits/activation, patch/group changes, or removal of the originating programmer. Up to 32 simultaneous requests and 4096 keys per grant.
- The designated recipient (including a Look user) can use `delegate set ID ATTRIBUTE VALUE` for raw levels/physical values, and `delegate gel ID BOOK NUMBER` for Spectra filter matching, or `delegate blend ID PERCENT BOOK NUMBER` with the fader of `gel blend` at PERCENT, from 0 for the most light to 100 for the best match. This is not permission to change normal programmer values. The drafts are transient overlays at the original programmer's mix precedence, not stored show data. No macro, mapped input or external app may acquire or use a grant.
- `delegate effect ID WORDS` starts, changes and stops effects on the assigned units and attributes, where `WORDS` are an effect command: `wave`, `ramp`, `step`, `chase`, `circle`, `steps`, `smooth`, `speed`, `beats`, `spread`, `stop`, `offset`, `size by`, `speed by`, `follow`, `effect NUMBER`, `effect off`, `effect size` or `effect rate`, for example `delegate effect ID wave cyan 100`. Without an attribute it goes for the assigned ones only, and one that would set anything else is refused. It is a preview as `delegate set` is. `random`, and `effect NUMBER new`, `set` and the like, are refused, as they change the library.
- `delegate time ID CUE UP [DOWN [DELAY]]` proposes fade and delay times, in seconds, for what that cue itself sets of the assigned units and attributes, for example `delegate time ID 3 2 4 1`. The cue is of the list that the owner was in when they delegated. No cue changes until the owner or the local desk gives `delegate done`; the designer then cannot. The times go in parts of the cue: one that has just the same values is used again, or else a new one is made, and values in other parts move to it. Without a DOWN it is as UP. Each value keeps its curve, and without a DELAY its delay, from its part, its own time or the cue, so values that differ in these go in several parts; Done is refused if the cue has not enough free parts. Another time proposal takes the place of the first. It shows as `time` in `/state.delegations`, with `may_done`. Locks and limits of both users hold, also at Done, and Done is refused if the cue is deleted or sets nothing of what was given any more.
- The Lighting Designer part opens the tools of a pending assignment. In `/state.delegations` only the one who may edit it gets `tools` (`gel` for color, then the family, `effects` and `times`), `values` (each attribute from 0 to 65535 as previewed or else as in the programmer, null where they differ or there is none) and `cues` (the numbers of the cues of its list).
- `delegate done ID` returns the draft as absolute values to the original programmer without switching either operator's selection, storing a cue, or reasserting unchanged output. `delegate cancel ID` discards the draft, restoring the underlying programmer mix (cue playback continues; this is not a rewind of intervening cue changes). Only the recipient may Done, except with proposed cue times; the recipient, origin owner or local desk may Cancel. Where the draft gives all of a referenced group one rule (a constant, a linear fan, one preset or palette, or an effect distribution), it comes back as a reference to the group; other values come back fixed. The reply and `report` of the finished assignment say which. A referenced group may be changed while the assignment is pending, but Done is then refused and the draft kept, until the group is as it was or the assignment is cancelled.
- On disconnect the preview is held until explicit Done/Cancel; a removed or recreated account or changed limits prevents further editing/Done. The desk can revoke it. Grants are session-only and not recovered on restart/show load: a desk that starts again on an engine that goes on gets its programmers back, each with its own values and the newest of what was set by hand, and no preview. What `delegate done` returns is one undo step of the one who asked. Recent pending/returned/cancelled status appears in `/state.delegations` and the designer sheet. A returned color can then be stored in a palette or preset by switching back to the original programmer.
- Boundaries of this increment: raw attribute and gel controls are integrated; the dedicated effect editor, other timing delegation than cue part times, rich Spectra editor integration, and shared persisted viewing groups are not implemented. Physical/show-scale acceptance remains outstanding.

The page on the network starts with `lumora-play --cues shows/my-show.json --ui 7070 --network 192.168.1.20`. `--ui` serves the page to this computer only, and `--network` also serves it on that address. The program prints one link per network address, with a placeholder, such as `http://192.168.1.20:7070/#key=THEIR-KEY`. Each user puts their own key in place of `THEIR-KEY`.

`lock cue CUE [LIST]`, `lock list LIST` and `lock group|preset|effect|macro|snapshot NUMBER` keep that thing from being changed by others, and `unlock` with the same words opens it.

### Designer tools on the page (Step 14)

The Lighting Designer part shows the tools of an assignment only to the one who may edit it. There are four:

- Gels, for colour: a gel book, search by number or name, sorting by number, hue or name, and Apply gel. The fader moves the applied filter from Brightest to Best match. It does nothing for lamps with cyan, magenta and yellow flags.
- Values: a slider and a typed value for each attribute of the family, such as `50` or `45deg`.
- Effects: wave, ramp, step and chase, with circle for pan and tilt, and a size in percent. Speed is in BPM, spread in percent, and Stop effects stops them.
- Times: up, down and delay in seconds, for a cue of the list the owner was in. Times are only proposed. No cue changes until the owner takes them with Done.

Gels, values and effects are previews until Done. Done and Cancel are large buttons. Done returns the draft to the operator's programmer, and Cancel discards it.

## Undo for each user
`undo` takes back the last change of the one who asks, and `redo` the last one of theirs that was taken back. Nobody undoes a change of another user, and a program (`app`) undoes only what it did itself. `undo all` takes back the latest step of anyone, and only the person at the computer can give it. What you change is yours for 30 seconds after your last change of it, and others cannot change it, also not by undo. `lock cue CUE [LIST]`, `lock list LIST` and `lock group|preset|effect|macro|snapshot NUMBER` keep that thing from being changed by others, and `unlock` with the same words opens it. For the person at the computer, `undo` also takes back what programs did, unless the program has locked it. Nothing is taken back if a later change of another is in the way.

## Backup and the main computer
The main computer offers its state with `lumora-play --cues shows/my-show.json --send --interface 192.168.1.20 --offer 192.168.1.20:7071`. It prints the key that a backup needs. The key is kept in the file `offer-key`, next to the engine's files. A backup follows it with `lumora-play --backup 192.168.1.20:7071 --key KEY`. It gets the show and what is live, and takes no commands that change the light. With `--send` and `--interface` it sends all the time, as sACN with a priority one lower, and goes on by itself when the main computer is gone. Its copy of the show is kept in the folder `backup`.

- A main computer started with `--offer` and `--send` sends nothing for up to five seconds after the start, or after it has not run for more than two seconds, such as after sleep. If a backup says that it has the light, the main computer waits, until `main take` is typed there. `main take` gets the show and what is live from the backup. `main take anyway` also takes over if the show here differs, or sends what is here if the backup is not heard.
- `backup take`, in the backup's terminal with the main computer stopped, makes it an ordinary desk with its copy of the show. It sends with the priority of the main computer, and as Art-Net what the show sends so, unless `--unicast` was given. `backup take anyway` also takes over if the copy differs from what is on stage.
- `q` ends what a backup sends. `--stop-backup` ends the engine of a backup, and `--stop-engine` the engine of a main computer or of a desk that has taken over.

## Two networks
`lumora-play --cues shows/my-show.json --send --interface 192.168.1.20 --second 10.0.0.20` sends everything from both cards, with the same sACN source and sequence numbers. A card that fails is named, the other goes on, and the failed one is tried again every second. `--unicast FIRST,SECOND` gives a receiver its address on each network, and without it the same address is used on both. `--priority N` sets the sACN priority, 0 to 200, and the default is 100. `--offer` and `--backup` can each be given twice, one address for each network.

- `networks` shows for each network its address, whether it sends, its last problem and whether a backup is heard on it.
- `network 1 off` or `network 2 off` stops sending on that card, to try the other one alone. `network 1 on` starts it again, and so does a restart. It is refused if the other one does not work, and it is on again by itself if the other one fails. Only the person at the computer can do it.
- `network 1 off` and `network 2 off` try Lumora, not the cables. To try the cables, unplug one.
- On Linux before 5.7, `--second` needs `CAP_NET_RAW` for `lumora-play`, for example `sudo setcap cap_net_raw+ep lumora-play`. Without it, `--second` is refused.

## Spectra
Spectra are the colour of lamps and the transmission of gel filters. The data is not in the show: it is in the folder `colour` beside the show file. Lumora reads it when it starts, when a show in another folder is opened, and after a GDTF import that stored data. What you import from the desk is read again at once. `help gel` and `help emitter` give the same forms as below.

### Bringing in data and books
- `colour/books/NAME.json` is a gel book. `gels/examples.json` in the repository is one to copy into `colour/books`: its book is called Examples, with the filters EX1 to EX5. Its curves are made up for Lumora and are not measured. EX5 has no curve, so it cannot be applied.
- `colour/lamps/NAME.json` is the emitter data of one lamp type in one mode. The file name is free: a lamp type is found by its manufacturer, model and mode, without regard to case or to spaces around them.
- Only files that end in `.json` and do not start with a dot are read, and no folders below `colour/books` or `colour/lamps`. A JSON file directly in `colour` is not read and is named as a problem. Links are not followed. A folder holds at most 64 books and 256 lamp files, 32 MB in all. A file that cannot be used is left out, and the problem is given with its path.
- On re-import, a GDTF type with newly measured cell centres may get a suffix such as `-2`. Existing fixtures keep the old type. Save a copy of the show and patch with the new type to use the positions. Profiles store optional `cell_um` by cell number in fixture-relative XYZ micrometres.
- GDTF: in the Patch menu of the page, choose "Add a type from a GDTF file", then the mode, then "Import type". The emitter measurements are stored as data of quality manufacturer, with the GDTF file as source and its revision date. Each curve is scaled to the luminous intensity in the file. An emitter that cannot be told apart, or has no usable curve and luminous intensity, is left out, and a note says why. Data that is already there for the lamp type is kept, and different data is not written over it.

CSV files have a header, then one row for each point. The first line that is not empty is the header, with two columns separated by a comma or a semicolon. Case and spaces around a column do not matter.

| Brings in | Header |
|---|---|
| A filter's transmission, `gel import` | `wavelength (nm),transmission (0-1)` or `wavelength (nm),transmission (%)` |
| An emitter's spectrum, `emitter import` | `wavelength (nm),power (W/sr/nm)`, `power (W/nm)` or `power (relative)` |

```
wavelength (nm),transmission (0-1)
400,0.0
580,0.0
620,0.8
700,0.8
```

- Wavelengths are in nm, from 360 to 830, and rise. Transmission is from 0 to 1, or from 0 to 100 with `(%)`. Powers are not negative, and not all zero.
- An emitter import needs the unit in brackets. A header that says only `power` is read, but refused on import.
- With a comma separator the numbers have a decimal point. With a semicolon they may have a decimal point or a decimal comma, but not both in one file.
- Nothing is normalised, sorted or thinned. A curve has at most 1000 points, and a file at most 2000 rows and 1 MB.

### Importing from the terminal
- `gel import BOOK NUMBER FILE [NAME]` puts a transmission in a book of your own, which is made in `colour/books` if it is not there. For example `gel import "My Book" 1 "my files/red.csv" Deep red`. A new filter is named NAME, or else after the file without its extension. A book that is not one of yours, such as Examples, is not changed.
- If the filter NUMBER is there, nothing is changed and Lumora asks. `gel import!` replaces its curve and source, and keeps its saved mixes.
- `emitter import TYPE ATTRIBUTE FILE measured|manufacturer|estimated`, for example `emitter import generic-rgbw red red.csv measured`. TYPE is the lamp type as `patch` names it. ATTRIBUTE is one of its emitters. `red`, `green` and `blue` also name the inverted cyan, magenta and yellow of a lamp, and `red_2` the second of its kind. The quality says how good the data is. The file and the date are kept as its source. Where there is data already, Lumora asks, and `emitter import!` replaces it.
- All emitters of one lamp type must have the same unit, so that they can be compared. If the data of the lamp type has another unit, the file is refused, and nothing is scaled.
- Only the person at the computer imports. A path is typed in the terminal. In the page, the Gels part and the Raw part each have "Choose a CSV file".
- `emitter TYPE`, for example `emitter generic-rgbw`, gives the unit of the lamp type. For each emitter it gives the quality, the source and the date. It then names the emitters without data, which `gel` estimates.

### Using a gel
Select the lamps first, for example with `f 1 thru 12`. Then:

```
gel Examples EX1
gel check Examples EX1
gel blend 30
gel save Mine 1 Warm
```

- `gel BOOK NUMBER` sets the selected lamps to the filter. Each lamp type gets its own mix of its emitters, from its data or else from an estimate. Only its emitters are set, and other emitters that give light are set dark, also in all cells. Units that cannot mix colours are skipped. The fader is at 50 with `gel`, or where it was saved if all selected lamps have a mix saved at one position. `gel blend` away from a saved position goes back to the calculated mix.
- `gel check BOOK NUMBER` says the same and changes nothing.
- `gel blend PERCENT` moves the fader of the applied filter: 0 is the most light, 100 the spectrum most like the filter. It stops working after a new selection, after what `gel` set or the patch has changed, after a cue has taken what it set, and after undo or redo. Then use `gel` again.
- `gel save BOOK NUMBER [NAME]` keeps the colour channels of the selected lamps in a book of your own, for each lamp type with the position of the fader. Those are what is set by hand, and else what is on now. The NUMBER must begin with a digit. Only the person at the computer can save. Two lamps of one type with different values are refused. Then `gel` sets the saved mix for those types.
- `gels book NAME`, `gels find [TEXT]`, `gels sort number|hue|name` and `gels choose NUMBER` are what the Gels part does. Choosing a filter changes no light.

The reply has the form `EX1 Example red from Examples: lowest score N (estimate). N selected, N estimated, N skipped`. The score is that of the lamp type that matches worst, and `(estimate)` is there when a lamp uses an estimate.

### The score
The score is from 0 to 100 and is a first proposal. It is 50 × (1 − Δu′v′ / 0.02), not below 0, plus 50 × the cosine of the angle between the spectrum of the mix and that of 3200 K light through the filter. A higher score is nearer. The page also says whether the colour can be reached. Where it cannot, each lamp type goes as near as its emitters allow.

### When Lumora guesses
- A lamp type with no data, or with data for only some of its emitters, is estimated from made-up curves in `typical.rs`, for names such as red, green, blue, white and amber. Data that is there is kept, but all emitters of that type are then marked as estimated. The reply shows `(estimate)` and counts the estimated lamps. The page's Gels part says "Would gain from data" with the lamp types that are estimated (not those guessed from flags).
- A lamp with cyan, magenta and yellow flags (inks, not inverted) and no emitters that can mix colours is guessed. The light is taken as a 6500 K source, and each flag takes away its part of it. Its score is N/A: the reply says `score N/A (estimate)`, and with other lamps that have a score, `N guessed from flags, score N/A`. The fader does nothing for these lamps, also with a saved mix. Their whites, wheels and CTO are not moved. A lamp with flags and emitters that can mix uses the emitters, and its flags stay as they are.
- Two coloured emitters are needed to mix a colour. White, warm white, cool white and UV do not count. Cells that cannot mix are set dark and counted as parts set dark. A unit that cannot mix at all is skipped, and if no selected unit can mix, `gel` refuses.

### The Gels and Raw parts
- The Gels part, "Find a filter in the gel books", has a list of books, a search by number or name, and sorting by Number, Hue or Name. Its colours are only a guide: a clear filter in 3200 K light shows as white. For the chosen filter it shows the score, "Apply" (which runs `gel` for it) and a "Brightest–Spectral" slider (`gel blend`). "Import your own" is for the person at the computer.
- The Raw part, "Each emitter and colour value of what is selected", has a row for each colour attribute of the selection, with its value, a fader and a number field. Where a lamp gives red, green and blue, the row shows that light, while Lumora stores cyan, magenta and yellow. "Import your own" is `emitter import` with a file chosen in the page.
- The gel books and both imports need a show: start it with `lumora-play --cues shows/my-show.json --ui 7070`.

### Not tried yet
- No real measurements. The curves in `gels/examples.json` and the typical emitters are made up, and no measured filter or lamp has been imported and checked. Scores and colours are a guide.
- No real lamps. The colour of no real lamp has been matched.
- The GDTF emitter format has not been checked against a real GDTF file.
- The score has not been checked against what people see.

## Risks
- Nothing is encrypted. The page, the show and what is live, the keys of the users and the traffic between the main computer and its backup can all be read by others on the network.
- A backup sends only as sACN. Universes that the show sends only as Art-Net are not backed up, and `backup take` sends them as Art-Net again.
- `backup take` is for a main computer that is stopped. It is refused while a main computer still sends on this computer. If the main computer is still heard, the backup warns, and both may send with the same priority.
- A backup, or a computer that has taken over, whose program has died while its engine still sends is not heard by a main computer that is started again. That main computer then sends over it. End such an engine with `--stop-backup` or `--stop-engine` before a restart.
- Anyone on the network can make a starting main computer wait by posing as a backup. Its claim of the light is counted before the key is checked. The person at the main computer then types `main take anyway`, which sends what is here if the backup is not heard.
- Users can see who holds what: `programmers` and `history` show it, and any user with `look` can read them.
- `network 1 off` tries Lumora, not the cables. Linux before 5.7 needs `CAP_NET_RAW` for `--second`.
- A main computer that is started again and hears no backup within five seconds, for example because the network is down, says so and sends. If the backup still sends, both send at once.
- Values that plugins hold on the main computer are not backed up, so there the light can differ.
- `main take` does not run calendar entries that fell due while a backup had the light. The main computer does not run its calendar while another has the light, and `main take` takes as done all times up to then. A backup that takes over (`backup take`) does run what fell due since the main computer was last heard, if it is at most a minute late when the backup takes over, or it has `catch up` and is the latest of its kind.
- The main computer, the backup and the engine must all be updated together, as protocol 39 (`VERSION` in `engine/src/wire.rs`). The engine refuses a desk of another version, and a main computer and a backup of another version refuse each other.
- MTC over SysEx may use unbounded memory on macOS (`desk/src/midi.rs`).
- Art-Net timecode takes one network card at a time on macOS.
- The last copy of an outside calendar is kept beside the users, not in the show, and names are matched exactly.
- A killed program loses a recording that has not ended. Its events are not in the timeline.
- `timeline NUMBER quantize COUNT seconds` counts real seconds, so at 23.976, 29.97 and 29.97df it does not match whole seconds of the timecode.

## Not tried yet
Sound inputs on a real Mac or Windows, including the microphone permission. Two real computers as main and backup. Real sACN receivers with two sources or on two networks. Real network cards and cables.

Calendar, outside calendars, timecode and timelines have not been tried in these ways. No real LTC, MTC or Art-Net timecode source has been used, and LTC has been tried only on made-up signals. No real Google or Apple calendar has been read, and no https link has been fetched from a real server. No night when the clocks changed has been run. None of it has been run on a Mac or Windows.

## How safe it is
Only programs on the same computer can connect, and no web page from elsewhere can. The keys are in `apps.json` in Lumora's own folder, `.lumora` in your home folder. They tell the programs apart and hold each to what it may do. They do not protect against harmful programs that run as you on the same computer, because those can read your files and use the control page.

## Operator words (step 11)

The terminal, page and authenticated desk API accept case-insensitive
programming words. One compound line is one edit; a refused subcommand rolls
back its local edit. The same app rights and restrictions apply as for the
underlying actions.

- `Fixture 101 Thru 110 Plus 120 Minus 105 At 80`, `Group 5`,
  `Next`, `Last` (walk the patched fixtures in number order).
- `At Full`, `At Out`, `Intensity 80`, `At 40 Thru 60`.
- `Color 12`, `Position 12`, `Beam 12` recall only that family from
  preset 12. `Preset 12` recalls it all. `Effect 4` recalls effect 4.
  Real palettes and decimal preset identifiers are step 12.
- `Store Group 5`, `Store Preset 12` save numbered objects. Existing
  named commands `group 5 Front` and `preset 12 Warm` still save.
  After a group number, a name that starts with `At`, `Full`, `Out`,
  `Intensity`, `Color`, `Position`, `Beam`, `Preset`, `Palette`, `Effect`,
  `Reference`, `Plus`, `Minus`, `Thru`, `Fixture` or `Group` is read as a
  command, not saved as a name, and so is a line that has `Delegate` in it.
  `group 5 Full` sets group 5 to full. To save such a name, use
  `Store Group 5 Full`, which stores the selection as group 5 named Full.
- `Store Cue 15 Fade 3 Delay 1 only`, `Cue 15 Fade 4`,
  `Cue 15 Delay 2`, `Update`, `Clear`, `Undo`. Optional `Please`
  at the end of a command; no extra confirmation state.

The page has a **Keyboard** part and a **Program keys** switch (F12 when
available). When switched on, letter keys enter words, digits enter numbers,
Shift gives the second layer, Enter submits, Backspace removes a word,
Escape cancels the typed line. Text fields keep normal typing.

Companion 0.4 adds programming through POST /api/run with an app key stored
in a private local file, plus typed-line, last-reply and timecode variables.
Install the package in the usual way. Playback and rotary controls do not
require the API key. Speed Editor and Replay Editor hardware is not tested.

### MIDI Show Control

Machine-local terminal only, not a remote API or macro; off at startup and
when another show is opened.

- `midi NAME msc DEVICE` enables an input (device 0–127);
  `midi NAME msc off` disables it.
- `midi msc send NAME DEVICE` chooses an output; `midi msc send off`
  disables sending; `midi msc test CUE` queues one Go.
- Lighting format and all-call Go, Stop, Resume, and Load are recognized.
  Go selects a valid cue/list; Stop and Resume idempotently pause/resume
  global playback after validating any addressed cue/list. Load is rejected
  explicitly (the engine has no separate next-cue load).
- A message equal (command, cue and list) to any carried out from the same
  input in the last 40 ms is dropped. At most 8 are carried out in any 40 ms.
  Drops are said in the status, at most once in 40 ms.
- Only the desk with the light acts or sends. Received Go is not echoed.
  Local cue starts and observed follow transitions send cue and list
  numbers. An output that fails is reported and retried at the next send;
  missed Go messages are never replayed. Rapid transitions made directly
  on the engine between desk polls may not be observed.
- No physical MSC device has been tested. macOS/Windows output uses midir;
  Linux has no physical MIDI backend in this project.

## Words of other desks (step 14)

Operators who come from ETC Eos or grandMA3 can type their own names for today's commands. The names translate to the existing commands and keep their meaning. The names are in the table `OTHER_NAMES` in `desk/src/words.rs`. None of these names is a command, and none is in `help`: `help Chan` answers unknown command. The line reader turns them into Lumora commands before a line runs. The first two notes below say where they go on a line.

| Name | Desk | In Lumora |
|---|---|---|
| Chan | Eos | `Fixture UNITS` |
| Channel | grandMA | `Fixture UNITS` |
| Record | Eos | `Store`, with what follows: `Store Cue CUE`, `Store Group NUMBER`, `Store Preset NUMBER`, `Store Palette FAMILY NUMBER` |
| Enter | Eos | `Please`, at the end of the lines that the notes list |
| Oops | grandMA | `undo` |
| Previous | grandMA | `Last` |
| Label | Eos | `name CUE [NAME]` and the other `name` forms |
| Go | Eos | `g [LIST]` |
| Go+ | grandMA | `g [LIST]` |
| Go- | grandMA | `b [LIST]` |
| Back | Eos | `b [LIST]` |
| Goto | grandMA | `c CUE [LIST]` |
| Go To Cue | Eos | `c CUE [LIST]` |
| Pause | grandMA | `p` |
| Off | grandMA | `r [LIST]` |
| Cue Only | Eos | `store CUE only`, after a cue number |
| IP | Eos | `Intensity Palette NUMBER` |
| FP | Eos | `Position PALETTE` |
| CP | Eos | `Color PALETTE` |
| BP | Eos | `Beam PALETTE` |
| At + 10 | Eos | `ATTRIBUTE by AMOUNT` for the dimmer, with 10 |
| At - 10 | Eos | `ATTRIBUTE by AMOUNT` for the dimmer, with -10 |
| +% | Eos | `ATTRIBUTE by AMOUNT` for the dimmer, with 10 |
| -% | Eos | `ATTRIBUTE by AMOUNT` for the dimmer, with -10 |

- `Record`, `Oops`, `Previous`, `Label`, `Go`, `Go+`, `Go-`, `Back`, `Goto`, `Go To Cue`, `Pause` and `Off` begin a line. `Chan` and `Channel` begin a line, and in a selection they can also follow `Plus` or `Minus`, as in `Fixture 1 Plus Chan 2`.
- `IP`, `FP`, `CP` and `BP` come before a palette number where a palette is recalled (`CP 1`, `Fixture 1 CP 1`) or stored (`Record CP 4`). `At +`, `At -`, `+%` and `-%` are values, as in `At + 10` and `Fixture 1 At + 10`. `Cue Only` comes after the cue number on a line that stores a cue.
- The names in the table can be written with small or capital letters (`chan 1`, `CHAN 1`). Names that you give keep the letters that were typed.
- A line that begins `Record` and goes on with something other than `off` is read as `Store`. So `Record Group 7` saves group 7, `Record Preset 3` saves preset 3 and `Record Cue 6` stores cue 6. `record 9` stores cue 9 too. In small letters, `record` alone starts a macro and `record off` stops it (`help record`). `Record` alone and `Record off` with a capital are unknown.
- `Enter` at the end of these lines counts as `Please`, in small or capital letters:
  - a line that begins with a name in the table, such as `Record Group 7 Enter` or `Go Enter`;
  - a line that begins `Fixture`, `At`, `Intensity`, `Color`, `Position`, `Beam`, `Palette`, `Full`, `Out`, `Next`, `Last`, `Cue` or `Store Cue`;
  - a line that begins `Clear`, `Undo` or `Update`, or `store` with a cue number, and the lines `effect NUMBER` and `effect off` with nothing else before `Enter`;
  - a line that begins `Group` or `Preset`, if that word has a capital letter. `Group 5 Enter` selects group 5, while `group 5 Enter` saves a group named Enter.
- After `Delegate To` on a `Fixture` or `Group` line, `Enter` is part of the name of who gets it. End that line with `Please`.
- On other lines, leave `Enter` out. It can end up in a name, as with `name group 3 Front Enter`, `Store Group 12 Enter` or `Store Palette Position 2 Enter`, or the line is refused, as with `g Enter` or `home Enter`.
- Storing a Position, Color or Beam palette needs values in that family in the selection. Recalling a palette number that does not exist says so.

## Selection and copy commands (step 14)

Each line below is in `help`. `home`, `sneak` and `copy cue` are undo steps. The selection commands, `highlight` and `remdim` are not.

- `home [ATTRIBUTE]` sets the selected units to their default values, and stops their effects. Offsets stay until `offset off`.
- `sneak [SECONDS]` lets go of what is set by hand on the selected units, fading to what is under it, in 5 seconds unless said.
- `sneak only ATTRIBUTES` does the same for some values only, such as `sneak only pan tilt`. The Release button of a block in the Values part uses it, and its Home button uses `home only` with the same names.
- `select last` selects what was selected before. `select active` selects the units that are lit.
- `highlight [on|off]` shows the selected units at full, open and white. `remdim [on|off]` takes the other units to 0. Both are laid over the output only: they are not stored and are not undo steps.
- `f next` and `f last` go through the selection one unit at a time, when more than one unit is selected. `select all of them` selects them all again.
- `copy cue CUE [thru CUE] FREE` copies cues as they look to free numbers. With `to FREE LIST` the copies go to another cue list.

## Keyboard layouts (step 14)

The Keyboard part and the Settings menu have a Key layout list with three layouts. Each user chooses their own, which is kept in their browser.

- **Lumora** is the layout as before.
- **Eos** has the letters that ETC lists for a computer keyboard on Windows, for what Lumora has: Q Cue, R Record, F Full, N Sneak. Keys for things Lumora does not have do nothing (E, J, K, L, P, V, W, Y, Z, `;`, `'`, `/`, `[` and `]`). A line that begins with a number is read as Chan. Where the browser keeps a key, such as Ctrl+L, Lumora uses another, Alt+L here, and the page shows which.
- **MA3** has the names of grandMA3 on the keys, and a Shift layer with Go+, Go-, Pause, Goto, Copy and Cue Only.

The Keyboard part shows whether Highlight, Rem Dim, Blackout and Freeze are on, whichever layout is chosen. `tools/step12-browser.cjs` checks the three layouts in a browser. `test.sh` does not run it.

## Step 14: not tried yet

- Nothing has run with real lamps or DMX. The tests and dry runs send nothing.
- The designer's tools, and the layouts, have not been used with a real operator or designer on real equipment. Physical and show-scale acceptance of the designer is still open (#511).
- The layouts have not been tried on a real Eos or grandMA3 keyboard.
- Two keyboard tests are still missing (#592).
- Left out of step 14 by choice 5 of #511: Blind and Preview, Park, Solo in cues, Query, Trace, Make Null, Recall From, At filters, Assign and Align. The list is also in ROADMAP.md.

## Step 12: palettes, presets and travelling groups (draft #507)

There is one Preset pool and four separate palette pools. Each has its own
number space, 1 to 99999 with up to three decimal places. For example, 200,
200.01, 200.1 and 200.101 are different; 0200.100 and 200.1 are the same.
Fractional object numbers are strings in the state and show files; existing
integers remain numbers for compatibility. IDs do not change with renumbering.
Cues and other object numbers are unchanged.

| Operator words | Action |
| --- | --- |
| `Store Palette Color 12` | Store the selected colour values |
| `Store Palette Beam 80 as universal` | Store selected beam values in a shared layer |
| `Position 12`, `Color 12`, `Beam 80` | Recall a palette from its own pool |
| `Intensity Palette 80` | Recall an intensity palette; `Intensity 80` still means 80% |
| `Palette Color 12 Mode Reference` | A new recall retains the palette link |
| `Palette Beam 80 Mode Absolute` | A new recall gives just the values |
| `Store Preset 200.1` | Store selected programmer values, including links |
| `Store Preset 200.1 Color` | Store only the selected colour values |
| `Preset 200.1`, `Preset 200.1 Color` | Recall a preset, or one family from it |
| `preset-copy 200.1 200.2` | Copy to a new stable object |
| `palette-name color 12 Green`, `palette-move color 12 12.1`, `palette-copy color 12.1 13` | Change identity's label or number; copy creates a new ID |
| `palette-uses color 12.1`, `palette-delete color 13` | Inspect use; delete only when unused; `restore` or Undo brings it back |
| `palette-colour color 12 3`, `palette-note color 12 Show green`, `palette-tag color 12 Tour`, `palette-untag color 12 Tour` | Change object marks (not light values) |
| `Group 201` | Fixed selection of the members today |
| `Group 201 Reference At 80` | Store a constant for the group, not today's fixture IDs |
| `Group 201 Reference At 0 Thru 100` | Linear fan in group order |
| `Store Group 201` | Replace membership with the current selection |
| `Store Cue 15 Fade 3` | Store mixed fixed and group values with timing |
| `store 15 only` | Store group changes for one cue, restoring or releasing the group at the next cue |
| `group-reference-preview 15 201 COLOR` | Check whether fixed colour data in cue 15 can become a group reference |
| `group-reference-convert 15 201 COLOR` | Commit the conversion if all cue values across the list remain identical |

Intensity is dimmer; Position is pan, tilt and pan/tilt speed; Color follows
the engine's colour attribute family, including colour mixing and wheels;
Beam is other supported raw attributes (including zoom). Palettes cannot
contain effects or other objects. The existing selective, type/global,
family and universal layers apply when storing. Each canvas palette pool
offers these storage layers; the default for a new palette is Selective.
An existing palette keeps its last recording type unless explicitly changed.
Reference is the default Apply Mode, independent of the recording layer.
Pan and tilt remain fixture-specific in every layer. For a touring remap,
store the new fixtures' focus values in the same position palette first.
Missing selective values refuse a remap atomically instead of borrowing
from another fixture. Where appropriate, explicitly store a shared layer
for the new members to resolve. Mode changes only affect new applications. For example, an Absolute Beam
palette recalled before Store Preset becomes independent zoom; a Reference
Color palette in the same preset follows later edits.

Group recipes retain group ID, attribute and constant, fan or palette/preset
link. Effect phase, spatial spread along axes or from a point, library index/count
and chase width are recalculated from the current group order, size and placement.
In a cue, the newest value wins. A group reference stored in a cue is above
fixed values that track from earlier cues, from that cue on, also for members
that join the group later. A fixed value stored in a later cue, or later into
the same cue, is above the reference. In a programmer, explicit fixture values
win per attribute. Overlapping group rules resolve in recorded order. Store and recall of recipe presets require the
full applicable group to be selected, never silently widen a partial
selection. Fixed entries and group entries can be in one preset or cue.
One reference group is selected at a time; alternate group-reference and
ordinary fixture selections to put mixed data into the same programmer.
An ordinary fixture selection returns to fixed mode. Combined group-reference
and fixture selections in a single selection expression are not supported;
use successive selections instead. The group pool and Keyboard show
reference selection. Recipes are compiled to the existing
engine cue cache on edits; no other output path. See
`desk/tests/group_references.rs` and `desk/tests/palettes.rs` for dry examples.
The integrated touring test `touring_two_groups_mixed_palette_preset_and_new_fixture_type`
changes two groups, including a different type and a four-to-six fixture effect,
and verifies linked colour, absolute zoom, fixed fixture values, tracking,
Undo, save/reopen and dry playback. A separate live-cue test verifies that
a group remap releases former members and applies new members through the
same engine edit, while fixed units retain their values. Run it with
`cargo test --locked -p lumora-desk --test group_references touring_two_groups`.

Step 11's saved compound key/macro actions with bound preset IDs are read as
explicit preset-family recalls. New `Color 12` is a real palette call.
Raw, unbound legacy family recalls (including text runs in partially bound lines)
in loaded keys, macros, timelines, calendar,
songs, controls and canvas buttons are bound to their old preset when the
meaning is unambiguous. If the preset is missing or a palette has the same
number, the show is refused with instructions to use `Preset 12 Color` or
`Palette Color 12` explicitly. Old named stores and `use PRESET` remain valid.

Cue Only and bounded tracking of group values use logical restore/release
boundaries, so the shield follows the new membership. At the boundary, a fixed
value from before the group store comes back. It is then an ordinary fixed
value of that cue, so a later change before it stops there. Whole blocks snapshot
logical contributions, including hidden overlaps, and stop cue-only tracking.
Whole-group cue parts follow the same group on a remap; fixture-specific timing
is not silently converted. Deleted cues/lists retain their group intent on
restore, provided the adjacent cue has not changed incompatibly. Unused dynamic
presets can be deleted and restored; in-use recipe sources are refused.
Fixed-to-group
conversion supports direct constant, linear fan and common linked values.
It refuses nonuniform or ambiguous values, blocks, effects and fixture-specific
cue parts. Preview is a dry run; conversion is one undoable edit.
Restricted programmers may store palettes/recipes only within their unit,
attribute and list scopes; group rules must cover an entirely permitted group.
Opening or recovering a show with a mismatched group-recipe cache is refused before playback;
unpatching the last member preserves the referenced empty group for reassignment.
`stop`, `effect off` and `offset off` also drop the group rules whose values
they take out of the programmer. They are refused if only part of a group would
lose an effect or offset that is in the programmer alone.

Shows saved by earlier versions, where an earlier fixed value stayed above a
later group reference, open with the same light: that value is written into the
cue of the reference. Store the reference again to let it win there. A show
that an earlier `stop` left unopenable opens too. Undo history from before the
upgrade may not be taken up again for such a show.

**Current limitations:** Remapping a fixture-specific cue part is refused rather
than silently moving its timing. Partial group blocks and ambiguous fixed-to-reference
conversions require explicit operator edits. Reference palettes can be stored from
whole unambiguous groups; partial dynamic palette store is refused. Use explicit Store Preset/Store Palette to change a linked group source rather
than flattening it with a generic preset update. Update changes a group assignment
when the source cue is unambiguous and tracking is on; Update Preset can update a
direct palette source without changing its Apply Mode. Discarded, unrecorded
group rules do not pin their former source indefinitely.
The loopback takeover test `backup_take_keeps_remapped_group_recipe_and_can_remap_again`
passed. For the optional browser smoke test, build the desk and run
`node tools/step12-browser.cjs` with Playwright and its Chromium installed
(or set CHROME_PATH). The first CI browser run exposed a missing selective palette value on a
replacement fixture; the remap was correctly refused. The revised browser
test chooses explicit storage layers, refocuses the replacement fixtures and
checks the remapped cue's dry output, including its fixed fixture. The Rust
tests also cover both the safe refusal and the compatible remap. Step 12 was approved and merged in PR #508. No real DMX or physical hardware
was tested.


### Sheet read models (Step 13, draft)

- `GET /track/LIST/ATTRIBUTE` retains its existing set triples and adds stable
  column IDs and per-cue `sources` pairs (column index, typed link), including
  direct palettes, indirect palette links via presets, and group reference intent.
- `GET /sheet/fixtures/all/values` or `selected/values`: physical and virtual
  attributes by fixture and cell, actual output value, current programmer value
  (or null), physical range, selection and stable ID. Replace `values` with
  `sources` for engine source explanations and programmer links.
- `GET /sheet/groups/LIST`: authored rules in the current programmer and the
  chosen cue list, current member numbers, group identity, attribute, recipe
  intent and tracking shield indication. It does not convert fixture data.
- The new endpoints are read-only and use the requesting user's seat. Fixture
  rows are capped at 200 (64 with source details); the group view at 200 rules.
  `more` reports omitted rows. The fixture view provides profile attributes, not a complete effect parameter editor. Source
  explanations and output are sampled separately, not frame-atomic.
- The Group Sheet is made from a copy, outside the thread that plays, one at a
  time. Four of the computer and two of all network users may wait or be made;
  one more is answered with the error `Lumora is busy`.
- Tracking filters compute state across the complete cue list. Changes only
  compares effective numeric values, and source identity when Sources is on.
  Stored only includes explicit unchanged values and blocks. A selected edit
  range may not span hidden cues; use All cues first. The ordinary tracking
  scope still determines how an edit propagates after the selected cues.
- Compact fixture rows compare displayed values, programmer values, fixture
  type and visible source labels. Their member selection is a fixture selection,
  not a new group reference. Only consecutive whole fixture numbers collapse
  to a range; cells are exact strings.


#### Paged tracking matrix and sheet interaction

- `GET /sheet/track/LIST/SCOPE/SELECTOR/KIND/PAGE` is read-only. SCOPE:
  `auto` (current selection or list), `selected` (empty means empty),
  `list` (fixtures stored in the list), or `all` (all patched fixtures).
  SELECTOR: one attribute name including an effect parameter, or
  `family-all`, `family-dimmer`, `family-position`, `family-colour`,
  `family-beam`. KIND: `fixtures`, `groups`, `both`.
  PAGE starts at 0, each page contains at most 200 columns, and returns
  `total`, `page_size`, `more`. Every cue remains in the response even
  when it has no stored values for the page.
- Fixture columns are exact fixture/cell IDs with attribute and physical
  metadata; group columns are stable logical group IDs with recipe intent.
  A group value is the authored constant/fan/link/effect intent, not the
  actual level of every member. Logical tracking uses the same authored
  rule history as the editor, including blocks and shield restore/release.
  The fixture columns reflect compiled cue changes, including fixed
  overrides. Cue fade timing is available when explicitly stored.
- A `dimmer` of a fixture is not repeated on its cells. A cell gets its own
  column if the list sets its dimmer, or if the reader's programmer has another
  level for it than for the fixture.
- Compact tracking matches fixture type, displayed attribute set, exact
  values, physical range and stored/tracked history over *all* cues in the
  displayed page (including hidden cues); with Sources on it also compares
  source identity. Expansion replaces combined edit targets with individual
  ones. Compact group membership is a display range, never a merger of
  separate authored group identities. Compact matching is page-local.
- Tracking edits operate on the exact unique fixture numbers represented
  by the chosen columns, in numeric fixture/cell order, and require one
  editable attribute and a contiguous full cue range. Group columns and
  effect parameter values are read-only here; select a group reference
  from its header and use the normal programmer and Store/Update commands
  for authored group changes. Mixed-attribute rectangles can be inspected
  but not assigned one ambiguous value. Changing a selected source or
  mapping may invalidate a stale selection. Tracking still propagates
  beyond the displayed range only according to the operator's explicit
  tracking scope.
- Fixture and group sheets accept an optional final `/PAGE` segment
  (`/sheet/fixtures/all/sources/0`, `/sheet/groups/1/0`).
  Existing URLs return page zero. Group rows include `covered`, `fixed`,
  `overlap` and `missing` member/cell numbers from the existing compiled
  state, not a separate renderer. Group shields describe the restored
  recipe or an explicit release. Group filtering applies to the loaded
  page; use the page navigation for more rules. Fixture rows include
  virtual profile attributes; effect editing remains in the effect tools.
