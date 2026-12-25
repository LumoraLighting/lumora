"use strict";
// The part "Nodes": each running effect of the selection as boxes joined by
// lines. The controls are those of the effect panel in common.js, so that both
// send the same commands and show the same. The lines only show what goes where.

/** Put the controls of a row of `effectsPanel` in boxes. */
function layNodes(row, stop) {
  const box = (name, ...controls) => {
    const e = make("div", "node");
    e.setAttribute("role", "group");
    e.setAttribute("aria-label", name);
    e.append(make("h3", "", name), ...controls);
    return e;
  };
  row.form = make("b");
  const source = box("Source", row.form, row.follow.e, row.pace, row.speed.e, row.master.parentElement, row.speedBy.e, row.library.rate.e);
  const spread = box("Spread", row.spread.e, row.by.e);
  const size = box("Size", row.to.e, row.sizeBy.e, row.library.size.e);
  if (row.steps) size.append(row.steps.box);
  row.boxes = { spread, size };
  row.e.className = "graph";
  row.e.append(source, spread, size, box("Attribute", row.name, stop));
}

function nodesPart(body) {
  const running = make("div");
  const none = make("p", "none");
  body.append(none, running);
  const draw = effectsPanel({ running, lay: layNodes });
  let show = null;
  return { draw() {
    // Nothing that was typed or chosen is for the effects of another show.
    if (show !== state.opened) draw.reset();
    show = state.opened;
    draw(state.attributes, state.selection.length > 0, state.variables);
    none.hidden = state.attributes.some((a) => a.effect);
    setText(none, state.selection.length ? "No effect is running on these units." : "Select units to see their effects.");
  } };
}
