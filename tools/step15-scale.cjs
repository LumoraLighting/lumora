// Dry acceptance: 8 synthetic RGBW strips, 1024 cells, 4096 attribute keys.
// This does not open a DMX/sACN/Art-Net output socket.
const assert=require("node:assert/strict"),fs=require("node:fs"),os=require("node:os"),path=require("node:path"),net=require("node:net");
const {spawn}=require("node:child_process");
const root=path.resolve(__dirname,"..");
const wait=ms=>new Promise(r=>setTimeout(r,ms));
async function eventually(fn,label){let last;for(let i=0;i<200;i++){try{last=await fn();if(last)return last;}catch(e){last=e.message;}await wait(100);}throw Error("Timeout: "+label+": "+JSON.stringify(last));}
async function main(){
  const server=net.createServer();await new Promise(r=>server.listen(0,"127.0.0.1",r));
  const port=server.address().port;await new Promise(r=>server.close(r));
  const base="http://127.0.0.1:"+port,home=fs.mkdtempSync(path.join(os.tmpdir(),"lumora-pixel-scale-"));
  const rig=path.join(home,"rig"),profile=path.join(home,"profiles","profile.json"),show=path.join(home,"show.json");
  fs.mkdirSync(rig);fs.mkdirSync(path.dirname(profile));const write=(file,data)=>fs.writeFileSync(file,JSON.stringify(data));
  const cells=128, strips=8, names=["cyan","magenta","yellow","white"];
  const attributes=Array.from({length:cells},(_,i)=>names.map((name,j)=>({name:name+"."+(i+1),coarse:i*4+j+1,fine:null,default:0}))).flat();
  const inverted=attributes.filter(a=>!a.name.startsWith("white.")).map(a=>a.name);
  write(profile,{manufacturer:"Synthetic",model:"128 RGBW cells",mode:"scaled dry test",channels:512,inverted,dimmed:attributes.map(a=>a.name),attributes});
  const ids=Array.from({length:strips},(_,i)=>"synthetic-strip-"+(i+1));
  write(path.join(rig,"patch.json"),ids.map((fixture,i)=>({fixture,universe:i+1,address:1,channels:512})));
  write(path.join(rig,"fixtures.json"),Object.fromEntries(ids.map((id,i)=>[id,i+1])));
  write(path.join(rig,"cues.json"),[]);write(show,{cues:[],groups:{},presets:{},pages:[{id:"test",name:"Scale",parts:[{type:"plugin:pixelmap/map",x:0,y:0,w:740,h:620}]}]});
  fs.mkdirSync(path.join(home,"plugins"));fs.cpSync(path.join(root,"plugins","pixelmap"),path.join(home,"plugins","pixelmap"),{recursive:true});
  const bin=process.env.LUMORA_PLAY||path.join(root,"target","debug",process.platform==="win32"?"lumora-play.exe":"lumora-play");
  const desk=spawn(bin,["--rig",rig,"--profile",profile,"--cues",show,"--ui",String(port),"--fade","0"],{cwd:root,env:{...process.env,LUMORA_HOME:home},stdio:["pipe","inherit","inherit"]});
  const done=new Promise((resolve,reject)=>{desk.on("exit",resolve);desk.on("error",reject);});
  try{
    const state=async()=>{const r=await fetch(base+"/state",{signal:AbortSignal.timeout(3000)});assert(r.ok);return r.json();};
    const status=async()=>(await state()).parts?.pixelmap?.shows;
    await eventually(async()=>{if(desk.exitCode!==null)throw Error("desk exited");return (await state()).units.length===strips;},"8-strip patch");
    console.log("Patch ready");desk.stdin.write("plugin pixelmap on\n");
    await eventually(async()=>Boolean((await status())?.rig?.length),"pixelmap engine connection");
    console.log("Plugin ready");
    const send=async(set)=>{const r=await fetch(base+"/part",{method:"POST",headers:{"Content-Type":"application/json","Origin":base},signal:AbortSignal.timeout(5000),body:JSON.stringify({plugin:"pixelmap",set})});const answer=await r.json();assert(r.ok&&!answer.error,JSON.stringify(answer));};
    const mapping={renderer:"cpu",strips:ids.map((id,i)=>({targets:[{id,first:1,count:cells}],origin:[0,i/7,0],end:[1,i/7,0]})),layers:[{kind:"solid",a:[1,.5,0,.25]}]};
    await send({mapping,_session_arm:null});
    const ready=await eventually(async()=>{const s=await status();return s?.pixels===1024&&!s.error&&!s.armed&&s;},"1024-pixel preview");
    console.log("Mapping ready");assert.equal(ready.preview.length,512);assert.equal(ready.preview.at(-1)[0],1);
    const before=(await state()).units.map(u=>u.cells.map(c=>c.levels));
    const expected=[0,32767,65535,16384];
    await send({_session_arm:ready.arm});
    await eventually(async()=>{const s=await state();return s.parts?.pixelmap?.shows?.armed&&s.units.every(u=>u.cells.length===cells&&u.cells.every(c=>names.every((name,j)=>c.levels[name]===expected[j])));},"4096 atomic values accepted by dry engine");
    console.log("Output accepted");assert.equal((await state()).sending,false);
    await send({_session_arm:null});
    await eventually(async()=>{const s=await state();return !s.parts?.pixelmap?.shows?.armed&&s.units.every((u,i)=>u.cells.length===cells&&u.cells.every((c,j)=>names.every(name=>c.levels[name]===before[i][j][name])));},"4096 keys released to underlying mix");
    console.log("Step 15 scaled dry acceptance passed: 1024 RGBW cells, 4096 values, 8 universes; no physical output.");
  }finally{
    if(desk.exitCode===null){desk.stdin.write("q!\n");desk.stdin.end();}
    await Promise.race([done,wait(3000)]);if(desk.exitCode===null)desk.kill();await done;
    fs.rmSync(home,{recursive:true,force:true});
  }
}
main().catch(e=>{console.error(e);process.exitCode=1;});
