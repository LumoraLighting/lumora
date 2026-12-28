// Integration smoke: local synthetic RGBW fixture, never --send.
// Optional --browser tests the actual sandboxed canvas with silent WAV data.
const assert=require("node:assert/strict");
const fs=require("node:fs"), os=require("node:os"), path=require("node:path"), net=require("node:net");
const {spawn}=require("node:child_process");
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
function wav(){
  // Silence, not music or a downloaded asset. 3 seconds, 1 channel, 8 kHz.
  const length=48000,b=Buffer.alloc(44+length);
  b.write("RIFF",0);b.writeUInt32LE(length+36,4);b.write("WAVEfmt ",8);
  b.writeUInt32LE(16,16);b.writeUInt16LE(1,20);b.writeUInt16LE(1,22);
  b.writeUInt32LE(8000,24);b.writeUInt32LE(16000,28);b.writeUInt16LE(2,32);
  b.writeUInt16LE(16,34);b.write("data",36);b.writeUInt32LE(length,40);return b;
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
  const bin=process.env.LUMORA_PLAY||path.join(root,"target","debug",process.platform==="win32"?"lumora-play.exe":"lumora-play");
  const desk=spawn(bin,["--rig",rig,"--profile",path.join(root,"profiles/generic-rgbw.json"),"--cues",file,"--ui",String(port),"--fade","0"],
    {cwd:root,env:{...process.env,LUMORA_HOME:home},stdio:["pipe","inherit","inherit"]});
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
      await media.locator('input[type="file"]').setInputFiles([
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
