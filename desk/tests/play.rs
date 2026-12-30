//! `Runner` and the `lumora-play` program. Sends to 127.0.0.1 only.

use std::io::Write;
use std::net::{Ipv4Addr, UdpSocket};
use std::process::{Command, Output as Finished, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use lumora_desk::runner::{Reply, Runner};
use lumora_engine::output::{Config, Destination, Output};
use serde_json::json;

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");
const CUES: &str = include_str!("../../rigs/iforte-ltx-24/cues.json");
const S: i64 = 1_000_000;

/// The demo cues without their own timing.
fn plain_cues() -> String {
    let mut cues: serde_json::Value = serde_json::from_str(CUES).unwrap();
    for cue in cues.as_array_mut().unwrap() {
        let cue = cue.as_object_mut().unwrap();
        cue.remove("timing");
        cue.remove("follow_us");
    }
    cues.to_string()
}

fn runner() -> Runner {
    Runner::load(PATCH, FIXTURES, PROFILE, &plain_cues(), 2 * S).unwrap()
}

/// Channel `c` (1..54) of the first unit, at time `t`.
fn channel(r: &mut Runner, t: i64, c: usize) -> u8 {
    r.tick(t).unwrap();
    r.frames()[0][c - 1]
}

fn receiver() -> (UdpSocket, String) {
    let s = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let addr = s.local_addr().unwrap().to_string();
    (s, addr)
}

fn receive(s: &UdpSocket) -> Vec<u8> {
    let mut buf = [0; 1024];
    let n = s.recv(&mut buf).unwrap();
    buf[..n].to_vec()
}

#[test]
fn commands_run_the_demo_cues() {
    let mut r = runner();
    assert_eq!(r.universes(), [1, 2, 3]);
    assert_eq!(channel(&mut r, 0, 53), 0);
    r.command("", 0).unwrap();
    assert_eq!(channel(&mut r, S, 53), 0x80);
    assert_eq!(channel(&mut r, 2 * S, 53), 255);
    r.command("g", 2 * S).unwrap();
    assert_eq!(channel(&mut r, 4 * S, 14), 255);
    // Pause holds; the same command resumes.
    r.command("b", 4 * S).unwrap();
    r.command("p", 5 * S).unwrap();
    let held = channel(&mut r, 5 * S, 14);
    assert_eq!(channel(&mut r, 50 * S, 14), held);
    r.command("p", 50 * S).unwrap();
    assert_eq!(channel(&mut r, 51 * S, 14), 0);
    // Unit 1 pans 45 degrees below centre in cue 3.
    r.command("c 3", 51 * S).unwrap();
    assert_eq!(channel(&mut r, 53 * S, 1), 0x6A);
    r.command("r", 53 * S).unwrap();
    assert_eq!(channel(&mut r, 55 * S, 53), 0);
    assert_eq!(channel(&mut r, 55 * S, 1), 128);
    assert_eq!(r.command("q", 55 * S), Ok(Reply::Quit));
}

#[test]
fn bad_commands_change_nothing() {
    let mut r = runner();
    for bad in ["x", "gone", "c", "c 9", "g 2", "b"] {
        assert!(r.command(bad, 0).is_err(), "{bad}");
    }
    let Ok(Reply::Text(status)) = r.command("s", 0) else {
        panic!()
    };
    assert!(status.starts_with("no cue"), "{status}");
}

#[test]
fn a_cue_that_cannot_play_is_found_when_loading() {
    let locked = CUES.replace("\"cyan\", \"value\"", "\"special_functions\", \"value\"");
    let error = Runner::load(PATCH, FIXTURES, PROFILE, &locked, 0)
        .err()
        .unwrap();
    assert_eq!(error, "cue 2: attribute is locked");
    assert!(Runner::load("[]", FIXTURES, PROFILE, CUES, 0).is_err());
    assert!(Runner::load(PATCH, "{}", PROFILE, CUES, 0).is_err());
}

#[test]
fn ticks_send_every_universe_and_stop_ends_the_streams() {
    let (rx, addr) = receiver();
    let mut r = runner();
    let mut config = Config::new(Ipv4Addr::LOCALHOST, r.universes().to_vec(), [1; 16]);
    config.destination = Destination::Unicast(addr.parse().unwrap());
    let mut output = Output::new(config).unwrap();
    output.enable();
    r.attach(output).unwrap();
    r.command("", 0).unwrap();
    r.tick(2 * S).unwrap();
    for universe in 1..=3 {
        let p = receive(&rx);
        assert_eq!((p[114], p[112]), (universe, 0));
        assert_eq!(p[126..], r.frames()[usize::from(universe) - 1]);
    }
    r.stop().unwrap();
    for _ in 0..9 {
        assert_eq!(receive(&rx)[112], 0x40);
    }
}

fn play(extra: &[&str]) -> Command {
    static RIG: std::sync::Once = std::sync::Once::new();
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
    let rig = concat!(env!("CARGO_TARGET_TMPDIR"), "/plain-rig");
    RIG.call_once(|| {
        std::fs::create_dir_all(rig).unwrap();
        std::fs::write(format!("{rig}/patch.json"), PATCH).unwrap();
        std::fs::write(format!("{rig}/fixtures.json"), FIXTURES).unwrap();
        std::fs::write(format!("{rig}/cues.json"), plain_cues()).unwrap();
    });
    let mut c = Command::new(env!("CARGO_BIN_EXE_lumora-play"));
    // Not where an engine of the user, or of another test, may be.
    static HOMES: AtomicUsize = AtomicUsize::new(0);
    let home = format!(
        "{}/play-{}-{}",
        env!("CARGO_TARGET_TMPDIR"),
        std::process::id(),
        HOMES.fetch_add(1, Ordering::SeqCst)
    );
    c.env("LUMORA_HOME", home);
    c.current_dir(root)
        .args(["--rig", rig])
        .args(["--profile", "profiles/robe-iforte-ltx-mode-1.json"])
        .args(["--fade", "0"])
        .args(extra)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c
}

fn finish(mut c: Command, input: &str) -> Finished {
    let mut child = c.spawn().unwrap();
    // The program may already have ended because of its arguments.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    child.wait_with_output().unwrap()
}

#[test]
fn program_sends_only_with_send() {
    let (rx, addr) = receiver();
    rx.set_read_timeout(Some(Duration::from_millis(200)))
        .unwrap();
    // An interface alone is still a dry run.
    let done = finish(
        play(&["--interface", "127.0.0.1", "--unicast", &addr]),
        "\ns\nq\n",
    );
    let text = String::from_utf8(done.stdout).unwrap();
    assert!(done.status.success());
    assert!(text.starts_with("Dry run"), "{text}");
    assert!(
        text.contains("cue 1 | iforte-ltx-01: dimmer 100%"),
        "{text}"
    );
    assert!(rx.recv(&mut [0; 1024]).is_err());

    let refused: [&[&str]; 4] = [
        &["--send"],
        &["--send", "--interface", "0.0.0.0"],
        &["--rate", "45"],
        &["--fast"],
    ];
    for args in refused {
        assert!(!finish(play(args), "").status.success(), "{args:?}");
    }
}

#[test]
fn program_sends_until_quit() {
    let (rx, addr) = receiver();
    let mut child = play(&["--send", "--interface", "127.0.0.1", "--unicast", &addr])
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    // Frames start at once, with the dimmer closed.
    assert_eq!(receive(&rx)[126 + 52], 0);
    stdin.write_all(b"\n").unwrap();
    while receive(&rx)[126 + 52] != 255 {}
    stdin.write_all(b"q\n").unwrap();
    let mut ended = 0;
    while ended < 9 {
        if receive(&rx)[112] == 0x40 {
            ended += 1;
        }
    }
    assert!(child.wait().unwrap().success());
}

#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "needs: sudo ifconfig lo0 alias 127.0.0.2"
)]
fn program_sends_on_two_networks_until_quit() {
    let (a, to_a) = receiver();
    let b = UdpSocket::bind("127.0.0.2:0").unwrap();
    b.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let to = format!("{to_a},{}", b.local_addr().unwrap());
    let mut args = vec!["--send", "--interface", "127.0.0.1", "--unicast", &to];
    let refused: [&[&str]; 3] = [&[], &["--second", "127.0.0.1"], &["--second", "0.0.0.0"]];
    for more in refused {
        let done = finish(play(&[&args[..], more].concat()), "q\n");
        assert!(!done.status.success(), "{more:?}");
    }
    args.extend(["--second", "127.0.0.2"]);
    let mut child = play(&args).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let first = receive(&a);
    assert_eq!(first, receive(&b));
    stdin.write_all(b"q\n").unwrap();
    for rx in [a, b] {
        let mut ended = 0;
        while ended < 9 {
            if receive(&rx)[112] == 0x40 {
                ended += 1;
            }
        }
    }
    let done = child.wait_with_output().unwrap();
    assert!(done.status.success());
    let text = String::from_utf8(done.stdout).unwrap();
    assert!(text.contains("from 127.0.0.1 and from 127.0.0.2"), "{text}");
}

