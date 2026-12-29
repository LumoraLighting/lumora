const {chromium}=require("playwright");
const fs=require("node:fs"),path=require("node:path"),assert=require("node:assert/strict");
function silence(){
  const samples=16000,b=Buffer.alloc(44+samples*2);
  b.write("RIFF",0);b.writeUInt32LE(b.length-8,4);b.write("WAVEfmt ",8);b.writeUInt32LE(16,16);
  b.writeUInt16LE(1,20);b.writeUInt16LE(1,22);b.writeUInt32LE(8000,24);b.writeUInt32LE(16000,28);
  b.writeUInt16LE(2,32);b.writeUInt16LE(16,34);b.write("data",36);b.writeUInt32LE(samples*2,40);return b;
}
async function main(){
  const browser=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})});
  try{
    const page=await browser.newPage();const errors=[];page.on("pageerror",error=>errors.push(String(error)));
    const mock='<script>window.saved=null;window.listener=null;window.lumora={on(fn){window.listener=fn;fn({timelines:[{id:"demo",name:"Demo",number:1}],transport:{},opened:"test",settings:{}})},set(v){window.saved=v.layout;window.listener({timelines:[{id:"demo",name:"Demo",number:1}],transport:{},opened:"test",settings:{layout:v.layout}})}};</script>';
    await page.setContent(mock+fs.readFileSync(path.join(__dirname,"../plugins/reference-media/media.html"),"utf8"));
    await page.locator("#files").setInputFiles({name:"Silence.wav",mimeType:"audio/wav",buffer:silence()});
    const spin=name=>page.getByRole("spinbutton",{name,exact:true});
    const button=name=>page.getByRole("button",{name,exact:true});
    const edit=async(name,value)=>{const e=spin(name);await e.fill(String(value));await e.press("Tab");};
    const seek=async value=>page.locator("#seek").evaluate((e,v)=>{e.value=String(v);e.dispatchEvent(new Event("input",{bubbles:true}));},value);
    await spin("Source in").waitFor();
    await page.waitForFunction(()=>Number(document.querySelector("#seek").max)===2);
    await edit("Audio fade in",.4);await edit("Audio fade out",.4);
    await seek(.2);assert(Math.abs(await page.locator("audio").evaluate(a=>a.volume)-.5)<.001);
    await seek(1.8);assert(Math.abs(await page.locator("audio").evaluate(a=>a.volume)-.5)<.001);
    await page.getByRole("slider",{name:"Track volume"}).evaluate(e=>{e.value=".6";e.dispatchEvent(new Event("input",{bubbles:true}));});
    assert(Math.abs(await page.locator("audio").evaluate(a=>a.volume)-.3)<.001);
    await edit("Audio fade in",1.9);assert.equal(await spin("Audio fade in").inputValue(),"0.4");
    await seek(.5);await button("Trim in at playhead").click();
    assert.equal(await spin("Track offset").inputValue(),"0.5");assert.equal(await spin("Source in").inputValue(),"0.5");
    await seek(1.5);await button("Trim out at playhead").click();assert.equal(await spin("Source out").inputValue(),"1.5");
    await button("Save arrangement").click();
    const saved=await page.evaluate(()=>window.saved.tracks[0]);
    assert.equal(saved.volume,.6);assert.equal(saved.fadeIn,.4);assert.equal(saved.fadeOut,.4);
    assert.equal(saved.trimIn,.5);assert.equal(saved.trimOut,1.5);
    await edit("Audio fade in",.2);await button("Load saved arrangement").click();
    assert.equal(await spin("Audio fade in").inputValue(),"0.4");
    await button("Prepare sample-aligned audio").click();
    await page.waitForFunction(()=>document.querySelector("#audioMode").textContent.includes("Sample-aligned"));
    await seek(.7);await button("Play").click();
    await page.waitForFunction(()=>scheduled.length===1&&clock.running);
    assert(await page.evaluate(()=>scheduled[0].envelope instanceof GainNode&&scheduled[0].envelope!==scheduled[0].gain));
    await button("Pause").click();assert.equal(await page.evaluate(()=>scheduled.length),0);
    await button("Leave prepared audio").click();
    await page.locator("#timeline").selectOption("demo");
    await button("Follow").click();
    assert(await spin("Audio fade in").isDisabled());assert(await button("Trim in at playhead").isDisabled());
    await button("Detach").click();assert(await spin("Audio fade in").isEnabled());
    await button("Remove all").click();assert.equal(await page.locator("audio").count(),0);
    assert.deepEqual(errors,[]);
    console.log("Reference-media browser smoke passed (silent media, mocked local show settings).");
  }finally{await browser.close();}
}
main().catch(e=>{console.error(e);process.exitCode=1;});
