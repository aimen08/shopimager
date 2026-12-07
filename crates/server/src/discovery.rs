//! Answers the agent's "where is the store PC?" broadcast.

use std::net::{Ipv4Addr, SocketAddr};

use protocol::{CONTROL_PORT, DISCOVERY_PORT, DISCOVERY_REPLY_PREFIX, DISCOVERY_REQUEST};
use tokio::net::UdpSocket;

use crate::{Event, Events, Service};

pub(crate) async fn run(ip: Ipv4Addr, events: Events) {
    let socket = match UdpSocket::bind((ip, DISCOVERY_PORT)).await {
        Ok(socket) => socket,
        Err(e) => {
            events.send(Event::ServiceFailed {
                service: Service::Discovery,
                error: format!("can't listen on UDP {ip}:{DISCOVERY_PORT}: {e}"),
            });
            return;
        }
    };
    events.send(Event::ServiceUp { service: Service::Discovery, addr: SocketAddr::new(ip.into(), DISCOVERY_PORT) });
    let reply = format!("{DISCOVERY_REPLY_PREFIX}{CONTROL_PORT}");
    let mut buf = [0u8; 512];
    loop {
        match socket.recv_from(&mut buf).await {
            Ok((n, from)) if buf[..n].starts_with(DISCOVERY_REQUEST) => {
                match socket.send_to(reply.as_bytes(), from).await {
                    Ok(_) => events.debug(format!("Agent at {} is looking for the store PC", from.ip())),
                    Err(e) => events.debug(format!("couldn't answer discovery from {from}: {e}")),
                }
            }
            Ok(_) => {}
            Err(e) => events.debug(format!("discovery receive error: {e}")),
        }
    }
}