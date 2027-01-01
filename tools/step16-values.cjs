// Browser test of the Values part with a mixed rig, a part of
// step13-browser.cjs. The desk is strictly loopback dry-run.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { withDesk } = require("./step16-fixtures.cjs");

module.exports = async function valueStrip(browser, root, port) {
  const units = Array.from({length: 4}, (_, i) => ({fixture: `unit-${i + 1}`,
    universe: 1, address: 1 + 54 * i, channels: 54}));
  const profile = "profiles/robe-iforte-ltx-mode-1.json";
  const parts = [{type: "values", x: 0, y: 0, w: 1370, h: 122}];
  await withDesk(browser, root, port, profile, units, async ({page, command, file, home}) => {
    await command("patch 5 generic-bar-12-rgb 2.1", "patch 6 generic-dimmer 2.100");
    await page.waitForFunction(() => state.units.length === 6);
    const strip = page.locator(".values-part");
    const slider = name => strip.getByRole("slider", {name, exact: true});
    const press = name => strip.getByRole("button", {name, exact: true});
    const blocks = () => strip.locator(".strip-block").evaluateAll(all => all.map(b => b.ariaLabel));
    const figure = name => slider(name).locator("b").textContent();
    const shows = (name, text) => page.waitForFunction(([name, text]) =>
      [...document.querySelectorAll(".strip-value")].find(e => e.ariaLabel === name)?.querySelector("b").textContent === text,
    [name, text]).catch(async e => { throw Error(`${name} shows ${await figure(name)}, not ${text}`); });
    const settled = () => page.waitForFunction(() => settled());
    // What the lamps have, as the desk tells it: a value of each fixture or cell.
    const read = (family, name, rows) => page.evaluate(async ([family, name, rows]) => {
      const sheet = await (await fetch("sheet/features")).json();
      return rows.map(n => sheet.rows.find(r => r.number === n).features[family].values[name].value);
    }, [family, name, rows.map(String)]);
    const percent = v => Math.round(v * 100 / 65535);
    const degrees = level => Math.round((-270 + 540 * level / 65535) * 10) / 10;
    // The output follows a command by a frame or so.
    async function has(family, name, rows, want, as = v => v) {
      let got;
      for (let i = 0; i < 100; i++) {
        got = (await read(family, name, rows)).map(as);
        if (String(got) === String(want)) return;
        await page.waitForTimeout(50);
      }
      assert.deepEqual(got, want, `${name} of ${rows}`);
    }
    const panned = (...want) => has("position", "pan", [1, 2], want, degrees);
    const sent = [];
    page.on("request", r => { if (r.url().endsWith("/command")) sent.push(JSON.parse(r.postData())); });
    let asked = 0;
    page.on("request", r => { if (r.url().endsWith("/sheet/features")) asked++; });
    const middle = async e => {
      await e.scrollIntoViewIfNeeded();
      const b = await e.boundingBox();
      return [b.x + b.width / 2, b.y + b.height / 2];
    };
    // Sideways by this many pixels, and let go.
    async function drag(name, by, {shift = false, up = 0} = {}) {
      const [x, y] = await middle(slider(name));
      if (shift) await page.keyboard.down("Shift");
      await page.mouse.move(x, y);
      await page.mouse.down();
      await page.mouse.move(x + by, y + up, {steps: 5});
      await page.mouse.up();
      if (shift) await page.keyboard.up("Shift");
      await settled();
    }
    async function scroll(name, down, shift = false) {
      await page.mouse.move(...await middle(slider(name)));
      if (shift) await page.keyboard.down("Shift");
      // The wheel is not waited for by itself.
      await page.evaluate(() => { window.wheeled = new Promise(done => addEventListener("wheel", done, {once: true, capture: true})); });
      await page.mouse.wheel(0, down);
      await page.evaluate(() => window.wheeled);
      if (shift) await page.keyboard.up("Shift");
      await settled();
    }

    // The part is as high as it was made for.
    assert.deepEqual(await page.evaluate(() => parts.values.size), [1370, 122]);
    assert.equal(await page.locator(".part").evaluate(e => e.offsetHeight), 122);

    // Nothing selected: no values, no keys of the show, and nothing is asked.
    await command("clear", "f none");
    await strip.getByText("Select fixtures to change values.").waitFor();
    assert.equal(await strip.getByRole("slider").count(), 0);
    asked = 0;
    await page.waitForTimeout(800);
    assert.equal(asked, 0);

    // A block for each group that the selection has, and More for the rest.
    await command("f 6");
    await slider("Dimmer").waitFor();
    assert.deepEqual(await blocks(), ["Dimmer"]);
    await command("f 5");
    await slider("Cyan").waitFor();
    assert.deepEqual(await blocks(), ["Dimmer", "Colour"]);
    await command("f 1 thru 2");
    await slider("Pan").waitFor();
    assert.deepEqual(await blocks(), ["Dimmer", "Position", "Colour", "Beam", "More"]);
    const more = strip.locator(".strip-block[aria-label=More]");
    assert.equal(await more.getByRole("slider", {name: "Colour time", exact: true}).count(), 1);
    assert.equal(await strip.locator(".strip-block[aria-label=Beam]").getByRole("slider", {name: "Zoom", exact: true}).count(), 1);

    // Name, unit, line and figure. Fixtures that differ show from and to.
    await command("Fixture 1", "pan -8deg", "Fixture 2", "pan 32deg", "f 1 thru 2");
    await shows("Pan", "-8 to 32");
    assert.match(await slider("Pan").locator("strong").textContent(), /^Pan ° •$/);
    assert.equal(await slider("Pan").getAttribute("aria-valuetext"), "-8 to 32 °, By hand");
    const line = () => slider("Pan").evaluate(e => {
      const rail = e.querySelector(".value-rail").getBoundingClientRect(), fill = e.querySelector(".value-rail i").getBoundingClientRect();
      return [(fill.left - rail.left) / rail.width, fill.width / rail.width];
    });
    const near = (got, want) => assert(Math.abs(got - want) < 0.01, `${got} for ${want}`);
    near((await line())[0], 262 / 540);
    near((await line())[1], 40 / 540);

    // Dragging sideways: 2 pixels for a degree, and one undo for one drag.
    await drag("Pan", 40);
    await shows("Pan", "12 to 52");
    await panned(12, 52);
    await command("undo");
    await shows("Pan", "-8 to 32");
    await panned(-8, 32);
    // Up and down is not sideways.
    await drag("Pan", 0, {up: 30});
    await panned(-8, 32);
    // Shift goes finely.
    await drag("Pan", 40, {shift: true});
    await panned(-6, 34);
    await command("undo");
    await shows("Pan", "-8 to 32");
    // At each end all stop together, and keep what differs.
    await drag("Pan", 700);
    await panned(230, 270);
    await drag("Pan", -700);
    await drag("Pan", -700);
    await panned(-270, -230);
    await command("Fixture 1", "pan -8deg", "Fixture 2", "pan 32deg", "f 1 thru 2");
    await shows("Pan", "-8 to 32");

    // Scrolling, up for more. With Shift a browser may turn the wheel sideways.
    await scroll("Pan", -100);
    await panned(-7, 33);
    await scroll("Pan", 100);
    await panned(-8, 32);
    await scroll("Pan", -100, true);
    await panned(-7.9, 32.1);
    await slider("Pan").evaluate(e => e.dispatchEvent(new WheelEvent("wheel", {deltaX: 100, shiftKey: true, cancelable: true})));
    await settled();
    await panned(-8, 32);

    // A swipe that is mostly sideways scrolls the strip and changes nothing.
    const scrolled = () => strip.locator(".value-strip").evaluate(e => e.scrollLeft);
    await page.mouse.move(...await middle(slider("Pan")));
    assert.equal(await scrolled(), 0);
    sent.length = 0;
    for (let i = 0; i < 30; i++) {
      await page.evaluate(() => { window.wheeled = new Promise(done => addEventListener("wheel", done, {once: true, capture: true})); });
      await page.mouse.wheel(30, 3);
      await page.evaluate(() => window.wheeled);
    }
    await settled();
    assert.deepEqual(sent, []);
    await panned(-8, 32);
    await page.waitForFunction(() => document.querySelector(".value-strip").scrollLeft > 0);
    await strip.locator(".value-strip").evaluate(e => { e.scrollLeft = 0; });

    // The arrows do the same, and never run what the show has on them, nor Go.
    await command("Store Cue 1", "Store Cue 2", "c 1", "key Down g", "key Up g", "key Right g", "key Left g", "key Shift+Right g",
      "key Space g", "key Enter g");
    const cue = () => page.evaluate(async () => (await (await fetch("state")).json()).lists[0].cue);
    await slider("Pan").focus();
    for (const [key, want] of [["ArrowRight", -7], ["ArrowUp", -6], ["ArrowLeft", -7], ["ArrowDown", -8], ["Shift+ArrowRight", -7.9]]) {
      await page.keyboard.press(key);
      await settled();
      await panned(want, want + 40);
    }
    await page.keyboard.press("Space");
    await page.keyboard.press("Enter");
    // Many presses of one kind add up to what they say.
    for (let i = 0; i < 30; i++) await page.keyboard.press("ArrowRight");
    await settled();
    await shows("Pan", "22.1 to 62.1");
    // The arrows on a button, and on the part itself, are not for the show.
    for (const e of [press("Home Position"), strip]) {
      await e.focus();
      for (const key of ["ArrowRight", "ArrowDown"]) await page.keyboard.press(key);
    }
    // The focus stays in the part when the selection changes under it.
    await slider("Pan").focus();
    await command("f 1");
    await page.waitForFunction(() => document.activeElement.ariaLabel === "Pan");
    await page.keyboard.press("ArrowLeft");
    await command("f none");
    await page.waitForFunction(() => document.activeElement.className === "values-part");
    await page.keyboard.press("ArrowRight");
    await page.waitForTimeout(200);
    assert.equal(await cue(), "1");
    // A button that Tab went to is pressed by Space, and nothing else is done.
    await command("f 1 thru 2", "pan 10");
    await press("Release Dimmer").focus();
    await page.keyboard.press("Tab"); // Home of Position is some way on.
    for (let i = 0; i < 20 && await page.evaluate(() => document.activeElement.ariaLabel) !== "Home Position"; i++) await page.keyboard.press("Tab");
    await page.keyboard.press("Space");
    await shows("Pan", "0");
    await page.keyboard.press("Enter");
    await settled();
    assert.equal(await cue(), "1");
    await command("key Down off", "key Up off", "key Right off", "key Left off", "key Shift+Right off", "key Space off", "key Enter off");

    // Home and Release use `home` and `sneak`, each one undo step.
    await command("r", "clear", "f 1 thru 2", "pan 30deg", "tilt 20deg", "At 50");
    await shows("Pan", "30");
    sent.length = 0;
    await press("Release Position").click();
    await settled();
    assert.deepEqual(sent.map(s => s.lines), [["sneak only pan tilt"]]);
    await shows("Pan", "0");
    await shows("Dimmer", "50");
    await command("undo");
    await shows("Pan", "30");
    sent.length = 0;
    await press("Home Position").click();
    await settled();
    assert.deepEqual(sent.map(s => s.lines), [["home only pan tilt"]]);
    await shows("Pan", "0");
    await shows("Dimmer", "50");

    // Colour and sign as in the cue on stage, and the word for a screen reader.
    const says = (name, text) => page.waitForFunction(([name, text]) =>
      [...document.querySelectorAll(".strip-value")].find(e => e.ariaLabel === name)?.ariaValueText === text, [name, text])
      .catch(async e => { throw Error(`${name} says ${await slider(name).getAttribute("aria-valuetext")}, not ${text}; ${await page.evaluate(async () => JSON.stringify((await (await fetch("sheet/features")).json()).rows[0].features.dimmer))}`); });
    await command("clear", "f 1", "At 70", "Store Cue 3", "clear", "f 1", "At 40", "Store Cue 4", "clear", "c 4", "c 3", "f 1");
    await says("Dimmer", "70 %, Up");
    assert.equal(await slider("Dimmer").getAttribute("data-status"), "up");
    assert.equal(await slider("Dimmer").locator("small").textContent(), "↑");
    await command("c 4");
    await says("Dimmer", "40 %, Down");
    await command("r");

    // The name of the preset, if all of the selection is of one.
    const long = "Downstage centre special for the second act singer";
    await command("f 1 thru 2", "pan 25deg", "tilt 0deg", "Store Preset 2", `name preset 2 ${long}`, "clear", "f 1 thru 2", "Preset 2");
    const source = strip.locator(".strip-block[aria-label=Position] .strip-heading span");
    await page.waitForFunction(text => document.querySelector('.strip-block[aria-label=Position] span').textContent === text, `2 ${long}`);
    // Long names are all there to be read, and nothing covers another.
    const cut = () => strip.evaluate(part => {
      const out = [];
      for (const e of part.querySelectorAll(".strip-value strong, .strip-value b, .strip-heading > *")) {
        const at = e.getBoundingClientRect(), box = e.parentElement.getBoundingClientRect();
        if (e.clientWidth && (e.scrollWidth > e.clientWidth + 1 || e.scrollHeight > e.clientHeight + 1) || at.left < box.left - 1 || at.right > box.right + 1
          || at.top < box.top - 1 || at.bottom > box.bottom + 1) out.push(e.textContent);
      }
      for (const block of part.querySelectorAll(".strip-block")) {
        const all = [...block.children].slice(1).map(e => e.getBoundingClientRect());
        if (all.some((a, i) => i && a.left < all[i - 1].right - 0.5)) out.push("overlap " + block.ariaLabel);
      }
      const strip = part.querySelector(".value-strip");
      if (strip.scrollHeight > strip.clientHeight) out.push(`too high by ${strip.scrollHeight - strip.clientHeight}`);
      return out;
    });
    assert.deepEqual(await cut(), []);
    for (const rows of ["roomy", "dense"]) {
      await page.evaluate(rows => { document.documentElement.dataset.rows = rows; }, rows);
      assert.deepEqual(await cut(), [], rows);
    }
    // A name that goes moves nothing, and nor does a value that gets longer.
    const places = () => strip.locator(".strip-value").evaluateAll(all => all.map(e => Math.round(e.getBoundingClientRect().x)));
    const before = await places();
    await slider("Pan").focus();
    await page.keyboard.press("ArrowRight");
    await page.waitForFunction(() => document.querySelector('.strip-block[aria-label=Position] span').textContent === "");
    assert.deepEqual(await places(), before);
    // Not when only some of the selection are of it.
    await command("clear", "f 1 thru 2", "Preset 2", "Fixture 3", "pan 1", "f 1 thru 3");
    await page.waitForTimeout(1200); // The sheet is asked for twice a second.
    assert.equal(await source.textContent(), "");

    // A value that snaps goes one step of DMX at a time. A preset gives it no name of a slot.
    await command("clear", "f 1 thru 2", "gobo_wheel dmx 10");
    await shows("Gobo wheel", "10");
    assert.equal(await slider("Gobo wheel").locator("strong").textContent(), "Gobo wheel DMX •");
    await slider("Gobo wheel").focus();
    await page.keyboard.press("ArrowRight");
    await shows("Gobo wheel", "11");
    await page.keyboard.press("Shift+ArrowRight");
    await shows("Gobo wheel", "12");
    await scroll("Gobo wheel", -100);
    await shows("Gobo wheel", "13");
    await drag("Gobo wheel", 28);
    await shows("Gobo wheel", "16");
    await has("beam", "gobo_wheel", [1, 2], [16 * 256, 16 * 256]);

    // Cells: only those that are selected, and what differs stays.
    const cells = Array.from({length: 12}, (_, i) => `5.${i + 1}`);
    await command("clear", "f 5.2", "cyan 20", "f 5.3", "cyan 40", "f 5.2 5.3");
    await shows("Cyan", "20 to 40");
    await drag("Cyan", 20);
    await shows("Cyan", "30 to 50");
    await has("colour", "cyan", cells, [0, 30, 50, 0, 0, 0, 0, 0, 0, 0, 0, 0], percent);

    // Mixed types: a value goes to those that have it, and only to the selected.
    await command("clear", "f 1 6", "At 40", "f 5", "At 60", "f 1 5 6");
    await shows("Dimmer", "40 to 60");
    await drag("Dimmer", 10);
    await shows("Dimmer", "45 to 65");
    await has("dimmer", "dimmer", [1, 2, 5, 6], [45, 0, 65, 45], percent);

    // Another selection, made elsewhere, during a drag: nothing more is sent.
    const elsewhere = line => page.evaluate(async line => { await fetch("command", {method: "POST", body: JSON.stringify({lines: [line]})}); }, line);
    await command("clear", "f 1 thru 2", "pan 0deg");
    await shows("Pan", "0");
    let [x, y] = await middle(slider("Pan"));
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x + 10, y);
    await settled();
    await elsewhere("f 3");
    await page.waitForFunction(() => state.selection.join() === "3");
    sent.length = 0;
    await page.mouse.move(x + 60, y, {steps: 5});
    await page.mouse.up();
    await page.waitForTimeout(200);
    assert.deepEqual(sent.filter(s => s.lines.some(l => l.startsWith("pan"))), []);
    await has("position", "pan", [3], [0], degrees);

    // While one change is on its way, the next ones are added up into one, so
    // that Go has at most two to wait for. A change that waits is not sent for
    // lamps that are selected meanwhile.
    async function slowDrag(then) {
      await command("clear", "f 1 thru 2", "pan 0deg");
      await shows("Pan", "0");
      let let_go;
      const gate = new Promise(resolve => { let_go = resolve; });
      await page.route("**/command", async route => {
        if (route.request().postData().includes("pan by")) await gate;
        await route.continue();
      });
      sent.length = 0;
      [x, y] = await middle(slider("Pan"));
      await page.mouse.move(x, y);
      await page.mouse.down();
      await page.mouse.move(x + 40, y, {steps: 10});
      await page.mouse.up();
      const waits = await page.evaluate(() => waiting.length);
      await then();
      let_go();
      await settled();
      await page.unrouteAll({behavior: "wait"});
      return waits;
    }
    assert.equal(await slowDrag(async () => {}), 1);
    assert.equal(sent.length, 2);
    await panned(20, 20);
    await command("undo"); // The one drag.
    await panned(0, 0);
    await slowDrag(async () => {
      await elsewhere("f 4");
      await page.waitForFunction(() => state.selection.join() === "4");
      await page.waitForFunction(() => waiting.length === 0);
    });
    assert.equal(sent.filter(s => s.lines[0].startsWith("pan by")).length, 1);

    // A value is not moved by what the desk said before the last command was done.
    await command("clear", "f 1 thru 2", "pan 260deg");
    await shows("Pan", "260");
    await page.route("**/state?*", () => {}); // No more news.
    await page.waitForTimeout(400);
    await press("Home Position").click();
    await page.waitForFunction(() => !sending && !waiting.length);
    sent.length = 0;
    await slider("Pan").focus();
    await page.keyboard.press("ArrowRight");
    await drag_without_waiting("Pan", 20);
    await page.waitForTimeout(200);
    assert.deepEqual(sent, []);
    async function drag_without_waiting(name, by) {
      const [x, y] = await middle(slider(name));
      await page.mouse.move(x, y);
      await page.mouse.down();
      await page.mouse.move(x + by, y, {steps: 3});
      await page.mouse.up();
    }
    await page.unrouteAll({behavior: "ignoreErrors"});
    await shows("Pan", "0");

    // The desk is asked for the names at most twice a second, also during a drag.
    await command("clear", "f 1 thru 2");
    await page.waitForTimeout(600);
    asked = 0;
    const from = Date.now();
    [x, y] = await middle(slider("Tilt"));
    await page.mouse.move(x, y);
    await page.mouse.down();
    for (let i = 1; i <= 20; i++) {
      await page.mouse.move(x + 2 * i, y);
      await page.waitForTimeout(100);
    }
    await page.mouse.up();
    const took = Date.now() - from;
    assert(asked <= took / 500 + 2, `asked ${asked} times in ${took} ms`);

    // Another show ends a drag.
    await command("save");
    const other = path.join(home, "other.json");
    fs.copyFileSync(file, other);
    [x, y] = await middle(slider("Pan"));
    await page.mouse.move(x, y);
    await page.mouse.down();
    const opened = await page.evaluate(() => state.opened);
    await elsewhere(`open! ${other}`);
    await page.waitForFunction(was => state.opened !== was, opened);
    sent.length = 0;
    await page.mouse.move(x + 40, y, {steps: 4});
    await page.mouse.up();
    await page.waitForTimeout(200);
    assert.deepEqual(sent.filter(s => s.lines.some(l => l.startsWith("pan"))), []);

    if (process.env.LUMORA_SCREENSHOTS) {
      await command("clear", "f 1 thru 2", "At 60", "Fixture 1", "pan -8deg", "Fixture 2", "pan 32deg", "f 1 thru 2", "tilt 20deg");
      await page.setViewportSize({width: 1440, height: 900});
      await shows("Pan", "-8 to 32");
      await says("Cyan", "0 %, Unchanged");
      await strip.locator(".value-strip").evaluate(e => { e.scrollLeft = 0; });
      await page.locator(".part").screenshot({path: path.join(process.env.LUMORA_SCREENSHOTS, "values.png")});
      await page.screenshot({path: path.join(process.env.LUMORA_SCREENSHOTS, "page.png")});
    }
  }, parts);
  console.log("Values part browser test passed.");
};
