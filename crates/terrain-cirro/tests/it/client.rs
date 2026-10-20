use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;

use terrain_cirro::{Command, client};

/// A fake Node agent answering each connection with the next canned
/// `(status, body)`, and reporting each request line it got.
fn fake_agent(
    answers: Vec<(&'static str, &'static str)>,
) -> (PathBuf, mpsc::Receiver<String>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("agent.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for (status, body) in answers {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            tx.send(line.trim_end().to_string()).unwrap();
            let mut header = String::new();
            while reader.read_line(&mut header).unwrap() > 2 {
                header.clear();
            }
            write!(
                stream,
                "HTTP/1.0 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    (socket, rx, dir)
}

#[test]
fn park_and_wake_post_to_the_agent_and_its_error_comes_back() {
    let (socket, requests, _dir) = fake_agent(vec![
        (
            "200 OK",
            r#"{"name":"web","vm_address":null,"mem_mib":256,"vcpus":1,"started_at":1,"ended":null}"#,
        ),
        ("409 Conflict", r#"{"error":"quiz is not parked"}"#),
    ]);

    assert_eq!(client::act(&socket, "web", Command::Park), Ok(()));
    assert_eq!(requests.recv().unwrap(), "POST /vms/web/park HTTP/1.0");

    assert_eq!(
        client::act(&socket, "quiz", Command::Wake),
        Err("quiz is not parked".into())
    );
    assert_eq!(requests.recv().unwrap(), "POST /vms/quiz/wake HTTP/1.0");
}

#[test]
fn a_poll_reads_stats_and_every_vm_and_a_missing_socket_is_an_error() {
    let (socket, requests, dir) = fake_agent(vec![
        ("200 OK", r#"{"now":5,"node":[],"vms":[]}"#),
        (
            "200 OK",
            r#"[{"name":"quiz","vm_address":null,"mem_mib":256,"vcpus":1,"started_at":1,"ended":{"at":3,"reason":"parked"}}]"#,
        ),
    ]);

    let poll = client::poll(&socket).unwrap();
    assert_eq!(poll.stats.now, 5);
    assert_eq!(poll.vms[0].name, "quiz");
    assert_eq!(requests.recv().unwrap(), "GET /stats HTTP/1.0");
    assert_eq!(requests.recv().unwrap(), "GET /vms?all=true HTTP/1.0");

    let gone = client::poll(&dir.path().join("nothing.sock")).unwrap_err();
    assert!(gone.contains("nothing.sock"), "{gone}");
}
