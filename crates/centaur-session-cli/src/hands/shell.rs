use super::{Gateway, Target};
use eyre::Result;

#[cfg(not(unix))]
pub(super) async fn interact(gateway: &Gateway, t: &Target) -> Result<()> {
    eyre::bail!(
        "Open the terminal in your browser: {}",
        gateway.page(Some(t.run))
    )
}

#[cfg(unix)]
pub(super) async fn interact(gateway: &Gateway, t: &Target) -> Result<()> {
    use crossterm::{
        cursor::Show,
        execute,
        terminal::{disable_raw_mode, enable_raw_mode, size},
    };
    use futures_util::{SinkExt, StreamExt};
    use serde_json::json;
    use std::{
        fs::OpenOptions,
        io::{Read, Write},
        os::unix::fs::OpenOptionsExt,
        time::Duration,
    };
    use tokio::{
        io::unix::AsyncFd,
        net::TcpStream,
        signal::unix::{SignalKind, signal},
        time::timeout,
    };
    use tokio_tungstenite::{
        client_async_tls,
        tungstenite::{Message, client::IntoClientRequest},
    };

    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = disable_raw_mode();
            let _ = execute!(std::io::stdout(), Show, crossterm::style::ResetColor);
        }
    }

    let mut url = url::Url::parse(&gateway.origin)?;
    url.set_scheme("wss")
        .map_err(|_| eyre::eyre!("Invalid workflow origin"))?;
    url.set_path(&format!("/api/runs/{}/pty/{}", t.run, t.hand));
    let mut request = url.as_str().into_client_request()?;
    request
        .headers_mut()
        .insert("Origin", gateway.origin.parse()?);
    request
        .headers_mut()
        .insert("Cookie", gateway.cookie.clone());
    let host = url
        .host_str()
        .ok_or_else(|| eyre::eyre!("Missing workflow host"))?;
    // One TLS handshake on this exact origin. Never replay a cookie on a redirect.
    let mut socket = timeout(Duration::from_secs(20), async {
        let stream = TcpStream::connect((host, url.port().unwrap_or(443))).await?;
        stream.set_nodelay(true)?;
        client_async_tls(request, stream).await.map(|(s, _)| s)
    })
    .await?
    .map_err(|_| eyre::eyre!("Terminal unavailable. Check the original Hand and your sign-in."))?;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open("/dev/tty")?;
    // SAFETY: the registration owns this File until drop. It cannot be closed or replaced elsewhere.
    let tty = unsafe { AsyncFd::register_with_interest(file, tokio::io::Interest::READABLE) }?;
    let mut resize = signal(SignalKind::window_change())?;
    let mut term = signal(SignalKind::terminate())?;
    let mut hup = signal(SignalKind::hangup())?;
    let mut stdout = std::io::stdout();
    let mut buf = [0; 16384];
    eprintln!(
        "Shared Hand {} • Ctrl+] detaches without stopping the workflow.",
        t.hand
    );
    enable_raw_mode()?;
    let restore = Restore;
    let dimensions = || -> Result<Message> {
        let (cols, rows) = size()?;
        Ok(Message::text(
            json!({"type":"resize","cols":cols,"rows":rows}).to_string(),
        ))
    };
    socket.send(dimensions()?).await?;
    loop {
        tokio::select! {
            _=term.recv()=>break,
            _=hup.recv()=>break,
            _=resize.recv()=>socket.send(dimensions()?).await?,
            ready=tty.readable()=>{
                let mut ready=ready?;
                let Ok(count)=ready.try_io(|fd|fd.get_ref().read(&mut buf)) else {continue};
                let data=&buf[..count?];
                if data.is_empty() || data.contains(&0x1d) {break}
                socket.send(Message::binary(data.to_vec())).await?;
            }
            next=socket.next()=>match next.transpose()? {
                Some(Message::Binary(bytes))=>{stdout.write_all(&bytes)?;stdout.flush()?;}
                Some(Message::Ping(_))=>socket.flush().await?,
                Some(Message::Close(_))|None=>break,
                _=>{}
            },
        }
    }
    drop(restore);
    let _ = timeout(Duration::from_secs(1), socket.close(None)).await;
    Ok(())
}
