use std::io::{BufReader, BufWriter, ErrorKind};
use std::net::TcpStream;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use anyhow::{Context as _, Result};
use protocol::{ToHost, ToProducer};

use crate::producer::Event;

#[derive(Clone)]
pub struct HostLink(Arc<Mutex<BufWriter<TcpStream>>>);

impl HostLink {
    /// Connects to the host and forwards its messages as events. The process exits when the host
    /// goes away, even while the main thread is loading or rendering.
    pub fn connect(port: u16, events: Sender<Event>) -> Result<Self> {
        let stream = TcpStream::connect(("127.0.0.1", port))
            .with_context(|| format!("connecting to the host on port {port}"))?;
        stream.set_nodelay(true)?;
        let mut reader = BufReader::new(stream.try_clone()?);
        std::thread::Builder::new()
            .name("host-reader".into())
            .spawn(move || {
                crate::engine::favor_this_thread();
                loop {
                    match protocol::read_message::<ToProducer>(&mut reader) {
                        Ok(Some(message)) => {
                            if events.send(Event::Host(message)).is_err() {
                                break;
                            }
                        }
                        // A newer host's message: the rest still apply.
                        Err(e) if e.kind() == ErrorKind::InvalidData => {
                            eprintln!("renderer: skipped a host message: {e}");
                        }
                        Ok(None) | Err(_) => break,
                    }
                }
                std::process::exit(0);
            })?;
        Ok(Self(Arc::new(Mutex::new(BufWriter::new(stream)))))
    }

    /// Write errors are ignored: they mean the host is gone, which ends the reader thread too.
    pub fn send(&self, message: &ToHost) {
        let _ = protocol::write_message(&mut *self.0.lock().unwrap(), message);
    }

    pub fn status(&self, message: String) {
        self.send(&ToHost::Status { message });
    }
}
