//! Stands in for the GPUI host: launches the renderer, speaks the protocol, and reads the shared
//! slots from this process the way the host's GPU does.
#![allow(dead_code)]

use std::io::{BufReader, BufWriter};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command};
use std::ptr;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use objc2_io_surface::{IOSurfaceLockOptions, IOSurfaceRef};
use protocol::{Scene, ToHost, ToProducer};

pub struct FakeHost {
    pub child: Child,
    writer: BufWriter<TcpStream>,
    messages: Receiver<ToHost>,
}

#[derive(Debug, Clone)]
pub struct Ring {
    pub generation: u32,
    pub width: u32,
    pub height: u32,
    pub ids: Vec<u32>,
}

#[derive(Debug, Clone, Copy)]
pub struct Frame {
    pub generation: u32,
    pub slot: u32,
    pub seq: u64,
    pub gpu_ms: f32,
    pub input_stamp: u64,
}

pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Image {
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let start = ((y * self.width + x) * 4) as usize;
        self.rgba[start..start + 4].try_into().unwrap()
    }

    pub fn save(&self, path: &Path) {
        let file = std::fs::File::create(path).unwrap();
        let mut encoder = png::Encoder::new(file, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&self.rgba)
            .unwrap();
    }
}

impl FakeHost {
    pub fn launch(renderer: &str, args: &[String]) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let child = Command::new(renderer)
            .args(["--port", &port.to_string()])
            .args(args)
            .spawn()
            .unwrap();
        let (stream, _) = listener.accept().unwrap();
        stream.set_nodelay(true).unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let (sender, messages) = mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(Some(message)) = protocol::read_message(&mut reader) {
                if sender.send(message).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            writer: BufWriter::new(stream),
            messages,
        }
    }

    pub fn send(&mut self, message: &ToProducer) {
        protocol::write_message(&mut self.writer, message).unwrap();
    }

    pub fn open(&mut self, view: u32, scene: Scene, (width, height): (u32, u32), fps: u32) {
        self.send(&ToProducer::OpenView {
            view,
            scene,
            width,
            height,
            scale: 2.0,
            fps,
            active: true,
        });
    }

    pub fn next(&self, deadline: Instant) -> Option<ToHost> {
        self.messages
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .ok()
    }

    pub fn ring(&self, view: u32, timeout: Duration) -> Ring {
        let deadline = Instant::now() + timeout;
        loop {
            match self.next(deadline).expect("no surfaces in time") {
                ToHost::Surfaces {
                    view: v,
                    generation,
                    width,
                    height,
                    ids,
                } if v == view => {
                    return Ring {
                        generation,
                        width,
                        height,
                        ids,
                    };
                }
                ToHost::Status { message } => eprintln!("status: {message}"),
                _ => {}
            }
        }
    }

    pub fn frame(&mut self, view: u32, generation: u32, timeout: Duration) -> Frame {
        let frame = self.unacked_frame(view, generation, timeout);
        self.send(&ToProducer::Ack {
            view,
            generation,
            slot: frame.slot,
            seq: frame.seq,
        });
        frame
    }

    pub fn unacked_frame(&self, view: u32, generation: u32, timeout: Duration) -> Frame {
        let deadline = Instant::now() + timeout;
        loop {
            match self.next(deadline).expect("no frame in time") {
                ToHost::Frame {
                    view: v,
                    generation: g,
                    slot,
                    seq,
                    gpu_ms,
                    input_stamp,
                    ..
                } if v == view && g == generation => {
                    return Frame {
                        generation,
                        slot,
                        seq,
                        gpu_ms,
                        input_stamp,
                    };
                }
                ToHost::Status { message } => eprintln!("status: {message}"),
                _ => {}
            }
        }
    }
}

impl Drop for FakeHost {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn read_slot(id: u32) -> Image {
    let surface = IOSurfaceRef::lookup(id).expect("the slot's IOSurface is not global");
    let (width, height) = (surface.width(), surface.height());
    let mut rgba = Vec::with_capacity(width * height * 4);
    unsafe {
        surface.lock(IOSurfaceLockOptions::ReadOnly, ptr::null_mut());
        let base = surface.base_address().as_ptr().cast::<u8>();
        for y in 0..height {
            let row = base.add(y * surface.bytes_per_row());
            rgba.extend_from_slice(std::slice::from_raw_parts(row, width * 4));
        }
        surface.unlock(IOSurfaceLockOptions::ReadOnly, ptr::null_mut());
    }
    Image {
        width: width as u32,
        height: height as u32,
        rgba,
    }
}
