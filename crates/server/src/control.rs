//! TCP control channel to the agents running in WinPE: they say hello with their hardware details, get a label
//! ("PC 3"), and receive commands from the dashboard.

use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use protocol::{AgentMessage, CONTROL_PORT, ServerMessage};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::{Command, Event, Events, Service};

const HELLO_TIMEOUT: Duration = Duration::from_secs(30);
const PING_EVERY: Duration = Duration::from_secs(10);
const DEAD_AFTER: Duration = Duration::from_secs(35);

struct Connection {
    label_number: u32,
    label: String,
    sender: UnboundedSender<ServerMessage>,
}

#[derive(Default)]
struct Registry {
    next_conn: u64,
    connections: HashMap<u64, Connection>,
    /// The number each machine had, so a PC that reboots or reconnects keeps "PC 3".
    remembered: HashMap<String, u32>,
}

impl Registry {
    fn register(&mut self, machine_id: &str, sender: UnboundedSender<ServerMessage>) -> (u64, String) {
        self.next_conn += 1;
        let conn = self.next_conn;
        let in_use: HashSet<u32> = self.connections.values().map(|c| c.label_number).collect();
        let number = match self.remembered.get(machine_id) {
            Some(n) if !in_use.contains(n) => *n,
            _ => {
                let taken_by_others: HashSet<u32> = self
                    .remembered
                    .iter()
                    .filter(|(id, _)| id.as_str() != machine_id)
                    .map(|(_, n)| *n)
                    .collect();
                (1..).find(|n| !in_use.contains(n) && !taken_by_others.contains(n)).unwrap()
            }
        };
        self.remembered.insert(machine_id.to_string(), number);
        let label = format!("PC {number}");
        self.connections.insert(conn, Connection { label_number: number, label: label.clone(), sender });
        (conn, label)
    }
}

pub(crate) async fn run(ip: Ipv4Addr, events: Events, mut commands: UnboundedReceiver<Command>) {
    let registry: Arc<Mutex<Registry>> = Arc::default();

    let (command_registry, command_events) = (registry.clone(), events.clone());
    tokio::spawn(async move {
        while let Some(command) = commands.recv().await {
            let (conn, message) = match command {
                Command::Identify { conn } => (conn, ServerMessage::Identify),
                Command::Reboot { conn } => (conn, ServerMessage::Reboot),
                Command::Shutdown { conn } => (conn, ServerMessage::Shutdown),
                Command::Install { conn, plan } => (conn, ServerMessage::Install { plan }),
            };
            let target = command_registry
                .lock()
                .unwrap()
                .connections
                .get(&conn)
                .map(|c| (c.sender.clone(), c.label.clone()));
            match target {
                Some((sender, label)) => {
                    if let ServerMessage::Install { plan } = &message {
                        command_events.info(format!("{label}: installing {} on disk {}", plan.edition_name, plan.disk));
                    } else {
                        command_events.debug(format!("{label}: sending {message:?}"));
                    }
                    let _ = sender.send(message);
                }
                None => command_events.warn("That PC is no longer connected."),
            }
        }
    });

    let listener = match TcpListener::bind((ip, CONTROL_PORT)).await {
        Ok(listener) => listener,
        Err(e) => {
            events.send(Event::ServiceFailed {
                service: Service::Control,
                error: format!("can't listen on TCP {ip}:{CONTROL_PORT}: {e}. Is ShopImager already running?"),
            });
            return std::future::pending().await;
        }
    };
    events.send(Event::ServiceUp { service: Service::Control, addr: SocketAddr::new(ip.into(), CONTROL_PORT) });
    loop {
        match listener.accept().await {
            Ok((stream, addr)) => {
                tokio::spawn(handle(stream, addr, registry.clone(), events.clone()));
            }
            Err(e) => events.debug(format!("control accept error: {e}")),
        }
    }
}

async fn handle(stream: TcpStream, addr: SocketAddr, registry: Arc<Mutex<Registry>>, events: Events) {
    let _ = stream.set_nodelay(true);
    let (reader, mut writer) = stream.into_split();
    let mut lines = BufReader::new(reader).lines();

    let info = match tokio::time::timeout(HELLO_TIMEOUT, lines.next_line()).await {
        Ok(Ok(Some(line))) => match protocol::decode::<AgentMessage>(&line) {
            Ok(AgentMessage::Hello { info }) => info,
            other => {
                events.debug(format!("{}: expected hello, got {other:?}", addr.ip()));
                return;
            }
        },
        _ => return,
    };

    let (sender, mut outgoing) = unbounded_channel();
    let (conn, label) = registry.lock().unwrap().register(&info.id, sender);
    let welcome = protocol::encode(&ServerMessage::Welcome { label: label.clone() });
    if writer.write_all(&welcome).await.is_ok() {
        events.info(format!("{label} connected: {} {} ({})", info.manufacturer, info.model, addr.ip()));
        events.send(Event::MachineConnected { conn, label: label.clone(), ip: addr.ip(), info });

        let mut ping = tokio::time::interval(PING_EVERY);
        ping.tick().await;
        let mut last_seen = Instant::now();
        loop {
            tokio::select! {
                line = lines.next_line() => match line {
                    Ok(Some(line)) => {
                        last_seen = Instant::now();
                        match protocol::decode::<AgentMessage>(&line) {
                            Ok(AgentMessage::Status { text }) => events.send(Event::MachineStatus { conn, text }),
                            Ok(AgentMessage::Progress { step, steps, label, percent }) => {
                                events.send(Event::MachineProgress { conn, step, steps, label, percent })
                            }
                            Ok(AgentMessage::InstallDone { ok, message }) => {
                                if ok {
                                    events.info(format!("{label}: {message}"));
                                } else {
                                    events.error(format!("{label}: install failed: {message}"));
                                }
                                events.send(Event::MachineInstallDone { conn, ok, message });
                            }
                            Ok(AgentMessage::Pong | AgentMessage::Hello { .. }) => {}
                            Err(e) => events.debug(format!("{label}: unreadable message ({e})")),
                        }
                    }
                    _ => break,
                },
                Some(message) = outgoing.recv() => {
                    if writer.write_all(&protocol::encode(&message)).await.is_err() {
                        break;
                    }
                }
                _ = ping.tick() => {
                    if last_seen.elapsed() > DEAD_AFTER {
                        events.warn(format!("{label} stopped responding"));
                        break;
                    }
                    if writer.write_all(&protocol::encode(&ServerMessage::Ping)).await.is_err() {
                        break;
                    }
                }
            }
        }
        events.info(format!("{label} disconnected"));
        events.send(Event::MachineDisconnected { conn });
    }
    registry.lock().unwrap().connections.remove(&conn);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_reused_per_machine_and_never_shared() {
        let mut reg = Registry::default();
        let (tx, _rx) = unbounded_channel();
        let (c1, l1) = reg.register("machine-a", tx.clone());
        let (_c2, l2) = reg.register("machine-b", tx.clone());
        assert_eq!((l1.as_str(), l2.as_str()), ("PC 1", "PC 2"));
        // machine-a reboots: same label when it comes back.
        reg.connections.remove(&c1);
        let (_c3, l3) = reg.register("machine-c", tx.clone());
        assert_eq!(l3, "PC 3", "a new PC must not take the label of one that is rebooting");
        let (_c4, l4) = reg.register("machine-a", tx);
        assert_eq!(l4, "PC 1");
    }
}