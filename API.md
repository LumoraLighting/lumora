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

## How safe it is
Only programs on the same computer can connect, and no web page from elsewhere can. The keys are in `apps.json` in Lumora's own folder, `.lumora` in your home folder. They tell the programs apart and hold each to what it may do. They do not protect against harmful programs that run as you on the same computer, because those can read your files and use the control page.
