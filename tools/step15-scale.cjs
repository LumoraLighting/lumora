// Dry acceptance: 1024 local or 4096 distributed RGBW cells, atomic values and release.
// A full distributed frame and its release must exceed the legacy 256 KiB line limit.
// This does not open a DMX/sACN/Art-Net output socket.
const assert=require("node:assert/strict"),fs=require("node:fs"),os=require("node:os"),path=require("node:path"),net=require("node:net");
const {spawn,spawnSync}=require("node:child_process"),crypto=require("node:crypto");
const root=path.resolve(__dirname,".."),distributed=process.argv.includes("--distributed");
const wait=ms=>new Promise(r=>setTimeout(r,ms));
async function eventually(fn,label){let last;for(let i=0;i<200;i++){try{last=await fn();if(last)return last;}catch(e){last=e.message;}await wait(100);}throw Error("Timeout: "+label+": "+JSON.stringify(last));}
async function freePort(){const server=net.createServer();await new Promise(r=>server.listen(0,"127.0.0.1",r));const port=server.address().port;await new Promise(r=>server.close(r));return port;}
async function main(){
  const port=await freePort();
  const base="http://127.0.0.1:"+port,home=fs.mkdtempSync(path.join(os.tmpdir(),"lumora-pixel-scale-"));
  const rig=path.join(home,"rig"),profile=path.join(home,"profiles","profile.json"),show=path.join(home,"show.json");
  fs.mkdirSync(rig);fs.mkdirSync(path.dirname(profile));const write=(file,data)=>fs.writeFileSync(file,JSON.stringify(data));
  const cells=128, strips=distributed?32:8, names=["cyan","magenta","yellow","white"];
  const attributes=Array.from({length:cells},(_,i)=>names.map((name,j)=>({name:name+"."+(i+1),coarse:i*4+j+1,fine:null,default:0}))).flat();
  const inverted=attributes.filter(a=>!a.name.startsWith("white.")).map(a=>a.name);
  write(profile,{manufacturer:"Synthetic",model:"128 RGBW cells",mode:"scaled dry test",channels:512,inverted,dimmed:attributes.map(a=>a.name),attributes});
  const ids=Array.from({length:strips},(_,i)=>"synthetic-strip-"+String(i+1).padStart(2,"0"));
  if(distributed){
    const keys=ids.flatMap(id=>attributes.map(a=>[id,a.name]));
    const full=keys.map(([id,name])=>[id,name,65535]);
    const bytes=record=>Buffer.byteLength(JSON.stringify(record)+"\n");
    assert(bytes({Set:{values:full,gone:[]}})>256*1024,"test must require a batched Set");
    assert(bytes({Set:{values:[],gone:keys}})>256*1024,"test must require a batched release");
  }
  write(path.join(rig,"patch.json"),ids.map((fixture,i)=>({fixture,universe:i+1,address:1,channels:512})));
  write(path.join(rig,"fixtures.json"),Object.fromEntries(ids.map((id,i)=>[id,i+1])));
  write(path.join(rig,"cues.json"),[]);write(show,{cues:[],groups:{},presets:{},pages:[{id:"test",name:"Scale",parts:[{type:"plugin:pixelmap/map",x:0,y:0,w:740,h:620}]}]});
  fs.mkdirSync(path.join(home,"plugins"));fs.cpSync(path.join(root,"plugins","pixelmap"),path.join(home,"plugins","pixelmap"),{recursive:true});
  const bin=process.env.LUMORA_PLAY||path.join(root,"target","debug",process.platform==="win32"?"lumora-play.exe":"lumora-play");
  const desk=spawn(bin,["--rig",rig,"--profile",profile,"--cues",show,"--ui",String(port),"--fade","0"],{cwd:root,env:{...process.env,LUMORA_HOME:home},stdio:["pipe","inherit","inherit"]});
  const done=new Promise((resolve,reject)=>{desk.on("exit",resolve);desk.on("error",reject);});
  const workers=[];
  try{
    if(distributed){
      const cert=path.join(home,"cert.pem"),key=path.join(home,"key.pem");
      const result=spawnSync("openssl",["req","-x509","-newkey","rsa:2048","-nodes","-days","1","-subj","/CN=Lumora-scale-test","-keyout",key,"-out",cert],{stdio:"ignore"});
      assert.equal(result.status,0,"create local test certificate");
      const fingerprint=new crypto.X509Certificate(fs.readFileSync(cert)).fingerprint256.replaceAll(":","").toLowerCase();
      for(let i=0;i<4;i++){
        const port=await freePort(),token=crypto.randomBytes(32).toString("hex");
        const worker=spawn("python3",[path.join(root,"plugins/pixelmap/render_worker.py"),"--bind","127.0.0.1","--port",String(port),"--cert",cert,"--key",key],{env:{...process.env,LUMORA_PIXEL_WORKER_TOKEN:token},stdio:["ignore","pipe","inherit"]});
        workers.push({process:worker,endpoint:{address:"127.0.0.1",port,fingerprint,token}});
        await new Promise((resolve,reject)=>{
          const timeout=setTimeout(()=>reject(Error("Worker start timeout")),5000);
          worker.once("error",e=>{clearTimeout(timeout);reject(e);});
          worker.once("exit",()=>{clearTimeout(timeout);reject(Error("Worker exited during setup"));});
          worker.stdout.once("data",()=>{clearTimeout(timeout);resolve();});
        });
      }
    }
    const state=async()=>{const r=await fetch(base+"/state",{signal:AbortSignal.timeout(3000)});assert(r.ok);return r.json();};
    const status=async()=>(await state()).parts?.pixelmap?.shows;
    await eventually(async()=>{if(desk.exitCode!==null)throw Error("desk exited");return (await state()).units.length===strips;},"strip patch");
    console.log("Patch ready");desk.stdin.write("plugin pixelmap on\n");
    await eventually(async()=>Boolean((await status())?.rig?.length),"pixelmap engine connection");
    console.log("Plugin ready");
    const send=async(set)=>{const r=await fetch(base+"/part",{method:"POST",headers:{"Content-Type":"application/json","Origin":base},signal:AbortSignal.timeout(5000),body:JSON.stringify({plugin:"pixelmap",set})});const answer=await r.json();assert(r.ok&&!answer.error,JSON.stringify(answer));};
    const mapping={renderer:distributed?"distributed":"cpu",strips:ids.map((id,i)=>({targets:[{id,first:1,count:cells}],origin:[0,i/(strips-1),0],end:[1,i/(strips-1),0]})),layers:[{kind:"solid",a:[1,.5,0,.25]}]};
    await send({mapping,_session_arm:null});
    let ready=await eventually(async()=>{const s=await status();return s?.pixels===cells*strips&&!s.error&&!s.armed&&s;},"scaled pixel preview");
    const before=(await state()).units.map(u=>u.cells.map(c=>c.levels));
    if(distributed){
      assert(ready.renderer.pending);
      await send({_session_workers:{token:ready.distributed.token,workers:workers.map(w=>w.endpoint)},_session_arm:null});
      ready=await eventually(async()=>{const s=await status();if(s?.distributed?.error)throw Error(s.distributed.error);return s?.distributed?.ready&&!s.armed&&s;},"distributed TLS workers ready");
      assert.deepEqual(ready.distributed.workers.map(w=>w.pixels),[1024,1024,1024,1024]);
      console.log("Distributed ready; shard frame:",ready.distributed.frame_ms,"ms");
    }
    console.log("Mapping ready");assert.equal(ready.preview.length,512);assert.equal(ready.preview.at(-1)[0],1);
    const expected=[0,32767,65535,16384];
    const armStarted=performance.now();
    await send({_session_arm:ready.arm});
    const accepted=await eventually(async()=>{
      const s=await state(),p=s.parts?.pixelmap?.shows;
      if(distributed&&p?.distributed?.error)throw Error(p.distributed.error);
      return p?.armed&&s.units.length===strips&&s.units.every(u=>u.cells.length===cells&&u.cells.every(c=>names.every((name,j)=>c.levels[name]===expected[j])))&&s;
    },"atomic values accepted by dry engine");
    console.log("Output accepted after",Math.round(performance.now()-armStarted),"ms (UI polling + dry engine, not frame throughput)");assert.equal(accepted.sending,false);
    const releaseStarted=performance.now();
    if(distributed){
      assert(workers[0].process.kill(),"terminate first worker");
      console.log("Worker terminated");
      let observed=0;
      await eventually(async()=>{const s=await status();if(observed++%10===0)console.log("After worker loss:",s?{armed:s.armed,ready:s.distributed?.ready,error:s.distributed?.error,rotated:s.distributed?.token!==ready.distributed.token}:null);return s?.distributed&&!s.armed&&!s.distributed.ready&&s.distributed.token!==ready.distributed.token&&s.arm!==ready.arm;},"worker failure invalidates pairing and arm");
      console.log("Pairing and arm invalidated");
    }else await send({_session_arm:null});
    await eventually(async()=>{const s=await state();return !s.parts?.pixelmap?.shows?.armed&&s.units.length===strips&&s.units.every((u,i)=>u.cells.length===cells&&u.cells.every((c,j)=>names.every(name=>c.levels[name]===before[i][j][name])));},"all keys released to underlying mix");
    if(distributed){
      // An obsolete arm may never revive either a failed or disconnected worker session.
      await send({_session_arm:ready.arm});
      for(let i=0;i<3;i++){
        await wait(300);
        const s=await state(),p=s.parts?.pixelmap?.shows;
        assert(p&&!p.armed&&!p.distributed.ready&&p.arm!==ready.arm);
        assert.equal(s.units.length,strips);
        assert(s.units.every((u,j)=>u.cells.length===cells&&u.cells.every((c,k)=>names.every(name=>c.levels[name]===before[j][k][name]))));
      }
    }
    assert.equal((await state()).sending,false);
    console.log("Output released after",Math.round(performance.now()-releaseStarted),"ms (UI polling + dry engine)");
    console.log("Step 15 scaled dry acceptance passed: "+cells*strips+" RGBW cells, "+cells*strips*4+" values, "+strips+" universes; no physical output.");
  }catch(error){
    const pluginLog=path.join(home,"plugins","pixelmap.log");
    if(fs.existsSync(pluginLog))console.error("Pixelmap log:",fs.readFileSync(pluginLog,"utf8").slice(-4000));
    throw error;
  }finally{
    for(const w of workers)if(w.process.exitCode===null){w.process.kill();}
    if(desk.exitCode===null){desk.stdin.write("q!\n");desk.stdin.end();}
    await Promise.race([done,wait(3000)]);if(desk.exitCode===null)desk.kill();await done;
    fs.rmSync(home,{recursive:true,force:true});
  }
}
main().catch(e=>{console.error(e);process.exitCode=1;});