#[test]
fn an_output_can_have_a_second_address() {
    let mut r = runner();
    let Ok(Reply::Text(told)) = r.command("output all artnet 10.0.0.5,10.1.0.5", 0) else {
        panic!()
    };
    assert!(
        told.contains("Art-Net to 10.0.0.5 (second network 10.1.0.5)"),
        "{told}"
    );
    assert!(r.show().contains("\"second\":\"10.1.0.5:6454\""));
    for wrong in ["10.0.0.5,", "10.0.0.5,239.255.0.1"] {
        let command = format!("output all sacn {wrong}");
        assert!(r.command(&command, 0).is_err(), "{wrong}");
    }
}

/// Dimmer cues on unit 1. Cue 1 rises in 1 s after a delay of 1 s and is
/// followed after 4 s; cue 2 falls in 2 s and is followed after 3 s.
const TIMED: &str = r#"[
  {"id":"a","number":"1","block":false,"follow_us":4000000,
   "timing":{"up_us":1000000,"down_us":9000000,"delay_us":1000000},
   "changes":[{"fixture":"iforte-ltx-01","attribute":"dimmer","value":65280}]},
  {"id":"b","number":"2","block":false,"follow_us":3000000,
   "timing":{"up_us":9000000,"down_us":2000000},
   "changes":[{"fixture":"iforte-ltx-01","attribute":"dimmer","value":0}]},
  {"id":"c","number":"3","block":false,"follow_us":1,
   "changes":[{"fixture":"iforte-ltx-01","attribute":"dimmer","value":65280}]}
]"#;

