const test = require("node:test");
const assert = require("node:assert/strict");
const { trackedRows, visibleTrackRows, fixtureRange, compactFixtures } = require("../desk/ui/sheets.js");
test("filters preserve tracking, equal stores, releases and blocks", () => {
  const cue = (set = [], block = false, sources = []) => ({set, block, sources});
  const sheet = {units:[{}], cues: [
    cue([[0, 100, null]]), cue(), cue([[0,100,null]]),
    cue([[0,100,null]],false,[[0,{id:"palette-1",label:"Blue"}]]),
    cue(), cue([[0,null,null]]), cue(), cue([],true),
  ]};
  const rows = trackedRows(sheet);
  assert.deepEqual(visibleTrackRows(sheet,rows,"all",false),[0,1,2,3,4,5,6,7]);
  assert.deepEqual(visibleTrackRows(sheet,rows,"changes",false),[0,5]);
  assert.deepEqual(visibleTrackRows(sheet,rows,"changes",true),[0,3,5]);
  assert.deepEqual(visibleTrackRows(sheet,rows,"stored",true),[0,2,3,5,7]);
  assert.equal(rows[4][0][0],100);
  assert.equal(rows[6][0],null);
});
test("500 cues remain tracked across filtered rows", () => {
  const sheet = {units:[{},{}],cues:Array.from({length:500},(_,i) => ({
    set:i===0?[[0,65535,null]]:i===499?[[1,32768,null]]:[],block:false,
  }))};
  const rows = trackedRows(sheet);
  assert.deepEqual(visibleTrackRows(sheet,rows,"changes",false),[0,499]);
  assert.deepEqual(rows[499].map(v=>v[0]),[65535,32768]);
});
test("fixture compaction keeps nonconsecutive ranges and exact cell identities", () => {
  const rows = Array.from({length:25},(_,i)=>({number:String(i+1),color:i===19?"Blue":"Green",position:i===19?"B":"A"}));
  const groups = compactFixtures(rows,r=>[r.color,r.position]);
  assert.equal(groups[0].label,"1 Thru 19 + 21 Thru 25");
  assert.equal(groups[0].members.length,24);
  assert.equal(groups[1].label,"20");
  assert.equal(fixtureRange(["1.1","1.10","2","3","5"]),"1.1 + 1.10 + 2 Thru 3 + 5");
  rows[19].color="Green"; rows[19].position="A";
  assert.equal(compactFixtures(rows,r=>[r.color,r.position])[0].label,"1 Thru 25");
});
test("same displayed values with different sources can be kept separate", () => {
  const rows=[{number:"1",value:80,source:"Palette 12"},{number:"2",value:80,source:"absolute"}];
  assert.equal(compactFixtures(rows,r=>r.value).length,1);
  assert.equal(compactFixtures(rows,r=>[r.value,r.source]).length,2);
});
const {compactTrackColumns,trackEditTarget}=require("../desk/ui/sheets.js");
test("tracking groups entire fixture bundles across displayed attributes and hidden history",()=>{
  const units=Array.from({length:25},(_,n)=>["cyan","pan"].map(attribute=>({
    kind:"fixture",id:`unit-${n+1}`,number:String(n+1),attribute,type:"Wash",editable:true,physical:null
  }))).flat();
  const cue=(set=[])=>({set,block:false});
  const sheet={units,cues:[cue(units.map((_,i)=>[i,100,null])),cue([[38,200,null],[39,300,null]]),cue()]};
  const states=trackedRows(sheet);
  const cols=compactTrackColumns(sheet,states,false,true);
  assert.equal(cols.length,4);
  assert.equal(cols[0].label,"1 Thru 19 + 21 Thru 25");
  assert.equal(cols[2].label,"20");
  const target=trackEditTarget(cols,0,0,sheet);
  assert.equal(target.attribute,"cyan");
  assert.equal(target.numbers.length,24);
  assert(!target.numbers.includes("20"));
  assert.equal(trackEditTarget(cols,0,1,sheet),null);
  const expanded=compactTrackColumns(sheet,states,false,true,new Set([cols[0].bundle]));
  assert.equal(expanded.length,50);
  assert.equal(new Set(expanded.flatMap(c=>c.indices)).size,50);
});
test("group columns never compact or edit as fixed fixtures; sources distinguish identical history",()=>{
  const units=[{kind:"group",id:"g",number:"201",attribute:"dimmer",editable:false},
    ...["1","2"].map(n=>({kind:"fixture",id:n,number:n,type:"Spot",attribute:"dimmer",editable:true}))];
  const sheet={units,cues:[{set:[[0,{constant:100},null],[1,100,null],[2,100,null]],sources:[[1,{id:"a"}],[2,{id:"b"}]],block:false}]};
  const states=trackedRows(sheet);
  const compact=compactTrackColumns(sheet,states,false,true);
  assert.equal(compact.length,2);
  assert.equal(trackEditTarget(compact,0,0,sheet),null);
  assert.deepEqual(trackEditTarget(compact,1,1,sheet).numbers,["1","2"]);
  assert.equal(compactTrackColumns(sheet,states,true,true).length,3);
  assert.equal(trackEditTarget(compact,0,1,sheet),null);
});
