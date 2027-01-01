// Browser test of the Fixtures part with 200 fixtures, a part of
// step13-browser.cjs. The desk is strictly loopback dry-run.
const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");

// Until the desk itself tells that this is selected. A predicate of
// waitForFunction must not be async: its promise is taken as true at once.
async function deskSelects(page, want) {
  let got;
  for (let i = 0; i < 100; i++) {
    got = await page.evaluate(async () => (await (await fetch("state")).json()).selection.join());
    if (got === want) return;
    await page.waitForTimeout(100);
  }
  assert.equal(got, want, "the selection of the desk");
}

// What can be seen of the label of a row: the numbers cut to what fits, and all
// of the name of the group, both inside the first cell.
async function labelSeen(button, name) {
  const seen = await button.evaluate(b => {
    const cell = b.closest("td").getBoundingClientRect();
    const of = e => {
      if (!e) return null;
      const at = e.getBoundingClientRect();
      const top = document.elementFromPoint(at.x + at.width / 2, at.y + at.height / 2);
      return {wide: e.clientWidth, needs: e.scrollWidth, inside: at.left >= cell.left - 1 && at.right <= cell.right + 1,
        onTop: top === e, dots: getComputedStyle(e).textOverflow, words: e.textContent};
    };
    return {button: of(b).inside, numbers: of(b.querySelector(".feature-numbers")),
      name: of(b.querySelector(".feature-name")), title: b.title};
  });
  const said = JSON.stringify(seen);
  assert(seen.button, said);
  const {numbers} = seen;
  assert(numbers.inside && numbers.onTop && numbers.wide > 100 && numbers.needs > numbers.wide && numbers.dots === "ellipsis", said);
  if (name) assert(seen.name?.words === name && seen.name.inside && seen.name.onTop && seen.name.needs <= seen.name.wide, said);
  assert.equal(seen.title, name ? `${numbers.words} ${name}` : numbers.words);
}

