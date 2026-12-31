// Browser test of the Fixtures part with 200 fixtures, a part of
// step13-browser.cjs. The desk is strictly loopback dry-run.
const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");

module.exports = async function fixtureTable(browser, root, port) {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), "lumora-fixtures-"));
  const rig = path.join(home, "rig");
  fs.mkdirSync(rig);
  const units = Array.from({length: 200}, (_, i) => ({fixture: `unit-${i + 1}`,
    universe: 1 + Math.floor(i / 9), address: 1 + 54 * (i % 9), channels: 54}));
  fs.writeFileSync(path.join(rig, "patch.json"), JSON.stringify(units));
  fs.writeFileSync(path.join(rig, "fixtures.json"), JSON.stringify(Object.fromEntries(units.map((u, i) => [u.fixture, i + 1]))));
  const file = path.join(home, "show.json");
  fs.writeFileSync(file, JSON.stringify({cues: [], groups: {}, presets: {},
    pages: [{id: "test", name: "Fixtures", parts: [{type: "fixtures", x: 0, y: 0, w: 1500, h: 700}]}]}));
  const bin = process.env.LUMORA_PLAY || path.join(root, "target", "debug", process.platform === "win32" ? "lumora-play.exe" : "lumora-play");
  const desk = spawn(bin, ["--rig", rig, "--profile", "profiles/robe-iforte-ltx-mode-1.json",
    "--cues", file, "--ui", String(port), "--fade", "0"], {
    cwd: root, env: {...process.env, LUMORA_HOME: home}, stdio: ["pipe", "inherit", "inherit"]
  });
  const done = new Promise((resolve, reject) => {
    desk.on("error", reject);
    desk.on("exit", resolve);
  });
  const base = `http://127.0.0.1:${port}`;
  let page;
  try {
    let ready = false;
    for (let i = 0; i < 80; i++) {
      if (desk.exitCode !== null) throw Error("desk stopped before serving");
      try { if ((await fetch(base + "/state")).ok) { ready = true; break; } } catch {}
      await new Promise(resolve => setTimeout(resolve, 100));
    }
    assert(ready, "desk did not start");
    page = await browser.newPage({viewport: {width: 1600, height: 900}});
    const errors = [];
    page.on("pageerror", error => errors.push(String(error)));
    await page.goto(base);
    await page.waitForFunction(() => state?.units?.length === 200);
    assert.equal(await page.evaluate(() => state.sending), false);
    async function command(...lines) {
      const response = page.waitForResponse(r => r.url().endsWith("/command") && r.request().method() === "POST");
      await page.evaluate(lines => run(...lines), lines);
      const result = await (await response).json();
      assert(!result.error, JSON.stringify(result));
      await page.waitForFunction(() => settled());
    }
    const singers = [1, 2, 3, 4, 5, 6, 25, 26, 27, 28, 29, 30];
    await command("Fixture 1 Thru 6 25 Thru 30", "group Singers", "At 80",
      ...singers.flatMap((n, i) => [`Fixture ${n}`, `pan ${40 + i}`, "tilt 60"]),
      "Fixture 1 Thru 6 25 Thru 30", "Store Preset 2", "name preset 2 Singer",
      "Store Cue 1", "clear", "Fixture 1 Thru 6 25 Thru 30", "Preset 2", "At 80", "Store Cue 2", "clear", "g", "g");

    const table = page.locator(".features-table");
    const lines = table.locator("tbody tr");
    const names = () => table.locator("tbody .feature-select").allTextContents();
    const tool = name => table.getByRole("button", {name: new RegExp(`^${name}( \\d+)?$`)});
    const row = name => table.getByRole("button", {name: `Select ${name}`, exact: true});
    const rowsAre = async (...want) => {
      await page.waitForFunction(want => JSON.stringify([...document.querySelectorAll(".features-table tbody .feature-select")]
        .map(b => b.textContent)) === JSON.stringify(want), want);
    };
    // The selection of the desk, as the desk itself tells it.
    async function selects(numbers) {
      const want = numbers.join();
      await page.waitForFunction(async want =>
        (await (await fetch("state")).json()).selection.join() === want, want);
      await page.waitForFunction(want => settled() && state.selection.join() === want, want);
    }

    // Grouping: what shows the same is one row, with the name of a whole group.
    await rowsAre("1–6, 25–30 Singers", "7–24, 31–200");
    const position = lines.first().locator("td").nth(2);
    assert.equal(await position.locator("strong").textContent(), "2 Singer");
    assert.match(await position.textContent(), /-?[\d.]+° to -?[\d.]+° \/ = -?[\d.]+°|-?[\d.]+° to -?[\d.]+° \/ -?[\d.]+°/);
    assert.equal(await lines.first().locator("td i").count(), 1);
    assert.equal(await lines.first().evaluate(e => getComputedStyle(e).height), "23px"); // 19 to 24

    // Opening.
    await table.getByRole("button", {name: "Expand 1–6, 25–30"}).click();
    await rowsAre("1–6, 25–30 Singers", ...singers.map(String), "7–24, 31–200");
    await table.getByRole("button", {name: "Collapse 1–6, 25–30"}).click();
    await rowsAre("1–6, 25–30 Singers", "7–24, 31–200");

    // Each way to select.
    const others = units.map((_, i) => i + 1).filter(n => !singers.includes(n));
    await row("1–6, 25–30 Singers").click();
    await selects(singers);
    assert.equal(await row("1–6, 25–30 Singers").getAttribute("aria-pressed"), "true");
    await row("7–24, 31–200").click({modifiers: ["Control"]});
    await selects([...singers, ...others]);
    await tool("Selected").click();
    await rowsAre("1–6, 25–30 Singers", "7–24, 31–200");
    await tool("All").click();
    await tool("Group equal").click();
    await page.waitForFunction(() => document.querySelectorAll(".features-table tbody tr").length === 200);
    const at = n => lines.nth(n - 1).locator(".feature-select");
    await at(2).click();
    await selects([2]);
    await at(4).click({modifiers: ["Control"]});
    await selects([2, 4]);
    await at(6).click({modifiers: ["Meta"]});
    await selects([2, 4, 6]);
    await at(3).click();
    await at(7).click({modifiers: ["Shift"]});
    await selects([3, 4, 5, 6, 7]);
    // Dragging.
    const middle = async n => {
      const box = await at(n).boundingBox();
      return [box.x + box.width / 2, box.y + box.height / 2];
    };
    await page.mouse.move(...await middle(8));
    await page.mouse.down();
    await page.mouse.move(...await middle(11), {steps: 5});
    await page.mouse.up();
    await selects([8, 9, 10, 11]);
    // Ctrl and a click on a Mac asks for a menu, and nothing comes up.
    await page.keyboard.down("Control");
    await page.mouse.move(...await middle(13));
    await page.mouse.down();
    assert.equal(await at(13).evaluate(e => e.dispatchEvent(new MouseEvent("contextmenu", {bubbles: true, cancelable: true, ctrlKey: true}))), false);
    await selects([8, 9, 10, 11, 13]);
    await page.mouse.up();
    await page.keyboard.up("Control");
    // The arrows.
    await at(5).click();
    await selects([5]);
    await page.keyboard.press("ArrowDown");
    await selects([6]);
    await page.keyboard.press("ArrowUp");
    await selects([5]);
    await page.keyboard.press("Shift+ArrowDown");
    await page.keyboard.press("Shift+ArrowDown");
    await selects([5, 6, 7]);
    await at(10).click();
    await selects([10]);
    await page.keyboard.press("Meta+ArrowDown");
    await selects([10, 11]);

    // On, and a selection that was made elsewhere.
    await command("clear", "Fixture 3");
    await page.waitForFunction(() => document.querySelector(".features-table tbody tr:nth-child(3) .feature-select").ariaPressed === "true");
    await tool("Group equal").click();
    await tool("On").click();
    await rowsAre("1–6, 25–30 Singers");
    await tool("All").click();

    // A value that went down is not a dimmer unless it is one.
    await command("clear", "Fixture 7", "pan 70", "At 50", "Store Cue 3", "clear",
      "Fixture 7", "pan 20", "At 20", "Store Cue 4", "clear", "c 3", "c 4");
    await page.waitForFunction(() => document.querySelector('.features-table [aria-label$=", Dimmer down"]')
      && document.querySelector('.features-table [aria-label$=", Down"]'));

    // Values has a column for each value.
    await tool("Values").click();
    await table.getByRole("columnheader", {name: "Pan", exact: true}).waitFor();
    await table.getByRole("columnheader", {name: "Tilt", exact: true}).waitFor();

    // 200 fixtures, each in a row of its own, with layout.
    const drawn = name => page.evaluate(name => {
      const button = [...document.querySelectorAll(".feature-tools button")].find(b => b.textContent === name);
      const from = performance.now();
      button.click();
      document.querySelector(".features-table table").getBoundingClientRect();
      return [performance.now() - from, document.querySelectorAll(".features-table tbody tr").length];
    }, name);
    // The middle of three, each from a table that was drawn as groups.
    async function ungrouped() {
      const times = [];
      for (let i = 0; i < 3; i++) {
        const [time, count] = await drawn("Group equal");
        assert.equal(count, 200);
        times.push(time);
        await drawn("Group equal");
      }
      return times.sort((a, b) => a - b)[1];
    }
    await tool("Presets").click();
    const presets = await ungrouped();
    await tool("Values").click();
    const each = await ungrouped();
    console.log(`200 fixtures drawn in ${presets.toFixed(1)} ms with presets and ${each.toFixed(1)} ms with values.`);
    assert(presets < 50, `presets took ${presets} ms`);
    assert(each < 50, `values took ${each} ms`);
    assert.deepEqual(errors, []);
  } finally {
    if (page) await page.close();
    if (desk.exitCode === null) {
      desk.stdin.end("q!\n");
      const kill = setTimeout(() => desk.kill(), 3000);
      await done;
      clearTimeout(kill);
    }
    fs.rmSync(home, {recursive: true, force: true});
  }
};
