//! Public API: starts the service on its own Tokio thread; it is driven with
//! `Command`s and changes arrive as `Event`s.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use tokio::task::{AbortHandle, JoinHandle};

use crate::ble;
use crate::endpoint::{self, DeviceType, EndpointInfo};
use crate::error::Result;
use crate::mdns::{self, Mdns};
use crate::transfer::{Transfer, TransferState};
use crate::unicast;
use crate::{inbound, outbound};

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub device_name: String,
    pub device_type: DeviceType,
    pub download_dir: PathBuf,
    /// TCP port for receiving. 0 = random.
    pub port: u16,
    /// Whether we're visible so others can send us files.
    pub visible: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteDevice {
    /// Full mDNS service name; identifies the device.
    pub id: String,
    pub name: String,
    pub device_type: DeviceType,
    pub addr: SocketAddr,
}

#[derive(Clone, Debug)]
pub enum Event {
    /// The service is listening on this port.
    Listening {
        port: u16,
    },
    DeviceFound(RemoteDevice),
    DeviceLost(String),
    Transfer(Transfer),
    /// Something the user should know about (structured, so the UI can translate it).
    Notice(Notice),
}

#[derive(Clone, Debug)]
pub enum Notice {
    /// The configured port was busy; a random one is used instead.
    PortUnavailable { requested: u16, error: String },
    /// The BLE wake-up beacon couldn't start (Bluetooth off, no adapter…).
    BluetoothUnavailable(String),
    /// Couldn't announce ourselves on the network.
    AdvertiseFailed(String),
    /// The service stopped because of an unrecoverable error.
    Fatal(String),
}

impl Notice {
    pub fn is_error(&self) -> bool {
        matches!(self, Self::AdvertiseFailed(_) | Self::Fatal(_))
    }
}

#[derive(Debug)]
pub enum Command {
    SetConfig(Config),
    StartDiscovery,
    StopDiscovery,
    Send {
        device: RemoteDevice,
        files: Vec<PathBuf>,
    },
    /// The user's answer to an incoming transfer.
    Respond {
        id: u64,
        accept: bool,
    },
    Cancel(u64),
    Shutdown,
}

/// Freely cloneable; send `Command::Shutdown` to stop the service.
#[derive(Clone)]
pub struct Handle {
    tx: mpsc::UnboundedSender<Command>,
}

impl Handle {
    pub fn send(&self, cmd: Command) {
        let _ = self.tx.send(cmd);
    }
}

type Emitter = Box<dyn Fn(Event) + Send + Sync>;

pub(crate) struct Shared {
    config: Mutex<Config>,
    emit: Emitter,
    pub(crate) pending: Mutex<HashMap<u64, oneshot::Sender<bool>>>,
    transfers: Mutex<HashMap<u64, Transfer>>,
    tasks: Mutex<HashMap<u64, AbortHandle>>,
    next_id: AtomicU64,
    pub(crate) endpoint_id: String,
}

impl Shared {
    pub(crate) fn config(&self) -> Config {
        self.config.lock().unwrap().clone()
    }

    pub(crate) fn my_endpoint_info(&self) -> EndpointInfo {
        let c = self.config();
        EndpointInfo::new(c.device_type, c.device_name)
    }

    pub(crate) fn publish(&self, event: Event) {
        if let Event::Transfer(t) = &event {
            let mut map = self.transfers.lock().unwrap();
            if t.state.is_finished() {
                map.remove(&t.id);
            } else {
                map.insert(t.id, t.clone());
            }
        }
        (self.emit)(event);
    }

    fn new_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    fn track(self: &Arc<Self>, id: u64, handle: JoinHandle<()>) {
        let abort = handle.abort_handle();
        self.tasks.lock().unwrap().insert(id, abort);
        let me = self.clone();
        tokio::spawn(async move {
            let _ = handle.await;
            me.tasks.lock().unwrap().remove(&id);
        });
    }
}

/// Starts the service. `on_event` is called from the service thread.
pub fn start(config: Config, on_event: impl Fn(Event) + Send + Sync + 'static) -> Result<Handle> {
    let (tx, rx) = mpsc::unbounded_channel();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .thread_name("eds-core")
        .build()?;
    let shared = Arc::new(Shared {
        config: Mutex::new(config),
        emit: Box::new(on_event),
        pending: Mutex::new(HashMap::new()),
        transfers: Mutex::new(HashMap::new()),
        tasks: Mutex::new(HashMap::new()),
        next_id: AtomicU64::new(1),
        endpoint_id: endpoint::random_endpoint_id(),
    });
    std::thread::Builder::new()
        .name("eds-core-main".into())
        .spawn(move || {
            runtime.block_on(async move {
                if let Err(e) = run(shared.clone(), rx).await {
                    shared.publish(Event::Notice(Notice::Fatal(e.to_string())));
                }
            });
        })?;
    Ok(Handle { tx })
}

struct Listener {
    port: u16,
    task: JoinHandle<()>,
}