fn timed() -> Runner {
    Runner::load(PATCH, FIXTURES, PROFILE, TIMED, 2 * S).unwrap()
}

#[test]
fn cues_use_their_own_timing_and_follow() {
    let mut r = timed();
    r.command("", 0).unwrap();
    assert_eq!(channel(&mut r, S, 53), 0);
    assert_eq!(channel(&mut r, S + S / 2, 53), 0x7F);
    assert_eq!(channel(&mut r, 2 * S, 53), 255);
    let Ok(Reply::Text(status)) = r.command("s", 3 * S) else {
        panic!()
    };
    assert!(status.contains("next cue in 1.0 s"), "{status}");
    // Cue 2 starts at 4 s and falls in 2 s; cue 3 starts at 7 s with the
    // default 2 s. Nothing follows the last cue.
    assert_eq!(channel(&mut r, 4 * S - 1, 53), 255);
    assert_eq!(r.cue().as_deref(), Some("1"));
    assert_eq!(channel(&mut r, 5 * S, 53), 0x7F);
    assert_eq!(r.cue().as_deref(), Some("2"));
    assert_eq!(channel(&mut r, 8 * S, 53), 0x7F);
    assert_eq!(channel(&mut r, 99 * S, 53), 255);
    assert_eq!(r.cue().as_deref(), Some("3"));
}

