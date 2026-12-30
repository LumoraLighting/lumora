// The same pure JavaScript used by the sandboxed media part.
const assert = require("node:assert/strict");
const test = require("node:test");
const vm = require("node:vm");
const fs = require("node:fs");
const path = require("node:path");
const html = fs.readFileSync(path.join(__dirname,"../plugins/reference-media/media.html"),"utf8");
const script = html.match(/<script id="transport-model">([\s\S]*?)<\/script>/)[1];
const {ReferenceClock,frameIndex,frameTime,frameSnap,boundedFrame,stepFrame,viewWindow,centeredView,viewClip,viewTicks,splitPlan,sourcePlan,clipAt,clipRange,validFades,fadeLevel,fadePlan,trimAtPlayhead,lanePlan,appendOffset,peakBins,stamp,checkedNote,checkedLayout,matchTrack,fftMagnitudes,analyzeAudio,estimateBeatGrid,scheduleClip,channelRoutes,outputChannels,exportOtio,readOtio}=vm.runInNewContext(script+";({ReferenceClock,frameIndex,frameTime,frameSnap,boundedFrame,stepFrame,viewWindow,centeredView,viewClip,viewTicks,splitPlan,sourcePlan,clipAt,clipRange,validFades,fadeLevel,fadePlan,trimAtPlayhead,lanePlan,appendOffset,peakBins,stamp,checkedNote,checkedLayout,matchTrack,fftMagnitudes,analyzeAudio,estimateBeatGrid,scheduleClip,channelRoutes,outputChannels,exportOtio,readOtio})");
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
test("prepared tracks schedule exact source offsets and shared future start time",()=>{
  const plan=scheduleClip(4,5,20,2,12,2,100);
  assert.equal(plan.when,100.5);
  assert.equal(plan.source,2);
  assert.equal(plan.length,10);
  const mid=scheduleClip(8,5,20,2,12,1,100);
  assert.equal(mid.when,100);assert.equal(mid.source,5);assert.equal(mid.length,7);
  assert.equal(scheduleClip(15,5,20,2,12,1,100),null);
  const a=scheduleClip(0,0,3,0,null,1,5),b=scheduleClip(0,0,3,0,null,1,5);
  assert.equal(a.when,b.when);
  assert.equal(outputChannels([{route:1,channels:2},{route:3,channels:2}],8),4);
  assert.equal(outputChannels([{route:2,channels:2}],2),null);
  assert.equal(outputChannels([{route:1,channels:1}],2),2);
  assert.equal(outputChannels([{route:16,channels:2}],32),null);
});
test("trimmed clip range and legacy arrangement defaults",()=>{
  assert.equal(clipRange(10,2,6).length,4);
  assert.equal(clipAt(5,5,10,2,6).time,2);
  assert.equal(clipAt(8,5,10,2,6).time,5);
  assert.equal(clipAt(9,5,10,2,6).active,false);
  assert.equal(clipRange(10,8,2),null);
  const t={name:"test.wav",size:5,video:false,offset:0,volume:1,muted:false};
  const layout=checkedLayout({tracks:[t],notes:[]});
  assert.equal(layout.tracks[0].trimIn,0);assert.equal(layout.tracks[0].trimOut,null);assert.equal(layout.tracks[0].route,1);assert.equal(layout.tracks[0].fadeIn,0);assert.equal(layout.tracks[0].fadeOut,0);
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
test("constant tempo candidates are bounded, observed, and refused for ambiguous or coarse input",()=>{
  const points=Array.from({length:24},(_,i)=>.2+i*.5+(i%3-1)*.005);
  const result=estimateBeatGrid(points,.05);
  assert(result&&Math.abs(result.bpm-120)<=.5);
  assert(result.beats.every(at=>points.includes(at)));
  assert.equal(estimateBeatGrid(points,.5),null);
  assert.equal(estimateBeatGrid(points.slice(0,5),.05),null);
  assert.equal(estimateBeatGrid([0,.27,.87,1.1,1.9,2.12,2.82,3.8,4.4,4.77,5.9,6.04],.05),null);
});
const geoHtml=fs.readFileSync(path.join(__dirname,"../plugins/pixelmap/map.html"),"utf8");
const {placedStrip,resamplePath,svgPoints}=vm.runInNewContext(geoHtml.match(/<script id="geometry-model">([\s\S]*?)<\/script>/)[1]+";({placedStrip,resamplePath,svgPoints})",{TextEncoder});
const plain=x=>JSON.parse(JSON.stringify(x));
test("only selected RGB fixtures enter a uniformly normalized stable-ID mapping",()=>{
  const geometry=[{id:"a",number:1,selected:true,place:{x:-2,y:0,z:2}},
    {id:"b",number:2,selected:true,place:{x:2,y:2,z:2}},
    {id:"c",number:3,selected:true,place:{x:100,y:100,z:0}},
    {id:"d",number:4,selected:false,place:{x:200,y:200,z:0}}];
  const strip=placedStrip(geometry,[{id:"a",whole:true},{id:"b",whole:true},{id:"c",whole:false},{id:"d",whole:true}]);
  assert.deepEqual(plain(strip),{targets:[{id:"a"},{id:"b"}],points:[[0,.25,.5],[1,.75,.5]]});
  assert.throws(()=>placedStrip(geometry,[]));
  const follow=placedStrip(geometry,[{id:"a",whole:true},{id:"b",whole:true}],true);
  assert.deepEqual(plain(follow),{targets:[{id:"a"},{id:"b"}],follow:{center:[0,1,2],span:4}});
  assert.equal(placedStrip(geometry,[{id:"a",whole:true}],true).follow.span,1);
});
test("drawn and SVG paths preserve distance, aspect and depth",()=>{
  const path=[[0,0,.4],[1,0,.4],[1,1,.4]];
  assert.deepEqual(plain(resamplePath(path,5)),[[0,0,.4],[.5,0,.4],[1,0,.4],[1,.5,.4],[1,1,.4]]);
  assert.deepEqual(plain(svgPoints([[0,0],[100,50]],[0,0,100,50],.25,"xz")),[[0,.25,.75],[1,.25,.25]]);
  assert.throws(()=>resamplePath([[0,0,0],[0,0,0]],4));
  assert.throws(()=>svgPoints([[0,0],[110,50]],[0,0,100,50],0));
});
test("OTIO metadata round trips, respects time ranges and refuses unsupported edits",()=>{
  const t={name:"Silence.wav",size:1234,video:false,offset:2.5,trimIn:.2,trimOut:1.5,volume:.7,muted:false,route:2,fadeIn:.25,fadeOut:.5};
  const layout={tracks:[t],notes:[{at:3,text:"Standby"}],timeline:"line"};
  const doc=exportOtio(layout,[3]);
  assert.equal(doc.OTIO_SCHEMA,"Timeline.1");
  assert.equal(doc.tracks.children[0].children[0].OTIO_SCHEMA,"Gap.1");
  const clip=doc.tracks.children[0].children[1];
  assert.equal(clip.media_reference.OTIO_SCHEMA,"MissingReference.1");
  assert(!JSON.stringify(doc).includes("target_url"));
  const files=[{name:t.name,size:t.size,video:false,duration:3}];
  const imported=plain(readOtio(doc,files));
  assert.equal(imported.tracks[0].offset,2.5);assert.equal(imported.tracks[0].trimIn,.2);
  assert(Math.abs(imported.tracks[0].trimOut-1.5)<1e-8);assert.equal(imported.tracks[0].route,2);assert.equal(imported.tracks[0].fadeIn,.25);assert.equal(imported.tracks[0].fadeOut,.5);
  assert.deepEqual(imported.notes,layout.notes);
  // An external reference is metadata only; even its URL is not consulted.
  clip.media_reference={OTIO_SCHEMA:"ExternalReference.1",target_url:"https://example.invalid/no-fetch.wav"};
  assert.equal(readOtio(doc,files).tracks[0].name,t.name);
  assert.throws(()=>readOtio(doc,[]));
  assert.throws(()=>readOtio(doc,[...files,...files]));
  clip.metadata.lumora.fadeIn=2;assert.throws(()=>readOtio(doc,files));clip.metadata.lumora.fadeIn=.25;
  clip.effects=[{OTIO_SCHEMA:"LinearTimeWarp.1"}];
  assert.throws(()=>readOtio(doc,files));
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

test("audio fades follow trimmed clip time and reject invalid or overlapping values",()=>{
  assert.equal(fadeLevel(0,10,2,4),0);
  assert.equal(fadeLevel(1,10,2,4),.5);
  assert.equal(fadeLevel(4,10,2,4),1);
  assert.equal(fadeLevel(8,10,2,4),.5);
  assert.equal(fadeLevel(10,10,2,4),0);
  assert.equal(fadeLevel(11,10,0,0),0);
  assert.equal(fadeLevel(0,10,0,0),1);
  assert.equal(validFades(3,3,6),true);
  assert.equal(validFades(4,3,6),false);
  assert.equal(validFades(-1,0,6),false);
  assert.equal(validFades(NaN,0,6),false);
  assert.equal(validFades("1",0,6),false);
  const t={name:"Silent.wav",size:20,video:false,offset:0,volume:.5,muted:false,trimIn:2,trimOut:6};
  assert.equal(checkedLayout({tracks:[{...t,fadeIn:3,fadeOut:2}],notes:[]}),null);
});
test("sample-aligned envelopes use absolute audio-clock time at start, seek and speed",()=>{
  assert.deepEqual(plain(fadePlan(0,10,2,4,2,100)),[
    {at:100,level:0},{at:101,level:1},{at:103,level:1},{at:105,level:0}]);
  assert.deepEqual(plain(fadePlan(1,10,2,4,1,100)),[
    {at:100,level:.5},{at:101,level:1},{at:105,level:1},{at:109,level:0}]);
  assert.deepEqual(plain(fadePlan(8,10,2,4,.5,100)),[{at:100,level:.5},{at:104,level:0}]);
  assert.deepEqual(plain(fadePlan(0,4,2,2,1,0)),[{at:0,level:0},{at:2,level:1},{at:4,level:0}]);
  assert.deepEqual(plain(fadePlan(0,4,0,0,1,0)),[{at:0,level:1}]);
  assert.equal(fadePlan(4,4,0,0,1,0),null);
  assert.equal(fadePlan(0,4,3,2,1,0),null);
});
test("playhead trims preserve source alignment, reject exterior playheads and protect fades",()=>{
  const edited=trimAtPlayhead(13,10,20,2,12,"in",1,1);
  assert.deepEqual(plain(edited),{offset:13,trimIn:5,trimOut:12});
  assert.equal(clipAt(15,10,20,2,12).time,clipAt(15,edited.offset,20,edited.trimIn,edited.trimOut).time);
  assert.deepEqual(plain(trimAtPlayhead(13,10,20,2,null,"out",1,1)),{offset:10,trimIn:2,trimOut:5});
  assert.equal(trimAtPlayhead(10,10,20,2,12,"in"),null);
  assert.equal(trimAtPlayhead(20,10,20,2,12,"out"),null);
  assert.equal(trimAtPlayhead(19,10,20,2,12,"in",1,1),null);
  assert.equal(trimAtPlayhead(11,10,20,2,12,"out",1,1),null);
});

test("sequential lane plan sorts clips, preserves gaps and rejects overlap or mixed media",()=>{
  const a={name:"A",lane:2,video:false,offset:1,duration:5,trimIn:1,trimOut:3};
  const b={name:"B",lane:2,video:false,offset:4,duration:2,trimIn:0,trimOut:null};
  const c={name:"C",lane:4,video:true,offset:0,duration:3,trimIn:0,trimOut:null};
  const d={name:"D",lane:4,video:true,offset:3,duration:2,trimIn:0,trimOut:null};
  const plan=lanePlan([d,b,a,c]);assert.deepEqual(Array.from(plan.keys()),[2,4]);
  assert.deepEqual(plain(plan.get(2).map(x=>[x.clip.name,x.start,x.end])),[["A",1,3],["B",4,6]]);
  assert.equal(appendOffset([d,b,a,c],2),6);assert.equal(appendOffset([d,b,a,c],4),5);assert.equal(appendOffset([d,b,a,c],8),0);
  assert(lanePlan([a,{...b,offset:3}]));
  assert.equal(lanePlan([a,{...b,offset:2.99}]),null);
  assert.equal(lanePlan([a,{...b,video:true}]),null);
  assert.equal(lanePlan([c,{...d,lane:5}]),null);
  assert.equal(lanePlan([{...a,duration:NaN}]),null);
  assert.equal(lanePlan([{...a,lane:9}]),null);
});
test("multi-clip OTIO round trip preserves lane IDs, leading and interior gaps, trim and fades",()=>{
  const base={size:123,video:false,volume:.8,muted:false,route:1,trimIn:0,trimOut:2,fadeIn:.25,fadeOut:.25};
  const tracks=[
    {...base,name:"A.wav",lane:3,offset:1},
    {...base,name:"B.wav",lane:3,offset:4},
    {...base,name:"C.webm",lane:6,offset:0,video:true},
    {...base,name:"D.webm",lane:6,offset:2,video:true}
  ];
  const layout={tracks,notes:[],timeline:""};
  const doc=exportOtio(layout,[5,5,5,5]);
  assert.equal(doc.tracks.children.length,2);
  assert.deepEqual(plain(doc.tracks.children[0].children.map(c=>c.OTIO_SCHEMA)),["Gap.1","Clip.1","Gap.1","Clip.1"]);
  assert.deepEqual(plain(doc.tracks.children[1].children.map(c=>c.OTIO_SCHEMA)),["Clip.1","Clip.1"]);
  const files=tracks.map(t=>({...t,duration:5}));
  assert.deepEqual(plain(readOtio(doc,files)),plain(checkedLayout(layout)));
  assert.equal(checkedLayout({tracks:[tracks[0],{...tracks[1],offset:2}],notes:[]}),null);
  assert.equal(checkedLayout({tracks:[tracks[0],{...tracks[2],lane:3}],notes:[]}),null);
  assert.equal(checkedLayout({tracks:[tracks[2],{...tracks[3],lane:7}],notes:[]}),null);
  assert.throws(()=>exportOtio({tracks:[{...tracks[0],trimOut:null},tracks[1]],notes:[]},[5,5]));
  doc.tracks.children[1].metadata.lumora.lane=3;assert.throws(()=>readOtio(doc,files));
  doc.tracks.children[1].metadata.lumora.lane=6;
  doc.tracks.children[0].children.push(doc.tracks.children[0].children[1]);
  assert.throws(()=>readOtio(doc,files));
});

test("rational frame grid and directional stepping stay exact across long timelines",()=>{
  assert.equal(frameTime(30000,"29.97"),1001);
  assert.equal(frameTime(30000,"29.97df"),1001);
  assert.equal(frameTime(24000,"23.976"),1001);
  assert.equal(frameTime(90000,"25"),3600);
  for(const rate of ["23.976","24","25","29.97","29.97df","30"]){
    for(const n of [0,1,29,1000,107892,2592000]){
      const seconds=frameTime(n,rate);
      assert.equal(frameIndex(seconds,rate),n);
      assert.equal(frameIndex(seconds,rate,"floor"),n);
      assert.equal(frameIndex(seconds,rate,"ceil"),n);
      assert.equal(stepFrame(seconds,rate,1,200000),frameTime(n+1,rate));
      assert.equal(stepFrame(seconds,rate,-1,200000),frameTime(Math.max(0,n-1),rate));
    }
  }
  assert.equal(stepFrame(.015,"25",1,5),.04);
  assert.equal(stepFrame(.015,"25",-1,5),0);
  assert.equal(boundedFrame(1.019,"25",1.019),1);
  assert.equal(frameSnap(1.001,"25","ceil"),1.04);
  assert.equal(frameIndex(-1,"25"),null);
  assert.equal(frameIndex(Infinity,"25"),null);
  assert.equal(frameTime(1.5,"25"),null);
  assert.equal(frameTime(1,"constructor"),null);
  assert.equal(frameIndex(1,"25","bad"),null);
});
test("editing grid settings round trip in metadata, old layouts remain unsnapped",()=>{
  const t={name:"Silence.wav",size:5,video:false,offset:.12,volume:1,muted:false};
  const old=checkedLayout({tracks:[t],notes:[]});
  assert.equal(old.editRate,"25");assert.equal(old.snapFrames,false);
  const layout={tracks:[t],notes:[],editRate:"29.97df",snapFrames:true};
  const doc=exportOtio(layout,[2]);
  const restored=readOtio(doc,[{...t,duration:2}]);
  assert.equal(restored.editRate,"29.97df");assert.equal(restored.snapFrames,true);
  assert(Math.abs(restored.tracks[0].offset-.12)<1e-9); // settings do not move existing clips
  assert.equal(checkedLayout({...layout,editRate:"30.1"}),null);
  assert.equal(checkedLayout({...layout,snapFrames:"true"}),null);
});

test("timeline viewport zoom, pan and centering preserve bounded time coordinates",()=>{
  assert.deepEqual(plain(viewWindow(100,4,30)),{start:30,end:55,span:25,maxStart:75});
  assert.deepEqual(plain(viewWindow(100,4,99)),{start:75,end:100,span:25,maxStart:75});
  assert.deepEqual(plain(centeredView(100,4,50)),{start:37.5,end:62.5,span:25,maxStart:75});
  assert.equal(centeredView(100,4,0).start,0);
  assert.equal(centeredView(100,4,100).start,75);
  assert.equal(viewWindow(.2,64,5).span,.2);
  assert.equal(viewWindow(100,3,7).span,100);
  assert.equal(viewWindow(NaN,4,0).span,0);
  assert.equal(viewWindow(350,64,-100).start,0);
});
test("viewport clip geometry retains fade proportions and bounded ruler ticks",()=>{
  const v=viewWindow(100,4,30);
  assert.deepEqual(plain(viewClip(25,10,v)),{left:-20,width:40});
  assert.deepEqual(plain(viewClip(50,20,v)),{left:80,width:80});
  assert.equal(viewClip(20,10,v),null);
  assert.equal(viewClip(55,1,v),null);
  assert.equal(viewClip(30,0,v),null);
  const ticks=Array.from(viewTicks(v));
  assert(ticks.length>0&&ticks.length<=12);
  assert(ticks.every(t=>t.at>=v.start&&t.at<=v.end&&t.left>=0&&t.left<=100));
  assert.equal(viewTicks(viewWindow(0,1)).length,0);
  assert(viewTicks(viewWindow(86400,64,80000)).length<=12);
});

test("split preserves source time and original fade envelope across the boundary",()=>{
  const t={duration:20,offset:10,trimIn:2,trimOut:12,fadeIn:2,fadeOut:3};
  const split=splitPlan(t,15);
  assert.deepEqual(plain(split),{left:{trimOut:7,fadeOut:0},right:{offset:15,trimIn:7,trimOut:12,fadeIn:0,fadeOut:3}});
  for(const time of [10,11,14,15,16,19.5]){
    const part=time<15?{...t,...split.left}:{...t,...split.right};
    assert.equal(clipAt(time,t.offset,t.duration,t.trimIn,t.trimOut).time,clipAt(time,part.offset,part.duration,part.trimIn,part.trimOut).time);
    const original=clipRange(t.duration,t.trimIn,t.trimOut),newRange=clipRange(part.duration,part.trimIn,part.trimOut);
    assert.equal(fadeLevel(time-t.offset,original.length,t.fadeIn,t.fadeOut),fadeLevel(time-part.offset,newRange.length,part.fadeIn,part.fadeOut));
  }
  assert.equal(splitPlan(t,11),null);assert.equal(splitPlan(t,18),null);
  assert.equal(splitPlan(t,10),null);assert.equal(splitPlan(t,20),null);
  assert.equal(splitPlan({...t,offset:NaN},15),null);
  assert(splitPlan({...t,trimOut:null,fadeOut:0},15));
});
test("one local source can restore multiple distinct clip identities and OTIO ranges",()=>{
  const a={name:"Silence.wav",size:5,video:false,offset:0,volume:.7,muted:false,lane:1,trimIn:0,trimOut:1,fadeIn:.25,fadeOut:0,clipId:11};
  const b={...a,offset:1,trimIn:1,trimOut:2,fadeIn:0,fadeOut:.25,clipId:12};
  const c={...a,offset:3,clipId:13};
  const layout={tracks:[a,b,c],notes:[]};
  const source={name:a.name,size:a.size,video:false,duration:2};
  const plan=sourcePlan(layout,[source]);assert.equal(plan.length,3);assert(plan.every(item=>item.source===source));
  assert.equal(sourcePlan(layout,[]),null);assert.equal(sourcePlan(layout,[source,{...source}]),null);
  assert.equal(sourcePlan(layout,[{...source,duration:1.5}]),null);
  assert.equal(checkedLayout({tracks:[a,{...b,clipId:11}],notes:[]}),null);
  const otio=exportOtio(layout,[2,2,2]);assert.deepEqual(plain(readOtio(otio,[source])),plain(checkedLayout(layout)));
  assert.equal(sourcePlan({tracks:[a,{...b,offset:.5}],notes:[]},[source]),null);
  assert.equal(checkedLayout({tracks:[{...a,clipId:undefined}],notes:[]}).tracks[0].clipId,1);
});
test("explicit paired audio crossfades are bounded and persist without OTIO loss",()=>{
  const base={name:"a.wav",size:5,video:false,offset:0,volume:1,muted:false,trimIn:0,trimOut:2,duration:2,lane:1,clipId:1,fadeIn:0,fadeOut:.5};
  const next={...base,name:"b.wav",clipId:2,offset:1.5,fadeIn:.5,fadeOut:0,crossfadeFrom:1};
  const layout=tracks=>({tracks,notes:[]});
  assert(lanePlan([next,base]));
  assert.equal(appendOffset([base,next],1),3.5);
  assert(checkedLayout(layout([next,base])));
  assert(sourcePlan(layout([next,base]),[base,next]));
  assert.throws(()=>exportOtio(layout([base,next]),[2,2]),/Crossfades are not supported/);
  assert.equal(fadeLevel(1.75,2,0,.5),.5);
  assert.equal(fadeLevel(.25,2,.5,0),.5);
  for(const broken of [
    {...next,crossfadeFrom:null}, {...next,crossfadeFrom:3},
    {...next,fadeIn:.4}, {...next,offset:2}, {...next,offset:0},
    {...next,trimOut:.25}, {...next,trimOut:null},
  ]){
    assert.equal(lanePlan([base,broken]),null);
    assert.equal(checkedLayout(layout([base,broken])),null);
  }
  assert.equal(lanePlan([{...base,video:true},{...next,video:true}]),null);
  const mid={...next,fadeOut:1.75};
  const third={...next,clipId:3,offset:1.75,fadeIn:1.75,crossfadeFrom:2};
  assert.equal(lanePlan([base,mid,third]),null);
  assert.equal(checkedLayout(layout([base,mid,third])),null);
});

test("rehearsal ranges preserve endpoints, reject malformed notes and keep legacy points",()=>{
  const point={at:1,text:"Standby"},range={at:2,end:4.5,text:"Scene change"};
  assert.deepEqual(plain(checkedNote(point)),point);
  assert.deepEqual(plain(checkedNote(range)),range);
  for(const end of [null,NaN,Infinity,-1,2,1.9,172801,"4"])assert.equal(checkedNote({...range,end}),null);
  assert.equal(checkedNote({...range,text:" "}),null);
  assert.equal(checkedNote({...range,text:"x".repeat(121)}),null);
  const clip={name:"Silence.wav",size:1234,video:false,offset:0,volume:.7,muted:false};
  const layout={tracks:[clip],notes:[point,range]};
  assert.deepEqual(plain(checkedLayout(layout)).notes,layout.notes);
  assert.equal(checkedLayout({...layout,notes:Array(51).fill(range)}),null);
  const doc=exportOtio(layout,[5]);
  assert.deepEqual(plain(readOtio(doc,[{name:clip.name,size:clip.size,video:false,duration:5}])).notes,layout.notes);
  doc.metadata.lumora.notes[1].end=2;
  assert.throws(()=>readOtio(doc,[{name:clip.name,size:clip.size,video:false,duration:5}]));
});

test("equal-power envelopes preserve summed squared gain and schedule bounded seek ramps",()=>{
  for(let i=0;i<=100;i++){
    const t=i/100,a=fadeLevel(1+t,2,0,1,"linear","equal-power"),b=fadeLevel(t,2,1,0,"equal-power","linear");
    assert(Math.abs(a*a+b*b-1)<1e-12);
  }
  const points=fadePlan(.25,2,1,1,2,100,"equal-power","equal-power");
  assert(Math.abs(points[0].level-Math.sin(Math.PI/8))<1e-12);
  assert(points.length<=66);assert.equal(points.at(-1).at,100.875);assert.equal(points.at(-1).level,0);
  assert(points.every((p,i)=>!i||p.at>points[i-1].at));
  assert.equal(fadePlan(0,2,1,1,1,0,"bogus"),null);
});
test("explicit discrete channel maps preserve order, mute channels and reject invalid routes",()=>{
  const plain=v=>JSON.parse(JSON.stringify(v));
  assert.deepEqual(plain(channelRoutes({route:1,channels:4,routeMap:[4,0,1,7]})),[4,0,1,7]);
  assert.equal(outputChannels([{route:1,channels:4,routeMap:[4,0,1,7]}],8),7);
  for(const routeMap of [[1,1],[0,0],[1,17],[1],["1",2],[]])assert.equal(channelRoutes({route:1,channels:2,routeMap}),null);
  assert.equal(outputChannels([{route:1,channels:2,routeMap:[1,8]}],2),null);
  const a={name:"a.wav",size:5,video:false,offset:0,volume:1,muted:false,trimIn:0,trimOut:2,lane:1,clipId:1,fadeIn:0,fadeOut:.5,fadeOutCurve:"equal-power",routeMap:[2,1]};
  const b={...a,name:"b.wav",clipId:2,offset:1.5,fadeIn:.5,fadeOut:0,fadeInCurve:"equal-power",crossfadeFrom:1};
  const layout={tracks:[a,b],notes:[]};
  const checked=checkedLayout(layout);
  assert.deepEqual(plain(checked.tracks[0].routeMap),[2,1]);assert.equal(checked.tracks[1].fadeInCurve,"equal-power");
  assert.equal(checkedLayout({tracks:[a,{...b,fadeInCurve:"linear"}],notes:[]}),null);
  assert.equal(checkedLayout({tracks:[{...a,routeMap:[1,1]}],notes:[]}),null);
  const solo={...a,fadeOut:.5};const doc=exportOtio({tracks:[solo],notes:[]},[2]);
  const restored=readOtio(doc,[{...solo,duration:2}]);assert.deepEqual(plain(restored.tracks[0].routeMap),[2,1]);assert.equal(restored.tracks[0].fadeOutCurve,"equal-power");
});
