"use strict";
// Tracking is computed across every cue. Display columns can represent a
// single fixture attribute, a compact bundle, or authored logical group data.

const FRESH = 250;
const NOT_HERE = "Choose fixture cells of one editable attribute. Group recipes and effects are inspection only here.";
const FORMS = ["Sine", "Ramp", "Step", "Cosine"];
const PART_WORDS = {
  form: v => FORMS[v] ?? FORMS[0],
  speed: v => `${v / 100} BPM`,
  beats: v => v ? `${v / 100} ${v === 100 ? "beat" : "beats"}` : "no beat",
  phase: v => `${Number(((v / 65536) * 100).toFixed(0))}%`,
  width: v => `${Number(((v / 65536) * 100).toFixed(0))}%`,
  offset: (v, physical) => offsetText((v - 32768) * 2, physical),
};
function trackSheet(body, o) {
  let rowHeight;
  const which = make("select");
  which.ariaLabel = "What is shown";
  const family = sheetSelect("Tracking attribute family", [["all","All attributes"],["dimmer","Intensity"],["position","Position"],["colour","Color"],["beam","Beam"]]);
  const scope = sheetSelect("Tracking fixture scope", [["auto","Selection or list"],["selected","Selected fixtures"],["list","Fixtures in list"],["all","All patched fixtures"]]);
  const kind = sheetSelect("Tracking column kind", [["fixtures","Fixtures"],["both","Fixtures and groups"],["groups","Groups"]]);
  const filter = sheetSelect("Tracking cue filter", [["all","All cues"],["changes","Changes only"],["stored","Stored only"]]);
  const compact = sheetToggle("Compact"), sources = sheetToggle("Sources");
  compact.input.ariaLabel = "Compact tracking";
  sources.input.ariaLabel = "Show sources";
  const prev = button("‹", () => turnPage(-1)), next = button("›", () => turnPage(1));
  prev.ariaLabel = "Previous tracking columns"; next.ariaLabel = "Next tracking columns";
  const whose = make("span");
  const top = make("div","row");
  top.append(family,which,scope,kind,filter,compact.e,sources.e,prev,next,whose);
  const scroll = make("div","scroll sheet"), head = make("div","line head"), rows = make("div","rows");
  const none = make("p","none");
  scroll.append(head,rows,none);
  const form = make("form"), about = make("p"), goes = make("select");
  goes.ariaLabel = "How far a change goes on";
  const value = field("Value", {size:8,placeholder:"50"});
  const TYPE = "Percent, 45deg, 4000K or dmx 128. 20 thru 80 spreads over the units";
  value.title = TYPE;
  const set = make("button","","Set");
  const off = button("As before", () => change("off"));
  const release = button("Release", () => change("release"));
  const block = button("Block", () => {
    const t = editTarget();
    if (!fresh() || !t || span()[0] !== span()[1]) return say("Choose one fresh, editable cue first.", true);
    send(inList(o,[`${block.dataset.word} ${sheet.cues[span()[0]].number} ${t.attribute} for ${t.numbers.join(" ")}`]),newGesture());
  });
  const row = make("div","row"); row.append(value,set,off,release,block);
  const what = make("div","about"); what.append(about,goes); form.append(what,row);
  const box = make("div","many track"); box.append(top,scroll,form); body.append(box);

  let name = "dimmer", sheet = null, also = [], states = [], visible = [], display = [], page = 0;
  let generation = 0, picked = null, shown = "", far = "", offered = "";
  let asked = "", context = "", busy = false, since = -Infinity, error = "";
  const expanded = new Set();
  const l = () => theList(o);
  const selector = () => name === "*" ? `family-${family.value}` : name;
  const contextNow = () => JSON.stringify([state.opened,l().id,selector(),scope.value,kind.value,page,state.selection,state.programmers.find(p=>p.chosen)?.number]);
  const rowOf = id => sheet?.cues.findIndex(c=>c.id===id) ?? -1;
  const span = () => {
    const ends = [rowOf(picked?.cue),rowOf(picked?.last)];
    return ends.includes(-1) ? null : ends.sort((a,b)=>a-b);
  };
  const columns = () => [Math.min(picked.from,picked.to),Math.max(picked.from,picked.to)];
  const editTarget = () => picked && sheet && trackEditTarget(display,...columns(),sheet);
  const columnKey=(col,model)=>JSON.stringify(col.indices.map(i=>{
    const u=model.units[i];return [u.kind,u.id,u.attribute];
  }));
  const keepPick=()=>{
    if(!picked||!sheet||!span()) return null;
    const [from,to]=columns();
    return {picked:{...picked},keys:display.slice(from,to+1).map(c=>columnKey(c,sheet))};
  };
  const restorePick=keep=>{
    if(!keep) return;
    const keys=display.map(c=>columnKey(c,sheet));
    const first=keys.findIndex((key,i)=>keep.keys.every((k,j)=>k===keys[i+j]));
    if(first<0)return;
    const last=first+keep.keys.length-1,old=keep.picked;
    const a=visible.indexOf(rowOf(old.cue)),b=visible.indexOf(rowOf(old.last));
    if(a<0||b<0||Math.abs(a-b)!==Math.abs(rowOf(old.cue)-rowOf(old.last)))return;
    picked={...old,from:old.from<=old.to?first:last,to:old.from<=old.to?last:first};
  };
  const fresh = () => sheet && span() && asked === JSON.stringify([contextNow(),state.edits]);
  const isIn = i => picked && i >= columns()[0] && i <= columns()[1];
  const turnPage = delta => { page = Math.max(0,page+delta); picked=null; draw(); };
  const follow = () => {
    states = trackedRows(sheet);
    visible = visibleTrackRows(sheet,states,filter.value,sources.input.checked);
    display = compactTrackColumns(sheet,states,sources.input.checked,compact.input.checked,expanded);
    generation++;
  };
  const viewChanged = () => {
    picked=null; far=""; scroll.scrollTop=0; scroll.scrollLeft=0;
    if(sheet) follow();
    draw();
  };
  for (const input of [filter,sources.input,compact.input]) input.addEventListener("change",viewChanged);
  const queryChanged = () => { page=0; picked=null; expanded.clear(); draw(); };
  for (const input of [scope,kind]) input.addEventListener("change",queryChanged);
  which.addEventListener("change",()=>{name=which.value;queryChanged();which.blur();});
  family.addEventListener("change",()=>{name="*";queryChanged();family.blur();});
  const reach = (from,i) => {
    let last=from;
    while(last+1<states.length && !sheet.cues[last+1].block && !states[last+1][i]?.[1]) last++;
    return last;
  };
  const end = cue => {
    const to=far || (l().cue_only?"only":"track");
    if(to==="only") return cue;
    if(to==="track") return states.length-1;
    return Math.max(cue,rowOf(to));
  };
  const words = (v,col,src) => {
    if(v===null) return "–";
    if(col.kind==="group") return groupIntent({intent:v,attribute:col.attribute,source:src});
    const told=PART_WORDS[col.attribute.slice(col.attribute.lastIndexOf(".")+1)];
    return (told ? told(v,col.physical) : valueText(v,col.physical,0)).replace("dmx ","");
  };
  const drawGoes = (upper,lower,t) => {
    const several=lower>upper;
    const till=Math.max(...t.indices.map(i=>reach(lower,i)));
    const track=till===lower?"Stops here":`Goes on to ${till===states.length-1?"the end of the list":`cue ${sheet.cues[till].number}`}`;
    const between=several?[]:sheet.cues.slice(lower+1,till);
    const all=[["track",track],["only",several?"These cues only":"This cue only"],...between.map(c=>[c.id,`Goes on to cue ${c.number}`])];
    const key=JSON.stringify(all);
    if(key!==offered){offered=key;goes.replaceChildren(...all.map(([v,t])=>new Option(t,v)));}
    if(!all.some(([v])=>v===far)) far="";
    goes.value=far || (l().cue_only?"only":"track");
  };
  goes.addEventListener("change",()=>{far=goes.value;paint();value.focus({preventScroll:true});});
  const paint = () => {
    if(!sheet) return;
    const [upper,lower]=span()??[-1,-1], t=editTarget();
    const lasts=new Map(t?.indices.map(i=>[i,Math.min(end(lower),reach(lower,i))])??[]);
    rowHeight = parseFloat(getComputedStyle(scroll).getPropertyValue("--press"));
    const first=Math.max(0,Math.floor(scroll.scrollTop/rowHeight)-4);
    const last=Math.min(visible.length,first+Math.ceil(scroll.clientHeight/rowHeight)+8);
    const now=l().cue;
    const wide=sources.input.checked || compact.input.checked || name==="*" || kind.value!=="fixtures";
    scroll.classList.toggle("show-sources",wide);
    const key=JSON.stringify([rowHeight,first,last,picked,now,showing,far,l().cue_only,generation]);
    if(key===shown) return;
    shown=key;
    scroll.style.setProperty("--units",display.length);
    // Head buttons are conventional keyboard-accessible expand/select actions.
    const focused=document.activeElement?.dataset?.trackHead;
    head.replaceChildren(make("span","cue","Cue"),...display.map((col,i)=>{
      const h=make("div","track-colhead");
      const label=col.label+(name==="*" ? ` · ${title(col.attribute)}` : "");
      const select=button(label,()=>{
        if(!sheet || asked!==JSON.stringify([contextNow(),state.edits])) return say("The sheet is refreshing.",true);
        if(col.kind==="group") run(`Group ${col.number} Reference`);
        else run(`Fixture ${col.indices.map(j=>sheet.units[j].number).join(" ")}`);
      });
      select.title=col.kind==="group"?`Select Group ${col.number} ${col.name} as reference`:`Select fixtures ${col.label} · ${title(col.attribute)}`;
      select.dataset.trackHead=`select-${i}`;
      if(col.bundle){
        const toggle=button(col.expanded?"−":"+",()=>{
          if(expanded.has(col.bundle)) expanded.delete(col.bundle);else expanded.add(col.bundle);
          viewChanged();
        });
        toggle.ariaLabel=`${col.expanded?"Collapse":"Expand"} tracking ${col.label}`;
        toggle.dataset.trackHead=`toggle-${i}`;
        h.append(toggle);
      }
      h.append(select);
      return h;
    }));
    if(focused) [...head.querySelectorAll("button")].find(b=>b.dataset.trackHead===focused)?.focus({preventScroll:true});
    rows.style.height=`${visible.length*rowHeight}px`;
    rows.replaceChildren(...visible.slice(first,last).map((r,k)=>{
      const c=sheet.cues[r], e=make("div",`line${c.number===now?" live":""}${c.block?" block":""}`);
      e.style.top=`${(first+k)*rowHeight}px`;
      const called=make("button","cue",cueWords(c)); called.type="button"; called.dataset.at=r;
      if(c.timing) called.title=`Fade in ${c.timing.fade_in_us/1e6}s · Fade out ${c.timing.fade_out_us/1e6}s · Delay ${c.timing.delay_us/1e6}s`;
      e.append(called,...display.map((col,i)=>{
        const v=states[r][col.indices[0]];
        const chosen=r>=upper&&r<=lower&&isIn(i);
        const reached=t && r>lower && col.indices.every(j=>r<=(lasts.get(j)??-1));
        const b=make("button",[v?.[1]?"set":"",v?.[2]||v?.[3]?"preset":"",chosen?"on":"",reached?"reached":"",col.kind==="group"?"group-intent":""].join(" "),v?words(v[0],col,v[3]):"");
        const src=sheetSourceText(v?.[3]) || (v?.[2]?`Preset ${v[2]}`:"");
        if(sources.input.checked&&src) b.append(make("small","sheet-source",src));
        b.type="button"; b.dataset.at=`${r} ${i}`; b.tabIndex=-1;
        b.ariaLabel=`Cue ${c.number}, ${col.kind==="group"?"group":"fixture"} ${col.label}, ${title(col.attribute)}, ${v?words(v[0],col,v[3]):"nothing"}${v?.[1]?", stored":v?", tracked":""}${src?", "+src:""}`;
        if(src) b.title=src;
        return b;
      }));
      return e;
    }));
    form.hidden=upper<0;
    if(upper<0) return;
    const several=lower>upper;
    const cues=several?`Cues ${cueWords(sheet.cues[upper])} to ${cueWords(sheet.cues[lower])}`:`Cue ${cueWords(sheet.cues[upper])}`;
    setText(about,t?`${cues} · ${title(t.attribute)} · Fixtures ${fixtureRange(t.numbers)}`:`${cues} · ${NOT_HERE}`);
    value.readOnly=!t; value.placeholder=t?"50":"–"; value.title=t?TYPE:NOT_HERE;
    goes.hidden=!t; set.disabled=release.disabled=!t;
    if(!t){value.value="";off.disabled=block.disabled=true;return;}
    drawGoes(upper,lower,t);
    const chosen=states.slice(upper,lower+1).flatMap(r=>t.indices.map(i=>r[i]));
    off.disabled=!chosen.some(s=>s?.[1]);
    block.dataset.word="block"; setText(block,"Block");
    if(several){block.disabled=true;return;}
    const same=(s,i)=>{
      const before=states[upper-1]?.[t.indices[i]];
      return s?.[1] && (s[0]===null ? !before || before[0]===null : before && before[0]===s[0] && before[2]===s[2] && JSON.stringify(before[3])===JSON.stringify(s[3]));
    };
    const open=chosen.some(s=>s&&!s[1]);
    block.dataset.word=open||!chosen.some(same)?"block":"unblock";
    setText(block,block.dataset.word==="block"?"Block":"Unblock");
    block.disabled=sheet.cues[upper].block||!(open||chosen.some(same));
  };
  const choose=(r,from,to=from,anchor=r)=>{
    if(!sheet?.cues[r]||!display[from]||!display[to]) return;
    const at=visible.indexOf(r), anchorAt=visible.indexOf(anchor);
    if(at<0||anchorAt<0) return;
    if(Math.abs(at-anchorAt)!==Math.abs(r-anchor)) return say("This range includes hidden cues. Choose All cues before editing the whole range.",true);
    const [cue,last]=[sheet.cues[anchor].id,sheet.cues[r].id];
    if((cue!==last||picked?.cue!==cue||picked?.last!==last)&&far!=="only"&&far!=="track") far="";
    picked={cue,last,from,to};paint();
    scroll.scrollTop=Math.min(at*rowHeight,Math.max(scroll.scrollTop,(at+2)*rowHeight-scroll.clientHeight));
    const wide=head.children[to+1], start=head.firstChild.offsetWidth;
    scroll.scrollLeft=Math.min(wide.offsetLeft-start,Math.max(scroll.scrollLeft,wide.offsetLeft+wide.offsetWidth-scroll.clientWidth));
    paint();value.focus({preventScroll:true});value.select();
  };
  const change=to=>{
    const chosen=span(),t=editTarget();
    if(!chosen||!t) return say(NOT_HERE,true);
    if(!fresh()) return say("The sheet has changed; choose again after it refreshes.",true);
    const [first,last]=chosen.map(r=>sheet.cues[r].number);
    const cues=chosen[0]===chosen[1]?first:`${first} thru ${last}`;
    const target=sheet.cues.find(c=>c.id===far);
    const till=target?` to ${target.number}`:far?` ${far}`:"";
    ask(...inList(o,[`in ${cues} ${t.attribute} ${to}${till} for ${t.numbers.join(" ")}`]));
  };
  form.addEventListener("submit",event=>{
    event.preventDefault();
    if(!value.value.trim()) return say("Write a value first, such as 50.",true);
    change(value.value.trim());value.select();
  });
  value.addEventListener("keydown",event=>{
    if(event.key==="Escape"){picked=null;value.blur();paint();return;}
    const by={ArrowUp:[-1,0],ArrowDown:[1,0],...(!value.value?{ArrowLeft:[0,-1],ArrowRight:[0,1]}:{})}[event.key];
    if(!by||!span()) return;
    event.preventDefault();
    if(by[0]) choose(visible[visible.indexOf(rowOf(picked.last))+by[0]],picked.from,picked.to);
    else choose(rowOf(picked.last),picked.to+by[1],picked.to+by[1],rowOf(picked.cue));
  });
  const press=(r,i,shift)=>{
    const more=shift&&span(),anchor=more?rowOf(picked.cue):r;
    if(i===undefined) choose(r,0,display.length-1,anchor);
    else choose(r,more?picked.from:i,i,anchor);
  };
  let drag=null;
  rows.addEventListener("pointerdown",event=>{
    const e=event.button===0&&event.target.closest("[data-at]");
    if(!e) return;
    const [r,i]=e.dataset.at.split(" ").map(Number);
    event.preventDefault();drag=event.pointerType==="mouse"?{x:event.clientX,y:event.clientY,name:i===undefined,moved:false}:null;
    press(r,i,event.shiftKey);
  });
  rows.addEventListener("click",event=>{
    if(event.detail===0&&event.target.matches(".cue")) press(Number(event.target.dataset.at),undefined,event.shiftKey);
  });
  rows.addEventListener("pointermove",event=>{
    if(!drag||!(event.buttons&1)){drag=null;return;}
    drag.moved ||= Math.hypot(event.clientX-drag.x,event.clientY-drag.y)>4;
    const e=drag.moved&&document.elementFromPoint(event.clientX,event.clientY)?.closest("[data-at]");
    if(!e||!rows.contains(e)||!span()) return;
    const [r,i]=e.dataset.at.split(" ").map(Number);
    const to=drag.name?picked.to:i??picked.to;
    if(r!==rowOf(picked.last)||to!==picked.to) choose(r,picked.from,to,rowOf(picked.cue));
  });
  scroll.addEventListener("scroll",paint);
  const fill=filled(which,a=>new Option(a==="*"?"Entire family":title(a),a));
  const get=async key=>{
    busy=true;since=performance.now();
    const request=context;
    try{
      const answer=await(await fetch(`sheet/track/${l().id}/${scope.value}/${selector()}/${kind.value}/${page}`)).json();
      if(request===context&&key===JSON.stringify([contextNow(),state.edits])){
        if(answer.error){error=answer.error;sheet=null;asked=key;}
        else {
          const keep=keepPick();
          also=answer.also;sheet=answer;error="";asked=key;
          if(page>0&&!sheet.units.length){page=0;asked="";}
          // Preserve only an exactly identical set of stable columns and cue IDs.
          picked=null;follow();restorePick(keep);
        }
      }
    }catch{error="Tracking data unavailable";}
    busy=false;draw();
  };
  const draw=()=>{
    const names=state.attributes.filter(a=>family.value==="all"||a.family===family.value).map(a=>a.name);
    const all=["*",...names,...also.filter(a=>family.value==="all"||names.includes(a.split(".")[0]))];
    if(!all.includes(name)) {name="*";page=0;}
    fill(all);if(which.value!==name) which.value=name;
    const ctx=contextNow();
    if(ctx!==context){
      context=ctx;sheet=null;picked=null;far="";error="";asked=shown="";
      form.hidden=true;head.replaceChildren();rows.replaceChildren();rows.style.height="0";
    }
    const key=JSON.stringify([ctx,state.edits]);
    if(key!==asked&&!busy&&performance.now()-since>FRESH) get(key);
    prev.disabled=page===0;next.disabled=!sheet?.more;
    if(!sheet){
      none.hidden=false;head.hidden=rows.hidden=form.hidden=true;setText(none,error||"Loading tracking…");return;
    }
    setText(whose,`${visible.length}/${sheet.cues.length} cues · ${sheet.units.length} of ${sheet.total} columns · page ${page+1}${sheet.more?" · more columns":""}`);
    none.hidden=sheet.cues.length>0&&display.length>0&&visible.length>0;
    setText(none,!sheet.cues.length?"No cues yet.":!display.length?"No columns match this scope.":"No cues match this filter.");
    head.hidden=rows.hidden=!none.hidden;
    if(!none.hidden){picked=null;form.hidden=true;}
    paint();
  };
  return {draw,fit:paint};
}