async fn listen(shared: &Arc<Shared>, port: u16) -> Result<Listener> {
    let listener = match TcpListener::bind(("0.0.0.0", port)).await {
        Ok(l) => l,
        Err(e) if port != 0 => {
            shared.publish(Event::Notice(Notice::PortUnavailable {
                requested: port,
                error: e.to_string(),
            }));
            TcpListener::bind(("0.0.0.0", 0)).await?
        }
        Err(e) => return Err(e.into()),
    };
    let port = listener.local_addr()?.port();
    let s = shared.clone();
    let task = tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((stream, peer)) => {
                    tracing::info!(%peer, "incoming connection");
                    let id = s.new_id();
                    let handle = tokio::spawn(inbound::run(s.clone(), id, stream, peer));
                    s.track(id, handle);
                }
                Err(e) => {
                    tracing::warn!("accept failed: {e}");
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                }
            }
        }
    });
    shared.publish(Event::Listening { port });
    Ok(Listener { port, task })
}

fn refresh_advertisement(shared: &Shared, mdns: &mut Mdns, advert: &unicast::SharedAdvert, port: u16) {
    let config = shared.config();
    let current = if config.visible {
        match mdns.advertise(&shared.endpoint_id, &shared.my_endpoint_info(), port) {
            Ok(ad) => Some(ad),
            Err(e) => {
                shared.publish(Event::Notice(Notice::AdvertiseFailed(e.to_string())));
                None
            }
        }
    } else {
        mdns.unadvertise();
        None
    };
    *advert.lock().unwrap() = current;
}

struct Discovery {
    task: JoinHandle<()>,
    _beacon: Option<ble::Beacon>,
}

async fn run(shared: Arc<Shared>, mut rx: mpsc::UnboundedReceiver<Command>) -> Result<()> {
    let mut mdns = Mdns::new()?;
    let mut listener = listen(&shared, shared.config().port).await?;
    let advert = unicast::SharedAdvert::default();
    let _unicast = crate::session::AbortOnDrop(unicast::spawn(advert.clone()));
    refresh_advertisement(&shared, &mut mdns, &advert, listener.port);

    let mut discovery: Option<Discovery> = None;

    while let Some(cmd) = rx.recv().await {
        match cmd {
            Command::SetConfig(new) => {
                let old = shared.config();
                *shared.config.lock().unwrap() = new.clone();
                if new.port != old.port {
                    listener.task.abort();
                    listener = listen(&shared, new.port).await?;
                }
                if new.port != old.port
                    || new.visible != old.visible
                    || new.device_name != old.device_name
                    || new.device_type != old.device_type
                {
                    refresh_advertisement(&shared, &mut mdns, &advert, listener.port);
                }
            }
            Command::StartDiscovery if discovery.is_none() => {
                let events = mdns.browse()?;
                let s = shared.clone();
                let task = tokio::spawn(async move {
                    while let Ok(ev) = events.recv_async().await {
                        match ev {
                            mdns_sd::ServiceEvent::ServiceResolved(svc) => {
                                if let Some(dev) = mdns::to_remote_device(&svc, &s.endpoint_id) {
                                    s.publish(Event::DeviceFound(dev));
                                }
                            }
                            mdns_sd::ServiceEvent::ServiceRemoved(_, fullname) => {
                                s.publish(Event::DeviceLost(fullname));
                            }
                            mdns_sd::ServiceEvent::SearchStopped(_) => break,
                            _ => {}
                        }
                    }
                });
                let beacon = match ble::start_beacon().await {
                    Ok(b) => Some(b),
                    Err(e) => {
                        shared.publish(Event::Notice(Notice::BluetoothUnavailable(e.to_string())));
                        None
                    }
                };
                discovery = Some(Discovery { task, _beacon: beacon });
            }
            Command::StartDiscovery => {}
            Command::StopDiscovery => {
                if let Some(d) = discovery.take() {
                    mdns.stop_browse();
                    d.task.abort();
                }
            }
            Command::Send { device, files } => {
                let id = shared.new_id();
                let handle = tokio::spawn(outbound::run(shared.clone(), id, device, files));
                shared.track(id, handle);
            }
            Command::Respond { id, accept } => {
                if let Some(tx) = shared.pending.lock().unwrap().remove(&id) {
                    let _ = tx.send(accept);
                }
            }
            Command::Cancel(id) => {
                if let Some(task) = shared.tasks.lock().unwrap().remove(&id) {
                    task.abort();
                }
                shared.pending.lock().unwrap().remove(&id);
                let snapshot = shared.transfers.lock().unwrap().get(&id).cloned();
                if let Some(mut t) = snapshot {
                    t.state = TransferState::Cancelled;
                    shared.publish(Event::Transfer(t));
                }
            }
            Command::Shutdown => break,
        }
    }

    *advert.lock().unwrap() = None;
    mdns.unadvertise();
    // Give the mDNS "goodbye" time to go out.
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    Ok(())
}
