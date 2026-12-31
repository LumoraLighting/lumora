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

// The words of a document that cannot be read on what is behind them, and, in a
// part of the canvas or of a plugin, those that are not 13 px. What is large on
// purpose keeps its size. With `force`, all that can be selected, pressed or on
// is made so first, in the same turn, so that nothing is drawn in between.
function unreadable(force) {
  if (force) {
    const all = selector => document.querySelectorAll(selector);
    all(window === parent ? ".part button" : "button").forEach(e => e.setAttribute("aria-pressed", "true"));
    all(".find li").forEach(e => e.setAttribute("aria-selected", "true"));
    all(".calendar-pick, .timecode-tracks button, .timeline-rows button, .setlist-songs button, #pages button")
      .forEach(e => e.setAttribute("aria-current", "true"));
    all(".editor .chart .line:not(.head)").forEach(e => e.classList.add("picked"));
    all(".cues button, .object, .playback button, .beat button, .finish, .program-lamp, .speed .light")
      .forEach(e => e.classList.add("on"));
    all(".sheet .rows button:not(.cue)").forEach(e => e.classList.add(...force === "held" ? ["set", "reached"] : ["on"]));
    all(".lists li").forEach(e => e.classList.add("live"));
    if (force === "live" || force === "down") all(".act").forEach(e => e.classList.add(force));
    if (force === "live") all(".cues button").forEach(e => e.classList.add("now", "next"));
    if (force === "held") all(".unit, .bar .cell, .fader").forEach(e => e.classList.add("held"));
  }
  const colour = s => { const [r, g, b, a = 1] = s.match(/[\d.]+/g).map(Number); return [r, g, b, a]; };
  const premultiplied = ([r, g, b, a]) => [r * a, g * a, b * a, a];
  const onTop = (top, under) => under.map((v, i) => top[i] + v * (1 - top[3]));
  const light = c => {
    const [r, g, b] = c.map(v => (v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const panel = document.createElement("i");
  panel.style.color = "var(--panel)";
  document.body.append(panel);
  const ground = colour(getComputedStyle(panel).color).slice(0, 3);
  panel.remove();
  const found = [];
  for (const e of document.body.querySelectorAll("*")) {
    const written = e.matches("select, textarea, input:not([type=range], [type=color], [type=checkbox], [type=file])")
      || [...e.childNodes].some(n => n.nodeType === 3 && n.textContent.trim());
    if (!written || e.closest("option, style, script, svg") || !e.checkVisibility({visibilityProperty: true})) continue;
    // The colour of the words and of their ground, from the inside out, so that
    // what is see-through or dimmed lets through what is behind it.
    const style = getComputedStyle(e);
    let ink = premultiplied(colour(style.color)), paper = [0, 0, 0, 0];
    for (let n = e; n; n = n.parentElement) {
      const {backgroundColor, opacity} = getComputedStyle(n);
      const behind = premultiplied(colour(backgroundColor));
      ink = onTop(ink, behind).map(v => v * opacity);
      paper = onTop(paper, behind).map(v => v * opacity);
    }
    const [a, b] = [ink, paper].map(c => light(onTop(c, [...ground, 1]).slice(0, 3)));
    const ratio = (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
    const words = `${e.tagName}.${e.className} "${(e.textContent || e.value).slice(0, 30)}"`;
    if (ratio < 4.5) found.push(`contrast ${ratio.toFixed(2)}: ${words}`);
    const inPart = e.closest(".part") || window !== parent;
    if (inPart && !e.closest(".go, .jump:not(.unset), .timecode-digits, .timeline-position, #live, #next") && style.fontSize !== "13px") found.push(`${style.fontSize}: ${words}`);
  }
  return found;
}

// A selected element must still look different when it is also held by hand,
// live, held down or off limits. Gives those that do not.
function hidden() {
  const look = e => [e, ...e.querySelectorAll("*")].map(x => {
    const s = getComputedStyle(x);
    return [s.backgroundColor, s.color, s.outlineStyle, s.opacity].join();
  }).join();
  const found = [];
  for (const e of document.querySelectorAll(window === parent ? ".part button, .part .fader" : "button")) {
    const states = e.matches(".unit, .bar .cell, .fader") ? ["held"] : e.matches(".act") ? ["live", "down"] : ["disabled"];
    const pressed = e.matches(".fader") ? e.querySelector("button.name") : e;
    const was = {name: e.className, pressed: pressed?.getAttribute("aria-pressed"), disabled: e.disabled};
    pressed?.setAttribute("aria-pressed", "true");
    for (const state of states) {
      e.classList.remove(...states);
      if (state === "disabled") e.disabled = false;
      const plain = look(e);
      if (state === "disabled") e.disabled = true;
      else e.classList.add(state);
      if (look(e) === plain) found.push(`${state} is lost when selected: ${e.tagName}.${was.name} in .${e.parentElement.className}`);
      e.className = was.name;
      if (state === "disabled") e.disabled = was.disabled;
    }
    if (was.pressed === null) pressed?.removeAttribute("aria-pressed");
    else if (pressed) pressed.setAttribute("aria-pressed", was.pressed);
  }
  return found;
}

async function main() {
  const root = path.resolve(__dirname, "..");
  const home = fs.mkdtempSync(path.join(os.tmpdir(), "lumora-step12-"));
  const file = path.join(home, "show.json");
  const port = await freePort();
  const base = `http://127.0.0.1:${port}`;
  const part = (type, x, y, w, h) => ({ type, x, y, w, h });
  for (const name of ["pixelmap", "reference-media", "cues", "breathe"]) {
    fs.cpSync(path.join(root, "plugins", name), path.join(home, "plugins", name), {recursive: true});
  }
  fs.writeFileSync(file, JSON.stringify({
    cues: [], groups: {}, presets: {},
    pages: [{id: "test", name: "Step 12", parts: [
      part("keyboard", 0, 0, 720, 340),
      part("paletteIntensity", 0, 350, 320, 320),
      part("palettePosition", 330, 350, 320, 320),
      part("paletteColor", 660, 350, 320, 320),
      part("paletteBeam", 990, 350, 320, 320),
      part("presets", 730, 0, 320, 340),
      {...part("fader", 1060, 0, 120, 340), own: {what: {master: "grand"}}},
      part("curves", 1190, 0, 360, 340),
    ]}, {id: "look", name: "Look", parts: [
      part("units", 0, 0, 500, 400),
      part("track", 510, 0, 500, 400),
      part("cues", 1020, 0, 500, 400),
      part("plugin:pixelmap/nodes", 0, 410, 500, 500),
      part("plugin:pixelmap/map", 510, 410, 500, 500),
      part("plugin:reference-media/transport", 1020, 410, 500, 500),
      part("faders", 1530, 0, 420, 300),
      part("position", 1530, 310, 300, 300),
      part("colour", 1530, 620, 300, 300),
      part("places", 1960, 310, 300, 300),
      part("gels", 1960, 620, 340, 400),
      part("jump", 0, 920, 200, 100),
      part("button", 210, 920, 200, 100),
      part("keyboard", 420, 920, 720, 340),
      part("lists", 1150, 920, 360, 300),
      part("fixture_sheet", 1520, 920, 500, 300),
      part("fixtures", 2040, 920, 700, 300),
    ].map(p => p.type === "cues" || p.type === "track" ? {...p, list: 1} : p)}],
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
    await page.keyboard.press("F12");
    await page.waitForFunction(() => document.querySelector("#program-keys").getAttribute("aria-pressed") === "true");
    async function command(action) {
      const response = page.waitForResponse(r => r.url().endsWith("/command") && r.request().method() === "POST");
      await action();
      const result = await (await response).json();
      assert(!result.error, JSON.stringify(result));
    }
    async function keys(...strokes) {
      await page.evaluate(() => document.activeElement?.blur());
      for (const k of strokes) await page.keyboard.press(k);
      await command(() => page.keyboard.press("Enter"));
    }
    // Clear first takes the selection and, pressed again, the values.
    async function clear() {
      await page.evaluate(() => document.activeElement?.blur());
      await command(() => page.keyboard.press("X"));
      await command(() => page.keyboard.press("X"));
      await page.waitForFunction(() => !state.selection.length && !state.programmer);
    }
    await keys("F", "1", "T", "4", "A", "8", "0");
    await keys("S", "G", "2", "0", "1");
    // Raw encoder values use the same commands as the view's encoders.
    await command(() => page.evaluate(() => run("cyan 25", "pan 30", "zoom 80")));
    // Four independent canvas forms, with the same object number.
    const families = ["intensity", "position", "color", "beam"];
    async function storePalette(family, scope) {
      const type = page.getByRole("combobox", {name: `Type of ${family} palette when it is saved`, exact: true});
      const field = type.locator("..").getByRole("textbox", {name: "Number / name", exact: true});
      await type.selectOption(scope);
      await field.fill("12");
      await command(() => field.press("Enter"));
    }
    for (const family of families) {
      await storePalette(family, family === "position" ? "selective" : "universal");
    }
    await page.waitForFunction(() => state.palettes.length === 4 && state.palettes.every(p =>
      p.type === (p.family === "position" ? "selective" : "universal")));
    await keys("Shift+P", "B", "1", "2", "Shift+M", "Shift+A");
    await page.waitForFunction(() => state.palettes.some(p => p.family === "beam" && p.apply_mode === "absolute"));
    await clear();
    await keys("G", "2", "0", "1", "Shift+R");
    await page.waitForFunction(() => Boolean(state.reference_group));
    await keys("I", "Shift+P", "1", "2");
    await keys("O", "1", "2");
    await keys("J", "1", "2");
    await keys("B", "1", "2");
    await keys("S", "R", "2", "0", "0", ".", "1");
    await keys("F", "8", "A", "5", "0");
    await keys("S", "C", "1", "D", "3");
    await clear();
    // Pan/tilt are always per fixture. Refocus the new lamps in the same
    // position palette before changing the group membership.
    await keys("F", "5", "T", "7");
    await command(() => page.evaluate(() => run("pan 40")));
    await storePalette("position", "selective");
    await clear();
    await keys("F", "5", "T", "7");
    await keys("S", "G", "2", "0", "1");
    await clear();
    await page.waitForFunction(() => state.groups[0].units.join(",") === "5,6,7");
    const v = await get();
    assert.equal(v.presets[0].number, "200.1");
    assert.equal(v.cues[0].number, "1");
    assert.deepEqual(v.cues[0].time, [3, 3, 0]);
    // Run the remapped cue without sending. The group has moved; the fixed
    // fixture remains in the cue, and every new member gets the same levels.
    await command(() => page.evaluate(() => run("g")));
    await page.waitForFunction(() => state.cues[0].current
      && [5, 6, 7].every(n => state.units.find(u => u.number === n)?.levels.dimmer === 52428)
      && state.units.find(u => u.number === 8)?.levels.dimmer === 32768);
    const played = await get();
    const levels = n => played.units.find(u => u.number === n).levels;
    assert.equal(levels(1).dimmer, 0);
    for (const n of [5, 6, 7]) {
      assert.equal(levels(n).cyan, 16384);
      assert.equal(levels(n).pan, 26214);
      assert.equal(levels(n).zoom, 52428);
    }
    // Clear takes away the last word only, and sends nothing.
    const line = () => page.locator(".program-keyboard output").textContent();
    let sent = 0;
    page.on("request", r => { if (r.url().endsWith("/command")) sent++; });
    await page.evaluate(() => document.activeElement?.blur());
    for (const k of ["F", "1", "T", "4"]) await page.keyboard.press(k);
    assert.equal(await line(), "Fixture 1 Thru 4");
    await page.keyboard.press("X");
    assert.equal(await line(), "Fixture 1 Thru");
    await page.locator(".program-main button[data-word=Clear]").click();
    assert.equal(await line(), "Fixture 1");
    await page.waitForTimeout(500);
    assert.equal(sent, 0);
    await page.keyboard.press("Escape");
    // All of each layout is in the part of 720 by 340 that saved pages have.
    for (const layout of ["lumora", "eos", "ma3"]) {
      await page.locator(".program-keyboard select").selectOption(layout);
      for (const layer of ["first", "second"]) {
        const over = await page.locator(".program-keyboard").evaluate(box => {
          const body = box.parentElement;
          const wide = [...box.querySelectorAll("button")].filter(b => b.scrollWidth > b.clientWidth);
          return [body.scrollHeight - body.clientHeight, ...wide.map(b => b.textContent)];
        });
        assert.deepEqual(over, [0], `${layout}, ${layer} layer`);
        await page.locator(".program-shift").click();
      }
    }
    // Backspace takes away a word there too, and is Clear in Eos.
    await page.locator(".program-keyboard select").selectOption("eos");
    for (const k of ["1", "T", "4"]) await page.keyboard.press(k);
    await page.keyboard.press("Backspace");
    assert.equal(await line(), "1 Thru");
    assert.equal(sent, 0);
    await page.keyboard.press("Escape");
    // What the keys of Eos send, and that the desk takes it.
    async function sends(strokes, ...want) {
      for (const k of strokes) await page.keyboard.press(k);
      const request = page.waitForRequest(r => r.url().endsWith("/command"));
      await command(() => page.keyboard.press("Enter"));
      assert.deepEqual((await request).postDataJSON().lines, want);
    }
    await command(() => page.evaluate(() => run("submaster House")));
    await sends(["1", "T", "4", "A", "8", "0"], "Chan 1 Thru 4 At 80");
    await sends(["C", "Q", "1", "C", "5"], "Copy Cue 1 To 5");
    await sends(["Delete", "Q", "5"], "delete cue 5");
    await sends(["Q", "1", "B"], "block 1");
    await sends(["S", "1", "A", "5", "0"], "master 1 50");
    await sends(["S", "1", "F"], "master 1 100");
    await sends(["S", "1", "O"], "master 1 0");
    await sends(["1", "Home"], "Chan 1", "home");
    await sends(["1", "N"], "Chan 1", "sneak");
    // A submaster without a level would be the grand master, so it is not sent.
    const before = sent;
    for (const k of ["S", "5", "0", "Enter"]) await page.keyboard.press(k);
    await page.waitForTimeout(300);
    assert.equal(sent, before);
    assert.equal(await line(), "master 50");
    await page.keyboard.press("Escape");
    // A fader or a button that has the focus leaves these keys to the keyboard.
    for (const focus of [".part [role=slider]", "#edit"]) {
      await page.locator(focus).first().focus();
      for (const k of ["1", "PageDown", "Home"]) await page.keyboard.press(k);
      assert.equal(await line(), "1 Next Home", focus);
      await page.keyboard.press("Backspace");
      await page.keyboard.press("Backspace");
      assert.equal(await line(), "1", focus);
      await sends([], "Chan 1");
      assert.equal(await page.locator("#edit").getAttribute("aria-pressed"), "false");
    }
    // A long line does not push Please out of the part.
    await page.evaluate(() => { for (let i = 0; i < 40; i++) programKey("Thru"); });
    assert.equal(await page.locator(".program-keyboard").evaluate(b => b.parentElement.scrollHeight - b.parentElement.clientHeight), 0);
    await page.keyboard.press("Escape");
    // Go and the other keys that act at once are sent when pressed, also while
    // Clear waits to hear what is selected. In Eos units on the line go first.
    const lines = [];
    page.on("request", r => { if (r.url().endsWith("/command")) lines.push(r.postDataJSON().lines); });
    const settle = () => page.waitForFunction(() => !clearWaits && settled());
    async function after(action, ...want) {
      lines.length = 0;
      await action();
      await settle();
      assert.deepEqual(lines, want);
    }
    const press = (...strokes) => async () => { for (const k of strokes) await page.keyboard.press(k); };
    await command(() => page.evaluate(() => run("f 1")));
    await settle();
    await page.route("**/state?*", async route => {
      await new Promise(resolve => setTimeout(resolve, 1500));
      await route.continue();
    });
    lines.length = 0;
    await press("Backspace", "Space")();
    await page.waitForTimeout(300);
    assert.deepEqual(lines, [["Go"]]);
    await settle();
    assert.deepEqual(lines, [["Go"], ["f none"]]);
    await page.unroute("**/state?*");
    // What else is pressed while Clear waits comes after it, in the order it
    // was pressed. Only Go and Back do not wait.
    async function waiting(strokes, atOnce, ...want) {
      await command(() => page.evaluate(() => run("highlight off", "remdim off", "f 1 thru 3")));
      await settle();
      await page.route("**/state?*", async route => {
        await new Promise(resolve => setTimeout(resolve, 1500));
        await route.continue();
      });
      lines.length = 0;
      await press(...strokes)();
      await page.waitForTimeout(300);
      assert.deepEqual(lines, atOnce, strokes.join(" "));
      await settle();
      assert.deepEqual(lines, [...atOnce, ...want], strokes.join(" "));
      await page.unroute("**/state?*");
      assert.equal((await line()).trim(), "");
    }
    await waiting(["Backspace", "2", "\\"], [], ["f none"], ["Chan 2", "Highlight"]);
    await waiting(["Backspace", "2", "H"], [], ["f none"], ["Chan 2", "Remdim"]);
    await waiting(["Backspace", "H", "\\"], [], ["f none"], ["Remdim"], ["Highlight"]);
    await waiting(["Backspace", "C", "Q", "1", "C", "7", "Enter"], [], ["f none"], ["Copy Cue 1 To 7"]);
    await waiting(["Backspace", "9", "Shift+Backspace", "3", "Enter"], [], ["f none"], ["Chan 3"]);
    await waiting(["Backspace", "1", "T", "Backspace", "Enter"], [], ["f none"], ["Chan 1"]);
    await waiting(["Backspace", "Backspace", "2", "Enter"], [], ["f none"], ["clear"], ["Chan 2"]);
    await waiting(["Backspace", "Space", "Control+Space"], [["Go"], ["Back"]], ["f none"]);
    // Lumora and MA3 have Clear on X, and the same order.
    for (const [layout, unit] of [["lumora", "F"], ["ma3", "F"]]) {
      await page.locator(".program-keyboard select").selectOption(layout);
      await waiting(["X", unit, "2", "Enter", "H"], [], ["f none"], ["Fixture 2"], ["Highlight"]);
    }
    await page.locator(".program-keyboard select").selectOption("eos");
    await command(() => page.evaluate(() => run("highlight off", "remdim off")));
    // Without contact Clear is not done, which is said. What was typed since is
    // kept up to the first key that sends or clears, so no lines are joined.
    async function failed(strokes, kept, from, atOnce = []) {
      await settle();
      await page.route("**/state?*", async route => {
        await new Promise(resolve => setTimeout(resolve, 800));
        await route.abort();
      });
      lines.length = 0;
      await press("Backspace", ...strokes)();
      await page.waitForFunction(() => !clearWaits);
      const said = await page.locator("#hint").textContent();
      assert.match(said, /Clear was not done/);
      assert.equal(/from (.*) on is dropped/.exec(said)?.[1], from, strokes.join(" "));
      await page.unroute("**/state?*");
      const since = await page.evaluate(() => performance.now());
      await page.waitForFunction(t => stateAsked > t && settled(), since);
      assert.deepEqual(lines, atOnce, strokes.join(" "));
      assert.equal((await line()).trim(), kept, strokes.join(" "));
      await page.keyboard.press("Shift+Backspace");
    }
    await failed(["Q", "1", "Enter", "5"], "Cue 1", "Enter");
    await failed(["1", "H", "5"], "1", "Rem Dim");
    await failed(["1", "\\", "5"], "1", "Highlight");
    await failed(["Backspace", "5"], "", "Clear");
    await failed(["1", "Backspace", "2", "Enter"], "2", "Enter");
    await failed(["1", "Shift+Backspace", "2"], "2", undefined);
    await failed(["C", "Q", "1", "C", "5"], "Copy Cue 1 To 5", undefined);
    await failed(["Space", "Control+Space", "4"], "4", undefined, [["Go"], ["Back"]]);
    await after(press("1", "H"), ["Chan 1", "Remdim"]);
    await after(press("1", "\\"), ["Chan 1", "Highlight"]);
    // AltGr, as some keyboards need it for the backslash.
    const down = event => () => page.evaluate(e =>
      document.body.dispatchEvent(new KeyboardEvent("keydown", {bubbles: true, cancelable: true, ...e})), event);
    await after(down({key: "\\", code: "Minus", ctrlKey: true, altKey: true}), ["Highlight"]);
    // Option with E and I on a Mac.
    for (const code of ["KeyE", "KeyI"]) await down({key: "Dead", code, altKey: true})();
    assert.equal(await line(), "Effect IP");
    await page.keyboard.press("Escape");
    // After a click, Space is Go and not the button again.
    for (const [button, sent] of [[".program-main button[data-word=Remdim]", "Remdim"], ["#blackout", "blackout on"]]) {
      await after(() => page.locator(button).click(), [sent]);
      await after(press("Space"), ["Go"]);
    }
    // A button that was reached with Tab is pressed by Space.
    await page.locator(".program-main button[data-word=Highlight]").focus();
    await press("Tab", "Shift+Tab")();
    await after(press("Space"), ["Highlight"]);
    // The lamps show what is on.
    const lamps = () => page.locator(".program-lamp.on").allTextContents();
    await command(() => page.evaluate(() => run("highlight on", "remdim on", "freeze on", "blackout on")));
    await page.waitForFunction(() => document.querySelectorAll(".program-lamp.on").length === 4);
    assert.deepEqual(await lamps(), ["Highlight on", "Rem Dim on", "Blackout on", "Freeze on"]);
    await command(() => page.evaluate(() => run("highlight off", "remdim off", "freeze off", "blackout off")));
    await page.waitForFunction(() => !document.querySelector(".program-lamp.on"));
    // The keys of what Lumora does not have do nothing, also where the show has
    // something on them.
    await command(() => page.evaluate(() => run("key E tap")));
    await page.waitForFunction(() => state.keys.some(k => k.key === "E"));
    await after(press("E", "J", "K", "L", "P", "V", "W", "Y", "Z", ";", "'", "/", "[", "]"));
    assert.equal((await line()).trim(), "");
    // Each user has a layout of their own.
    assert.deepEqual(await page.evaluate(() => {
      const was = state.you;
      const names = [];
      state.you = {name: "Anna"};
      chooseLayout("ma3");
      names.push(layoutName());
      state.you = {name: "Bo"};
      names.push(layoutName());
      state.you = was;
      names.push(layoutName());
      drawProgramKeys();
      return names;
    }), ["ma3", "lumora", "eos"]);
    // A point of a curve is taken away with Delete and Backspace, which the
    // keyboard leaves to it.
    await command(() => page.evaluate(() => run("curve soft 0 0 30 30 60 60 100 100")));
    await page.getByRole("combobox", {name: "Curve", exact: false}).last().selectOption("soft");
    const dots = page.locator(".curve button");
    await page.waitForFunction(() => document.querySelectorAll(".curve button").length === 4);
    for (const [k, left] of [["Delete", 3], ["Backspace", 2]]) {
      await settle();
      await dots.first().focus();
      await command(() => page.keyboard.press(k));
      await settle();
      await page.waitForFunction(n => document.querySelectorAll(".curve button").length === n, left);
      assert.equal((await line()).trim(), "");
    }
    // The look, with what is really put on top of what.
    desk.stdin.write("plugin pixelmap on\nplugin reference-media on\n");
    await command(() => page.evaluate(() => run("place 1 0 0 3", "place 2 1 0 3")));
    await command(() => page.evaluate(() => run("f none", "clear", "f 1 thru 6", "dimmer 70")));
    await page.locator("#pages button", {hasText: "Look"}).click();
    await page.waitForFunction(() => document.querySelectorAll("iframe.frame").length === 3);
    const nodes = page.frameLocator('iframe.frame[src*="nodes"]');
    await nodes.locator("#add").evaluate(e => e.click());
    await nodes.locator("#add").evaluate(e => e.click());
    // Does `run` in the page of each plugin part that is on the canvas now. A
    // frame is there before its page is, and one that is replaced meanwhile
    // starts it all again.
    async function inFrames(run) {
      for (let attempt = 1; ; attempt++) {
        try {
          await page.waitForFunction(() => document.querySelectorAll("iframe.frame").length
            === page.parts.filter(o => o.type.startsWith("plugin:")).length);
          const results = [];
          for (const element of await page.$$("#world iframe.frame")) {
            const frame = await element.contentFrame();
            await frame.waitForFunction(() => document.readyState === "complete" && typeof lumora === "object");
            results.push([frame.url(), await run(frame)]);
          }
          return results;
        } catch (error) {
          if (attempt === 5 || !/detached|not attached|context was destroyed|reading 'waitForFunction'|of null/i.test(error.message)) throw error;
        }
      }
    }
    const readable = async (what, force) => {
      await settle();
      const frames = await inFrames(frame => frame.evaluate(unreadable, force));
      assert.deepEqual(await page.evaluate(unreadable, force), [], `${what} ${force ?? ""}`);
      for (const [url, found] of frames) assert.deepEqual(found, [], `${what} ${force ?? ""}, ${url}`);
    };
    await readable("selected units and plugin parts");
    const oneLine = [".sheet .rows .line", ".cues button", ".fixture-name button", ".lists .choose"];
    await page.waitForFunction(all => all.every(s => [...document.querySelectorAll(s)].some(e => e.offsetHeight)), oneLine);
    const look = await page.evaluate(oneLine => {
      const of = (selector, name) => getComputedStyle(document.querySelector(selector))[name];
      // The rows that are there, with the height they have.
      const rows = oneLine
        .flatMap(s => [...document.querySelectorAll(s)].filter(e => e.offsetHeight).slice(0, 3).map(e => [s, e.offsetHeight]));
      return {
        ground: of("body", "backgroundColor"),
        panel: of(".part", "backgroundColor"),
        heading: of(".part > h2", "backgroundColor"),
        row: of(".sheet .rows .line", "backgroundColor"),
        cue: of(".cues button:not(.now, .on)", "backgroundColor"),
        text: of("body", "color"),
        headings: [...new Set([...document.querySelectorAll(".part > h2")].map(e => e.offsetHeight))],
        font: of(".part", "fontFamily"),
        low: rows.filter(([, h]) => h < 19 || h > 24),
        found: [...new Set(rows.map(([s]) => s))],
        round: [...document.querySelectorAll("#world *")]
          .map(e => getComputedStyle(e).borderTopLeftRadius).filter(r => parseFloat(r) > 2 && r !== "50%"),
      };
    }, oneLine);
    assert.deepEqual(look, {
      ground: "rgb(11, 12, 14)",
      panel: "rgb(22, 24, 27)",
      heading: "rgb(33, 36, 41)",
      row: "rgb(33, 36, 41)",
      cue: "rgb(33, 36, 41)",
      text: "rgb(241, 242, 243)",
      headings: [24],
      font: '"Avenir Next Condensed", Bahnschrift, "Arial Narrow", "Liberation Sans Narrow", system-ui, sans-serif',
      low: [],
      found: oneLine,
      round: [],
    });
    // What is selected is yellow, in every part that shows it.
    for (const selected of [".unit[aria-pressed=true] .label", ".plan-unit[aria-pressed=true] b"]) {
      assert.equal(await page.locator(selected).first().evaluate(e => getComputedStyle(e).backgroundColor), "rgb(242, 194, 48)", selected);
    }
    // Faders and pads with nothing selected are off, and can still be read.
    await command(() => page.evaluate(() => run("f none", "clear")));
    await page.waitForFunction(() => document.querySelector(".fader.off") && document.querySelector(".pad.off"));
    await readable("off");
    await command(() => page.evaluate(() => run("highlight on")));
    await page.waitForFunction(() => document.querySelector(".program-main button[data-word=Highlight][aria-pressed=true]"));
    await readable("a key that is on");
    await command(() => page.evaluate(() => run("highlight off")));
    await command(() => page.evaluate(() => run("f 1 thru 6", "dimmer 70")));
    // By hand is still marked on a selected unit.
    const ground = locator => locator.evaluate(e => getComputedStyle(e).backgroundColor);
    assert.equal(await ground(page.locator(".unit.held[aria-pressed=true] .level").first()), "rgb(255, 138, 127)");
    await page.locator(".cues button").first().hover();
    await readable("a cue under the mouse");
    await page.locator("#find").click();
    await page.keyboard.type("1");
    for (const row of [".find li[aria-selected=false]", ".find li[aria-selected=true]"]) {
      await page.locator(row).first().hover();
      await readable(row);
    }
    const found = row => page.locator(row).first().evaluate(e => getComputedStyle(e).backgroundColor);
    await page.locator(".find li[aria-selected=false]").first().hover();
    assert.equal(await found(".find li[aria-selected=true]"), "rgb(242, 194, 48)");
    assert.equal(await found(".find li[aria-selected=false]:hover"), "rgb(47, 51, 56)");
    await page.keyboard.press("Escape");
    await page.keyboard.press("Escape");
    // No corner of a plugin part is rounder than 2 px.
    for (const [url, round] of await inFrames(frame => frame.evaluate(() => [...document.querySelectorAll("*")]
      .map(e => getComputedStyle(e).borderTopLeftRadius).filter(r => parseFloat(r) > 2 && r !== "50%")))) {
      assert.deepEqual(round, [], url);
    }
    // Rows: Roomy is for this browser, also in the plugin parts and after a reload.
    async function rows(want, height) {
      await page.waitForFunction(h => document.querySelector(".sheet .rows .line")?.offsetHeight === h, height);
      assert.equal(await page.evaluate(() => localStorage.getItem("lumora-rows")), want);
      const told = async frame => {
        await frame.waitForFunction(w => document.documentElement.dataset.rows === w, want);
        return frame.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--press").trim());
      };
      for (const press of [await told(page.mainFrame()), ...(await inFrames(told)).map(([, p]) => p)]) {
        assert.equal(press, `${height}px`);
      }
    }
    async function choose(label) {
      await page.getByRole("button", {name: "Settings", exact: true}).click();
      await page.getByLabel("Rows:").selectOption({label});
      await page.keyboard.press("Escape");
    }
    await choose("Roomy");
    await rows("roomy", 36);
    await page.reload();
    await page.waitForFunction(() => state?.units?.length === 24);
    await page.locator("#pages button", {hasText: "Look"}).click();
    await page.waitForFunction(() => document.querySelectorAll("iframe.frame").length === 3);
    await rows("roomy", 36);
    await choose("Dense");
    await rows("dense", 22);
    // Every part, with the effect editor open: whatever is selected, pressed or
    // on, its words can be read.
    await command(() => page.evaluate(() => run("f 1 thru 6", "dimmer 70", "store group 1", "song add Opening")));
    desk.stdin.write("plugin cues on\nplugin breathe on\n");
    const every = await page.evaluate(() => [...Object.keys(parts), ...pluginParts().map(p => p[0])]);
    const put = types => page.evaluate(types => {
      page = pages[0];
      page.parts = types.map((type, i) => ({type, x: i % 3 * 570, y: Math.floor(i / 3) * 460, w: 560, h: 450,
        ...(partOf({type}).list && {list: state.lists[0].id})}));
      show();
    }, types);
    const forced = async what => {
      for (const force of ["on", "live", "down", "held"]) await readable(what, force);
      assert.deepEqual(await page.evaluate(hidden), [], what);
      for (const [url, found] of await inFrames(frame => frame.evaluate(hidden))) assert.deepEqual(found, [], `${what}, ${url}`);
    };
    // The rows of one line, in Dense.
    const measure = () => page.evaluate(() => [".speed", ".raw-row", ".cues button", ".sheet .rows .line", ".fixture-name button"]
      .flatMap(s => [...document.querySelectorAll(s)].filter(e => e.offsetHeight).map(e => [s, e.offsetHeight])));
    const measured = new Set();
    for (let at = 0; at < every.length; at += 6) {
      const some = every.slice(at, at + 6);
      await put(some);
      await settle();
      if (some.includes("library")) {
        const library = page.locator(".part").filter({has: page.locator("h2", {hasText: "Effect library"})});
        await library.getByRole("button", {name: "New step effect", exact: true}).click();
        await library.locator(".tiles .object").first().waitFor();
        await library.getByRole("button", {name: "Edit", exact: true}).click();
        await library.locator(".tiles .object").first().click();
        await library.locator(".chart .line input[type=checkbox]").first().check();
        await readable("a chosen row of the effect editor");
        const row = library.locator(".chart .line.picked").first();
        assert.equal(await row.evaluate(e => getComputedStyle(e).backgroundColor), "rgb(242, 194, 48)");
      }
      for (const [type, rows] of [["speeds", ".speed"], ["raw", ".raw-row"], ["cues", ".cues button"],
        ["track", ".sheet .rows .line"], ["fixture_sheet", ".fixture-name button"]]) {
        if (some.includes(type)) await page.waitForFunction(s => [...document.querySelectorAll(s)].some(e => e.offsetHeight), rows);
      }
      for (const [selector, height] of await measure()) {
        assert(height >= 19 && height <= 24, `${selector}: ${height}`);
        measured.add(selector);
      }
      await forced(some.join(" "));
    }
    assert.equal(measured.size, 5, [...measured].join());
    // By hand stays red on selected cells, with a bar that has several.
    await command(() => page.evaluate(() => run("patch 25 generic-bar-12-rgb 9.1")));
    await page.waitForFunction(() => state.units.some(u => u.number === 25 && u.cells.length === 12));
    await command(() => page.evaluate(() => run("f none", "clear", "f 25")));
    await put(["cells"]);
    await page.getByRole("button", {name: "Select cells one by one"}).click();
    await command(() => page.evaluate(() => run("dimmer 60")));
    const cell = page.locator(".bar .cell.held[aria-pressed=true]").first();
    await cell.waitFor();
    assert.equal(await cell.evaluate(e => getComputedStyle(e).backgroundColor), "rgb(255, 138, 127)");
    await readable("cells held by hand");
    assert.deepEqual(await page.evaluate(hidden), [], "cells");
    // Selected tags, picks, gels and designer choices are yellow, and the rows of
    // Find are on the colour of rows, with or without data for them on the page.
    assert.deepEqual(await page.evaluate(() => [
      ["many", "row tags"], ["picks"], ["gels", "swatches"], ["designer", "designer-tools"], ["find"],
    ].map(classes => {
      const box = document.createElement("div");
      let inner = box;
      for (const name of classes) {
        inner = inner.appendChild(document.createElement("div"));
        inner.className = name;
      }
      const e = inner.appendChild(document.createElement(classes[0] === "find" ? "li" : "button"));
      e.setAttribute("aria-pressed", "true");
      document.body.append(box);
      const ground = getComputedStyle(e).backgroundColor;
      box.remove();
      return ground;
    })), [...Array(4).fill("rgb(242, 194, 48)"), "rgb(33, 36, 41)"]);
    assert.deepEqual(errors, []);
    assert.equal(v.sending, false);
    console.log("Step 12 browser smoke test passed.");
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
