//! Prueba de punta a punta: una instancia le manda archivos a otra por
//! localhost usando el protocolo completo (UKEY2, cifrado, payloads).

use std::sync::mpsc;
use std::time::Duration;

use ez_droid_share_core::{start, Command, Config, DeviceType, Direction, Event, RemoteDevice, TransferState};

fn config(name: &str, dir: &std::path::Path) -> Config {
    Config {
        device_name: name.into(),
        device_type: DeviceType::Laptop,
        download_dir: dir.to_path_buf(),
        port: 0,
        visible: false,
    }
}

fn wait<T>(rx: &mpsc::Receiver<Event>, mut f: impl FnMut(&Event) -> Option<T>) -> T {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let ev = rx.recv_timeout(left).expect("timeout esperando evento");
        if let Some(v) = f(&ev) {
            return v;
        }
    }
}

fn run_transfer(accept: bool) -> (Vec<Event>, Vec<Event>, tempdir::TempDirs) {
    let dirs = tempdir::TempDirs::new();
    let (rtx, rrx) = mpsc::channel();
    let (stx, srx) = mpsc::channel();
    let receiver = start(config("Receptor", &dirs.recv), move |e| {
        let _ = rtx.send(e);
    })
    .unwrap();
    let sender = start(config("Emisor", &dirs.send), move |e| {
        let _ = stx.send(e);
    })
    .unwrap();

    let port = wait(&rrx, |e| match e {
        Event::Listening { port } => Some(*port),
        _ => None,
    });

    let files: Vec<_> = [
        ("hola.txt", b"hola mundo".to_vec()),
        ("grande.bin", vec![42u8; 1_300_000]),
    ]
    .into_iter()
    .map(|(name, data)| {
        let p = dirs.send.join(name);
        std::fs::write(&p, data).unwrap();
        p
    })
    .collect();

    sender.send(Command::Send {
        device: RemoteDevice {
            id: "test".into(),
            name: "Receptor".into(),
            device_type: DeviceType::Laptop,
            addr: format!("127.0.0.1:{port}").parse().unwrap(),
        },
        files,
    });

    let mut recv_events = Vec::new();
    let mut send_events = Vec::new();
    let mut pins = (None, None);
    loop {
        let ev = wait(&rrx, |e| Some(e.clone()));
        if let Event::Transfer(t) = &ev {
            assert_eq!(t.direction, Direction::Incoming);
            if t.pin.is_some() {
                pins.0 = t.pin.clone();
            }
            if t.state == TransferState::AwaitingUser {
                assert_eq!(t.peer_name, "Emisor");
                assert_eq!(t.items.len(), 2);
                receiver.send(Command::Respond { id: t.id, accept });
            }
            let done = t.state.is_finished();
            recv_events.push(ev);
            if done {
                break;
            }
        }
    }
    loop {
        let ev = wait(&srx, |e| Some(e.clone()));
        if let Event::Transfer(t) = &ev {
            if t.pin.is_some() {
                pins.1 = t.pin.clone();
            }
            let done = t.state.is_finished();
            send_events.push(ev);
            if done {
                break;
            }
        }
    }
    assert!(pins.0.is_some());
    assert_eq!(pins.0, pins.1, "ambos lados deben mostrar el mismo PIN");
    (recv_events, send_events, dirs)
}

fn last_state(events: &[Event]) -> TransferState {
    events
        .iter()
        .rev()
        .find_map(|e| match e {
            Event::Transfer(t) => Some(t.state.clone()),
            _ => None,
        })
        .unwrap()
}

#[test]
fn transfer_accepted() {
    let (recv, send, dirs) = run_transfer(true);
    assert_eq!(last_state(&recv), TransferState::Done);
    assert_eq!(last_state(&send), TransferState::Done);
    assert_eq!(std::fs::read(dirs.recv.join("hola.txt")).unwrap(), b"hola mundo");
    assert_eq!(
        std::fs::read(dirs.recv.join("grande.bin")).unwrap(),
        vec![42u8; 1_300_000]
    );
}

#[test]
fn transfer_rejected() {
    let (recv, send, dirs) = run_transfer(false);
    assert_eq!(last_state(&recv), TransferState::Rejected);
    assert_eq!(last_state(&send), TransferState::Rejected);
    assert_eq!(std::fs::read_dir(&dirs.recv).unwrap().count(), 0);
}

mod tempdir {
    use std::path::PathBuf;

    pub struct TempDirs {
        root: PathBuf,
        pub send: PathBuf,
        pub recv: PathBuf,
    }

    impl TempDirs {
        pub fn new() -> Self {
            let root = std::env::temp_dir().join(format!("eds-test-{}", rand_suffix()));
            let send = root.join("send");
            let recv = root.join("recv");
            std::fs::create_dir_all(&send).unwrap();
            std::fs::create_dir_all(&recv).unwrap();
            Self { root, send, recv }
        }
    }

    impl Drop for TempDirs {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn rand_suffix() -> String {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        format!("{n:x}-{}", std::process::id())
    }
}
