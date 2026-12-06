//! Local HTTP/1.1 static server supporting `GET`, `HEAD`, `206 Partial Content` Range, and CORS.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};

use crate::error::CliError;

/// Serves `dist_dir` locally on `127.0.0.1:<port>` with HTTP Range (`206`) and CORS headers.
pub fn run_serve(dist_dir: &Path, port: u16) -> Result<(), CliError> {
    let addr = format!("127.0.0.1:{port}");
    let listener = TcpListener::bind(&addr).map_err(|source| CliError::Io {
        path: dist_dir.to_path_buf(),
        source,
    })?;
    println!(
        "serving {} at http://{addr}/viewer.html",
        dist_dir.display()
    );
    for stream_res in listener.incoming() {
        let Ok(stream) = stream_res else {
            continue;
        };
        let root = dist_dir.to_path_buf();
        std::thread::spawn(move || {
            drop(handle_connection(stream, &root));
        });
    }
    Ok(())
}

fn handle_connection(mut stream: TcpStream, root: &Path) -> std::io::Result<()> {
    let mut buf = [0_u8; 4096];
    let n = stream.read(&mut buf)?;
    if n == 0 {
        return Ok(());
    }
    let req_text = String::from_utf8_lossy(buf.get(..n).unwrap_or(&[]));
    let mut lines = req_text.lines();
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let raw_path = parts.next().unwrap_or("/");

    if method == "OPTIONS" {
        return write_cors_preflight(&mut stream);
    }
    if method != "GET" && method != "HEAD" {
        return write_status(&mut stream, "405 Method Not Allowed", b"Method Not Allowed");
    }

    let Some(file_path) = resolve_safe_path(root, raw_path) else {
        return write_status(&mut stream, "404 Not Found", b"Not Found");
    };
    let Ok(mut file) = File::open(&file_path) else {
        return write_status(&mut stream, "404 Not Found", b"Not Found");
    };
    let total_len = file.metadata()?.len();
    let content_type = guess_content_type(&file_path);

    let range_hdr = lines.find_map(|line| {
        let (k, v) = line.split_once(':')?;
        k.eq_ignore_ascii_case("range").then_some(v.trim())
    });

    if let Some(range_str) = range_hdr
        && let Some((start, end)) = parse_range(range_str, total_len)
    {
        let slice_len = end.saturating_sub(start).saturating_add(1);
        let header = format!(
            "HTTP/1.1 206 Partial Content\r\nContent-Type: {content_type}\r\nContent-Length: {slice_len}\r\nContent-Range: bytes {start}-{end}/{total_len}\r\nAccept-Ranges: bytes\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(header.as_bytes())?;
        if method == "GET" {
            file.seek(SeekFrom::Start(start))?;
            let mut limited = file.take(slice_len);
            std::io::copy(&mut limited, &mut stream)?;
        }
        return Ok(());
    }

    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {total_len}\r\nAccept-Ranges: bytes\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(header.as_bytes())?;
    if method == "GET" {
        std::io::copy(&mut file, &mut stream)?;
    }
    Ok(())
}

fn resolve_safe_path(root: &Path, raw_path: &str) -> Option<PathBuf> {
    let clean = raw_path.split('?').next().unwrap_or("/");
    let rel = if clean == "/" {
        "viewer.html"
    } else {
        clean.trim_start_matches('/')
    };
    let mut out = root.to_path_buf();
    for seg in rel.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return None;
        }
        out.push(seg);
    }
    out.is_file().then_some(out)
}

fn parse_range(header: &str, total_len: u64) -> Option<(u64, u64)> {
    let spec = header.strip_prefix("bytes=")?;
    let (s_str, e_str) = spec.split_once('-')?;
    let start = s_str.trim().parse::<u64>().ok()?;
    let end = if e_str.trim().is_empty() {
        total_len.saturating_sub(1)
    } else {
        e_str
            .trim()
            .parse::<u64>()
            .ok()?
            .min(total_len.saturating_sub(1))
    };
    (start <= end && total_len > 0).then_some((start, end))
}

fn guess_content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("json") | Some("jsonl") => "application/json; charset=utf-8",
        Some("pmtiles") => "application/vnd.pmtiles",
        Some("glb") => "model/gltf-binary",
        Some("3tz") => "application/zip",
        _ => "application/octet-stream",
    }
}

fn write_cors_preflight(stream: &mut TcpStream) -> std::io::Result<()> {
    stream.write_all(
        b"HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, HEAD, OPTIONS\r\nAccess-Control-Allow-Headers: Range\r\nConnection: close\r\n\r\n",
    )
}

fn write_status(stream: &mut TcpStream, status: &str, body: &[u8]) -> std::io::Result<()> {
    let hdr = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(hdr.as_bytes())?;
    stream.write_all(body)
}
