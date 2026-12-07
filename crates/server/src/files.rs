//! Sends the Windows image and app installers to agents over TCP (FILE_PORT). One request per connection:
//! a JSON line, a JSON answer line, then the raw bytes from the requested offset (so downloads can resume).

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Instant;

use protocol::{FILE_PORT, FileRequest, FileResponse};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncSeekExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

use crate::apps::AppStore;
use crate::images::WindowsImage;
use crate::{Event, Events, Service};

pub(crate) async fn run(ip: Ipv4Addr, data_dir: PathBuf, events: Events) {
    let listener = match TcpListener::bind((ip, FILE_PORT)).await {
        Ok(listener) => listener,
        Err(e) => {
            events.send(Event::ServiceFailed { service: Service::Files, error: format!("can't listen on TCP {ip}:{FILE_PORT}: {e}") });
            return;
        }
    };
    events.send(Event::ServiceUp { service: Service::Files, addr: SocketAddr::new(ip.into(), FILE_PORT) });
    loop {
        if let Ok((stream, addr)) = listener.accept().await {
            let (data_dir, events) = (data_dir.clone(), events.clone());
            tokio::spawn(async move {
                if let Err(e) = serve(stream, &data_dir, &events).await {
                    events.debug(format!("file transfer to {} stopped: {e}", addr.ip()));
                }
            });
        }
    }
}

/// "image" → the Windows image; "apps/<id>/<file>" → a cached installer. Anything else is refused.
pub fn resolve(data_dir: &Path, request: &str) -> Option<PathBuf> {
    if request == "image" {
        let image = WindowsImage::load(data_dir)?;
        let path = PathBuf::from(image.path);
        return path.is_file().then_some(path);
    }
    AppStore::new(data_dir).file_path(request)
}

async fn serve(stream: TcpStream, data_dir: &Path, events: &Events) -> anyhow::Result<()> {
    let _ = stream.set_nodelay(true);
    let peer = stream.peer_addr()?.ip();
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    (&mut reader).take(4096).read_line(&mut line).await?;
    let request: FileRequest = protocol::decode(&line)?;
    let mut stream = reader.into_inner();

    let Some(path) = resolve(data_dir, &request.path) else {
        let answer = FileResponse { size: None, error: Some(format!("{} isn't available on the store PC", request.path)) };
        stream.write_all(&protocol::encode(&answer)).await?;
        return Ok(());
    };
    let mut file = tokio::fs::File::open(&path).await?;
    let size = file.metadata().await?.len();
    let offset = request.offset.min(size);
    stream.write_all(&protocol::encode(&FileResponse { size: Some(size), error: None })).await?;
    file.seek(std::io::SeekFrom::Start(offset)).await?;

    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let started = Instant::now();
    if request.path == "image" {
        events.info(format!("Sending {name} ({}) to {peer}", protocol::format_bytes(size - offset)));
    }
    let mut source = BufReader::with_capacity(1 << 20, file);
    let sent = tokio::io::copy_buf(&mut source, &mut stream).await?;
    stream.shutdown().await.ok();
    if request.path == "image" {
        let seconds = started.elapsed().as_secs_f64().max(0.001);
        events.info(format!("Sent {name} to {peer} in {seconds:.0}s ({:.0} MB/s)", sent as f64 / 1e6 / seconds));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn serves_apps_from_an_offset_and_refuses_everything_else() {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let data = std::env::temp_dir().join(format!("shopimager-files-{nanos}"));
        std::fs::create_dir_all(data.join("apps").join("7zip")).unwrap();
        let content: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(data.join("apps").join("7zip").join("7z.msi"), &content).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (events, _rx) = Events::for_test();
        let dir = data.clone();
        tokio::spawn(async move {
            let _keep = _rx;
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let (dir, events) = (dir.clone(), events.clone());
                tokio::spawn(async move { serve(stream, &dir, &events).await });
            }
        });

        async fn fetch(addr: SocketAddr, path: &str, offset: u64) -> (FileResponse, Vec<u8>) {
            let mut stream = TcpStream::connect(addr).await.unwrap();
            stream.write_all(&protocol::encode(&FileRequest { path: path.into(), offset })).await.unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let mut rest = Vec::new();
            reader.read_to_end(&mut rest).await.unwrap();
            (protocol::decode(&line).unwrap(), rest)
        }

        let (answer, bytes) = fetch(addr, "apps/7zip/7z.msi", 0).await;
        assert_eq!(answer.size, Some(300_000));
        assert!(bytes == content);
        let (_, tail) = fetch(addr, "apps/7zip/7z.msi", 299_000).await;
        assert!(tail == content[299_000..]);
        let (refused, nothing) = fetch(addr, "apps/../../secret", 0).await;
        assert!(refused.size.is_none() && refused.error.is_some() && nothing.is_empty());
        let (no_image, _) = fetch(addr, "image", 0).await;
        assert!(no_image.size.is_none());
        std::fs::remove_dir_all(data).unwrap();
    }
}