#[test]
fn follow_times_do_not_depend_on_how_often_ticks_come() {
    for end in [4 * S + 7, 5 * S, 7 * S + 123_456, 8 * S] {
        let (mut often, mut once) = (timed(), timed());
        often.command("", 0).unwrap();
        once.command("", 0).unwrap();
        for t in (0..end).step_by(33_333) {
            often.tick(t).unwrap();
        }
        often.tick(end).unwrap();
        // Two follows can be due in a single tick.
        once.tick(end).unwrap();
        assert_eq!(often.cue(), once.cue());
        assert_eq!(often.frames(), once.frames(), "at {end}");
    }
}

#[test]
fn pause_holds_the_follow_time_and_back_cancels_it() {
    let mut r = timed();
    r.command("", 0).unwrap();
    r.command("p", 3 * S).unwrap();
    r.tick(50 * S).unwrap();
    assert_eq!(r.cue().as_deref(), Some("1"));
    r.command("p", 50 * S).unwrap();
    r.tick(51 * S - 1).unwrap();
    assert_eq!(r.cue().as_deref(), Some("1"));
    r.tick(51 * S).unwrap();
    assert_eq!(r.cue().as_deref(), Some("2"));
    // Going back stays there.
    r.command("b", 52 * S).unwrap();
    r.tick(90 * S).unwrap();
    assert_eq!(r.cue().as_deref(), Some("1"));
    // Go starts following again, and release ends it.
    r.command("g", 90 * S).unwrap();
    r.command("r", 91 * S).unwrap();
    r.tick(99 * S).unwrap();
    assert_eq!(r.cue(), None);
    // A follow that is due comes before a command given at the same time.
    r.command("c 1", 100 * S).unwrap();
    r.command("g", 104 * S).unwrap();
    assert_eq!(r.cue().as_deref(), Some("3"));
}

#[test]
fn the_demo_cues_load() {
    let mut r = Runner::load(PATCH, FIXTURES, PROFILE, CUES, 0).unwrap();
    r.command("", 0).unwrap();
    r.tick(6 * S).unwrap();
    assert_eq!(r.cue().as_deref(), Some("2"));
    r.tick(60 * S).unwrap();
    assert_eq!(r.cue().as_deref(), Some("2"));
}

/// The `key` of each cue in the state.
fn in_state(r: &mut Runner, t: i64, key: &str) -> Vec<serde_json::Value> {
    let view = r.view(t).unwrap();
    let cues = view["cues"].as_array().unwrap();
    cues.iter().map(|c| c[key].clone()).collect()
}

fn say(r: &mut Runner, t: i64, line: &str) -> String {
    match r.command(line, t) {
        Ok(Reply::Text(text)) => text,
        other => panic!("{line}: {other:?}"),
    }
}

#[test]
fn hang_is_set_shown_and_saved() {
    let mut r = runner();
    let before = r.show();
    assert_eq!(in_state(&mut r, 0, "hang"), vec![json!(null); 4]);

    assert_eq!(say(&mut r, 0, "hang 1 2.5"), "hang set for cue 1");
    assert_eq!(say(&mut r, 0, "hang 2 -0,5"), "hang set for cue 2");
    let hangs = [json!(2.5), json!(-0.5), json!(null), json!(null)];
    assert_eq!(in_state(&mut r, 0, "hang"), hangs);
    let list = say(&mut r, 0, "list");
    let lines: Vec<&str> = list.lines().collect();
    assert!(
        lines[0].ends_with(", next cue 2.5 s after the fades are complete"),
        "{list}"
    );
    assert!(
        lines[1].ends_with(", next cue 0.5 s before the fades are complete"),
        "{list}"
    );
    assert!(!lines[2].contains("next cue"), "{list}");

    let mut again = Runner::load(PATCH, FIXTURES, PROFILE, &r.show(), 2 * S).unwrap();
    assert_eq!(in_state(&mut again, 0, "hang"), hangs);
    assert_eq!(say(&mut again, 0, "list"), list);

    for bad in [
        "hang 1",
        "hang 1 x",
        "hang 9 1",
        "hang 1 90000",
        "hang 1 -90000",
    ] {
        assert!(r.command(bad, 0).is_err(), "{bad}");
    }
    assert_eq!(in_state(&mut r, 0, "hang"), hangs);

    // Each is one undo step.
    say(&mut r, 0, "hang 1 off");
    assert_eq!(in_state(&mut r, 0, "hang")[0], json!(null));
    say(&mut r, 0, "undo");
    assert_eq!(in_state(&mut r, 0, "hang"), hangs);
    say(&mut r, 0, "undo");
    say(&mut r, 0, "undo");
    assert_eq!(r.show(), before);
}

