//! A fake `yt-dlp` program for tests, serving probe, metadata and download runs, writing only into the task folder.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::ExitCode;

const CHUNK: usize = 8192;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            _ = writeln!(std::io::stderr(), "ERROR: {reason}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let url = args.iter().rev().find(|a| !a.starts_with('-')).ok_or("no link")?;
    if args.iter().any(|a| a == "--dump-single-json") {
        return probe(url);
    }
    if args.iter().any(|a| a.starts_with("--print=")) {
        say("[rmlx-name] clip.mp4")?;
        return say("[rmlx-size] 65536");
    }
    download(url)
}

fn probe(url: &str) -> Result<(), String> {
    let status = line(&mut answer(url)?)?;
    if status.split(' ').nth(1) == Some("200") {
        say(r#"{"title":"clip","id":"clip"}"#)
    } else {
        Err(status.trim().to_owned())
    }
}

fn download(url: &str) -> Result<(), String> {
    let mut body = answer(url)?;
    let status = line(&mut body)?;
    if status.split(' ').nth(1) != Some("200") {
        return Err(status.trim().to_owned());
    }
    let mut length = 0;
    loop {
        let header = line(&mut body)?;
        if header.trim_end().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.trim().eq_ignore_ascii_case("Content-Length")
        {
            length = value.trim().parse().unwrap_or(length);
        }
    }
    let mut file = std::fs::File::create("clip.mp4").map_err(|e| e.to_string())?;
    let mut done = 0;
    loop {
        let mut chunk = [0u8; CHUNK];
        let read = body.read(&mut chunk).map_err(|e| e.to_string())?;
        if read == 0 {
            break;
        }
        file.write_all(&chunk[..read]).map_err(|e| e.to_string())?;
        done += read as u64;
        progress(done, length, "downloading")?;
    }
    progress(done, length, "finished")
}

fn progress(done: u64, total: u64, status: &str) -> Result<(), String> {
    say(&format!(r#"{{"status":"{status}","downloaded_bytes":{done},"total_bytes":{total}}}"#))
}

fn answer(url: &str) -> Result<BufReader<TcpStream>, String> {
    let rest = url.strip_prefix("http://").ok_or_else(|| format!("Unsupported URL: {url}"))?;
    let (host, path) = match rest.split_once('/') {
        Some((host, path)) => (host, format!("/{path}")),
        None => (rest, "/".to_owned()),
    };
    let mut stream = TcpStream::connect(host).map_err(|e| format!("Unable to connect to {host}: {e}"))?;
    let request = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).map_err(|e| e.to_string())?;
    Ok(BufReader::new(stream))
}

fn line(answer: &mut BufReader<TcpStream>) -> Result<String, String> {
    let mut line = String::new();
    answer.read_line(&mut line).map_err(|e| e.to_string())?;
    if line.is_empty() {
        return Err("the link closed".to_owned());
    }
    Ok(line)
}

fn say(line: &str) -> Result<(), String> {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{line}").and_then(|()| out.flush()).map_err(|e| e.to_string())
}
