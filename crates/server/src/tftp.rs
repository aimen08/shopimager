//! Read-only TFTP server: RFC 1350 plus the blksize/tsize/timeout options (RFC 2347-2349) and windowsize
//! (RFC 7440), which Microsoft's boot manager uses to download WinPE quickly.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use anyhow::bail;
use tokio::net::UdpSocket;

use crate::{Event, Events, Service};

const RRQ: u16 = 1;
const WRQ: u16 = 2;
const DATA: u16 = 3;
const ACK: u16 = 4;
const ERROR: u16 = 5;
const OACK: u16 = 6;

/// Largest block that fits one Ethernet frame (1500 - IP 20 - UDP 8 - TFTP 4), so nothing gets fragmented.
const MAX_BLKSIZE: usize = 1468;
const MAX_WINDOW: usize = 64;
const MAX_RETRIES: u32 = 8;
/// Files above this size report progress to the UI (that's WinPE itself).
const PROGRESS_THRESHOLD: u64 = 4 * 1024 * 1024;

#[derive(Debug, PartialEq)]
pub struct Request {
    pub opcode: u16,
    pub filename: String,
    pub mode: String,
    pub options: Vec<(String, String)>,
}

pub fn parse_request(buf: &[u8]) -> Option<Request> {
    if buf.len() < 4 {
        return None;
    }
    let opcode = u16::from_be_bytes([buf[0], buf[1]]);
    let mut fields = buf[2..].split(|b| *b == 0).map(|f| String::from_utf8_lossy(f).into_owned());
    let filename = fields.next()?;
    let mode = fields.next()?.to_ascii_lowercase();
    let rest: Vec<String> = fields.collect();
    let options = rest
        .chunks(2)
        .filter(|pair| pair.len() == 2 && !pair[0].is_empty())
        .map(|pair| (pair[0].to_ascii_lowercase(), pair[1].clone()))
        .collect();
    Some(Request { opcode, filename, mode, options })
}

/// Maps a requested name (`\Boot\BCD`, `/boot/x64/bcd`, ...) to a file under `root`. Exact path first, then
/// the first file with the same name anywhere under `root` (shallowest first), because boot managers differ in
/// which folder they ask for. Never leaves `root`.
pub fn resolve(root: &Path, requested: &str) -> Option<PathBuf> {
    let cleaned = requested.replace('\\', "/");
    let parts: Vec<&str> = cleaned.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    if parts.is_empty() || parts.iter().any(|p| *p == ".." || p.contains(':')) {
        return None;
    }
    let direct = parts.iter().fold(root.to_path_buf(), |path, part| path.join(part));
    if direct.is_file() {
        return Some(direct);
    }
    let wanted = parts.last()?.to_ascii_lowercase();
    let mut queue = std::collections::VecDeque::from([root.to_path_buf()]);
    while let Some(dir) = queue.pop_front() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        let mut subdirs = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                subdirs.push(path);
            } else if entry.file_name().to_string_lossy().to_ascii_lowercase() == wanted {
                return Some(path);
            }
        }
        subdirs.sort();
        queue.extend(subdirs);
    }
    None
}

/// Keeps served files in memory, so several PCs booting at once read WinPE from disk only once.
#[derive(Default)]
struct FileCache {
    files: Mutex<HashMap<PathBuf, (SystemTime, Arc<Vec<u8>>)>>,
}

impl FileCache {
    async fn get(&self, path: &Path) -> std::io::Result<Arc<Vec<u8>>> {
        let modified = tokio::fs::metadata(path).await?.modified()?;
        if let Some((cached_at, data)) = self.files.lock().unwrap().get(path) {
            if *cached_at == modified {
                return Ok(data.clone());
            }
        }
        let data = Arc::new(tokio::fs::read(path).await?);
        self.files.lock().unwrap().insert(path.to_path_buf(), (modified, data.clone()));
        Ok(data)
    }
}

pub(crate) async fn run(ip: Ipv4Addr, root: PathBuf, events: Events) {
    match UdpSocket::bind((ip, 69)).await {
        Ok(socket) => {
            events.send(Event::ServiceUp { service: Service::Tftp, addr: SocketAddr::new(ip.into(), 69) });
            serve(socket, ip, root, events).await;
        }
        Err(e) => events.send(Event::ServiceFailed {
            service: Service::Tftp,
            error: format!("can't listen on UDP {ip}:69: {e}. Another TFTP server may be running."),
        }),
    }
}