#[test]
fn hang_and_follow_take_each_others_place() {
    let mut r = runner();
    say(&mut r, 0, "follow 1 4");
    assert_eq!(
        say(&mut r, 0, "hang 1 -1"),
        "hang set for cue 1, in place of its follow"
    );
    assert_eq!(in_state(&mut r, 0, "follow")[0], json!(null));
    assert_eq!(in_state(&mut r, 0, "hang")[0], json!(-1.0));
    // One undo brings back what was there.
    say(&mut r, 0, "undo");
    assert_eq!(in_state(&mut r, 0, "follow")[0], json!(4.0));
    assert_eq!(in_state(&mut r, 0, "hang")[0], json!(null));
    say(&mut r, 0, "redo");

    // Taking away what is not there leaves the other.
    assert_eq!(say(&mut r, 0, "follow 1 off"), "follow set for cue 1");
    assert_eq!(in_state(&mut r, 0, "hang")[0], json!(-1.0));
    assert_eq!(
        say(&mut r, 0, "follow 1 3"),
        "follow set for cue 1, in place of its hang"
    );
    assert_eq!(in_state(&mut r, 0, "hang")[0], json!(null));
    assert_eq!(say(&mut r, 0, "hang 1 off"), "hang set for cue 1");
    assert_eq!(in_state(&mut r, 0, "follow")[0], json!(3.0));
    say(&mut r, 0, "follow 1 off");
    say(&mut r, 0, "undo");
    say(&mut r, 0, "undo");
    assert_eq!(in_state(&mut r, 0, "hang")[0], json!(-1.0));
}

#[test]
fn the_next_cue_starts_by_a_hang() {
    // The fades of the cues take 2 s.
    for (hang, at) in [("1.5", 3 * S + S / 2), ("-0.5", S + S / 2)] {
        let mut r = runner();
        say(&mut r, 0, &format!("hang 1 {hang}"));
        r.command("", 0).unwrap();
        r.tick(at - 1).unwrap();
        assert_eq!(r.cue().as_deref(), Some("1"), "{hang}");
        r.tick(at).unwrap();
        assert_eq!(r.cue().as_deref(), Some("2"), "{hang}");
    }
}

#[test]
fn a_dry_run_knows_which_show_it_is_for_its_link() {
    // Off, so that no link is read.
    let done = finish(play(&[]), "outside link off\nq!\n");
    let text = String::from_utf8(done.stdout).unwrap();
    assert!(
        text.contains("the link and its copy are forgotten"),
        "{text}"
    );
}

#[test]
fn what_is_recorded_is_kept_when_the_input_ends() {
    let show = format!(
        "{}/recorded-{}.json",
        env!("CARGO_TARGET_TMPDIR"),
        std::process::id()
    );
    let input = "timeline add Song\ntimeline 1 record\ng\n";
    std::fs::write(&show, plain_cues()).unwrap();
    // Only a desk that sends has the light. To this computer only.
    let (_rx, addr) = receiver();
    let send = [
        "--send",
        "--interface",
        "127.0.0.1",
        "--unicast",
        &addr,
        "--cues",
        &show,
    ];
    let done = finish(play(&send), input);
    let text = String::from_utf8(done.stdout).unwrap();
    assert!(
        done.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&done.stderr)
    );
    assert!(text.contains("kept 1 recorded events"), "{text}");
    let kept = std::fs::read_to_string(format!("{show}.autosave")).unwrap();
    assert!(kept.contains("\"events\""), "{kept}");
}