// A dry-run desk with these fixtures, and a page with the part, for `body`.
async function withDesk(browser, root, port, profile, units, body,
  parts = [{type: "fixtures", x: 0, y: 0, w: 1500, h: 700}]) {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), "lumora-fixtures-"));
  const rig = path.join(home, "rig");
  fs.mkdirSync(rig);
  fs.writeFileSync(path.join(rig, "patch.json"), JSON.stringify(units));
  fs.writeFileSync(path.join(rig, "fixtures.json"), JSON.stringify(Object.fromEntries(units.map((u, i) => [u.fixture, i + 1]))));
  const file = path.join(home, "show.json");
  fs.writeFileSync(file, JSON.stringify({cues: [], groups: {}, presets: {},
    pages: [{id: "test", name: "Test", parts}]}));
  const bin = process.env.LUMORA_PLAY || path.join(root, "target", "debug", process.platform === "win32" ? "lumora-play.exe" : "lumora-play");
  const desk = spawn(bin, ["--rig", rig, "--profile", profile,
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
    await page.waitForFunction(count => state?.units?.length === count, units.length);
    assert.equal(await page.evaluate(() => state.sending), false);
    async function command(...lines) {
      const response = page.waitForResponse(r => r.url().endsWith("/command") && r.request().method() === "POST");
      await page.evaluate(lines => run(...lines), lines);
      const result = await (await response).json();
      assert(!result.error, JSON.stringify(result));
      await page.waitForFunction(() => settled());
    }
    await body({page, command, file, home});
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
}

module.exports = async function fixtureTable(browser, root, port) {
  const units = Array.from({length: 200}, (_, i) => ({fixture: `unit-${i + 1}`,
    universe: 1 + Math.floor(i / 9), address: 1 + 54 * (i % 9), channels: 54}));
  await withDesk(browser, root, port, "profiles/robe-iforte-ltx-mode-1.json", units, async ({page, command, file, home}) => {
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
      await deskSelects(page, want);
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
    // Selected shows only what is.
    assert.equal(await tool("Selected").textContent(), "Selected 12");
    await tool("Selected").click();
    await rowsAre("1–6, 25–30 Singers");
    await tool("All").click();
    await rowsAre("1–6, 25–30 Singers", "7–24, 31–200");
    await row("7–24, 31–200").click({modifiers: ["Control"]});
    await selects([...singers, ...others]);
    await tool("Selected").click();
    await rowsAre("1–6, 25–30 Singers", "7–24, 31–200");
    await tool("All").click();
    // An edit of the show leaves a row open, and a drag goes on over it.
    const rowCount = () => page.evaluate(() => Number(document.querySelector(".features-table table").ariaRowCount) - 1);
    const sheet = () => page.waitForResponse(r => r.url().endsWith("/sheet/features"));
    const middle = async name => {
      const box = await name.boundingBox();
      return [box.x + box.width / 2, box.y + box.height / 2];
    };
    await table.getByRole("button", {name: "Expand 7–24, 31–200"}).click();
    assert.equal(await rowCount(), 2 + 188);
    assert((await lines.count()) < 80, "rows out of sight are drawn");
    await page.mouse.move(...await middle(row("1–6, 25–30 Singers")));
    await page.mouse.down();
    await page.mouse.move(...await middle(row("8")), {steps: 3});
    let asked = sheet();
    await command("name cue 1 Opening");
    await asked;
    await (await sheet()).finished();
    await page.mouse.up();
    await selects([...singers, 7, 8]);
    assert.equal(await rowCount(), 2 + 188);
    // A range into an open group ends where it was let go.
    await row("1–6, 25–30 Singers").click();
    await selects(singers);
    await row("9").click({modifiers: ["Shift"]});
    await selects([...singers, 7, 8, 9]);
    await row("8").click();
    await selects([8]);
    await row("1–6, 25–30 Singers").click({modifiers: ["Shift"]});
    await selects([...singers, 7, 8]);
    await table.getByRole("button", {name: "Collapse 7–24, 31–200"}).click();

    await tool("Group equal").click();
    await page.waitForFunction(() => document.querySelector(".features-table table").ariaRowCount === "201");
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
    await page.mouse.move(...await middle(at(8)));
    await page.mouse.down();
    await page.mouse.move(...await middle(at(11)), {steps: 5});
    await page.mouse.up();
    await selects([8, 9, 10, 11]);
    // Ctrl and a click on a Mac asks for a menu, and nothing comes up.
    await page.keyboard.down("Control");
    await page.mouse.move(...await middle(at(13)));
    await page.mouse.down();
    assert.equal(await at(13).evaluate(e => e.dispatchEvent(new MouseEvent("contextmenu", {bubbles: true, cancelable: true, ctrlKey: true}))), false);
    await selects([8, 9, 10, 11, 13]);
    await page.mouse.up();
    await page.keyboard.up("Control");
    // The arrows, which never run what the show has on them, such as Go.
    await command("c 1", "key Down g", "key Up g", "key Right g", "key Left g");
    const cue = () => page.evaluate(() => state.lists[0].cue);
    assert.equal(await cue(), "1");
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
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("ArrowLeft");
    // Also when the row with the focus is scrolled out of sight.
    await at(3).click();
    await selects([3]);
    // Once the desk says nothing new, only the scrolling itself draws rows.
    for (let i = 0; i < 2; i++) await (await page.waitForResponse(r => r.url().endsWith("/sheet/features"))).finished();
    await page.locator(".feature-scroll").evaluate(e => { e.scrollTop = e.scrollHeight; });
    await row("200").waitFor();
    assert.equal(await page.evaluate(() => document.activeElement.className), "feature-scroll");
    await page.keyboard.press("ArrowDown");
    await selects([4]);
    await row("4").and(page.locator(":focus")).waitFor();
    assert.equal(await cue(), "1");
    await command("key Down off", "key Up off", "key Right off", "key Left off", "c 2");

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
      return [performance.now() - from, Number(document.querySelector(".features-table table").ariaRowCount) - 1];
    }, name);
    // The fastest of seven, each from a table that was drawn as groups. A busy
    // machine only adds time, so the fastest says most about the page itself.
    async function ungrouped() {
      const times = [];
      for (let i = 0; i < 7; i++) {
        const [time, count] = await drawn("Group equal");
        assert.equal(count, 200);
        times.push(time);
        await drawn("Group equal");
      }
      return Math.min(...times);
    }
    await tool("Presets").click();
    const presets = await ungrouped();
    await tool("Values").click();
    const each = await ungrouped();
    console.log(`200 fixtures drawn in ${presets.toFixed(1)} ms with presets and ${each.toFixed(1)} ms with values.`);
    assert(presets < 50, `presets took ${presets} ms`);
    assert(each < 50, `values took ${each} ms`);

    // 200 fixtures that all differ, in Values, while they fade.
    const each200 = value => units.flatMap((_, i) => [`Fixture ${i + 1}`, `pan ${value(i) / 4}`, `At ${value(i) / 2}`]);
    await command("clear", ...each200(i => i + 1), "Store Cue 10", "clear",
      ...each200(i => 200 - i), "Store Cue 11", "clear", "time 10 0", "time 11 8", "c 10");
    await page.waitForFunction(() => document.querySelector(".features-table table").ariaRowCount === "201");
    const dimmer = () => lines.first().locator("td").nth(1).textContent();
    const before = await dimmer();
    await page.evaluate(() => {
      window.blocked = [];
      new PerformanceObserver(list => blocked.push(...list.getEntries().map(e => e.duration)))
        .observe({entryTypes: ["longtask"]});
    });
    await command("c 11");
    await page.waitForTimeout(5000);
    const blocked = await page.evaluate(() => blocked);
    assert.notEqual(await dimmer(), before);
    assert.equal(await rowCount(), 200);
    console.log(`During a fade the page was blocked for 50 ms or more ${blocked.length} times.`);
    // One or two can be the machine. With all rows drawn there are more than ten.
    assert(blocked.length <= 2, `blocked for ${blocked.map(Math.round)} ms`);
    // The fastest of nine of each, for the same reason.
    const changes = {Presets: [], Values: []};
    for (let i = 0; i < 9; i++)
      for (const name of ["Presets", "Values"]) changes[name].push((await drawn(name))[0]);
    for (const [name, times] of Object.entries(changes)) {
      console.log(`${name} with fixtures that differ: ${times.map(Math.round).join(", ")} ms.`);
      const time = Math.min(...times);
      assert(time < 50, `${name} with fixtures that differ took ${time} ms`);
    }

    // The rows in view are those of the place that is scrolled to, at any size.
    await tool("Presets").click();
    const viewport = page.locator(".feature-scroll");
    const inView = name => row(name).evaluate(e => {
      const all = e.closest(".feature-scroll").getBoundingClientRect();
      const head = e.closest("table").tHead.getBoundingClientRect();
      const at = e.getBoundingClientRect();
      return at.top >= head.bottom - 1 && at.bottom <= all.bottom + 1;
    });
    await command("c 1");
    await tool("Group equal").click();
    await viewport.evaluate(e => { e.scrollTop = 0; });
    await row("1").click();
    await selects([1]);
    for (let n = 2; n <= 40; n++) {
      await page.keyboard.press("ArrowDown");
      await row(String(n)).and(page.locator(":focus")).waitFor();
    }
    await selects([40]);
    assert(await inView("40"), "the arrows left the view");
    assert.equal(await row("40").locator("xpath=ancestor::tr").getAttribute("aria-rowindex"), "41");
    // The heading and the numbers stay, and the columns line up.
    await viewport.evaluate(e => { e.scrollLeft = 300; });
    const places = await viewport.evaluate(e => {
      const x = c => c.getBoundingClientRect().x;
      const head = [...e.querySelector("thead tr").children], first = [...e.querySelector("tbody tr").children];
      const at = e.getBoundingClientRect();
      return {head: e.querySelector("thead").getBoundingClientRect().y - at.y, name: x(first[0]) - at.x,
        apart: head.slice(1).map((c, i) => Math.abs(x(c) - x(first[i + 1])))};
    });
    assert(Math.abs(places.head) < 2 && Math.abs(places.name) < 2, JSON.stringify(places));
    assert(places.apart.every(d => d < 1), JSON.stringify(places));
    const drawnRows = await lines.count();
    await viewport.evaluate(e => { e.scrollLeft = 0; e.style.flex = "none"; e.style.height = "1400px"; });
    await page.waitForFunction(n => document.querySelectorAll(".features-table tbody tr").length > n + 20, drawnRows);
    await viewport.evaluate(e => { e.style.flex = e.style.height = ""; e.scrollTop = 0; });
    // Enter on a row selects it, the right button does not.
    await row("3").focus();
    await page.keyboard.press("Enter");
    await selects([3]);
    await row("5").click({button: "right"});
    await selects([3]);
    await tool("Group equal").click();

    // A row that goes takes no focus out of the table with it.
    await command("clear", "c 2");
    await rowsAre("1–6, 25–30 Singers", "7–24, 31–200");
    await row("7–24, 31–200").click();
    await selects(others);
    await command("Fixture 7", "At 30");
    await rowsAre("1–6, 25–30 Singers", "7", "8–24, 31–200");
    assert.equal(await page.evaluate(() => document.activeElement.className), "feature-scroll");

    // A drag holds the table still, though rows would move under the pointer.
    await command("clear");
    await rowsAre("1–6, 25–30 Singers", "7–24, 31–200");
    await page.mouse.move(...await middle(row("7–24, 31–200")));
    await page.mouse.down();
    await command("Fixture 1", "At 30");
    for (let i = 0; i < 2; i++) await (await sheet()).finished();
    assert.deepEqual(await names(), ["1–6, 25–30 Singers", "7–24, 31–200"]);
    await page.mouse.up();
    await selects(others);
    await rowsAre("1", "2–6, 25–30", "7–24, 31–200");
    // A drag that the browser takes away selects nothing new and lets the table go on.
    const [x, y] = await middle(row("2–6, 25–30"));
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x + 1, y); // Now the table has the pointer.
    await page.locator(".features-table tbody").evaluate(e => e.releasePointerCapture(1));
    await page.mouse.move(x + 2, y); // The loss is told before the next move.
    await command("clear");
    await rowsAre("1–6, 25–30 Singers", "7–24, 31–200");
    await page.mouse.up();
    await selects(others);

    // Part of a row that is selected, and a value by hand.
    await command("Fixture 3");
    const singersRow = lines.first();
    await page.waitForFunction(() => document.querySelector(".features-table .feature-select").ariaPressed === "mixed");
    assert.equal(await singersRow.getAttribute("class"), "feature-some");
    // A row that is part selected has an edge, and one that is selected is filled.
    const look = (r, what) => r.locator("td").first().evaluate((e, what) => getComputedStyle(e)[what], what);
    assert.equal(await look(singersRow, "borderLeftWidth"), "4px");
    await command("f 7 thru 24 31 thru 200");
    await page.waitForFunction(() => document.querySelector(".features-table tbody tr:nth-child(2)").classList.contains("feature-all"));
    assert.notEqual(await look(lines.nth(1), "backgroundColor"), await look(singersRow, "backgroundColor"));
    await command("Fixture 3");
    await command("Preset 2", "At 90");
    await rowsAre("1–2, 4–6, 25–30", "3", "7–24, 31–200");
    const hand = lines.nth(1);
    assert.equal(await hand.locator('[aria-label="90%, By hand"]').count(), 1);
    assert.equal(await hand.locator("strong").getAttribute("class"), "feature-hand");
    await tool("Values").click();
    await lines.first().locator('td[title$=" from 2 Singer"]').first().waitFor();
    assert.equal(await lines.first().locator("td i").count(), 1);
    await tool("Presets").click();

    // A row that was open and is gone is closed when it comes back.
    await command("clear", "f none");
    await table.getByRole("button", {name: "Expand 1–6, 25–30"}).click();
    await selects([]);
    assert.equal(await rowCount(), 2 + singers.length);
    await command("Fixture 1", "At 30");
    await rowsAre("1", "2–6, 25–30", "7–24, 31–200");
    await command("clear");
    await rowsAre("1–6, 25–30 Singers", "7–24, 31–200");

    // What went up, and what only an effect changed, as the desk would say.
    await command("c 4", "c 3");
    await page.waitForFunction(() => document.querySelector('.features-table [aria-label="50%, Up"].feature-up, .features-table .feature-up [aria-label="50%, Up"], .features-table span.feature-up[aria-label="50%, Up"]'));
    await page.route("**/sheet/features", async route => {
      const response = await route.fetch();
      const json = await response.json();
      for (const r of json.rows) Object.assign(r.features.dimmer.values.dimmer, {status: "unchanged", changed: true});
      await route.fulfill({response, json});
    });
    await page.locator('.features-table [aria-label$=", Unchanged level, changed by the cue"]').first().waitFor();
    await page.unrouteAll({behavior: "wait"});
    await page.waitForFunction(() => !document.querySelector('.features-table [aria-label$="changed by the cue"]'));

    // Another unit is shown at once, though the desk says the same, and an empty view says so.
    await page.evaluate(() => { showing = "dmx"; });
    await page.waitForFunction(() => document.querySelector(".features-table tbody td:nth-child(2)").textContent.includes("dmx"));
    await page.evaluate(() => { showing = "real"; });
    await command("clear", "r");
    await rowsAre("1–200");
    await tool("On").click();
    await table.getByText("No matching fixtures").waitFor();
    await tool("All").click();

    // Another show closes the rows and drops a drag, also with the same rows.
    await table.getByRole("button", {name: "Expand 1–200"}).click();
    assert.equal(await rowCount(), 201);
    await command("save");
    const other = path.join(home, "other.json");
    fs.copyFileSync(file, other);
    await page.mouse.move(...await middle(row("2")));
    await page.mouse.down();
    const opened = await page.evaluate(() => state.opened);
    await command(`open! ${other}`);
    await page.waitForFunction(was => state.opened !== was, opened);
    await rowsAre("1–200");
    await page.mouse.up();
    await (await sheet()).finished();
    await selects([]);
  });

  // A long label shows the numbers that fit and always the name of the group.
  const forty = units.slice(0, 40);
  await withDesk(browser, root, port, "profiles/robe-iforte-ltx-mode-1.json", forty, async ({page, command}) => {
    const odd = forty.map((_, i) => i + 1).filter(n => n % 2).join(" ");
    await command(`Fixture ${odd}`, "group Odd side", "At 80", "f none");
    const rows = page.locator(".features-table .feature-select");
    await page.waitForFunction(() => document.querySelector(".features-table .feature-name"));
    await labelSeen(rows.first(), "Odd side");
    await labelSeen(rows.nth(1), null);
    // Also when it is selected, which fills the cell.
    await rows.first().click();
    await deskSelects(page, odd.replaceAll(" ", ","));
    await labelSeen(rows.first(), "Odd side");
    // A busy desk after another selection leaves the table and what is open.
    await page.locator(".features-table .feature-expand").first().click();
    const count = () => page.evaluate(() => document.querySelector(".features-table table").ariaRowCount);
    assert.equal(await count(), "23"); // The heading, two rows and twenty fixtures.
    let busy = 0;
    await page.route("**/sheet/features", route => { busy++; return route.fulfill({json: {error: "Lumora is busy"}}); });
    await command("f 2");
    for (let i = 0; i < 100 && busy < 2; i++) await page.waitForTimeout(50);
    assert(busy >= 2);
    assert.equal(await count(), "23");
    await page.unrouteAll({behavior: "wait"});
  });

  // A long group name still leaves room for the numbers, and the name is seen.
  await withDesk(browser, root, port, "profiles/robe-iforte-ltx-mode-1.json", forty, async ({page, command}) => {
    const odd = forty.map((_, i) => i + 1).filter(n => n % 2).join(" ");
    const long = "Front truss wash, stage left and right, odd side only";
    await command(`Fixture ${odd}`, `group ${long}`, "At 80", "f none");
    const row = page.locator(".features-table .feature-select").first();
    await page.waitForFunction(() => document.querySelector(".features-table .feature-name"));
    const seen = await row.evaluate(b => {
      const cell = b.closest("td").getBoundingClientRect();
      const of = e => {
        if (!e) return null;
        const at = e.getBoundingClientRect();
        const top = document.elementFromPoint(at.x + at.width / 2, at.y + at.height / 2);
        return {wide: e.clientWidth, needs: e.scrollWidth, inside: at.left >= cell.left - 1 && at.right <= cell.right + 1,
          onTop: top === e, words: e.textContent};
      };
      return {numbers: of(b.querySelector(".feature-numbers")), name: of(b.querySelector(".feature-name"))};
    });
    const said = JSON.stringify(seen);
    assert(seen.numbers && seen.numbers.inside && seen.numbers.onTop && seen.numbers.wide > 20, said);
    // The name may be cut with dots, but it is on screen, inside the cell, and wide enough to read.
    assert(seen.name && seen.name.words === long && seen.name.inside && seen.name.onTop && seen.name.wide > 100, said);
  });

  // Cells are dark with their fixture, and are selected by their numbers.
  const bar = [{fixture: "bar", universe: 1, address: 1, channels: 36}];
  await withDesk(browser, root, port, "profiles/generic-bar-12-rgb.json", bar, async ({page, command}) => {
    const table = page.locator(".features-table");
    const on = count => table.getByRole("button", {name: `On ${count}`, exact: true}).waitFor();
    await table.locator("tbody tr").first().waitFor();
    await on(0); // The cells are at full, and their fixture is at 0.
    await command("Fixture 1", "At 50");
    await on(13);
    // Many cells in one row: as many numbers as fit, and never nothing.
    const cells = table.getByRole("button", {name: `Select ${Array.from({length: 12}, (_, i) => `1.${i + 1}`).join(", ")}`, exact: true});
    await cells.waitFor();
    await labelSeen(cells, null);
    await command("Fixture 1.2", "At 0");
    await on(12);
    await table.getByRole("button", {name: "Group equal"}).click();
    // 1.10 is another cell than 1.1.
    for (const cell of ["1.2", "1.10"]) {
      await table.getByRole("button", {name: `Select ${cell}`, exact: true}).click();
      await deskSelects(page, cell);
    }
  });
};

module.exports.withDesk = withDesk;
