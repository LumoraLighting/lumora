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

## How safe it is
Only programs on the same computer can connect, and no web page from elsewhere can. The keys are in `apps.json` in Lumora's own folder, `.lumora` in your home folder. They tell the programs apart and hold each to what it may do. They do not protect against harmful programs that run as you on the same computer, because those can read your files and use the control page.
