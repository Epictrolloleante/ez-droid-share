//! Herramienta de prueba sin interfaz gráfica.
//!
//!   cargo run --example cli -- discover
//!   cargo run --example cli -- send "<parte del nombre>" archivo1 [archivo2 ...]
//!   cargo run --example cli -- receive [puerto] [carpeta]
//!
//! Con RUST_LOG=debug se ve todo el protocolo.
//! Variables opcionales: EDS_NAME (nombre visible) y EDS_DEVICE_TYPE
//! (phone, tablet, laptop) para simular otro dispositivo.

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ez_droid_share_core::{start, Command, Config, DeviceType, Event, TransferState};

fn main() {
    tracing_subscriber_init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = args.first().map(String::as_str).unwrap_or("discover");

    let port = if mode == "receive" {
        args.get(1).and_then(|p| p.parse().ok()).unwrap_or(9300)
    } else {
        0
    };
    let dir = args
        .get(2)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("eds-recibidos"));
    let (tx, rx) = mpsc::channel();
    let handle = start(
        Config {
            device_name: std::env::var("EDS_NAME").unwrap_or_else(|_| format!("{} (CLI)", hostname())),
            device_type: match std::env::var("EDS_DEVICE_TYPE").as_deref() {
                Ok("phone") => DeviceType::Phone,
                Ok("tablet") => DeviceType::Tablet,
                _ => DeviceType::Laptop,
            },
            download_dir: dir.clone(),
            port,
            visible: mode == "receive",
        },
        move |e| {
            let _ = tx.send(e);
        },
    )
    .expect("no arrancó el servicio");

    match mode {
        "discover" => {
            handle.send(Command::StartDiscovery);
            println!("Buscando 30 s… (pon el teléfono en Quick Share → recibir)");
            let end = Instant::now() + Duration::from_secs(30);
            while let Ok(ev) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
                print_event(&ev);
            }
        }
        "send" => {
            let needle = args.get(1).expect("falta el nombre del destino").to_lowercase();
            let files: Vec<PathBuf> = args[2..].iter().map(PathBuf::from).collect();
            assert!(!files.is_empty(), "faltan archivos");
            handle.send(Command::StartDiscovery);
            println!("Buscando un dispositivo que contenga \"{needle}\"…");
            let device = loop {
                match rx
                    .recv_timeout(Duration::from_secs(180))
                    .expect("no apareció el dispositivo")
                {
                    Event::DeviceFound(d) if d.name.to_lowercase().contains(&needle) => break d,
                    ev => print_event(&ev),
                }
            };
            println!("Enviando a {} ({})", device.name, device.addr);
            handle.send(Command::Send { device, files });
            loop {
                let ev = rx.recv().unwrap();
                print_event(&ev);
                if let Event::Transfer(t) = &ev {
                    if t.state.is_finished() {
                        break;
                    }
                }
            }
        }
        "receive" => {
            println!("Visible; guardando en {}. Ctrl+C para salir.", dir.display());
            for ev in rx {
                print_event(&ev);
                if let Event::Transfer(t) = &ev {
                    if t.state == TransferState::AwaitingUser {
                        println!("  → aceptando automáticamente (PIN {:?})", t.pin);
                        handle.send(Command::Respond { id: t.id, accept: true });
                    }
                }
            }
        }
        other => eprintln!("modo desconocido: {other}"),
    }
}

fn print_event(ev: &Event) {
    match ev {
        Event::Transfer(t) => println!(
            "[{}] {:?} {} — PIN {} — {}/{} bytes",
            t.id,
            t.state,
            t.peer_name,
            t.pin.as_deref().unwrap_or("-"),
            t.bytes_done,
            t.bytes_total
        ),
        other => println!("{other:?}"),
    }
}

fn hostname() -> String {
    std::fs::read_to_string("/etc/hostname")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "Linux".into())
}

fn tracing_subscriber_init() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,mdns_sd=warn".into()),
        )
        .try_init();
}
