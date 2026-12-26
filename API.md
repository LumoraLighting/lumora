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

## Users and the page on the network
`users` shows the users and their limits. `user add NAME look|play|change` adds one, and the reply has its key, which is not shown again. `look` sees everything, `play` runs cues and macros, and `change` programs the show, as for `app`. `user remove NAME` takes a user away.

- `user NAME units GROUP|all` limits a user to groups, `user NAME attributes FAMILY|all` to the families dimmer, position, colour and beam, and `user NAME lists LIST|all` to cue lists. Groups and lists are by number or name, with commas between them, such as `user Kim units Front, Back wash`. `all` takes the limit away.
- A limit is kept with the user, and the show is not changed. A request that would change anything outside the limits is refused as a whole.
- `programmer give PROGRAMMER USER` puts a copy of the values of a programmer into the programmer of a user, in place of what the user's programmer had. It is done at once and is not kept for later.

The page on the network starts with `lumora-play --cues shows/my-show.json --ui 7070 --network 192.168.1.20`. `--ui` serves the page to this computer only, and `--network` also serves it on that address. The program prints one link per network address, with a placeholder, such as `http://192.168.1.20:7070/#key=THEIR-KEY`. Each user puts their own key in place of `THEIR-KEY`.

`lock cue CUE [LIST]`, `lock list LIST` and `lock group|preset|effect|macro|snapshot NUMBER` keep that thing from being changed by others, and `unlock` with the same words opens it.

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

## Not tried yet
Sound inputs on a real Mac or Windows, including the microphone permission. Two real computers as main and backup. Real sACN receivers with two sources or on two networks. Real network cards and cables.

## How safe it is
Only programs on the same computer can connect, and no web page from elsewhere can. The keys are in `apps.json` in Lumora's own folder, `.lumora` in your home folder. They tell the programs apart and hold each to what it may do. They do not protect against harmful programs that run as you on the same computer, because those can read your files and use the control page.
