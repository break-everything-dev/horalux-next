//! Tests of the framing, the client and the event stream.

use super::*;
use crate::ipc::protocol::StatusInfo;
use crate::local::LocalListener;

fn temp_socket(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("horalux-ipc-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("s.sock");
    (dir, path)
}

#[test]
fn framing_round_trips() {
    let mut buf = Vec::new();
    let sent = ServerMessage::event(Event::VisibilityChanged { visible: true, paused: false });
    write_message(&mut buf, &sent).unwrap();
    write_message(&mut buf, &ServerMessage::response(3, Response::Ok)).unwrap();
    assert_eq!(buf.iter().filter(|&&b| b == b'\n').count(), 2);
    let mut r = std::io::Cursor::new(buf);
    let a: ServerMessage = read_message(&mut r).unwrap().unwrap();
    let b: ServerMessage = read_message(&mut r).unwrap().unwrap();
    assert_eq!(a, sent);
    assert_eq!(b.response, Some(Response::Ok));
    assert!(read_message::<_, ServerMessage>(&mut r).unwrap().is_none());
}

#[test]
fn oversized_lines_give_one_error_then_resync() {
    let big = "x".repeat(3 * MAX_MESSAGE_BYTES);
    let tail = r#"{"v":1,"id":5,"request":{"type":"quit"}}"#;
    let ping = r#"{"v":1,"id":6,"request":{"type":"ping"}}"#;
    // The crafted tail of the long line must not run as a request.
    let input = format!("{big}{tail}\n\n   \n{ping}\n");
    let mut r = LineReader::new(BufReader::with_capacity(4096, input.as_bytes()));
    assert!(matches!(r.read_message::<ClientMessage>(), Err(IpcError::TooLarge)));
    let next: ClientMessage = r.read_message().unwrap().unwrap();
    assert_eq!(next.id, 6, "blank lines skipped, resynced at the next newline");
    assert!(r.read_message::<ClientMessage>().unwrap().is_none());

    // The free function behaves the same on a shared reader.
    let mut shared = BufReader::with_capacity(4096, input.as_bytes());
    assert!(read_message::<_, ClientMessage>(&mut shared).is_err());
    assert_eq!(read_message::<_, ClientMessage>(&mut shared).unwrap().unwrap().id, 6);

    // A line of exactly the limit is fine; encoding refuses bigger ones.
    let exact = format!("\"{}\"\n", "y".repeat(MAX_MESSAGE_BYTES - 2));
    let mut r = LineReader::new(exact.as_bytes());
    assert!(r.read_message::<String>().unwrap().is_some());
    assert!(matches!(encode_line(&"z".repeat(MAX_MESSAGE_BYTES)), Err(IpcError::TooLarge)));
}

#[test]
fn lines_survive_timeouts_in_the_middle() {
    /// Yields its chunks, with a "would block" error between them.
    struct Choppy(Vec<&'static [u8]>, bool);
    impl std::io::Read for Choppy {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.1 = !self.1;
            if self.1 {
                return Err(std::io::ErrorKind::WouldBlock.into());
            }
            let Some(chunk) = (!self.0.is_empty()).then(|| self.0.remove(0)) else { return Ok(0) };
            buf[..chunk.len()].copy_from_slice(chunk);
            Ok(chunk.len())
        }
    }
    let src = Choppy(vec![br#"{"v":1,"#, br#""event":{"type":"#, b"\"shutting_down\"}}\n"], false);
    let mut r = LineReader::new(BufReader::new(src));
    let mut timeouts = 0;
    let msg: ServerMessage = loop {
        match r.read_message() {
            Ok(Some(m)) => break m,
            Err(IpcError::Timeout) => timeouts += 1,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(msg.event, Some(Event::ShuttingDown));
    assert_eq!(timeouts, 3);
}

#[test]
fn io_errors_map_to_clear_variants() {
    use std::io::{Error, ErrorKind as K};
    assert!(matches!(IpcError::from(Error::from(K::WouldBlock)), IpcError::Timeout));
    assert!(matches!(IpcError::from(Error::from(K::BrokenPipe)), IpcError::Closed));
    assert!(matches!(IpcError::from(Error::from(K::PermissionDenied)), IpcError::Io(_)));
    assert!(is_trusted_uid(crate::paths::current_uid()));
    assert!(is_trusted_uid(0));
}

#[test]
fn connecting_to_nothing_is_not_running() {
    let (dir, path) = temp_socket("none");
    let err = Client::connect(&path).unwrap_err();
    assert!(err.is_not_running(), "{err:?}");
    // A stale socket file with nobody listening behind it.
    drop(LocalListener::bind(&path).unwrap());
    assert!(Client::connect(&path).unwrap_err().is_not_running());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn client_talks_to_a_server_and_maps_remote_errors() {
    let (dir, path) = temp_socket("client");
    let listener = LocalListener::bind(&path).unwrap();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        assert_eq!(peer_uid(&stream).unwrap(), crate::paths::current_uid());
        let mut reader = LineReader::new(BufReader::new(stream.try_clone().unwrap()));
        let mut writer = stream;
        let msg: ClientMessage = reader.read_message().unwrap().unwrap();
        assert_eq!(msg.request, Request::Ping);
        let pong = Response::Pong { version: "x".into(), pid: 9 };
        write_message(&mut writer, &ServerMessage::response(msg.id, pong)).unwrap();
        let msg: ClientMessage = reader.read_message().unwrap().unwrap();
        let err = Response::Error { kind: ErrorKind::InvalidValue, message: "nope".into() };
        write_message(&mut writer, &ServerMessage::response(msg.id, err)).unwrap();
        let msg: ClientMessage = reader.read_message().unwrap().unwrap();
        let status = Response::Status(Box::new(StatusInfo { pid: 9, ..StatusInfo::default() }));
        write_message(&mut writer, &ServerMessage::response(msg.id, status)).unwrap();
    });
    let mut client = Client::connect(&path).unwrap();
    assert_eq!(client.ping().unwrap(), ("x".to_owned(), 9));
    let err = client.request(Request::Set { key: "a".into(), value: "b".into() }).unwrap_err();
    assert!(matches!(&err, IpcError::Remote { kind: ErrorKind::InvalidValue, .. }), "{err:?}");
    assert_eq!(err.to_string(), "nope");
    assert!(matches!(client.request(Request::Status).unwrap(), Response::Status(s) if s.pid == 9));
    server.join().unwrap();
    assert!(matches!(client.request(Request::Ping), Err(IpcError::Closed)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn requests_time_out_even_while_events_keep_arriving() {
    let (dir, path) = temp_socket("timeout");
    let listener = LocalListener::bind(&path).unwrap();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut writer = stream;
        // Never answer, but keep pushing events faster than the timeout.
        for _ in 0..20 {
            let e = ServerMessage::event(Event::VisibilityChanged { visible: false, paused: true });
            if write_message(&mut writer, &e).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    });
    let mut client = Client::connect(&path).unwrap();
    client.set_timeout(Some(Duration::from_millis(150)));
    let started = Instant::now();
    assert!(matches!(client.request(Request::Ping), Err(IpcError::Timeout)));
    // Generous: a loaded CI machine is slow, but never seconds slow.
    assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
    // The events that arrived meanwhile are kept.
    assert!(client.next_event(Some(Duration::from_millis(10))).is_ok());
    server.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn event_streams_keep_early_events_and_can_be_shut_down() {
    let (dir, path) = temp_socket("events");
    let listener = LocalListener::bind(&path).unwrap();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut writer = stream;
        let msg: ClientMessage = read_message(&mut reader).unwrap().unwrap();
        assert_eq!(msg.request, Request::Subscribe);
        // An event that races ahead of the reply must not be lost.
        let first = Event::VisibilityChanged { visible: true, paused: false };
        write_message(&mut writer, &ServerMessage::event(first)).unwrap();
        write_message(&mut writer, &ServerMessage::response(msg.id, Response::Ok)).unwrap();
        write_message(&mut writer, &ServerMessage::event(Event::ShuttingDown)).unwrap();
        // Wait for the client to hang up.
        let _ = read_message::<_, ClientMessage>(&mut reader);
    });
    let mut events = Client::connect(&path).unwrap().subscribe().unwrap();
    assert_eq!(events.recv_timeout(None).unwrap(), Event::VisibilityChanged { visible: true, paused: false });
    assert_eq!(events.recv_timeout(Some(Duration::from_secs(5))).unwrap(), Event::ShuttingDown);
    assert!(matches!(events.recv_timeout(Some(Duration::from_millis(50))), Err(IpcError::Timeout)));
    let handle = events.shutdown_handle();
    let stopper = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        handle.shutdown();
    });
    assert!(matches!(events.recv_timeout(None), Err(IpcError::Closed)));
    assert!(matches!(events.recv_timeout(None), Err(IpcError::Closed)));
    stopper.join().unwrap();
    server.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn shutting_down_does_not_wait_for_the_server() {
    let (dir, path) = temp_socket("hangup");
    let listener = LocalListener::bind(&path).unwrap();
    let (done, wait) = std::sync::mpsc::channel::<()>();
    // A server that never hangs up, such as one that is stuck.
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let msg: ClientMessage =
            read_message(&mut BufReader::new(stream.try_clone().unwrap())).unwrap().unwrap();
        write_message(&mut &stream, &ServerMessage::response(msg.id, Response::Ok)).unwrap();
        let _ = wait.recv();
    });
    let mut events = Client::connect(&path).unwrap().subscribe().unwrap();
    let handle = events.shutdown_handle();
    let reader = std::thread::spawn(move || {
        let waiting = events.recv_timeout(None);
        (waiting, events.recv_timeout(None))
    });
    std::thread::sleep(Duration::from_millis(100));
    handle.shutdown();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !reader.is_finished() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(reader.is_finished(), "the reader still waits");
    assert!(matches!(reader.join().unwrap(), (Err(IpcError::Closed), Err(IpcError::Closed))));
    done.send(()).unwrap();
    server.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
