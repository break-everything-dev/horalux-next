use horalux_core::local::LocalListener;
use std::io::BufReader;
use std::time::Instant;

use horalux_core::ipc::transport::{LineReader, write_message};
use horalux_core::ipc::{ClientMessage, ErrorKind, ServerMessage};

use super::*;

/// A tiny daemon: answers every request and echoes config changes to subscribers.
fn serve(listener: LocalListener, requests: Sender<Request>) {
    let subscribers: Arc<Mutex<Vec<horalux_core::local::LocalStream>>> = Arc::default();
    for stream in listener.incoming() {
        let Ok(stream) = stream else { return };
        let requests = requests.clone();
        let subscribers = subscribers.clone();
        std::thread::spawn(move || {
            let mut reader = LineReader::new(BufReader::new(stream.try_clone().unwrap()));
            let mut writer = stream.try_clone().unwrap();
            while let Ok(Some(msg)) = reader.read_message::<ClientMessage>() {
                let _ = requests.send(msg.request.clone());
                let response = match &msg.request {
                    Request::Ping => Response::Pong { version: "9.9".into(), pid: 1 },
                    Request::Status => Response::Status(Box::default()),
                    Request::GetConfig => Response::Config { config: Box::default(), warnings: vec![] },
                    Request::ListStyles => Response::Styles { styles: vec![] },
                    Request::ListOutputs => Response::Outputs { outputs: vec![] },
                    Request::SetConfig { config, .. } => {
                        for s in subscribers.lock().unwrap().iter_mut() {
                            let ev = Event::ConfigChanged { config: config.clone() };
                            let _ = write_message(s, &ServerMessage::event(ev));
                        }
                        Response::Config { config: config.clone(), warnings: vec!["clamped".into()] }
                    }
                    Request::Flash { duration_ms: Some(0) } => {
                        Response::Error { kind: ErrorKind::InvalidValue, message: "too short".into() }
                    }
                    _ => Response::Ok,
                };
                write_message(&mut writer, &ServerMessage::response(msg.id, response)).unwrap();
                if msg.request == Request::Subscribe {
                    subscribers.lock().unwrap().push(stream.try_clone().unwrap());
                }
            }
        });
    }
}

fn wait_for(rx: &Receiver<WorkerMsg>, mut pred: impl FnMut(&WorkerMsg) -> bool) -> Vec<WorkerMsg> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut seen = Vec::new();
    while Instant::now() < deadline {
        if let Ok(msg) = rx.recv_timeout(Duration::from_millis(50)) {
            let hit = pred(&msg);
            seen.push(msg);
            if hit {
                return seen;
            }
        }
    }
    panic!("timed out; saw {seen:#?}");
}

fn temp_socket(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("horalux-gui-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("s.sock");
    let _ = std::fs::remove_file(&path);
    path
}

#[test]
fn connects_fetches_previews_and_reports_events() {
    let path = temp_socket("connect");
    let listener = LocalListener::bind(&path).unwrap();
    let (req_tx, req_rx) = mpsc::channel();
    std::thread::spawn(move || serve(listener, req_tx));

    let (worker, rx) = Worker::spawn(path.clone(), || {}).unwrap();
    let seen = wait_for(&rx, |m| matches!(m, WorkerMsg::Status(_)));
    assert!(seen.contains(&WorkerMsg::Connected { version: "9.9".into() }));
    assert!(seen.iter().any(|m| matches!(m, WorkerMsg::Config(_))));
    assert!(seen.iter().any(|m| matches!(m, WorkerMsg::Styles(_))));

    // Wait until the event connection is subscribed before changing anything.
    let deadline = Instant::now() + Duration::from_secs(5);
    while !req_rx.try_iter().any(|r| r == Request::Subscribe) {
        assert!(Instant::now() < deadline, "never subscribed");
        std::thread::sleep(Duration::from_millis(20));
    }

    let mut config = Config::default();
    config.appearance.scale = 2.0;
    worker.request(
        Request::SetConfig { config: Box::new(config.clone()), transient: true },
        Purpose::Preview,
        "preview",
    );
    let seen = wait_for(&rx, |m| matches!(m, WorkerMsg::Done { purpose: Purpose::Preview, .. }));
    assert!(
        seen.iter().any(|m| matches!(m, WorkerMsg::PreviewApplied(c, w) if **c == config && w.len() == 1))
    );
    let is_event = |m: &WorkerMsg| matches!(m, WorkerMsg::Event(Event::ConfigChanged { .. }));
    if !seen.iter().any(is_event) {
        wait_for(&rx, is_event);
    }

    // Remote errors are reported with their message and keep the connection.
    worker.request(Request::Flash { duration_ms: Some(0) }, Purpose::Other, "flash");
    let seen = wait_for(&rx, |m| matches!(m, WorkerMsg::Failed { .. }));
    assert!(seen.iter().any(|m| matches!(m, WorkerMsg::Failed { message, .. } if message == "too short")));
    worker.request(Request::Save, Purpose::Save, "apply");
    let seen = wait_for(&rx, |m| matches!(m, WorkerMsg::Status(_)));
    assert!(seen.contains(&WorkerMsg::Done { purpose: Purpose::Save, label: "apply".into() }));
    assert!(!seen.iter().any(|m| matches!(m, WorkerMsg::Disconnected { .. })));
    drop(worker);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn reports_a_missing_daemon_and_connects_when_it_appears() {
    let path = temp_socket("reconnect");
    let (worker, rx) = Worker::spawn(path.clone(), || {}).unwrap();
    let seen = wait_for(&rx, |m| matches!(m, WorkerMsg::Disconnected { .. }));
    assert!(seen.iter().any(|m| matches!(
        m,
        WorkerMsg::Disconnected { reason, not_running: true } if reason.contains("isn't running")
    )));

    // Requests while disconnected fail politely instead of blocking.
    worker.request(Request::Toggle, Purpose::Other, "toggle");
    wait_for(&rx, |m| matches!(m, WorkerMsg::Failed { label, .. } if label == "toggle"));

    let listener = LocalListener::bind(&path).unwrap();
    let (req_tx, _req_rx) = mpsc::channel();
    std::thread::spawn(move || serve(listener, req_tx));
    worker.send(Command::ReconnectNow);
    wait_for(&rx, |m| matches!(m, WorkerMsg::Connected { .. }));
    drop(worker);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn queued_requests_run_before_shutdown() {
    let path = temp_socket("drain");
    let listener = LocalListener::bind(&path).unwrap();
    let (req_tx, req_rx) = mpsc::channel();
    std::thread::spawn(move || serve(listener, req_tx));
    let (worker, rx) = Worker::spawn(path.clone(), || {}).unwrap();
    wait_for(&rx, |m| matches!(m, WorkerMsg::Status(_)));
    worker.request(
        Request::SetConfig { config: Box::default(), transient: true },
        Purpose::Preview,
        "restore",
    );
    drop(worker);
    assert!(
        req_rx.try_iter().any(|r| matches!(r, Request::SetConfig { transient: true, .. })),
        "the restore must reach the daemon before the window closes"
    );
    let _ = std::fs::remove_file(&path);
}
