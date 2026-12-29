const {chromium}=require("playwright");
const fs=require("node:fs"),path=require("node:path"),assert=require("node:assert/strict");
function silence(){
  const samples=16000,b=Buffer.alloc(44+samples*2);
  b.write("RIFF",0);b.writeUInt32LE(b.length-8,4);b.write("WAVEfmt ",8);b.writeUInt32LE(16,16);
  b.writeUInt16LE(1,20);b.writeUInt16LE(1,22);b.writeUInt32LE(8000,24);b.writeUInt32LE(16000,28);
  b.writeUInt16LE(2,32);b.writeUInt16LE(16,34);b.write("data",36);b.writeUInt32LE(samples*2,40);return b;
}
// Authored synthetic solid-red silent video from the existing Step 15 fixture.
const syntheticVideo=()=>Buffer.from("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","base64");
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
    // Append a second distinct audio clip after the first one's trimmed end.
    await page.locator("#files").setInputFiles({name:"Silence B.wav",mimeType:"audio/wav",buffer:silence()});
    await page.waitForFunction(()=>tracks.length===2&&tracks.every(t=>Number.isFinite(t.media.duration)));
    const target=spin("Target lane").nth(1);await target.fill("1");
    await button("Move to lane").nth(1).click();
    assert.equal(await page.locator(".clipLane").count(),2); // overlapping move refused
    await button("Append to lane").nth(1).click();
    assert.equal(await page.locator(".clipLane").count(),1);
    assert.equal(await spin("Track offset").nth(1).inputValue(),"1.5");
    await seek(2);assert(Math.abs(await page.locator("audio").nth(1).evaluate(a=>a.currentTime)-.5)<.05);
    await button("Save arrangement").click();
    assert.deepEqual(await page.evaluate(()=>window.saved.tracks.map(t=>t.lane)),[1,1]);
    await target.fill("2");await button("Move to lane").nth(1).click();
    assert.equal(await page.locator(".clipLane").count(),2);
    await button("Load saved arrangement").click();assert.equal(await page.locator(".clipLane").count(),1);
    await page.getByText("OTIO interchange (metadata only)",{exact:true}).click();
    await button("Create OTIO JSON").click();
    const otio=JSON.parse(await page.locator("#otioText").inputValue());
    assert.equal(otio.tracks.children.length,1);
    assert.deepEqual(otio.tracks.children[0].children.map(c=>c.OTIO_SCHEMA),["Gap.1","Clip.1","Clip.1"]);
    await button("Apply matching OTIO clips").click();assert((await page.locator("#message").textContent()).includes("Applied 2 of 2"));
    await button("Prepare sample-aligned audio").click();
    await page.waitForFunction(()=>document.querySelector("#audioMode").textContent.includes("Sample-aligned"));
    await seek(0);await button("Play").click();
    await page.waitForFunction(()=>scheduled.length===2&&clock.running);
    await button("Pause").click();await button("Leave prepared audio").click();
    // Two distinct silent video clips share one sequential video lane.
    await page.locator("#files").setInputFiles({name:"Red A.webm",mimeType:"video/webm",buffer:syntheticVideo()});
    await page.waitForFunction(()=>tracks.length===3&&tracks.every(t=>Number.isFinite(t.media.duration)));
    await page.locator("#files").setInputFiles({name:"Red B.webm",mimeType:"video/webm",buffer:syntheticVideo()});
    await page.waitForFunction(()=>tracks.length===4&&tracks.every(t=>Number.isFinite(t.media.duration)));
    assert.equal(await page.locator(".clipLane").count(),2);
    const start=await page.evaluate(()=>tracks[3].offset);
    assert.equal(start,await page.evaluate(()=>tracks[2].media.duration));
    await seek(start+.2);
    assert(await page.locator("video").first().evaluate(v=>v.hidden));
    assert.equal(await page.locator("video").nth(1).evaluate(v=>v.hidden),false);
    // Absolute rational-frame editing: 29.97 and 29.97df share the same grid.
    await page.locator("#editRate").selectOption("29.97df");
    await page.locator("#snapFrames").check();
    await spin("Go to frame").fill("3");await button("Go").click();
    assert(Math.abs(await page.evaluate(()=>clock.at(now()))-.1001)<1e-9);
    assert.equal(await page.locator("#frameReadout").textContent(),"Frame 3");
    await button("Next frame").click();assert(Math.abs(await page.evaluate(()=>clock.at(now()))-4*1001/30000)<1e-9);
    await button("Previous frame").click();assert(Math.abs(await page.evaluate(()=>clock.at(now()))-.1001)<1e-9);
    await seek(1.009);assert(Math.abs(await page.evaluate(()=>clock.at(now()))-1.001)<1e-9);
    await spin("Track offset").first().fill(".4");await spin("Track offset").first().press("Tab");
    assert(Math.abs(Number(await spin("Track offset").first().inputValue())-.4004)<1e-9);
    await button("Append to lane").nth(1).click();
    assert(Math.abs(Number(await spin("Track offset").nth(1).inputValue())-42*1001/30000)<1e-9);
    await button("Save arrangement").click();
    assert.equal(await page.evaluate(()=>window.saved.editRate),"29.97df");assert.equal(await page.evaluate(()=>window.saved.snapFrames),true);
    await page.locator("#snapFrames").uncheck();await page.locator("#editRate").selectOption("25");
    await button("Load saved arrangement").click();
    assert(await page.locator("#snapFrames").isChecked());assert.equal(await page.locator("#editRate").inputValue(),"29.97df");
    await page.locator("#timeline").selectOption("demo");await button("Follow").click();
    assert(await button("Next frame").isDisabled());assert(await page.locator("#editRate").isDisabled());await button("Detach").click();
    // Zoom and pan are view-only, with stable clip geometry and ruler seeks.
    await seek(1.001);
    const beforeView=await page.evaluate(()=>({time:clock.at(now()),layout:JSON.stringify(snapshot()),view:viewport(),width:parseFloat(tracks[0].block.style.width)}));
    await page.locator("#viewZoom").selectOption("8");
    const zoomed=await page.evaluate(()=>({time:clock.at(now()),layout:JSON.stringify(snapshot()),view:viewport(),width:parseFloat(tracks[0].block.style.width)}));
    assert.equal(zoomed.time,beforeView.time);assert.equal(zoomed.layout,beforeView.layout);
    assert(Math.abs(beforeView.view.span/zoomed.view.span-8)<1e-9);
    // CSSOM serializes percentage lengths to limited decimal precision.
    assert(Math.abs(zoomed.width/beforeView.width-8)<1e-4,JSON.stringify({beforeView,zoomed}));
    await page.locator("#viewPan").evaluate(e=>{e.value=e.max;e.dispatchEvent(new Event("input",{bubbles:true}));});
    assert(await page.evaluate(()=>tracks[0].block.hidden));assert.equal(await page.evaluate(()=>clock.at(now())),beforeView.time);
    await button("Show playhead").click();assert.equal(await page.evaluate(()=>tracks[0].block.hidden),false);
    await page.locator("#viewFollow").check();
    await spin("Go to frame").fill("450");await button("Go").click();
    assert(await page.evaluate(()=>{const v=viewport(),pos=clock.at(now());return pos>=v.start&&pos<=v.end;}));
    const ruler=button("Seek in visible timeline");const box=await ruler.boundingBox();
    await ruler.click({position:{x:box.width/2,y:10}});
    assert(await page.evaluate(()=>{const v=viewport(),pos=clock.at(now());return pos>=v.start&&pos<=v.end&&Math.abs(frameSnap(pos,editingRate())-pos)<1e-9;}));
    await page.locator("#viewZoom").selectOption("1");assert.equal(await page.evaluate(()=>viewport().start),0);
    await button("Remove all").click();assert.equal(await page.locator("audio,video").count(),0);
    assert.deepEqual(errors,[]);
    console.log("Reference-media browser smoke passed (silent media, mocked local show settings).");
  }finally{await browser.close();}
}
main().catch(e=>{console.error(e);process.exitCode=1;});
