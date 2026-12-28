// The same pure JavaScript used by the sandboxed media part.
const assert = require("node:assert/strict");
const test = require("node:test");
const vm = require("node:vm");
const fs = require("node:fs");
const path = require("node:path");
const html = fs.readFileSync(path.join(__dirname,"../plugins/reference-media/media.html"),"utf8");
const script = html.match(/<script id="transport-model">([\s\S]*?)<\/script>/)[1];
const {ReferenceClock,clipAt,clipRange,peakBins,stamp,checkedLayout,matchTrack,fftMagnitudes,analyzeAudio}=vm.runInNewContext(script+";({ReferenceClock,clipAt,clipRange,peakBins,stamp,checkedLayout,matchTrack,fftMagnitudes,analyzeAudio})");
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
test("trimmed clip range and legacy arrangement defaults",()=>{
  assert.equal(clipRange(10,2,6).length,4);
  assert.equal(clipAt(5,5,10,2,6).time,2);
  assert.equal(clipAt(8,5,10,2,6).time,5);
  assert.equal(clipAt(9,5,10,2,6).active,false);
  assert.equal(clipRange(10,8,2),null);
  const t={name:"test.wav",size:5,video:false,offset:0,volume:1,muted:false};
  const layout=checkedLayout({tracks:[t],notes:[]});
  assert.equal(layout.tracks[0].trimIn,0);assert.equal(layout.tracks[0].trimOut,null);
  assert.equal(checkedLayout({tracks:[{...t,trimIn:2,trimOut:1}],notes:[]}),null);
});
test("FFT separates a synthetic test tone and bounds silent analysis",()=>{
  // Pure numerical sine test vector; no generated media or music.
  const tone=Array.from({length:1024},(_,i)=>Math.sin(2*Math.PI*32*i/1024));
  const spectrum=fftMagnitudes(tone,512);
  assert.equal(spectrum.indexOf(Math.max(...spectrum)),32);
  assert(spectrum[32]>.95&&spectrum[7]<.001);
  const silence=analyzeAudio([new Float32Array(8000)],8000);
  assert.equal(silence.transients.length,0);assert(silence.frames.length<=600);
  assert(silence.frames.every(b=>b.length===20&&b.every(v=>v===0)));
  const pulse=new Float32Array(8000);pulse.fill(.8,4000,4250);
  assert(analyzeAudio([pulse],8000).transients.some(t=>t>.3&&t<.65));
});
const geoHtml=fs.readFileSync(path.join(__dirname,"../plugins/pixelmap/map.html"),"utf8");
const {placedStrip,resamplePath,svgPoints}=vm.runInNewContext(geoHtml.match(/<script id="geometry-model">([\s\S]*?)<\/script>/)[1]+";({placedStrip,resamplePath,svgPoints})");
const plain=x=>JSON.parse(JSON.stringify(x));
test("only selected RGB fixtures enter a uniformly normalized stable-ID mapping",()=>{
  const geometry=[{id:"a",number:1,selected:true,place:{x:-2,y:0,z:2}},
    {id:"b",number:2,selected:true,place:{x:2,y:2,z:2}},
    {id:"c",number:3,selected:true,place:{x:100,y:100,z:0}},
    {id:"d",number:4,selected:false,place:{x:200,y:200,z:0}}];
  const strip=placedStrip(geometry,[{id:"a",whole:true},{id:"b",whole:true},{id:"c",whole:false},{id:"d",whole:true}]);
  assert.deepEqual(plain(strip),{targets:[{id:"a"},{id:"b"}],points:[[0,.25,.5],[1,.75,.5]]});
  assert.throws(()=>placedStrip(geometry,[]));
});
test("drawn and SVG paths preserve distance, aspect and depth",()=>{
  const path=[[0,0,.4],[1,0,.4],[1,1,.4]];
  assert.deepEqual(plain(resamplePath(path,5)),[[0,0,.4],[.5,0,.4],[1,0,.4],[1,.5,.4],[1,1,.4]]);
  assert.deepEqual(plain(svgPoints([[0,0],[100,50]],[0,0,100,50],.25,"xz")),[[0,.25,.75],[1,.25,.25]]);
  assert.throws(()=>resamplePath([[0,0,0],[0,0,0]],4));
  assert.throws(()=>svgPoints([[0,0],[110,50]],[0,0,100,50],0));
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
