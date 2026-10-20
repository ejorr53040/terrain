//! The Node agent's API over its Unix socket, one request per connection.
//! ponytail: plain HTTP/1.0 by hand (no chunking, body ends at close) instead of
//! hyper; enough for the agent's JSON answers, switch if it ever streams.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use cirro_proto::ErrorBody;
use serde::de::DeserializeOwned;

use crate::{Command, Poll};

/// `GET /stats` and `GET /vms?all=true`.
pub fn poll(socket: &Path) -> Result<Poll, String> {
    Ok(Poll {
        stats: get(socket, "/stats")?,
        vms: get(socket, "/vms?all=true")?,
    })
}

/// Park or wake `vm`; the agent's error message on failure.
pub fn act(socket: &Path, vm: &str, command: Command) -> Result<(), String> {
    // A wake boots a VM from its snapshot, which takes a moment.
    request(socket, "POST", &command.path(vm), Duration::from_secs(30)).map(drop)
}

fn get<T: DeserializeOwned>(socket: &Path, path: &str) -> Result<T, String> {
    // Short, so a hung agent greys the Node block soon.
    let body = request(socket, "GET", path, Duration::from_secs(5))?;
    serde_json::from_slice(&body).map_err(|e| format!("unexpected answer to {path}: {e}"))
}

fn request(socket: &Path, method: &str, path: &str, timeout: Duration) -> Result<Vec<u8>, String> {
    let io = |e: std::io::Error| format!("Node agent at {}: {e}", socket.display());
    let mut stream = UnixStream::connect(socket).map_err(io)?;
    stream.set_read_timeout(Some(timeout)).map_err(io)?;
    write!(
        stream,
        "{method} {path} HTTP/1.0\r\nhost: agent\r\ncontent-length: 0\r\n\r\n"
    )
    .map_err(io)?;
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).map_err(io)?;
    let split = answer
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| format!("Node agent at {}: answer has no headers", socket.display()))?;
    let (head, body) = (
        String::from_utf8_lossy(&answer[..split]),
        answer[split + 4..].to_vec(),
    );
    let status = head.split(' ').nth(1).unwrap_or("");
    if status.starts_with('2') {
        return Ok(body);
    }
    Err(serde_json::from_slice::<ErrorBody>(&body)
        .map(|e| e.error)
        .unwrap_or_else(|_| format!("the Node agent answered {status} to {method} {path}")))
}
