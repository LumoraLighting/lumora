// Optional browser smoke test. Run with Node and Playwright installed after
// cargo build --locked -p lumora-desk. The desk is strictly loopback dry-run.
const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const net = require("node:net");
const { chromium } = require("playwright");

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
    const group = page.locator(".fixture-sheets").filter({has:page.getByRole("combobox",{name:"Group recipe scope"})});
    await group.getByRole("button",{name:/Group 201/}).first().waitFor();
    await page.getByRole("combobox",{name:"Fixture scope"}).selectOption("selected");
    await page.getByRole("combobox",{name:"Attribute family"}).selectOption("colour");
    await command("cyan 50", "Fixture 2", "cyan 25", "Fixture 1 Thru 3");
    const fixtures = page.locator(".fixture-sheets").filter({has:page.getByRole("combobox",{name:"Fixture scope"})});
    await fixtures.getByRole("button",{name:"1 + 3",exact:true}).waitFor();
    await fixtures.getByRole("button",{name:"Expand 1 + 3"}).click();
    await fixtures.getByRole("button",{name:"1",exact:true}).waitFor();
    await fixtures.getByRole("button",{name:"1 + 3",exact:true}).click();
    await page.waitForFunction(() => state.selection.map(String).join(",") === "1,3");
    assert.deepEqual(errors, []);
    assert.equal((await get()).sending, false);
    console.log("Step 13 browser smoke test passed.");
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
