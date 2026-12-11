//! Talks to a running Fader through its control port.

use crate::protocol::{Op, Request, Response};
use crate::server::{info_path, ControlInfo};
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(15);
const NOT_RUNNING: &str = "Fader is not running. Open Fader first, then try again.";

/// Sends `op` to the Fader running for this user.
pub fn send(op: &Op) -> Result<Value, String> {
    let path = info_path().ok_or("no config folder to find Fader in")?;
    let text = std::fs::read(&path).map_err(|_| NOT_RUNNING.to_string())?;
    let info: ControlInfo = serde_json::from_slice(&text)
        .map_err(|e| format!("Fader's control file is damaged: {e}"))?;
    send_to(info.port, &info.token, op)
}

/// Sends `op` to the control port on `port`.
pub fn send_to(port: u16, token: &str, op: &Op) -> Result<Value, String> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT)
        .map_err(|_| NOT_RUNNING.to_string())?;
    stream
        .set_read_timeout(Some(ANSWER_TIMEOUT))
        .map_err(|e| e.to_string())?;
    let request = Request {
        token: token.to_string(),
        op: op.clone(),
    };
    let mut line = serde_json::to_vec(&request).map_err(|e| e.to_string())?;
    line.push(b'\n');
    stream
        .write_all(&line)
        .map_err(|e| format!("could not reach Fader: {e}"))?;
    let mut answer = String::new();
    BufReader::new(stream)
        .read_line(&mut answer)
        .map_err(|e| format!("Fader did not answer: {e}"))?;
    let response: Response =
        serde_json::from_str(&answer).map_err(|e| format!("Fader's answer made no sense: {e}"))?;
    response.into_result()
}
