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
    use std::{io::Write, time::Duration};
    use tokio::{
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
    let mut resize = signal(SignalKind::window_change())?;
    let mut term = signal(SignalKind::terminate())?;
    let mut hup = signal(SignalKind::hangup())?;
    let mut stdout = std::io::stdout();
    eprintln!(
        "Shared Hand {} • Ctrl+] detaches without stopping the workflow.",
        t.hand
    );
    enable_raw_mode()?;
    let restore = Restore;
    let mut input = Input::start(std::io::stdin())?;
    let dimensions = || -> Result<Message> {
        let (cols, rows) = size()?;
        Ok(Message::text(
            json!({"type":"resize","cols":cols,"rows":rows}).to_string(),
        ))
    };
    socket.send(dimensions()?).await?;
    loop {
        tokio::select! {
            _ = term.recv() => break,
            _ = hup.recv() => break,
            _ = resize.recv() => socket.send(dimensions()?).await?,
            data = input.data.recv() => match data {
                Some(bytes) => socket.send(Message::binary(bytes?)).await?,
                None => break,
            },
            next = socket.next() => match next.transpose()? {
                Some(Message::Binary(bytes)) => {
                    stdout.write_all(&bytes)?;
                    stdout.flush()?;
                }
                Some(Message::Ping(_)) => socket.flush().await?,
                Some(Message::Close(_)) | None => break,
                _ => {}
            },
        }
    }
    drop(input);
    drop(restore);
    let _ = timeout(Duration::from_secs(1), socket.close(None)).await;
    Ok(())
}

// macOS kqueue rejects the controlling tty. Poll stdin in raw mode so we
// preserve escape sequences and can join the reader before returning to the TUI.
#[cfg(unix)]
struct Input {
    data: tokio::sync::mpsc::Receiver<std::io::Result<Vec<u8>>>,
    reader: Option<std::thread::JoinHandle<()>>,
}

#[cfg(unix)]
impl Input {
    fn start(stdin: impl std::os::fd::AsFd + Send + 'static) -> std::io::Result<Self> {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        use rustix::io::{Errno, read};
        let (tx, data) = tokio::sync::mpsc::channel(8);
        let reader = std::thread::Builder::new()
            .name("hand-stdin".into())
            .spawn(move || {
                let mut fds = [PollFd::new(&stdin, PollFlags::IN)];
                let mut buf = [0; 16384];
                let timeout = Timespec {
                    tv_sec: 0,
                    tv_nsec: 50_000_000,
                };
                while !tx.is_closed() {
                    let result = match poll(&mut fds, Some(&timeout)) {
                        Ok(0) | Err(Errno::INTR) => continue,
                        Ok(_) if tx.is_closed() => break,
                        Ok(_) => read(&stdin, &mut buf),
                        Err(error) => Err(error),
                    };
                    match result {
                        Ok(0) => break,
                        Ok(n) => {
                            let end = buf[..n].iter().position(|&b| b == 0x1d).unwrap_or(n);
                            if end != 0 && tx.blocking_send(Ok(buf[..end].to_vec())).is_err() {
                                break;
                            }
                            if end < n {
                                break;
                            }
                        }
                        Err(Errno::INTR | Errno::AGAIN) => continue,
                        Err(error) => {
                            let _ = tx.blocking_send(Err(error.into()));
                            break;
                        }
                    }
                }
            })?;
        Ok(Self {
            data,
            reader: Some(reader),
        })
    }
}

#[cfg(unix)]
impl Drop for Input {
    fn drop(&mut self) {
        self.data.close();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::Input;
    use std::{io::Write, os::unix::net::UnixStream};

    #[test]
    fn shell_passes_raw_keys_and_consumes_detach_locally() {
        let (read, mut write) = UnixStream::pair().unwrap();
        let mut input = Input::start(read).unwrap();
        write.write_all(b"\x1b[A\x03\x1d").unwrap();
        drop(write);
        let mut forwarded = Vec::new();
        while let Some(bytes) = input.data.blocking_recv() {
            forwarded.extend(bytes.unwrap());
        }
        assert_eq!(forwarded, b"\x1b[A\x03");
    }

    #[test]
    fn returning_to_picker_releases_idle_reader() {
        let (read, mut write) = UnixStream::pair().unwrap();
        let input = Input::start(read).unwrap();
        drop(input);
        assert!(write.write_all(b"q").is_err());
    }
}
