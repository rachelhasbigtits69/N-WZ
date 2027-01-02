//! Reading child output. `split`: hands out lines and optional percent pieces; `tail`: keeps the last bytes of a pipe.

use std::io;

use tokio::io::{AsyncRead, AsyncReadExt};

use super::Output;

pub(super) async fn split(
    pipe: Option<impl AsyncRead + Unpin>,
    mode: Output,
    on_output: &mut (impl FnMut(&str) + Send),
) -> io::Result<()> {
    let Some(mut pipe) = pipe else {
        return Ok(());
    };
    let (mut buf, mut piece, mut after_cr) = ([0u8; 8192], Vec::new(), false);
    let mut emit = |piece: &mut Vec<u8>| {
        on_output(&String::from_utf8_lossy(piece));
        piece.clear();
    };
    loop {
        let read = pipe.read(&mut buf).await?;
        if read == 0 {
            break;
        }
        for &byte in &buf[..read] {
            match byte {
                b'\n' if after_cr => {}
                b'\n' | b'\r' => emit(&mut piece),
                b'%' if mode == Output::Percent => {
                    piece.push(byte);
                    emit(&mut piece);
                }
                _ => piece.push(byte),
            }
            after_cr = byte == b'\r';
        }
    }
    if !piece.is_empty() {
        emit(&mut piece);
    }
    Ok(())
}

pub(super) async fn tail(pipe: Option<impl AsyncRead + Unpin>, keep: usize) -> io::Result<String> {
    let Some(mut pipe) = pipe else {
        return Ok(String::new());
    };
    let (mut kept, mut buf) = (Vec::new(), [0u8; 8192]);
    loop {
        let read = pipe.read(&mut buf).await?;
        if read == 0 {
            break;
        }
        kept.extend_from_slice(&buf[..read]);
        if kept.len() > keep.saturating_mul(2) {
            kept.drain(..kept.len() - keep);
        }
    }
    let start = kept.len().saturating_sub(keep);
    Ok(String::from_utf8_lossy(&kept[start..]).into_owned())
}
