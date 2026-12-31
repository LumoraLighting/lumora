#![cfg(unix)]
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

fn app(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_lumora-play"));
    cmd.arg("--app")
        .env("LUMORA_HOME", home)
        .env("PATH", home)
        .stdin(Stdio::null());
    cmd
}

fn wait_for<T>(mut f: impl FnMut() -> Option<T>) -> T {
    for _ in 0..500 {
        if let Some(v) = f() {
            return v;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("Lumora did not respond")
}
struct Desk(Child);
impl Drop for Desk {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn no_home_reports_the_problem() {
    let out = app(Path::new(env!("CARGO_BIN_EXE_lumora-play")))
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("Cannot start Lumora in"));
}

#[test]
fn one_page_without_stdin_and_orderly_shutdown() {
    let home = std::env::temp_dir().join(format!("Lumora start {}", std::process::id()));
    fs::create_dir(&home).unwrap();
    for name in ["open", "xdg-open"] {
        let path = home.join(name);
        fs::write(&path, "#!/bin/sh\necho \"$1\" > \"$LUMORA_HOME/opened\"\n").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let _busy = TcpListener::bind("127.0.0.1:7070").ok();
    for signal in [true, false] {
        let mut first = Desk(app(&home).spawn().unwrap());
        let mut second = Desk(app(&home).spawn().unwrap());
        let file = home.join("file");
        let port: u16 = wait_for(|| fs::read_to_string(&file).ok()?.parse().ok());
        assert!(port > 7070);
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let host = format!("127.0.0.1:{port}");
        let opened = home.join("opened");
        wait_for(|| {
            (fs::read_to_string(&opened).ok()?.trim() == format!("http://{host}/")).then_some(())
        });
        fs::remove_file(opened).unwrap();
        let other = wait_for(|| {
            if let Some(status) = first.0.try_wait().unwrap() {
                Some((true, status))
            } else {
                second.0.try_wait().unwrap().map(|s| (false, s))
            }
        });
        assert!(other.1.success());
        let desk = if other.0 { &mut second.0 } else { &mut first.0 };
        let call = |text: String| {
            let mut socket = TcpStream::connect(&host).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            socket.write_all(text.as_bytes()).unwrap();
            let mut reply = String::new();
            socket.read_to_string(&mut reply).unwrap();
            assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
            reply
        };
        let state = call(format!("GET /state HTTP/1.1\r\nHost: {host}\r\n\r\n"));
        assert!(state.contains("\"sending\":false"));
        if signal {
            assert!(Command::new("kill")
                .args(["-TERM", &desk.id().to_string()])
                .status()
                .unwrap()
                .success());
        } else {
            let body = r#"{"lines":["q!"]}"#;
            let reply=call(format!("POST /command HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\nContent-Length: {}\r\n\r\n{body}",body.len()));
            assert!(reply.contains("Closing Lumora"), "{reply}");
        }
        assert!(wait_for(|| desk.try_wait().unwrap()).success());
        assert!(!file.exists());
        let log = fs::read_to_string(home.join("logs/lumora.log")).unwrap();
        assert!(log.contains("Dry run"));
        assert!(log.contains("Desk stopped"));
    }
    fs::remove_dir_all(home).unwrap();
}

/// Run with Playwright available to node and CHROME_PATH set if needed.
#[test]
#[ignore = "requires Playwright and Chromium"]
fn browser_start_page() {
    let check = r#"
const {chromium}=require('playwright');
const fs=require('node:fs'), path=require('node:path');
const {spawn}=require('node:child_process');
const {once}=require('node:events');
const wait=ms=>new Promise(resolve=>setTimeout(resolve,ms));
(async()=>{
 const root=fs.mkdtempSync(path.join(require('node:os').tmpdir(),'Lumora shows '));
 const home=path.join(root,'.lumora'), folder=path.join(root,'Lumora');
 const browser=await chromium.launch({executablePath:process.env.CHROME_PATH});
 let desk;
 async function start(){
   desk=spawn(process.env.DESK,['--app'],{env:{...process.env,HOME:root,LUMORA_HOME:home},stdio:['ignore','ignore','inherit']});
   const file=path.join(home,'file');
   for(let i=0;i<200 && !fs.existsSync(file);i++)await wait(50);
   const url='http://127.0.0.1:'+fs.readFileSync(file,'utf8')+'/';
   const page=await browser.newPage({viewport:{width:1440,height:900}});
   page.setDefaultTimeout(6000);
   page.on('pageerror',err=>console.error(err.message));
   await page.goto(url);
   await page.getByText(/Not sending/).first().waitFor();
   return page;
 }
 async function end(page){
   await page.close();
   const done=once(desk,'exit');desk.kill('SIGTERM');await done;desk=null;
 }
 async function canvas(page){
   await page.waitForURL('**/canvas').catch(async e=>{throw Error((await page.locator('#error').textContent())||e.message)});
 }
 try{
   let page=await start();
   await page.locator('#name').fill('Evening show');
   await page.keyboard.press('Enter');
   await canvas(page);
   await end(page);
   page=await start();
   const recent=page.getByRole('button',{name:'Evening show'});
   await recent.waitFor();
   await recent.press('Enter');
   await canvas(page);
   await page.goto(new URL('/',page.url()).href);
   await page.locator('#shows button').first().waitFor();
   await page.evaluate(()=>{
     const dataTransfer=new DataTransfer();
     dataTransfer.items.add(new File(['[]'],'Tour.json'));
     window.dispatchEvent(new DragEvent('drop',{dataTransfer}));
   });
   await page.getByText('Copy and open').waitFor();
   if(fs.existsSync(path.join(folder,'Tour.json')))throw Error('copied before confirmation');
   await page.getByText('Copy and open').click();
   await canvas(page);
   const file=path.join(folder,'Tour.json');
   fs.mkdirSync(file+'.earlier');
   fs.writeFileSync(file+'.earlier/123.json','[]');
   fs.writeFileSync(file,'broken');
   await end(page);
   page=await start();
   await page.getByRole('button',{name:'Tour',exact:true}).click();
   await page.getByText(/Cannot open this show/).waitFor();
   if(process.env.START_SCREENSHOT)await page.screenshot({path:process.env.START_SCREENSHOT});
   await page.getByText('Open previous save as a copy').press('Enter');
   await canvas(page);
   if(fs.readFileSync(file,'utf8')!=='broken'|| !fs.existsSync(path.join(folder,'Tour recovered.json')))throw Error('recovery failed');
   await end(page);
 } finally {
   if(desk)desk.kill('SIGTERM');
   await browser.close();
   fs.rmSync(root,{recursive:true,force:true});
 }
})().catch(e=>{console.error(e);process.exitCode=1});
"#;
    assert!(Command::new("node")
        .env("DESK", env!("CARGO_BIN_EXE_lumora-play"))
        .args(["-e", check])
        .status()
        .unwrap()
        .success());
}
