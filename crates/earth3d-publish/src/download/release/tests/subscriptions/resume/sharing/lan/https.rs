//! Script each TLS session to detect unnecessary handshakes. All trust is
//! scoped to one temporary library. The system certificate store is untouched.
use super::*;
use rustls::{
    ClientConfig, RootCertStore, ServerConfig, ServerConnection, StreamOwned,
    pki_types::PrivatePkcs8KeyDer,
};
use std::{
    io::{self, BufRead, BufReader, Write},
    net::TcpStream,
    sync::atomic::{AtomicBool, Ordering},
};

mod tests;
mod validation;

fn certificates() -> (ClientConfig, ServerConfig) {
    let leaf = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
    let key = PrivatePkcs8KeyDer::from(leaf.signing_key.serialize_der());
    let cert = leaf.cert.der().clone();
    let mut roots = RootCertStore::empty();
    roots.add(cert.clone()).unwrap();
    let client = ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let server = ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert], key.into())
        .unwrap();
    (client, server)
}

struct Reply {
    status: &'static str,
    fields: String,
    bytes: Vec<u8>,
}

impl Reply {
    fn release(f: &Shared) -> Self {
        Self::ok(fs::read(f.site.dist.join("release.json")).unwrap())
    }

    fn ok(bytes: Vec<u8>) -> Self {
        Self {
            status: "200 OK",
            fields: String::new(),
            bytes,
        }
    }

    fn partial(bytes: &[u8], from: u64, end: u64) -> Self {
        let fields = format!(
            "Content-Range: bytes {from}-{}/{}\r\n",
            end - 1,
            bytes.len()
        );
        Self {
            status: "206 Partial Content",
            fields,
            bytes: bytes[from as usize..end as usize].to_vec(),
        }
    }

    fn redirect(to: &TcpListener) -> Self {
        Self {
            status: "307 Temporary Redirect",
            fields: format!("Location: http://{}/other\r\n", to.local_addr().unwrap()),
            bytes: vec![],
        }
    }

    fn send_blocking(&self, mut out: impl Write) -> io::Result<()> {
        write!(
            out,
            "HTTP/1.1 {}\r\nContent-Length: {}\r\n{}\r\n",
            self.status,
            self.bytes.len(),
            self.fields
        )?;
        out.write_all(&self.bytes)?;
        out.flush()
    }
}

#[derive(Debug, PartialEq)]
struct Request {
    line: String,
    range: Option<String>,
    identity: bool,
    validator: Option<String>,
}

fn serve_blocking(
    socket: TcpStream,
    config: ServerConfig,
    replies: Vec<Reply>,
) -> io::Result<Vec<Request>> {
    socket.set_read_timeout(Some(TIMEOUT))?;
    socket.set_write_timeout(Some(TIMEOUT))?;
    let session = ServerConnection::new(config.into()).unwrap();
    let mut input = BufReader::new(StreamOwned::new(session, socket));
    let mut seen = Vec::new();
    for reply in replies {
        let mut header = String::new();
        while !header.ends_with("\r\n\r\n") {
            if input.read_line(&mut header)? == 0 || header.len() > 8192 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
        }
        let lower = header.to_ascii_lowercase();
        seen.push(Request {
            line: header.lines().next().unwrap().to_string(),
            validator: header.lines().find_map(|s| {
                s.split_once(':')
                    .filter(|(k, _)| k.eq_ignore_ascii_case("If-None-Match"))
                    .map(|(_, v)| v.trim().to_string())
            }),
            range: lower
                .lines()
                .find_map(|s| s.strip_prefix("range: ").map(str::to_string)),
            identity: lower.lines().any(|s| s == "accept-encoding: identity"),
        });
        reply.send_blocking(input.get_mut())?;
    }
    Ok(seen)
}

fn replay<T>(
    replies: Vec<Reply>,
    run: impl FnOnce(&str, ClientConfig) -> T,
) -> (T, io::Result<Vec<Request>>) {
    sessions(vec![replies], run)
}

fn sessions<T>(
    mut connections: Vec<Vec<Reply>>,
    run: impl FnOnce(&str, ClientConfig) -> T,
) -> (T, io::Result<Vec<Request>>) {
    let (client, server) = certificates();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let accepted = AtomicBool::new(false);
    let flag = &accepted;
    std::thread::scope(|scope| {
        let worker = scope.spawn(move || {
            let mut seen = Vec::new();
            let last = connections.pop().unwrap();
            for replies in connections {
                seen.extend(serve_blocking(
                    listener.accept()?.0,
                    server.clone(),
                    replies,
                )?);
            }
            let (socket, _) = listener.accept()?;
            flag.store(true, Ordering::Release);
            drop(listener);
            seen.extend(serve_blocking(socket, server, last)?);
            Ok(seen)
        });
        let wake = WakeAccept {
            addr,
            accepted: &accepted,
        };
        let result = run(&format!("https://{addr}/maps"), client);
        drop(wake);
        (result, worker.join().unwrap())
    })
}
