//! A DNP3 master that frames requests by hand, over one TCP connection, to an outstation at link address 10.
#![allow(dead_code)]

use ferrofire::fd::proto::dnp3::link::{self, Parse};
use ferrofire::fd::proto::dnp3::transport::{self, Reassembler};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

pub struct Master {
    pub s: TcpStream,
    seq: u8,
    app: u8,
    rx: Vec<u8>,
    re: Reassembler,
}

impl Master {
    pub async fn connect(port: u16) -> Master {
        for _ in 0..50 {
            if let Ok(s) = TcpStream::connect(("127.0.0.1", port)).await {
                return Master {
                    s,
                    seq: 0,
                    app: 0,
                    rx: vec![],
                    re: Reassembler::new(4096),
                };
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("outstation never listened on {port}");
    }

    pub async fn send_raw(&mut self, bytes: &[u8]) {
        self.s.write_all(bytes).await.unwrap();
    }

    /// Send one request fragment (control octet and sequence are filled in) and return the first response fragment, or
    /// `None` when the outstation answered nothing or closed the connection.
    pub async fn request(&mut self, func: u8, objects: &[u8]) -> Option<Vec<u8>> {
        let mut frag = vec![0xC0 | self.app, func];
        frag.extend_from_slice(objects);
        self.app = (self.app + 1) & 15;
        for seg in transport::segment(&frag, &mut self.seq) {
            self.send_raw(&link::encode(0xC4, 10, 1, &seg)).await;
        }
        self.response(Duration::from_millis(1500)).await
    }

    pub async fn response(&mut self, wait: Duration) -> Option<Vec<u8>> {
        let mut buf = [0u8; 4096];
        timeout(wait, async {
            loop {
                while let Parse::Frame(f, used) = link::parse(&self.rx) {
                    self.rx.drain(..used);
                    if let Some(app) = self.re.push(&f.user).unwrap() {
                        return Some(app);
                    }
                }
                match self.s.read(&mut buf).await {
                    Ok(0) | Err(_) => return None,
                    Ok(n) => self.rx.extend_from_slice(&buf[..n]),
                }
            }
        })
        .await
        .unwrap_or(None)
    }

    /// True when the peer has closed (the next read returns end-of-file).
    pub async fn closed(&mut self) -> bool {
        let mut b = [0u8; 64];
        matches!(
            timeout(Duration::from_millis(1500), self.s.read(&mut b)).await,
            Ok(Ok(0)) | Ok(Err(_))
        )
    }
}
