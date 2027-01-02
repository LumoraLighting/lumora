// Optional browser smoke test. Run with Node and Playwright installed after
// cargo build --locked -p lumora-desk. The desk is strictly loopback dry-run.
const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const net = require("node:net");
const { chromium } = require("playwright");
const fixtureTable = require("./step16-fixtures.cjs");

async function freePort() {
  const server = net.createServer();
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  const port = server.address().port;
  await new Promise(resolve => server.close(resolve));
  return port;
}

async function main() {
  const root = path.resolve(__dirname, "..");
  const home = fs.mkdtempSync(path.join(os.tmpdir(), "lumora-step13-"));
  const file = path.join(home, "show.json");
  const port = await freePort();
  const base = `http://127.0.0.1:${port}`;
  const part = (type, x, y, w, h) => ({ type, x, y, w, h });
  fs.writeFileSync(file, JSON.stringify({
    cues: [], groups: {}, presets: {},
    pages: [{id: "test", name: "Step 13", parts: [
      part("fixture_sheet", 0, 0, 760, 420),
      part("group_sheet", 770, 0, 740, 350),
      part("track", 0, 430, 1000, 450),
      part("designer", 1010, 360, 560, 520),
    ]}],
  }));
  const bin = process.env.LUMORA_PLAY || path.join(root, "target", "debug", process.platform === "win32" ? "lumora-play.exe" : "lumora-play");
  const desk = spawn(bin, ["--rig", "rigs/iforte-ltx-24", "--profile", "profiles/robe-iforte-ltx-mode-1.json",
    "--cues", file, "--ui", String(port), "--fade", "0"], {
    cwd: root, env: {...process.env, LUMORA_HOME: home}, stdio: ["pipe", "inherit", "inherit"]
  });
  const done = new Promise((resolve, reject) => {
    desk.on("error", reject);
    desk.on("exit", resolve);
  });
  let browser;
  try {
    let ready = false;
    for (let i = 0; i < 80; i++) {
      if (desk.exitCode !== null) throw Error("desk stopped before serving");
      try { if ((await fetch(base + "/state")).ok) { ready = true; break; } } catch {}
      await new Promise(resolve => setTimeout(resolve, 100));
    }
    assert(ready, "desk did not start");
    browser = await chromium.launch({headless: true, ...(process.env.CHROME_PATH ? {executablePath: process.env.CHROME_PATH} : {})});
    const page = await browser.newPage({viewport: {width: 1600, height: 1000}});
    const errors = [];
    page.on("pageerror", error => errors.push(String(error)));
    await page.goto(base);
    await page.waitForFunction(() => state?.units?.length === 24);
    const get = () => page.evaluate(() => state);
    assert.equal((await get()).sending, false);
    async function command(...lines) {
      const response = page.waitForResponse(r => r.url().endsWith("/command") && r.request().method() === "POST");
      await page.evaluate(lines => run(...lines), lines);
      const result = await (await response).json();
      assert(!result.error, JSON.stringify(result));
      // The answer comes before the page shows what was done. Until it does, a
      // sheet can already be newer than the state, and a cell chosen in it is
      // lost when the state comes.
      await page.waitForFunction(() => settled());
    }
    await command("Fixture 1 Thru 3", "Store Group 201", "clear",
      "Group 201 Reference At 80", "Store Cue 1", "clear",
      "Fixture 9", "cyan 25", "Store Cue 2", "clear",
      "Fixture 1", "At 25", "Store Cue 3", "clear",
      "Fixture 1 Thru 3");
    await page.waitForFunction(() => state.cues.length === 3);
    const filter = page.getByRole("combobox", {name:"Tracking cue filter"});
    await filter.selectOption("changes");
    await page.waitForFunction(() => document.querySelectorAll(".track .rows .line").length === 2);
    await filter.selectOption("all");
    await page.waitForFunction(() => document.querySelectorAll(".track .rows .line").length === 3);
    await page.getByRole("combobox",{name:"Tracking column kind"}).selectOption("both");
    await page.getByRole("button",{name:"G 201",exact:true}).waitFor();
    await page.getByRole("checkbox",{name:"Compact tracking"}).check();
    await page.locator(".track .head").getByRole("button",{name:"2 Thru 3",exact:true}).waitFor();
    await page.getByRole("button",{name:"Expand tracking 2 Thru 3"}).click();
    await page.locator(".track .head").getByRole("button",{name:"2",exact:true}).waitFor();
    await page.getByRole("combobox",{name:"Tracking attribute family"}).selectOption("colour");
    await page.getByRole("combobox",{name:"What is shown"}).selectOption("*");
    await page.waitForFunction(()=>[...document.querySelectorAll(".track .head button")].some(b=>b.textContent.toLowerCase().includes("cyan")));
    await page.getByRole("combobox",{name:"Tracking attribute family"}).selectOption("dimmer");
    await page.getByRole("combobox",{name:"Tracking column kind"}).selectOption("fixtures");
    await page.getByRole("combobox",{name:"Tracking attribute family"}).selectOption("all");
    await page.getByRole("combobox",{name:"What is shown"}).selectOption("dimmer");
    await page.getByRole("checkbox",{name:"Compact tracking"}).uncheck();
    const group = page.locator(".fixture-sheets").filter({has:page.getByRole("combobox",{name:"Group recipe scope"})});
    await group.getByRole("button",{name:/Group 201/}).first().waitFor();
    await page.getByRole("combobox",{name:"Fixture scope",exact:true}).selectOption("selected");
    await page.getByRole("combobox",{name:"Attribute family",exact:true}).selectOption("colour");
    await command("cyan 50", "Fixture 2", "cyan 25", "Fixture 1 Thru 3");
    const fixtures = page.locator(".fixture-sheets").filter({has:page.getByRole("combobox",{name:"Fixture scope",exact:true})});
    await fixtures.getByRole("button",{name:"1 + 3",exact:true}).waitFor();
    await fixtures.getByRole("button",{name:"Expand 1 + 3"}).click();
    await fixtures.getByRole("button",{name:"1",exact:true}).waitFor();
    await fixtures.getByRole("button",{name:"1 + 3",exact:true}).click();
    await page.waitForFunction(() => state.selection.map(String).join(",") === "1,3");
    await command("clear", "Fixture 4 6", "At 40", "Store Cue 4", "clear",
      "Fixture 5", "At 80", "Store Cue 5", "clear", "Fixture 4 Thru 6");
    await page.getByRole("checkbox",{name:"Compact tracking"}).check();
    await page.locator(".track .head").getByRole("button",{name:"4 + 6",exact:true}).waitFor();
    const cell=page.locator(".track .rows button").filter({hasText:"40%"}).first();
    await cell.waitFor();
    // Select the exact compact column in the authored cue via its accessible name.
    await page.getByRole("button",{name:/Cue 4, fixture 4 \+ 6,.*40%/i}).click();
    await page.getByRole("combobox",{name:"How far a change goes on"}).selectOption("only");
    const edit=page.locator(".track form input");
    await edit.fill("30");
    const changed=page.waitForResponse(r=>r.url().endsWith("/command")&&r.request().method()==="POST");
    await edit.press("Enter");
    // The page refuses some edits itself and then sends nothing, so note what it
    // shows now: its words are gone before the wait for an answer gives up.
    const shows=await page.evaluate(()=>{
      const form=document.querySelector(".track form"),input=form.querySelector("input");
      return JSON.stringify({said:document.getElementById("hint").textContent,hidden:form.hidden,value:input.value,edits:state.edits,selection:state.selection});
    });
    const answer=await changed.catch(error=>{throw Error(`${error.message}\nAfter Enter the page showed ${shows}`);});
    const response=await answer.json();
    assert(!response.error,JSON.stringify(response));
    const matrix=await page.evaluate(async()=>await(await fetch("sheet/track/1/list/dimmer/fixtures/0")).json());
    const row=matrix.cues.find(c=>c.number==="4");
    const values=Object.fromEntries(row.set.map(([i,v])=>[matrix.units[i].number,v]));
    assert.equal(values["4"],19661);
    assert.equal(values["6"],19661);
    assert.equal(values["5"],undefined);
    // Step 14 combined designer view, in the same no-output browser dry run.
    await command("clear", "Fixture 1 3", "cyan 30", "programmer new Position", "Fixture 2", "pan 20");
    const designer=page.locator(".fixture-sheets").filter({has:page.getByRole("listbox",{name:"Operators to follow"})});
    await designer.getByRole("cell",{name:"1 + 3",exact:true}).waitFor();
    await designer.getByRole("cell",{name:"Pan",exact:true}).waitFor();
    await designer.getByRole("combobox",{name:"Designer attribute family"}).selectOption("color");
    await page.waitForFunction(()=>![...document.querySelectorAll(".fixture-sheets")].filter(e=>e.querySelector('[aria-label="Operators to follow"]')).some(e=>[...e.querySelectorAll("td")].some(td=>td.textContent==="Pan")));
    await designer.getByRole("checkbox",{name:"Compact designer"}).uncheck();
    await designer.getByRole("cell",{name:"1",exact:true}).waitFor();
    await designer.getByRole("cell",{name:"3",exact:true}).waitFor();
    await designer.getByRole("listbox",{name:"Operators to follow"}).selectOption("Desk");
    await designer.getByRole("textbox",{name:"Programming group name"}).fill("Rehearsal");
    await designer.getByRole("button",{name:"Save group"}).click();
    assert.equal(await designer.getByRole("combobox",{name:"Programming group"}).inputValue(),"Rehearsal");
    assert.deepEqual(errors, []);
    assert.equal((await get()).sending, false);
    console.log("Step 13 browser smoke test passed.");
    await fixtureTable(browser, root, await freePort());
    console.log("Fixture table browser test passed.");
  } finally {
    if (browser) await browser.close();
    if (desk.exitCode === null) {
      desk.stdin.end("q!\n");
      const kill = setTimeout(() => desk.kill(), 3000);
      await done;
      clearTimeout(kill);
    }
    fs.rmSync(home, {recursive: true, force: true});
  }
}
main().catch(error => { console.error(error); process.exitCode = 1; });