pub(crate) async fn serve(socket: UdpSocket, ip: Ipv4Addr, root: PathBuf, events: Events) {
    let cache = Arc::new(FileCache::default());
    let mut buf = vec![0u8; 2048];
    loop {
        let (len, client) = match socket.recv_from(&mut buf).await {
            Ok(v) => v,
            Err(e) => {
                events.debug(format!("TFTP receive error: {e}"));
                continue;
            }
        };
        let Some(request) = parse_request(&buf[..len]) else { continue };
        match request.opcode {
            RRQ => {
                let (root, cache, events) = (root.clone(), cache.clone(), events.clone());
                tokio::spawn(async move {
                    let name = request.filename.clone();
                    if let Err(e) = send_file(ip, client, request, &root, &cache, &events).await {
                        events.warn(format!("Sending {name} to {} failed: {e}", client.ip()));
                    }
                });
            }
            WRQ => {
                let _ = socket.send_to(&error_packet(2, "this server is read-only"), client).await;
            }
            _ => {}
        }
    }
}

enum Reply {
    Ack(u16),
    Error,
    Other,
    Timeout,
}

async fn recv_reply(socket: &UdpSocket, buf: &mut [u8], wait: Duration) -> Reply {
    match tokio::time::timeout(wait, socket.recv(buf)).await {
        Err(_) => Reply::Timeout,
        // On Windows an ICMP "port unreachable" shows up as a receive error; let the retry logic deal with it.
        Ok(Err(_)) => Reply::Timeout,
        Ok(Ok(n)) if n >= 4 => match u16::from_be_bytes([buf[0], buf[1]]) {
            ACK => Reply::Ack(u16::from_be_bytes([buf[2], buf[3]])),
            ERROR => Reply::Error,
            _ => Reply::Other,
        },
        Ok(Ok(_)) => Reply::Other,
    }
}

fn error_packet(code: u16, message: &str) -> Vec<u8> {
    let mut p = Vec::with_capacity(5 + message.len());
    p.extend_from_slice(&ERROR.to_be_bytes());
    p.extend_from_slice(&code.to_be_bytes());
    p.extend_from_slice(message.as_bytes());
    p.push(0);
    p
}

fn oack_packet(options: &[(String, String)]) -> Vec<u8> {
    let mut p = OACK.to_be_bytes().to_vec();
    for (key, value) in options {
        p.extend_from_slice(key.as_bytes());
        p.push(0);
        p.extend_from_slice(value.as_bytes());
        p.push(0);
    }
    p
}

/// Block numbers are 16-bit on the wire and roll over to 0 after 65535; `block` here is the absolute number.
fn data_packet(block: u64, data: &[u8], blksize: usize) -> Vec<u8> {
    let start = ((block - 1) as usize).saturating_mul(blksize).min(data.len());
    let end = (start + blksize).min(data.len());
    let mut p = Vec::with_capacity(4 + end - start);
    p.extend_from_slice(&DATA.to_be_bytes());
    p.extend_from_slice(&((block & 0xffff) as u16).to_be_bytes());
    p.extend_from_slice(&data[start..end]);
    p
}

