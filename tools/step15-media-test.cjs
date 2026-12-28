// The same pure JavaScript used by the sandboxed media part.
const assert = require("node:assert/strict");
const test = require("node:test");
const vm = require("node:vm");
const fs = require("node:fs");
const path = require("node:path");
const html = fs.readFileSync(path.join(__dirname,"../plugins/reference-media/media.html"),"utf8");
const script = html.match(/<script id="transport-model">([\s\S]*?)<\/script>/)[1];
const {ReferenceClock,clipAt,peakBins,stamp,checkedLayout,matchTrack}=vm.runInNewContext(script+";({ReferenceClock,clipAt,peakBins,stamp,checkedLayout,matchTrack})");
test("seek, pause and variable speed do not jump",()=>{
  const clock=new ReferenceClock();
  clock.seek(30,0);clock.play(5);
  assert.equal(clock.at(7),32);
  clock.speed(.5,7);
  assert.equal(clock.at(9),33);
  clock.pause(9);assert.equal(clock.at(100),33);
  clock.seek(120,100);clock.play(100);assert.equal(clock.at(104),122);
  clock.speed(2,104);assert.equal(clock.at(105),124);
  assert.throws(()=>clock.speed(Infinity,105));
});
test("audio and video clips share one clock with exact offsets",()=>{
  const check=(position,offset,length,active,time)=>{
    const actual=clipAt(position,offset,length);
    assert.equal(actual.active,active);assert.equal(actual.time,time);
  };
  check(5,10,20,false,0);check(10,10,20,true,0);check(15,10,20,true,5);
  check(30,10,20,false,20);check(100,10,20,false,20);check(5,0,NaN,false,0);
});
test("waveforms use both channels and stay bounded",()=>{
  const bins=Array.from(peakBins([[0,.3,.2,0],[0,.8,0,1.3]],2));
  assert.deepEqual(bins,[.8,1]);
  assert.deepEqual(Array.from(peakBins([],2)),[]);
  assert.equal(stamp(61.125),"01:01.125");
});
test("arrangements persist metadata only and reject ambiguous files",()=>{
  const t={name:"Reference.wav",size:1234,video:false,offset:60,volume:.5,muted:true,
    url:"blob:discard",bytes:[1,2],path:"/private"};
  const layout=checkedLayout({tracks:[t],notes:[{at:61.5,text:"Standby"}],timeline:"timeline-1"});
  assert(layout);
  assert(!("url" in layout.tracks[0])&&! ("bytes" in layout.tracks[0])&&! ("path" in layout.tracks[0]));
  assert.equal(matchTrack(layout,{name:t.name,size:t.size},false).offset,60);
  assert.equal(matchTrack(layout,{name:t.name,size:t.size+1},false),null);
  assert.equal(matchTrack({...layout,tracks:[...layout.tracks,...layout.tracks]},{name:t.name,size:t.size},false),null);
  assert.equal(checkedLayout({tracks:[{...t,volume:2}],notes:[]}),null);
  assert.equal(checkedLayout({tracks:[t],notes:[{at:Infinity,text:"invalid"}]}),null);
});
test("all inline scripts parse without browser side effects",()=>{
  for(const name of ["reference-media/media.html","pixelmap/map.html"]){
    const text=fs.readFileSync(path.join(__dirname,"../plugins",name),"utf8");
    for(const match of text.matchAll(/<script[^>]*>([\s\S]*?)<\/script>/g))new vm.Script(match[1]);
  }
});
