//! Local bridge for the menu bar. No network discovery or shell commands.
//! The menu only gets a port and a sending flag, never the show.
#[cfg(target_os = "macos")]
fn main() -> Result<(), String> {
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, SocketAddr, TcpStream};
    use std::time::Duration;
    let home = lumora_desk::folders::home()?;
    let port = std::fs::read_to_string(home.join("file"))
        .map_err(|_| "Waiting for the desk")?
        .trim()
        .parse::<u16>()
        .map_err(|_| "Invalid desk port")?;
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let wait = Duration::from_secs(2);
    let mut socket =
        TcpStream::connect_timeout(&address, wait).map_err(|_| "The desk is not answering")?;
    socket
        .set_read_timeout(Some(wait))
        .map_err(|e| e.to_string())?;
    socket
        .set_write_timeout(Some(wait))
        .map_err(|e| e.to_string())?;
    let request = match std::env::args().nth(1).as_deref() {
        Some("status") => format!("GET /state HTTP/1.1\r\nHost: {address}\r\n\r\n"),
        Some("stop") => {
            let body = r#"{"lines":["quit stop"]}"#;
            format!("POST /command HTTP/1.1\r\nHost: {address}\r\nOrigin: http://{address}\r\nContent-Length: {}\r\n\r\n{body}",body.len())
        }
        _ => return Err("Use status or stop".into()),
    };
    socket
        .write_all(request.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut reply = String::new();
    socket
        .take(32 * 1024 * 1024)
        .read_to_string(&mut reply)
        .map_err(|e| e.to_string())?;
    let (_, body) = reply.split_once("\r\n\r\n").ok_or("Incomplete response")?;
    let data: serde_json::Value = serde_json::from_str(body).map_err(|_| "Invalid response")?;
    if let Some(live) = data["sending"].as_bool() {
        println!("{port} {live}");
    } else if data["reply"] != "Closing Lumora" {
        return Err("Cannot confirm shutdown. Check the desk.".into());
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("The menu bar is only available on macOS.");
}