async fn send_file(
    ip: Ipv4Addr,
    client: SocketAddr,
    request: Request,
    root: &Path,
    cache: &FileCache,
    events: &Events,
) -> anyhow::Result<()> {
    let socket = UdpSocket::bind((ip, 0)).await?;
    socket.connect(client).await?;

    if request.mode != "octet" {
        socket.send(&error_packet(0, "only octet mode is supported")).await?;
        return Ok(());
    }
    let Some(path) = resolve(root, &request.filename) else {
        events.debug(format!("{} asked for {}: not found", client.ip(), request.filename));
        socket.send(&error_packet(1, "file not found")).await?;
        return Ok(());
    };
    let data = cache.get(&path).await?;
    let size = data.len() as u64;
    let name = path.strip_prefix(root).unwrap_or(&path).display().to_string();

    let mut blksize = 512usize;
    let mut window = 1usize;
    let mut timeout = Duration::from_secs(1);
    let mut accepted = Vec::new();
    for (key, value) in &request.options {
        match key.as_str() {
            "blksize" => {
                if let Ok(n) = value.parse::<usize>() {
                    blksize = n.clamp(8, MAX_BLKSIZE);
                    accepted.push((key.clone(), blksize.to_string()));
                }
            }
            "windowsize" => {
                if let Ok(n) = value.parse::<usize>() {
                    window = n.clamp(1, MAX_WINDOW);
                    accepted.push((key.clone(), window.to_string()));
                }
            }
            "timeout" => {
                if let Ok(n) = value.parse::<u64>() {
                    let n = n.clamp(1, 255);
                    timeout = Duration::from_secs(n);
                    accepted.push((key.clone(), n.to_string()));
                }
            }
            "tsize" => accepted.push((key.clone(), size.to_string())),
            _ => {}
        }
    }

    let mut buf = vec![0u8; 2048];
    if !accepted.is_empty() {
        let oack = oack_packet(&accepted);
        let mut acknowledged = false;
        for _ in 0..MAX_RETRIES {
            socket.send(&oack).await?;
            match recv_reply(&socket, &mut buf, timeout).await {
                Reply::Ack(0) => {
                    acknowledged = true;
                    break;
                }
                // Boot managers first ask only for the size (tsize), then cancel. Not a failure.
                Reply::Error => return Ok(()),
                _ => continue,
            }
        }
        if !acknowledged {
            bail!("the PC stopped answering");
        }
    }

    let client_ip = match client.ip() {
        IpAddr::V4(v4) => v4,
        IpAddr::V6(_) => Ipv4Addr::UNSPECIFIED,
    };
    let reports_progress = size > PROGRESS_THRESHOLD;
    let started = Instant::now();
    let mut last_report = Instant::now();
    // The last block is shorter than blksize, possibly empty, which tells the client the file ended.
    let total_blocks = size / blksize as u64 + 1;
    let mut base: u64 = 1; // first block not yet acknowledged
    let mut retries = 0;

    while base <= total_blocks {
        let end = (base + window as u64 - 1).min(total_blocks);
        for block in base..=end {
            socket.send(&data_packet(block, &data, blksize)).await?;
        }
        let deadline = Instant::now() + timeout;
        let mut advanced = false;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            match recv_reply(&socket, &mut buf, remaining).await {
                Reply::Ack(wire) => {
                    // Windows are at most 64 blocks, so the 16-bit number is unambiguous inside [base-1, end].
                    match (base - 1..=end).find(|b| (b & 0xffff) as u16 == wire) {
                        Some(acked) if acked >= base => {
                            base = acked + 1;
                            advanced = true;
                            break;
                        }
                        // The client re-acknowledged the block before this window: resend from `base`.
                        Some(_) => break,
                        // An old, duplicate acknowledgement: keep waiting.
                        None => continue,
                    }
                }
                Reply::Error => {
                    events.debug(format!("{} cancelled the download of {name}", client.ip()));
                    return Ok(());
                }
                Reply::Other => continue,
                Reply::Timeout => break,
            }
        }
        if advanced {
            retries = 0;
        } else {
            retries += 1;
            if retries > MAX_RETRIES {
                bail!("the PC stopped answering at block {base} of {total_blocks}");
            }
        }
        if reports_progress && last_report.elapsed() >= Duration::from_millis(500) {
            last_report = Instant::now();
            let sent = ((base - 1) * blksize as u64).min(size);
            events.send(Event::BootProgress { ip: client_ip, file: name.clone(), sent, total: size });
        }
    }

    let seconds = started.elapsed().as_secs_f64();
    if reports_progress {
        events.send(Event::BootProgress { ip: client_ip, file: name.clone(), sent: size, total: size });
        events.info(format!(
            "Sent {name} ({}) to {} in {seconds:.1}s ({:.0} MB/s)",
            protocol::format_bytes(size),
            client.ip(),
            size as f64 / 1_000_000.0 / seconds.max(0.001)
        ));
    } else {
        events.debug(format!("Sent {name} ({}) to {}", protocol::format_bytes(size), client.ip()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(test: &str) -> PathBuf {
        let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("shopimager-{test}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(dir.join("Boot").join("Fonts")).unwrap();
        dir
    }

    fn pseudo_random(len: usize) -> Vec<u8> {
        let mut x: u32 = 0x1234_5678;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect()
    }

    async fn start_server(root: &Path) -> SocketAddr {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = socket.local_addr().unwrap();
        let (events, _rx) = Events::for_test();
        let root = root.to_path_buf();
        tokio::spawn(async move {
            let _keep_receiver_alive = _rx;
            serve(socket, Ipv4Addr::LOCALHOST, root, events).await
        });
        addr
    }

    fn rrq(name: &str, options: &[(&str, &str)]) -> Vec<u8> {
        let mut p = RRQ.to_be_bytes().to_vec();
        for field in [name, "octet"].into_iter().chain(options.iter().flat_map(|(k, v)| [*k, *v])) {
            p.extend_from_slice(field.as_bytes());
            p.push(0);
        }
        p
    }

    /// Minimal client: acknowledges every `window`-th block and the last one, like a windowed boot manager.
    async fn download(server: SocketAddr, name: &str, options: &[(&str, &str)]) -> Result<Vec<u8>, u16> {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        socket.send_to(&rrq(name, options), server).await.unwrap();
        let (mut blksize, mut window) = (512usize, 1u64);
        let mut expected: u64 = 1;
        let mut out = Vec::new();
        let mut buf = vec![0u8; 4096];
        loop {
            let (n, peer) = tokio::time::timeout(Duration::from_secs(5), socket.recv_from(&mut buf))
                .await
                .expect("server answered")
                .unwrap();
            let opcode = u16::from_be_bytes([buf[0], buf[1]]);
            match opcode {
                OACK => {
                    let fields: Vec<String> =
                        buf[2..n].split(|b| *b == 0).map(|f| String::from_utf8_lossy(f).into_owned()).collect();
                    for pair in fields.chunks(2).filter(|p| p.len() == 2) {
                        match pair[0].as_str() {
                            "blksize" => blksize = pair[1].parse().unwrap(),
                            "windowsize" => window = pair[1].parse().unwrap(),
                            _ => {}
                        }
                    }
                    socket.send_to(&[0, 4, 0, 0], peer).await.unwrap();
                }
                DATA => {
                    let wire = u16::from_be_bytes([buf[2], buf[3]]);
                    if wire == (expected & 0xffff) as u16 {
                        let payload = &buf[4..n];
                        out.extend_from_slice(payload);
                        let last = payload.len() < blksize;
                        if expected % window == 0 || last {
                            let mut ack = ACK.to_be_bytes().to_vec();
                            ack.extend_from_slice(&wire.to_be_bytes());
                            socket.send_to(&ack, peer).await.unwrap();
                        }
                        expected += 1;
                        if last {
                            return Ok(out);
                        }
                    }
                }
                ERROR => return Err(u16::from_be_bytes([buf[2], buf[3]])),
                other => panic!("unexpected opcode {other}"),
            }
        }
    }

    #[test]
    fn parses_read_requests_with_options() {
        let req = parse_request(&rrq("\\Boot\\BCD", &[("tsize", "0"), ("BLKSIZE", "1456")])).unwrap();
        assert_eq!(req.opcode, RRQ);
        assert_eq!(req.filename, "\\Boot\\BCD");
        assert_eq!(req.mode, "octet");
        assert_eq!(req.options, vec![("tsize".into(), "0".into()), ("blksize".into(), "1456".into())]);
    }

    #[test]
    fn resolves_names_like_boot_managers_ask_for_them() {
        let root = temp_root("resolve");
        std::fs::write(root.join("Boot").join("BCD"), b"bcd").unwrap();
        std::fs::write(root.join("bootmgfw.efi"), b"efi").unwrap();
        assert_eq!(resolve(&root, "\\Boot\\BCD"), Some(root.join("Boot").join("BCD")));
        assert_eq!(resolve(&root, "bootmgfw.efi"), Some(root.join("bootmgfw.efi")));
        assert_eq!(resolve(&root, "/boot/x64/bcd"), Some(root.join("Boot").join("BCD")));
        assert_eq!(resolve(&root, "\\Boot\\..\\..\\secret"), None);
        assert_eq!(resolve(&root, "C:\\Windows\\win.ini"), None);
        assert_eq!(resolve(&root, "missing.bin"), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn windowed_download_with_block_number_rollover() {
        let root = temp_root("rollover");
        // 8-byte blocks: 70,001 blocks, so block numbers wrap past 65535 like a real WinPE download does.
        let content = pseudo_random(8 * 70_000 + 3);
        std::fs::write(root.join("Boot").join("boot.wim"), &content).unwrap();
        let server = start_server(&root).await;
        let got = download(server, "\\Boot\\boot.wim", &[("blksize", "8"), ("windowsize", "16"), ("tsize", "0")])
            .await
            .unwrap();
        assert_eq!(got.len(), content.len());
        assert!(got == content, "downloaded bytes differ");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn plain_rfc1350_download_ends_with_an_empty_block() {
        let root = temp_root("plain");
        let content = pseudo_random(1024); // exact multiple of 512
        std::fs::write(root.join("bootmgfw.efi"), &content).unwrap();
        let server = start_server(&root).await;
        assert_eq!(download(server, "bootmgfw.efi", &[]).await.unwrap(), content);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn missing_files_get_error_1_and_size_probes_can_cancel() {
        let root = temp_root("errors");
        std::fs::write(root.join("Boot").join("boot.sdi"), pseudo_random(3000)).unwrap();
        let server = start_server(&root).await;
        assert_eq!(download(server, "\\Boot\\Fonts\\wgl4_boot.ttf", &[]).await, Err(1));

        // tsize probe: read the size from the OACK, then cancel like bootmgr does.
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        socket.send_to(&rrq("\\Boot\\boot.sdi", &[("tsize", "0")]), server).await.unwrap();
        let mut buf = [0u8; 512];
        let (n, peer) = socket.recv_from(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], b"\x00\x06tsize\x003000\x00");
        socket.send_to(&error_packet(0, "size only"), peer).await.unwrap();
        // The server must still serve the real download afterwards.
        assert_eq!(download(server, "\\Boot\\boot.sdi", &[("blksize", "1456")]).await.unwrap().len(), 3000);
        std::fs::remove_dir_all(root).unwrap();
    }
}