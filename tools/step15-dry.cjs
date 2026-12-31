// Integration smoke: local synthetic RGBW fixture, never --send.
// Optional --browser tests the actual sandboxed canvas with silent WAV data.
const assert=require("node:assert/strict");
const fs=require("node:fs"), os=require("node:os"), path=require("node:path"), net=require("node:net");
const {spawn,spawnSync}=require("node:child_process");
const dgram=require("node:dgram");
const root=path.resolve(__dirname,"..");
const wait=ms=>new Promise(resolve=>setTimeout(resolve,ms));
async function eventually(fn,description){
  let last;
  for(let i=0;i<120;i++){try{last=await fn();if(last)return last;}catch(e){last=e.message;}await wait(100);}
  throw Error("Timed out: "+description+" ("+JSON.stringify(last)+")");
}
async function freePort(){
  const s=net.createServer();await new Promise(r=>s.listen(0,"127.0.0.1",r));
  const port=s.address().port;await new Promise(r=>s.close(r));return port;
}
async function freeUdpPort(){
  const socket=dgram.createSocket("udp4");
  try{
    await new Promise((resolve,reject)=>{socket.once("error",reject);socket.bind(0,"127.0.0.1",resolve);});
    return socket.address().port;
  }finally{socket.close();}
}
async function positionPacket(port,packet){
  const socket=dgram.createSocket("udp4");
  try{await new Promise((resolve,reject)=>socket.send(Buffer.from(JSON.stringify(packet)),port,"127.0.0.1",e=>e?reject(e):resolve()));}
  finally{socket.close();}
}
function psnChunk(id,body,nested=false){
  const head=Buffer.alloc(4);head.writeUInt16LE(id,0);head.writeUInt16LE(body.length|(nested?0x8000:0),2);
  return Buffer.concat([head,body]);
}
function psnData(frame,timestamp,id,x,y,z,validity=1){
  const head=Buffer.alloc(12);head.writeBigUInt64LE(BigInt(timestamp),0);head[8]=2;head[9]=2;head[10]=frame;head[11]=1;
  const pos=Buffer.alloc(12);[x,y,z].forEach((value,i)=>pos.writeFloatLE(value,i*4));
  const status=Buffer.alloc(4);status.writeFloatLE(validity);
  const marker=psnChunk(id,Buffer.concat([psnChunk(0,pos),psnChunk(3,status)]),true);
  return psnChunk(0x6755,Buffer.concat([psnChunk(0,head),psnChunk(1,marker,true)]),true);
}
async function sendPsn(socket,port,raw){
  await new Promise((resolve,reject)=>socket.send(raw,port,"127.0.0.1",e=>e?reject(e):resolve()));
}
function nativeFrame(token,seq,w,h,rgba){
  const head=Buffer.alloc(48);head.write("LMP1",0,"ascii");Buffer.from(token,"hex").copy(head,4);Buffer.from("f".repeat(32),"hex").copy(head,20);
  head.writeBigUInt64BE(BigInt(seq),36);head.writeUInt16BE(w,44);head.writeUInt16BE(h,46);
  return Buffer.concat([head,Buffer.alloc(w*h*4,Buffer.from(rgba))]);
}
async function nativeConnection(port){
  return new Promise((resolve,reject)=>{const socket=net.createConnection({host:"127.0.0.1",port},()=>resolve(socket));socket.once("error",reject);});
}
function wav(){
  // Silence, not music or a downloaded asset. 3 seconds, 1 channel, 8 kHz.
  const length=48000,b=Buffer.alloc(44+length);
  b.write("RIFF",0);b.writeUInt32LE(length+36,4);b.write("WAVEfmt ",8);
  b.writeUInt32LE(16,16);b.writeUInt16LE(1,20);b.writeUInt16LE(1,22);
  b.writeUInt32LE(8000,24);b.writeUInt32LE(16000,28);b.writeUInt16LE(2,32);
  b.writeUInt16LE(16,34);b.write("data",36);b.writeUInt32LE(length,40);return b;
}
// Authored synthetic solid-red 16x16, 5 fps, 12 seconds, silent VP8/WebM.
// Generated with ffmpeg lavfi color, contains no third-party media.
const syntheticVideo=()=>Buffer.from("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","base64");
// A mapping kept in a file works on the page as an inline one does.
async function mappingInAFile(pixel,{send,status,state,storeMapping,mapping}){
  const apply=async(data,ready)=>{
    const reference=storeMapping(data);
    await pixel.locator("#mapping").fill(JSON.stringify(reference));
    await pixel.getByRole("button",{name:"Validate & apply mapping"}).click();
    await eventually(async()=>{const s=await status();return s?.file?.pixel_file===reference.pixel_file&&!s.error&&await ready(s);},"mapping from a file: "+JSON.stringify(data.stream_input??data.renderer));
  };
  const stream={...mapping,layers:[{kind:"stream"}]};
  await apply({...stream,stream_input:"tcp",tracking_transform:{axes:[1,-3,2],offset:[1,2,3]}},async()=>await pixel.locator("#nativeMedia").isVisible()&&
    !await pixel.locator("#browserMedia").isVisible()&&await pixel.getByRole("button",{name:"Start native receiver"}).isEnabled());
  assert.equal(await pixel.locator("#streamInput").inputValue(),"tcp");
  assert.equal(await pixel.locator("#trackerAxes").inputValue(),"1,-3,2");
  assert.equal(await pixel.locator("#trackerOffset").inputValue(),"1,2,3");
  assert(await pixel.locator("#streamInput").isDisabled(),"the reference cannot be edited by the dropdown");
  await apply({...stream,stream_input:"file"},async()=>await pixel.locator("#fileMedia").isVisible()&&
    !await pixel.locator("#browserMedia").isVisible()&&await pixel.getByRole("button",{name:"Play / Jump"}).isEnabled());
  await apply({...mapping,stream_input:"multiple",loss:"layer",layers:[{kind:"stream",source:"front"},{kind:"stream",source:"back"}]},
    async()=>await pixel.locator("#names").isVisible()&&await pixel.getByRole("button",{name:"Play / Jump"}).isEnabled()&&
      await pixel.locator("#movieLoss").inputValue()==="layer");
  await pixel.locator("#movieName").fill("back");
  await pixel.locator("#moviePath").fill("/nonexistent/synthetic.webm");
  await pixel.getByRole("button",{name:"Play / Jump"}).click();
  await eventually(async()=>(await state()).parts.pixelmap.settings?._session_movie_1?.name==="back","second source of a file mapping plays in its own slot");
  await apply({...mapping,renderer:"distributed"},async()=>await pixel.locator("#renderer").inputValue()==="distributed"&&
    await pixel.locator("#distributedControls").isVisible());
  await pixel.getByRole("button",{name:"Add strip/grid"}).click();
  assert.match(await pixel.locator("#message").textContent(),/kept in a file/);
  await send({mapping,_session_movie_1:null,_session_arm:null});
  await eventually(async()=>{const s=await status();return !s?.error&&!s.file&&!s.source.required&&!s.distributed.required;},"inline mapping again");
}
const bytes=value=>Buffer.byteLength(JSON.stringify(value));
// Connect leaves room for what each input still sends, and Play and Pause send
// exactly what the desk takes.
async function inputsAndSettings({page,add,sent,holds,token}){
  const hex="f".repeat(32),mapping={renderer:"distributed",stream_input:"file",layers:[{kind:"stream"}]};
  const feed=(settings,shows)=>page.evaluate(([settings,shows,token])=>{
    window.sets.length=0;
    window.feed({settings,shows:{rig:[],pixels:4096,preview:[],arm:token,distributed:{required:true,token,workers:[]},...shows}});
  },[settings,shows,token]);
  const padded=(settings,size)=>({...settings,filler:"x".repeat(size-bytes({...settings,filler:""}))});
  await add(16);
  await feed({mapping},{source:{required:false}});
  await page.locator("#startWorkers").click();
  const workers=(await sent(page))[0]._session_workers;
  await page.locator("#stopWorkers").click();
  // For each input, the largest thing the session sends after Connect.
  const source=(input)=>({source:{required:true,input,token}});
  const command=path=>({token:hex,id:hex,input:"file",address:"",sender:-1,camera:-1,path,width:64,height:64,seconds:0,crop:null,loop:false,paused:false});
  const names=["front","back","left","right"];
  const later={
    browser:[mapping,source("browser"),{_session_frame:{token,publisher:token,seq:9,raster:{width:16,height:16,rgba:"A".repeat(1368)}}}],
    tcp:[mapping,source("tcp"),{_session_media_receiver:{token,port:9463}}],
    file:[mapping,source("file"),{_session_video:command("/"+"p".repeat(127))}],
    multiple:[{...mapping,layers:names.map(name=>({kind:"stream",source:name}))},source("multiple"),
      Object.fromEntries(names.map((name,i)=>["_session_movie_"+i,{token,name,command:command("/"+"p".repeat(99))}]))],
    placements:[mapping,{source:{required:false},geometry:{required:true,token,ids:["pixel-one","pixel-two"]}},
      {_session_geometry:{token,publisher:token,seq:9,places:[["pixel-one",4.5,2,6],["pixel-two",-4.5,2,6]]}}],
    tracker:[mapping,{source:{required:false},tracking:{required:true,token,ids:["201"],port:null}},
      {_session_tracking:{token,port:56565,protocol:"psn",interface:"192.168.100.10",sender:"192.168.100.20",group:"236.10.10.10"}}],
  };
  for(const [name,[applied,shows,message]] of Object.entries(later)){
    const room=8192-bytes(message)-bytes({_session_workers:workers});
    for(const [size,connects] of [[room+10,false],[room-800,true]]){
      // The size is of the settings before the workers and the message are added.
      await add(16);
      await feed(padded({mapping:applied},size),shows);
      await page.locator("#startWorkers").click();
      assert.equal((await sent(page)).length,connects?1:0,name+" "+size+": "+await page.locator("#message").textContent());
      if(connects)await page.locator("#stopWorkers").click();
    }
  }
  // Nothing but the arm is still to be sent.
  for(const [size,connects] of [[8192-bytes({_session_workers:workers})-20,false],[8192-bytes({_session_workers:workers})-100,true]]){
    await add(16);
    await feed(padded({mapping},size),{source:{required:false}});
    await page.locator("#startWorkers").click();
    assert.equal((await sent(page)).length,connects?1:0,"arm "+size);
    if(connects)await page.locator("#stopWorkers").click();
  }
  // A command that is already there is counted as it is if it is the longer one,
  // and a short one does not take the room of the longest path.
  const long=command("/"+"p".repeat(999)),short=command("/a");
  const multi={...mapping,stream_input:"multiple",layers:[{kind:"stream",source:"front"}]};
  for(const [input,applied,current] of [["file",mapping,{_session_video:long}],
      ["multiple",multi,{_session_movie_0:{token,name:"front",command:long}}],
      ["file",mapping,{_session_video:short}]]){
    const settings={mapping:applied,...current};
    // With the long one there is 20 bytes too little for the arm, and with the
    // short one there is room for it, but not for a long path.
    const size=8192-bytes({_session_workers:workers})-(current._session_video===short?200:20);
    await add(16);
    await feed(padded(settings,size),source(input));
    await page.locator("#startWorkers").click();
    assert.equal((await sent(page)).length,0,"current command, "+input+" "+size);
    assert.match(await page.locator("#message").textContent(),/a 128-character path for each source.*--store-mapping/);
  }
  // A mapping that is already in a file is not told to go there.
  await add(16);
  await feed(padded({mapping:{pixel_file:"d".repeat(64)}},8000),{source:{required:false}});
  await page.locator("#startWorkers").click();
  const message=await page.locator("#message").textContent();
  assert.match(message,/would\. Use fewer workers\.$/);assert.doesNotMatch(message,/128-character/);
  // Play: 8192 bytes go, one more is refused and releases the output.
  await page.getByText("Local video source",{exact:true}).click();
  await feed({mapping},source("file"));
  await page.locator("#moviePath").fill("/synthetic/\u00e4.webm");
  const play=async(size)=>{
    await feed(padded({mapping,_session_arm:token},size),source("file"));
    await page.getByRole("button",{name:"Play / Jump"}).click();
    return page.evaluate(()=>window.sets);
  };
  const first=(await play(2000))[0];
  const growth=bytes({...padded({mapping,_session_arm:token},2000),...first,_session_arm:undefined})-2000;
  const fitting=await play(8192-growth);
  assert.equal(bytes({...padded({mapping,_session_arm:token},8192-growth),...fitting[0],_session_arm:undefined}),8192);
  assert(fitting[0]._session_video,"a command that fits is sent");
  // The desk itself draws the line in the same place.
  const full={...padded({mapping,_session_arm:token},8192-growth),...fitting[0]};delete full._session_arm;
  assert.equal(await holds(full),true);
  assert.equal(await holds({...full,filler:full.filler+"x"}),false);
  assert.deepEqual(await play(8192-growth+1),[{_session_arm:null}]);
  assert.match(await page.locator("#message").textContent(),/would be 8193 bytes.*Output released/);
  // The buttons still belong to the source that is playing, not the refused one.
  const old=(await play(2000))[0]._session_video.id;
  assert.deepEqual(await play(8192),[{_session_arm:null}]);
  await feed({mapping},source("file"));
  await page.getByRole("button",{name:"Pause"}).click();
  assert.equal((await page.evaluate(()=>window.sets))[0]._session_video.id,old);
  // Resume is a byte longer than Pause: what does not fit changes nothing.
  const playing=(await play(2000))[0]._session_video;
  await feed(padded({mapping,_session_video:playing},8192),source("file"));
  await page.getByRole("button",{name:"Pause"}).click();
  const paused=(await page.evaluate(()=>window.sets))[0]._session_video;
  assert.equal(paused.paused,true,"Pause makes the settings shorter and goes");
  await feed(padded({mapping,_session_video:paused},8192),source("file"));
  await page.getByRole("button",{name:"Resume"}).click();
  assert.deepEqual(await page.evaluate(()=>window.sets),[]);
  assert.equal(await page.locator("#moviePause").textContent(),"Resume");
  assert.doesNotMatch(await page.locator("#message").textContent(),/Output released/);
  await feed({mapping,_session_video:paused},source("file"));
  await page.getByRole("button",{name:"Resume"}).click();
  assert.equal((await page.evaluate(()=>window.sets))[0]._session_video.paused,false,"Resume again resumes");
  // Stop goes however full the settings are.
  await feed(padded({mapping},8300),source("file"));
  await page.locator("#movieStop").click();
  assert.equal((await page.evaluate(()=>window.sets))[0]._session_video,null);
  // A new file takes the button back to Pause.
  const started=(await play(2000))[0]._session_video;
  await feed({mapping,_session_video:started},source("file"));
  await page.getByRole("button",{name:"Pause"}).click();
  assert.equal(await page.locator("#moviePause").textContent(),"Resume");
  await play(2000);
  assert.equal(await page.locator("#moviePause").textContent(),"Pause","a new file is not paused");
}
// What the page does with a reference in its editor.
async function fileInEditor(page,token){
  const reference={pixel_file:"d".repeat(64)},inline={renderer:"cpu",strips:[],layers:[]};
  const feed=(settings,file)=>page.evaluate(([settings,file,token])=>window.feed({settings,shows:{pixels:1,preview:[],arm:token,file,
    rig:[{id:"u",number:1,kind:"k",whole:true,cells:[1,2]}],distributed:{required:false},source:{required:false}}}),[settings,file,token]);
  const value=id=>page.locator("#"+id).inputValue(),disabled=()=>Promise.all(["renderer","movieLoss","streamInput"].map(id=>page.locator("#"+id).isDisabled()));
  await feed({mapping:reference},{pixel_file:"e".repeat(64),renderer:"distributed",stream_input:"tcp",loss:"layer",axes:[3,2,1],offset:[4,5,6]});
  assert.deepEqual([await value("renderer"),await value("streamInput"),await value("movieLoss"),await value("trackerAxes")],
    ["cpu","browser","all","1,2,3"],"what another file holds is not shown");
  assert.deepEqual(await disabled(),[true,true,true]);
  assert.match(await page.locator("#workerDraftStatus").textContent(),/–16 paired workers/);
  // Every tool that edits the draft says that a file is not edited here.
  const edits={trackerTransform:"click",bindMarker:"click",unbindMarker:"click",movieLoss:"change",streamInput:"change",
    renderer:"change",addStream:"click",append:"click",byDensity:"click",addShader:"click",zoneAdd:"click",addText:"click",calibration:"file"};
  const before=await value("mapping");
  for(const [id,how] of Object.entries(edits)){
    await page.evaluate(()=>{document.getElementById("message").textContent="";document.getElementById("textLayer").value="A";});
    if(how==="file")await page.locator("#"+id).setInputFiles({name:"c.json",mimeType:"application/json",buffer:Buffer.from(JSON.stringify({types:{k:{spectra:{}}}}))});
    else await page.evaluate(([id,how])=>document.getElementById(id)["on"+how](),[id,how]);
    await eventually(async()=>/kept in a file/.test(await page.locator("#message").textContent()),id+" on a reference");
    assert.equal(await value("mapping"),before,id);
  }
  // A draft that is being written is not put back by news about the file.
  await page.locator("#mapping").fill(JSON.stringify(inline));
  assert.deepEqual(await disabled(),[false,false,false]);
  await feed({mapping:reference},null);
  assert.deepEqual(await disabled(),[false,false,false]);
  await page.locator("#mapping").fill(JSON.stringify(reference));
  assert.deepEqual(await disabled(),[true,true,true]);
  await page.locator("#mapping").fill(JSON.stringify({...inline,types:{padding:"x".repeat(7600)}}));
  await page.evaluate(()=>document.getElementById("addShader").onclick());
  assert.match(await page.locator("#message").textContent(),/exceeds .* bytes.*pixelmap\.py --store-mapping/);
  await page.close();
}
// The pages alone, with a made-up desk, then what they send against the real one.
async function workersAndSettings(browser,{send,state,base,errors,mapping}){
  // Whether the desk takes these as all the settings of the plugin.
  const holds=async(settings)=>{
    await send(Object.fromEntries(Object.keys((await state()).parts.pixelmap.settings??{}).map(key=>[key,null])));
    const r=await fetch(base+"/part",{method:"POST",headers:{"Content-Type":"application/json","Origin":base},body:JSON.stringify({plugin:"pixelmap",set:settings})});
    const answer=await r.json(),taken=r.ok&&!answer.error;
    await send({...Object.fromEntries(Object.keys(settings).map(key=>[key,null])),mapping});
    return taken;
  };
  const open=async(name)=>{
    const page=await browser.newPage();page.on("pageerror",e=>errors.push(name+": "+e));
    await page.setContent("<script>window.sets=[];window.lumora={on:f=>window.feed=f,set:v=>window.sets.push(v)}</script>"+
      fs.readFileSync(path.join(root,"plugins/pixelmap",name),"utf8"));
    return page;
  };
  const token="a".repeat(32),sent=async(page)=>page.evaluate(()=>window.sets.filter(s=>s._session_workers));
  const page=await open("map.html");
  const show=async(settings)=>page.evaluate(([settings,token])=>window.feed({settings,shows:{rig:[],pixels:4096,preview:[],arm:token,
    distributed:{required:true,token,workers:[]},source:{required:true,input:"browser",token}}}),[settings,token]);
  const add=async(count)=>{
    await page.locator("#clearWorkers").click();
    for(let i=1;i<=count;i++){
      await page.locator("#workerAddress").fill("192.168.100."+(100+i));
      await page.locator("#workerFingerprint").fill("b".repeat(64));
      await page.locator("#workerToken").fill("c".repeat(64));
      await page.locator("#addWorker").click();
    }
  };
  const listed=async()=>(await page.locator("#workerDraftStatus").textContent()).split(" · ").length;
  // The desk takes these workers and a browser video frame of the largest size.
  const accepted=async(data,workers)=>{
    const frame={token,publisher:token,seq:Number.MAX_SAFE_INTEGER,raster:{width:16,height:16,rgba:Buffer.alloc(1024,255).toString("base64")}};
    await send({mapping:data,_session_workers:workers,_session_frame:frame,_session_arm:token});
    await send({mapping,_session_workers:null,_session_frame:null,_session_arm:null});
  };
  const reference={pixel_file:"d".repeat(64)};
  await show({mapping:reference});
  await page.getByText("Distributed render workers",{exact:true}).click();
  await add(17);
  assert.equal(await listed(),16);
  assert.match(await page.locator("#message").textContent(),/Maximum sixteen/);
  await page.locator("#startWorkers").click();
  const connected=await sent(page);
  assert.equal(connected.length,1);assert.equal(connected[0]._session_workers.workers.length,16);
  await accepted(reference,connected[0]._session_workers);
  await page.locator("#stopWorkers").click();
  await inputsAndSettings({page,add,sent,holds,token});
  await page.close();
  await fileInEditor(await open("map.html"),token);
  const nodes=await open("nodes.html");
  await nodes.evaluate(reference=>window.feed({settings:{mapping:reference},tempo:120}),reference);
  assert.match(await nodes.locator("#error").textContent(),/kept in a file/);
  await nodes.locator("#add").click();
  await nodes.locator("#apply").click();
  assert.match(await nodes.locator("#error").textContent(),/kept in a file/);
  assert.equal(await nodes.evaluate(()=>window.sets.length),0);
  await nodes.close();
}
async function main(){
  const home=fs.mkdtempSync(path.join(os.tmpdir(),"lumora-step15-")),port=await freePort(),base="http://127.0.0.1:"+port;
  const rig=path.join(home,"rig"),file=path.join(home,"show.json");
  fs.mkdirSync(rig);
  const write=(where,data)=>fs.writeFileSync(where,JSON.stringify(data));
  write(path.join(rig,"patch.json"),[{fixture:"pixel-one",universe:1,address:1,channels:4}]);
  write(path.join(rig,"fixtures.json"),{"pixel-one":1});
  write(path.join(rig,"cues.json"),[]);
  for(const name of ["pixelmap","reference-media"])fs.cpSync(path.join(root,"plugins",name),path.join(home,"plugins",name),{recursive:true});
  write(file,{cues:[],groups:{},presets:{},pages:[{id:"test",name:"Step 15",parts:[
    {type:"plugin:pixelmap/map",x:0,y:0,w:740,h:620},
    {type:"plugin:reference-media/transport",x:750,y:0,w:790,h:620}
  ]}]});
  // Where mappings too large for a setting are kept.
  const media=path.join(home,"media");fs.mkdirSync(media);
  const storeMapping=(data)=>{
    write(path.join(home,"draft.json"),data);
    const run=spawnSync("python3",[path.join(root,"plugins/pixelmap/pixelmap.py"),"--store-mapping",path.join(home,"draft.json")],
      {env:{...process.env,LUMORA_PIXEL_MEDIA:media},encoding:"utf8"});
    assert.equal(run.status,0,run.stderr);return JSON.parse(run.stdout);
  };
  const bin=process.env.LUMORA_PLAY||path.join(root,"target","debug",process.platform==="win32"?"lumora-play.exe":"lumora-play");
  const desk=spawn(bin,["--rig",rig,"--profile",path.join(root,"profiles/generic-rgbw.json"),"--cues",file,"--ui",String(port),"--fade","0"],
    {cwd:root,env:{...process.env,LUMORA_HOME:home,LUMORA_PIXEL_MEDIA:media},stdio:["pipe","inherit","inherit"]});
  const done=new Promise((resolve,reject)=>{desk.on("exit",resolve);desk.on("error",reject);});
  let browser;
  try{
    const state=async()=>{const r=await fetch(base+"/state");assert(r.ok);return r.json();};
    await eventually(async()=>{if(desk.exitCode!==null)throw Error("desk exited");return (await state()).units.length===1;},"startup");
    desk.stdin.write("plugin pixelmap on\nplugin reference-media on\ntimeline add Demo rate 25\nplace 1 4 2 6\nf 1\n");
    await eventually(async()=>{const u=(await state()).units[0];return u.id==="pixel-one"&&u.place?.x===4&&u.selected;}, "stable ID, placed fixture and selection");
    const status=async()=>(await state()).parts?.pixelmap?.shows;
    await eventually(async()=>{const s=await status();return s?.rig?.[0]?.id==="pixel-one"&&s;},"pixel engine rig");
    const send=async(set)=>{
      const r=await fetch(base+"/part",{method:"POST",headers:{"Content-Type":"application/json","Origin":base},body:JSON.stringify({plugin:"pixelmap",set})});
      const answer=await r.json();assert(r.ok&&!answer.error,JSON.stringify(answer));
    };
    const mapping={strips:[{targets:[{id:"pixel-one"}]}],layers:[{kind:"solid",a:[1,.5,0,0]}]};
    await send({mapping,_session_arm:null});
    const ready=await eventually(async()=>{const s=await status();return s?.pixels===1&&!s.error&&!s.armed&&s;},"unarmed pixel preview");
    const before=(await state()).units[0].levels;
    await send({_session_arm:ready.arm});
    await eventually(async()=>{const s=await state(),p=s.parts?.pixelmap?.shows;
      return p?.armed&&s.units[0].levels.magenta===32767&&s.units[0].levels.yellow===65535;},"inverted CMY 16-bit pixel output");
    assert.equal((await state()).sending,false);
    desk.stdin.write("save\n");
    await eventually(()=>Boolean(JSON.parse(fs.readFileSync(file,"utf8")).plugins?.pixelmap?.mapping),"saved mapping");
    assert(!Object.keys(JSON.parse(fs.readFileSync(file,"utf8")).plugins.pixelmap).some(k=>k.startsWith("_session_")));
    await send({_session_arm:null});
    await eventually(async()=>{const s=await state();return !s.parts?.pixelmap?.shows?.armed&&s.units[0].levels.magenta===before.magenta&&s.units[0].levels.yellow===before.yellow;},"release restores prior engine values");
    // Lease-backed sample source accepts only new session frames and never
    // resumes output on a cached frame or newly connected source.
    const streaming={...mapping,renderer:"gpu",layers:[{kind:"stream"}]};
    await send({mapping:streaming,_session_arm:null,_session_frame:null});
    const stream=await eventually(async()=>{const s=await status();return s?.source?.required&&!s.source.ready&&s;}, "stream requires active source");
    assert.equal(stream.renderer.requested,"gpu");
    assert(["cpu","gpu"].includes(stream.renderer.effective));
    if(stream.renderer.effective==="cpu")assert.match(stream.renderer.reason,/GPU unavailable|GPU render failed/);
    const frame=(seq,rgba)=>({token:stream.source.token,publisher:"a".repeat(32),seq,raster:{width:1,height:1,rgba:Buffer.from(rgba).toString("base64")}});
    await send({_session_frame:frame(0,[0,255,0,255])});
    const connected=await eventually(async()=>{const s=await status();return s?.source?.ready&&!s.armed&&s;}, "stream preview without arm");
    await send({_session_arm:connected.arm,_session_frame:frame(1,[0,255,0,255])});
    await eventually(async()=>{const s=await state();return s.parts?.pixelmap?.shows?.armed&&s.units[0].levels.cyan===65535&&s.units[0].levels.magenta===0;},"live sampled green dry output");
    await send({_session_frame:frame(2,[255,0,0,255])});
    await eventually(async()=>{const s=await state();return s.parts?.pixelmap?.shows?.armed&&s.units[0].levels.cyan===0&&s.units[0].levels.magenta===65535;},"fresh sampled red dry output");
    desk.stdin.write("save\n");
    await eventually(()=>JSON.parse(fs.readFileSync(file,"utf8")).plugins?.pixelmap?.mapping?.layers?.[0]?.kind==="stream","stream mapping saved");
    assert(!Object.keys(JSON.parse(fs.readFileSync(file,"utf8")).plugins.pixelmap).some(k=>k.startsWith("_session_")));
    await eventually(async()=>{const s=await state();return !s.parts?.pixelmap?.shows?.armed&&!s.parts?.pixelmap?.shows?.source?.ready&&s.units[0].levels.magenta===before.magenta&&s.units[0].levels.yellow===before.yellow;},"expired video lease restores underlay");
    await send({_session_frame:frame(3,[255,0,0,255]),_session_arm:connected.arm});
    await wait(450);
    assert(!(await status()).armed&&!(await status()).source.ready);
    assert.equal((await state()).saved,true,"session changes do not dirty saved show");
    // Native raw RGBA receiver lives on the same host, outside browser settings.
    const nativeMapping={...streaming,stream_input:"tcp"};
    await send({mapping:nativeMapping,_session_arm:null,_session_frame:null,_session_media_receiver:null});
    const native=await eventually(async()=>{const s=await status();return s?.source?.input==="tcp"&&!s.source.ready&&s;},"native mapping preview");
    const mediaPort=await freePort();await send({_session_media_receiver:{token:native.source.token,port:mediaPort}});
    await eventually(async()=>((await status())?.source?.port===mediaPort),"native loopback receiver started");
    const nativeSock=await nativeConnection(mediaPort);let nativeTimer;
    try{
      let seq=0,rgba=[0,255,0,255];const raw=nativeFrame(native.source.token,seq++,256,256,rgba);
      nativeSock.write(raw.subarray(0,4096));await wait(300);assert(!(await status()).source.ready,"partial native frame cannot arm");
      nativeSock.write(raw.subarray(4096));
      nativeTimer=setInterval(()=>nativeSock.write(nativeFrame(native.source.token,seq++,256,256,rgba)),200);nativeTimer.unref();
      const fresh=await eventually(async()=>{const s=await status();return s?.source?.ready&&s.source.size?.[0]===256&&!s.armed&&s;},"native 256-square preview");
      await send({_session_arm:fresh.arm});
      await eventually(async()=>{const s=await state();return s.parts?.pixelmap?.shows?.armed&&s.units[0].levels.cyan===65535&&s.units[0].levels.magenta===0;},"native green dry output");
      rgba=[255,0,0,255];await eventually(async()=>{const s=await state();return s.parts?.pixelmap?.shows?.armed&&s.units[0].levels.cyan===0&&s.units[0].levels.magenta===65535;},"native red dry output");
      desk.stdin.write("save\n");await eventually(()=>JSON.parse(fs.readFileSync(file,"utf8")).plugins?.pixelmap?.mapping?.stream_input==="tcp","native source mode persisted");
      assert(!Object.keys(JSON.parse(fs.readFileSync(file,"utf8")).plugins.pixelmap).some(k=>k.startsWith("_session_")));
    }finally{clearInterval(nativeTimer);nativeSock.destroy();}
    await eventually(async()=>{const s=await state();const p=s.parts?.pixelmap?.shows;return !p?.armed&&!p?.source?.ready&&p?.source?.port===null&&s.units[0].levels.magenta===before.magenta&&s.units[0].levels.yellow===before.yellow;},"native disconnect releases engine keys");
    const following={strips:[{targets:[{id:"pixel-one"}],follow:{center:[4,2,6],span:2}}],
      layers:[{kind:"gradient",axis:"x",a:[1,0,0,0],b:[0,0,1,0]}]};
    await send({mapping:following,_session_arm:null,_session_frame:null,_session_geometry:null});
    const geo=await eventually(async()=>{const s=await status();return s?.geometry?.required&&!s.geometry.ready&&s;},"placement lease required");
    const place=(seq,x)=>({token:geo.geometry.token,publisher:"c".repeat(32),seq,places:[["pixel-one",x,2,6]]});
    await send({_session_geometry:place(0,3)});
    const positioned=await eventually(async()=>{const s=await status();return s?.geometry?.ready&&!s.armed&&s;},"placement preview");
    await send({_session_arm:positioned.arm,_session_geometry:place(1,3)});
    await eventually(async()=>{const s=await state();return s.parts?.pixelmap?.shows?.armed&&s.units[0].levels.cyan===0&&s.units[0].levels.yellow===65535;},"placement left endpoint");
    await send({_session_geometry:place(2,5)});
    await eventually(async()=>{const s=await state();return s.parts?.pixelmap?.shows?.armed&&s.units[0].levels.cyan===65535&&s.units[0].levels.yellow===0;},"placement right endpoint");
    desk.stdin.write("save\n");
    await eventually(()=>Boolean(JSON.parse(fs.readFileSync(file,"utf8")).plugins?.pixelmap?.mapping?.strips?.[0]?.follow),"follow bounds saved");
    assert(!Object.keys(JSON.parse(fs.readFileSync(file,"utf8")).plugins.pixelmap).some(k=>k.startsWith("_session_")));
    await eventually(async()=>{const s=await state();return !s.parts?.pixelmap?.shows?.armed&&!s.parts?.pixelmap?.shows?.geometry?.ready&&s.units[0].levels.magenta===before.magenta&&s.units[0].levels.yellow===before.yellow;},"expired placement releases dry output");
    assert.equal((await state()).saved,true,"placement samples do not dirty saved show");
    const calibrated={...mapping,types:{[(await status()).rig[0].kind]:{spectra:{revision:1,reached:[true,true,true],matrix:{cyan:[.5,0,0],magenta:[0,.5,0],yellow:[0,0,.5],white:[.1,.2,.3]}}}}};
    await send({mapping:calibrated,_session_arm:null,_session_geometry:null});
    const cal=await eventually(async()=>{const s=await status();return !s?.error&&!s.geometry.required&&s.arm!==positioned.arm&&s;},"calibrated mapping validated");
    await send({_session_arm:cal.arm});
    await eventually(async()=>{const s=await state();return s.parts?.pixelmap?.shows?.armed&&s.units[0].levels.cyan===32767&&s.units[0].levels.magenta===49151&&s.units[0].levels.white===13107;},"calibrated dry RGBW output");
    const external={...following,tracking:{"pixel-one":"marker-201"}};
    await send({mapping:external,_session_arm:null,_session_tracking:null,_session_geometry:null});
    const tx=await eventually(async()=>{const s=await status();return s?.tracking?.required&&!s.geometry.required&&!s.armed&&s;}, "external tracking mapping");
    const udpPort=await freeUdpPort();
    assert.equal(tx.tracking.port,null,"no automatic network listener");
    await send({_session_tracking:{token:tx.tracking.token,port:udpPort}});
    await eventually(async()=>{const s=await status();return s.tracking?.port===udpPort&&!s.tracking.ready;},"explicit loopback receiver");
    const trackingPacket=(seq,x)=>({token:tx.tracking.token,publisher:"d".repeat(32),seq,places:[["marker-201",x,2,6]]});
    await positionPacket(udpPort,trackingPacket(0,3));
    const extReady=await eventually(async()=>{const s=await status();return s?.tracking?.ready&&!s.armed&&s;},"external marker preview");
    await send({_session_arm:extReady.arm});
    await positionPacket(udpPort,trackingPacket(1,3));
    await eventually(async()=>{const s=await state();return s.parts?.pixelmap?.shows?.armed&&s.units[0].levels.cyan===0;},"external position arms dry output");
    await positionPacket(udpPort,trackingPacket(2,5));
    await eventually(async()=>{const s=await state();return s.parts?.pixelmap?.shows?.armed&&s.units[0].levels.yellow===0;},"external marker moves mapped color");
    desk.stdin.write("save\n");
    await eventually(()=>Boolean(JSON.parse(fs.readFileSync(file,"utf8")).plugins?.pixelmap?.mapping?.tracking),"marker binding saved");
    assert(!Object.keys(JSON.parse(fs.readFileSync(file,"utf8")).plugins.pixelmap).some(k=>k.startsWith("_session_")));
    await eventually(async()=>{const s=await status();return !s.armed&&!s.tracking.ready&&s.tracking.port===null;},"lost external tracking releases output and closes receiver");
    assert.equal((await state()).saved,true,"external position packets do not dirty show");
    // Real synthetic PSN 2.x unicast packets, pinned to a single local sender.
    const psnMapping={...following,tracking:{"pixel-one":"201"}};
    const oldTracking=(await status()).tracking.token;
    await send({mapping:psnMapping,_session_arm:null,_session_tracking:null,_session_geometry:null});
    const psnSource=await eventually(async()=>{const s=await status();return s?.tracking?.ids?.[0]==="201"&&s.tracking.token!==oldTracking&&!s.armed&&s;},"numeric PSN marker mapping");
    const psnPort=await freeUdpPort(),psnSocket=dgram.createSocket("udp4");
    try{
      await new Promise((resolve,reject)=>{psnSocket.once("error",reject);psnSocket.bind(0,"127.0.0.1",resolve);});
      await send({_session_tracking:{token:psnSource.tracking.token,protocol:"psn",interface:"127.0.0.1",sender:"127.0.0.1",group:"",port:psnPort}});
      await eventually(async()=>{const s=await status();return s.tracking?.port===psnPort&&s.tracking.protocol==="psn"&&!s.tracking.ready;},"explicit PSN unicast receiver");
      await sendPsn(psnSocket,psnPort,psnData(254,100,201,3,2,6));
      const psnReady=await eventually(async()=>{const s=await status();return s?.tracking?.ready&&!s.armed&&s;},"PSN marker preview");
      await send({_session_arm:psnReady.arm});
      await sendPsn(psnSocket,psnPort,psnData(255,200,201,3,2,6));
      await eventually(async()=>{const s=await state();return s.parts?.pixelmap?.shows?.armed&&s.units[0].levels.cyan===0;},"PSN marker arms dry color");
      await sendPsn(psnSocket,psnPort,psnData(0,300,201,5,2,6));
      await eventually(async()=>{const s=await state();return s.parts?.pixelmap?.shows?.armed&&s.units[0].levels.yellow===0;},"PSN frame wrap moves color");
      await sendPsn(psnSocket,psnPort,psnData(1,400,201,5,2,6,0));
      await eventually(async()=>{const s=await status();return !s.armed&&!s.tracking.ready&&s.tracking.port===null;},"PSN hidden marker closes receiver and releases output");
    }finally{psnSocket.close();}

    await send({mapping,_session_arm:null,_session_frame:null,_session_geometry:null,_session_tracking:null});
    await eventually(async()=>{const s=await status();return !s?.error&&s?.pixels===1&&!s.source.required&&!s.geometry.required&&!s.tracking.required&&!s.armed&&s.arm!==cal.arm;}, "static mapping restored");
    const policy=(await fetch(base+"/part/reference-media/transport")).headers.get("content-security-policy");
    assert(policy.includes("media-src blob:")&&policy.includes("default-src 'none'")&&!policy.includes("connect-src"));
    if(process.argv.includes("--browser")){
      const {chromium}=require("playwright");
      browser=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})});
      const page=await browser.newPage({viewport:{width:1600,height:900}});
      const errors=[];page.on("pageerror",e=>errors.push(String(e)));
      await page.goto(base);
      const pixel=page.frameLocator('iframe[title="Pixel mapping"]');
      const media=page.frameLocator('iframe[title="Reference media"]');
      await pixel.getByRole("button",{name:"Arm mapped output (dry)"}).waitFor();
      await pixel.getByRole("button",{name:"Arm mapped output (dry)"}).click();
      await eventually(async()=>Boolean((await status())?.armed),"UI arms pixel mapping");
      await pixel.getByRole("button",{name:"Release output"}).click();
      await eventually(async()=>!(await status())?.armed,"UI releases");
      // Author an actual geometry mapping from the selected placed fixture.
      await pixel.locator("#mapping").fill(JSON.stringify({...mapping,strips:[]}));
      await pixel.getByRole("button",{name:"Add selected placed fixtures"}).click();
      const geometryDraft=JSON.parse(await pixel.locator("#mapping").inputValue());
      assert.deepEqual(geometryDraft.strips,[{targets:[{id:"pixel-one"}],points:[[.5,.5,.5]]}]);
      await pixel.getByRole("button",{name:"Validate & apply mapping"}).click();
      await eventually(async()=>{const s=await status();return !s?.error&&s?.preview?.[0]?.[0]===.5&&!s.armed;},"placed mapping validated");
      await pixel.locator("#mapping").fill(JSON.stringify({...following,strips:[]}));
      await pixel.getByRole("button",{name:"Follow selected placed fixtures"}).click();
      const followDraft=JSON.parse(await pixel.locator("#mapping").inputValue());
      assert.deepEqual(followDraft.strips,[{targets:[{id:"pixel-one"}],follow:{center:[4,2,6],span:1}}]);
      await pixel.getByRole("button",{name:"Validate & apply mapping"}).click();
      await pixel.getByRole("button",{name:"Start placement tracking"}).click();
      await eventually(async()=>Boolean((await status())?.geometry?.ready),"browser placement source");
      await pixel.getByRole("button",{name:"Arm mapped output (dry)"}).click();
      await eventually(async()=>Boolean((await status())?.armed),"browser placement output armed");
      desk.stdin.write("place 1 4.5 2 6\n");
      await eventually(async()=>{const p=await status();return p?.armed&&p.preview[0][0]===1;},"moving fixture updates source without refit");
      await pixel.getByRole("button",{name:"Stop tracking"}).click();
      await eventually(async()=>{const p=await status();return !p?.armed&&!p.geometry.ready;},"browser stops placement output");
      await pixel.getByText("External position tracking",{exact:true}).click();
      await pixel.locator("#markerId").fill("marker-201");
      await pixel.getByRole("button",{name:"Bind selected fixture"}).click();
      assert.equal(JSON.parse(await pixel.locator("#mapping").inputValue()).tracking["pixel-one"],"marker-201");
      await pixel.getByRole("button",{name:"Validate & apply mapping"}).click();
      const browserPort=await freeUdpPort();
      await pixel.locator("#trackerPort").fill(String(browserPort));
      await pixel.getByRole("button",{name:"Start receiver"}).click();
      const browserTracking=await eventually(async()=>{const s=await status();return s.tracking?.port===browserPort&&s;},"browser opens external tracking receiver");
      let externalSequence=0;
      const publishPosition=()=>positionPacket(browserPort,{token:browserTracking.tracking.token,publisher:"e".repeat(32),seq:externalSequence++,places:[["marker-201",4,2,6]]});
      await publishPosition();
      const positionTimer=setInterval(()=>publishPosition().catch(()=>{}),200);
      positionTimer.unref();
      try{
        await eventually(async()=>Boolean((await status()).tracking?.ready),"browser external position preview");
        await pixel.getByRole("button",{name:"Arm mapped output (dry)"}).click();
        await eventually(async()=>Boolean((await status()).armed),"browser external position armed");
        await pixel.getByRole("button",{name:"Stop receiver"}).click();
        await eventually(async()=>{const s=await status();return !s.armed&&!s.tracking.ready&&s.tracking.port===null;},"browser stops external position output");
      }finally{clearInterval(positionTimer);}
      // Author a numeric PSN binding and choose an explicit receiving/source
      // address in the real browser part, then feed local synthetic packets.
      await pixel.locator("#markerId").fill("201");
      await pixel.getByRole("button",{name:"Bind selected fixture"}).click();
      await pixel.getByRole("button",{name:"Validate & apply mapping"}).click();
      await pixel.locator("#trackerProtocol").selectOption("psn");
      await pixel.locator("#psnInterface").fill("127.0.0.1");
      await pixel.locator("#psnSender").fill("127.0.0.1");
      await pixel.locator("#psnGroup").fill("");
      const browserPsnPort=await freeUdpPort(), browserPsn=dgram.createSocket("udp4");
      await pixel.locator("#trackerPort").fill(String(browserPsnPort));
      await new Promise((resolve,reject)=>{browserPsn.once("error",reject);browserPsn.bind(0,"127.0.0.1",resolve);});
      let psnTimer;
      try{
        await pixel.getByRole("button",{name:"Start receiver"}).click();
        await eventually(async()=>{const s=await status();return s.tracking?.port===browserPsnPort&&s.tracking.protocol==="psn";},"browser PSN receiver");
        let counter=0;
        const publish=()=>{const seq=counter++;return sendPsn(browserPsn,browserPsnPort,psnData(seq%256,100+seq*100,201,4,2,6));};
        await publish();psnTimer=setInterval(()=>publish().catch(()=>{}),200);psnTimer.unref();
        await eventually(async()=>Boolean((await status()).tracking?.ready),"browser PSN position preview");
        await pixel.getByRole("button",{name:"Arm mapped output (dry)"}).click();
        await eventually(async()=>Boolean((await status()).armed),"browser PSN output armed");
        clearInterval(psnTimer);
        const seq=counter++;
        await sendPsn(browserPsn,browserPsnPort,psnData(seq%256,100+seq*100,201,4,2,6,0));
        await eventually(async()=>{const s=await status();return !s.armed&&!s.tracking.ready&&s.tracking.port===null;},"browser PSN validity loss releases");
      }finally{clearInterval(psnTimer);browserPsn.close();}



      await pixel.locator("#mapping").fill(JSON.stringify(geometryDraft));
      await pixel.getByText("Local video source",{exact:true}).click();
      await pixel.getByRole("button",{name:"Add video layer"}).click();
      await pixel.locator("#renderer").selectOption("gpu");
      assert.equal(JSON.parse(await pixel.locator("#mapping").inputValue()).renderer,"gpu");
      await pixel.getByRole("button",{name:"Validate & apply mapping"}).click();
      await eventually(async()=>{const s=await status();return s?.source?.required&&!s.source.ready&&!s.armed;},"video layer waits for source");
      await eventually(async()=>{const s=await status();return s.renderer?.requested==="gpu"&&["cpu","gpu"].includes(s.renderer.effective);},"GPU video renderer selected");
      // API status can advance before the iframe receives its next state poll.
      // Wait for the acknowledged selection to be visible, not the previous CPU label.
      await eventually(async()=>/GPU active|CPU selected|GPU render failed/.test(await pixel.locator("#rendererStatus").textContent()),"GPU selection reflected in browser");
      await pixel.locator("#videoFile").setInputFiles({name:"Synthetic red.webm",mimeType:"video/webm",buffer:syntheticVideo()});
      await pixel.getByRole("button",{name:"Start video sampling"}).click();
      await eventually(async()=>{const s=await status();return s?.source?.ready&&s?.preview?.[0]?.[3]>200&&!s.armed;},"browser video samples red in preview");
      await pixel.getByRole("button",{name:"Arm mapped output (dry)"}).click();
      await eventually(async()=>Boolean((await status())?.armed),"browser video armed explicitly");
      await pixel.getByRole("button",{name:"Stop sampling"}).click();
      await eventually(async()=>{const s=await status();return !s?.armed&&!s.source.ready;},"browser stop releases video output");
      await pixel.locator("#streamInput").selectOption("tcp");
      assert.equal(JSON.parse(await pixel.locator("#mapping").inputValue()).stream_input,"tcp");
      await pixel.getByRole("button",{name:"Validate & apply mapping"}).click();
      await eventually(async()=>{const s=await status();return s?.source?.input==="tcp"&&!s.source.ready;},"browser native input selected");
      const nativeBrowserPort=await freePort();await pixel.locator("#mediaPort").fill(String(nativeBrowserPort));
      await pixel.getByRole("button",{name:"Start native receiver"}).click();
      const nativeBrowser=await eventually(async()=>{const s=await status();return s?.source?.port===nativeBrowserPort&&s;},"browser starts native receiver");
      const nativeBrowserSock=await nativeConnection(nativeBrowserPort);let seq=0,tcpTimer;
      try{
        const publish=()=>nativeBrowserSock.write(nativeFrame(nativeBrowser.source.token,seq++,64,64,[0,0,255,255]));
        publish();tcpTimer=setInterval(publish,200);tcpTimer.unref();
        await eventually(async()=>{const s=await status();return s?.source?.ready&&s?.preview?.[0]?.[5]>200&&!s.armed;},"browser native 64-square blue preview");
        await pixel.getByRole("button",{name:"Arm mapped output (dry)"}).click();
        await eventually(async()=>Boolean((await status()).armed),"browser native arm");
        await pixel.getByRole("button",{name:"Stop native receiver"}).click();
        await eventually(async()=>{const s=await status();return !s.armed&&!s.source.ready&&s.source.port===null;},"browser stops native receiver and releases");
      }finally{clearInterval(tcpTimer);nativeBrowserSock.destroy();}
      await pixel.locator("#mapping").fill(JSON.stringify(mapping));
      await pixel.getByRole("button",{name:"Validate & apply mapping"}).click();
      await eventually(async()=>{const s=await status();return !s?.error&&!s.source.required;},"static preview restored");
      await pixel.locator("#calibration").setInputFiles({name:"synthetic-calibration.json",mimeType:"application/json",buffer:Buffer.from(JSON.stringify({types:calibrated.types}))});
      await eventually(async()=>Boolean(JSON.parse(await pixel.locator("#mapping").inputValue()).types),"browser imports matching calibration");
      const preCalibration=(await status()).arm;
      await pixel.getByRole("button",{name:"Validate & apply mapping"}).click();
      await eventually(async()=>{const s=await status();return s.arm!==preCalibration&&!!s.configuration&&!s.error;},"browser calibration validated");
      await pixel.getByRole("button",{name:"Arm mapped output (dry)"}).click();
      await eventually(async()=>{const s=await state();const p=s.parts?.pixelmap?.shows;if(p?.armed&&s.units[0].levels.white===13107)return true;throw Error(JSON.stringify({armed:p?.armed,configuration:p?.configuration,white:s.units[0].levels.white,error:p?.error}));},"browser calibrated output");
      await pixel.getByRole("button",{name:"Release output"}).click();

      await mappingInAFile(pixel,{send,status,state,storeMapping,mapping});
      await workersAndSettings(browser,{send,state,base,errors,mapping});

      await media.locator('#files').setInputFiles([
        {name:"Silence A.wav",mimeType:"audio/wav",buffer:wav()},
        {name:"Silence B.wav",mimeType:"audio/wav",buffer:wav()}
      ]);
      await eventually(async()=>await media.locator("audio").count()===2&&await media.getByRole("button",{name:"Play",exact:true}).isEnabled(),"silent local media loaded");
      await media.getByRole("button",{name:"Play",exact:true}).click();
      await eventually(async()=>await media.locator("audio").first().evaluate(a=>a.currentTime>.1&&!a.paused),"local audio playback");
      await media.getByRole("button",{name:"Pause",exact:true}).click();
      assert(await media.locator("audio").first().evaluate(a=>a.paused));
      await media.getByRole("spinbutton",{name:"Source in"}).first().fill("0.2");
      await media.getByRole("spinbutton",{name:"Source in"}).first().press("Tab");
      await media.getByRole("spinbutton",{name:"Source out"}).first().fill("1.5");
      await media.getByRole("spinbutton",{name:"Source out"}).first().press("Tab");
      await media.getByRole("button",{name:"Save arrangement"}).click();
      await eventually(async()=>{const l=(await state()).parts?.["reference-media"]?.settings?.layout;
        return l?.tracks?.[0]?.trimIn===.2&&l.tracks[0].trimOut===1.5;},"trimmed arrangement persisted as metadata");
      await media.getByRole("button",{name:"Analyze audio",exact:true}).first().click();
      await eventually(async()=>{const e=media.getByRole("combobox",{name:"Detected transients"}).first();return await e.isVisible()&&(await e.textContent()).includes("Detected transients (0)");},"silent audio FFT");
      // Same-device Web Audio mode: two silent files, second mono track on
      // output channel 2. HTML elements stay paused; playhead uses audio clock.
      await media.getByRole("spinbutton",{name:"Prepared output start channel"}).nth(1).fill("2");
      await media.getByRole("spinbutton",{name:"Prepared output start channel"}).nth(1).press("Tab");
      await media.getByRole("button",{name:"Prepare sample-aligned audio"}).click();
      await eventually(async()=>(await media.locator("#audioMode").textContent()).includes("Sample-aligned"),"prepared single-device audio graph");
      await media.getByRole("button",{name:"Stop",exact:true}).click();
      await media.getByRole("button",{name:"Play",exact:true}).click();
      await eventually(async()=>{const v=Number(await media.locator("#seek").inputValue());return v>.1&&await media.locator("audio").first().evaluate(a=>a.paused);},"audio-clock playhead progresses");
      await media.getByRole("button",{name:"Pause",exact:true}).click();
      const paused=await media.locator("#seek").inputValue();await wait(250);assert.equal(await media.locator("#seek").inputValue(),paused);
      await media.getByRole("button",{name:"Leave prepared audio"}).click();
      assert((await media.locator("#audioMode").textContent()).includes("Reference playback"));
      await media.getByText("OTIO interchange (metadata only)",{exact:true}).click();
      await media.getByRole("button",{name:"Create OTIO JSON"}).click();
      const otio=JSON.parse(await media.locator("#otioText").inputValue());
      assert.equal(otio.OTIO_SCHEMA,"Timeline.1");
      await media.getByRole("button",{name:"Apply matching OTIO clips"}).click();
      assert((await media.locator("#message").textContent()).includes("Applied 2 of 2"));
      const timeline=(await state()).timelines.find(t=>t.name==="Demo");
      await media.locator("#timeline").selectOption(timeline.id);
      desk.stdin.write("timeline 1 start\n");
      await media.getByRole("button",{name:"Follow",exact:true}).click();
      await eventually(async()=>(await media.locator("#sync").textContent()).includes("playing"),"read-only timeline follow");
      desk.stdin.write("timeline 1 pause\n");
      await eventually(async()=>(await media.locator("#sync").textContent()).includes("paused"),"timeline pause");
      await media.getByRole("button",{name:"Detach",exact:true}).click();
      await media.getByRole("button",{name:"Remove all",exact:true}).click();
      assert.equal(await media.locator("audio").count(),0);
      assert.deepEqual(errors,[]);
    }
    console.log("Step 15 dry integration passed.");
  }finally{
    if(browser)await browser.close();
    if(desk.exitCode===null){desk.stdin.end("q!\n");const kill=setTimeout(()=>desk.kill(),3000);await done;clearTimeout(kill);}
    fs.rmSync(home,{recursive:true,force:true});
  }
}
main().catch(e=>{console.error(e);process.exitCode=1;});
