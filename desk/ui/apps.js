"use strict";
// Other programs and AI that may use Lumora, under Settings. See API.md.

const APP_RIGHTS = [["look", "See everything"], ["play", "Run cues and macros"], ["change", "Program the show"]];
const rightOf = (label, now) => {
  const e = make("select");
  e.ariaLabel = label;
  for (const [value, text] of APP_RIGHTS) e.append(new Option(text, value));
  e.value = now;
  return e;
};

let appsBox = null;
let drawApps = () => {};
function otherPrograms() {
  const box = make("div", "shows apps");
  const rows = make("ul");
  const fresh = make("div", "fresh");
  fresh.hidden = true;

  /** The key is told only now, so it must be easy to take along. */
  const tellKey = (name, key) => {
    const line = (label, text) => {
      const row = make("div", "row");
      const e = Object.assign(make("input"), { value: text, readOnly: true, ariaLabel: label, spellcheck: false });
      e.addEventListener("focus", () => e.select());
      const copy = button("Copy", async () => {
        try {
          await navigator.clipboard.writeText(text);
          setText(copy, "Copied");
        } catch {
          e.focus(); // It is selected now, to be copied by hand.
        }
      });
      copy.ariaLabel = `Copy ${label}`;
      row.append(make("span", "", label), e, copy);
      return row;
    };
    const mcp = `${location.origin}/mcp`;
    fresh.replaceChildren(
      make("h3", "", `Set up ${name}`),
      make("p", "", "The key is shown only now. Whoever has it can do what you have allowed, from this computer."),
      line("Address for AI (MCP)", mcp),
      line("Key", key),
      line("In Claude Code", `claude mcp add --transport http lumora ${mcp} --header "Authorization: Bearer ${key}"`),
      button("Done", () => { fresh.hidden = true; fresh.replaceChildren(); }),
    );
    fresh.hidden = false;
    fresh.scrollIntoView({ block: "nearest" });
  };
  const order = async (line, name) => {
    try {
      const response = await fetch("command", { method: "POST", body: JSON.stringify({ lines: [line] }) });
      const result = await response.json();
      if (result.error) return say(result.error, true);
      tell(result.key ? `${name} has a key.` : result.reply);
      if (result.key) tellKey(name, result.key);
    } catch {
      say("Not sent. Lumora is not answering.", true);
    }
  };

  const all = Object.assign(make("input"), { type: "checkbox" });
  all.addEventListener("change", () => run(`app all ${all.checked ? "on" : "off"}`));
  const label = make("label");
  label.append(all, "Let these in");
  const fill = filled(rows, ({ name, may }) => {
    const row = make("li");
    const right = rightOf(`What ${name} may do`, may);
    right.addEventListener("change", () => run(`app ${name} ${right.value}`));
    const key = button("New key", () => order(`app ${name} key`, name));
    const gone = button("Remove", () => run(`app ${name} remove`));
    key.ariaLabel = `New key for ${name}`;
    gone.ariaLabel = `Remove ${name}`;
    row.append(make("b", "", name), right, key, gone);
    return row;
  });
  const form = make("form");
  const name = field("Name, such as claude", { maxLength: 32, spellcheck: false, size: 18 });
  const may = rightOf("What it may do", "look");
  form.append(name, may, make("button", "", "Let in"));
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    const called = name.value.trim().toLowerCase();
    if (!/^[a-z0-9_-]+$/.test(called)) return say("The name has only letters a to z, digits, - and _.", true);
    if (state.apps.all.some((a) => a.name === called)) return say(`${called} is let in already.`, true);
    order(`app ${called} ${may.value}`, called);
    name.value = "";
  });
  box.append(
    make("h3", "", "Other programs and AI"),
    make("p", "", "They can do what you can do, as far as you let them. What they change is in the list of changes with their name, and Undo takes it back."),
    label, rows, form, fresh,
  );
  drawApps = () => {
    label.hidden = !state.apps.all.length;
    all.checked = state.apps.on;
    fill(state.apps.all);
  };
  appsBox = box;
  if (state) drawApps();
  return box;
}
