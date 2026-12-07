use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::execution::mempool::sources::SUB_NEW_PENDING;

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut state: [u32; 5] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&(data.len() as u64 * 8).to_be_bytes());
    for chunk in msg.chunks(64) {
        let mut words = [0u32; 80];
        for (word, bytes) in words.iter_mut().zip(chunk.chunks(4)) {
            *word = u32::from_be_bytes(bytes.try_into().unwrap());
        }
        for round in 16..80 {
            words[round] =
                (words[round - 3] ^ words[round - 8] ^ words[round - 14] ^ words[round - 16]).rotate_left(1);
        }
        let mut work = state;
        for (round, word) in words.iter().enumerate() {
            let [first, second, third, fourth, fifth] = work;
            let (mix, constant) = match round {
                0..20 => ((second & third) | (!second & fourth), 0x5A82_7999),
                20..40 => (second ^ third ^ fourth, 0x6ED9_EBA1),
                40..60 => (
                    (second & third) | (second & fourth) | (third & fourth),
                    0x8F1B_BCDC,
                ),
                _ => (second ^ third ^ fourth, 0xCA62_C1D6),
            };
            let next = first
                .rotate_left(5)
                .wrapping_add(mix)
                .wrapping_add(fifth)
                .wrapping_add(constant)
                .wrapping_add(*word);
            work = [next, first, second.rotate_left(30), third, fourth];
        }
        for (total, part) in state.iter_mut().zip(work) {
            *total = total.wrapping_add(part);
        }
    }
    let mut out = [0u8; 20];
    for (bytes, word) in out.chunks_mut(4).zip(state) {
        bytes.copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                char::from(ALPHABET[(n >> (18 - 6 * i)) as usize & 63])
            } else {
                '='
            });
        }
    }
    out
}

async fn write_frame(stream: &mut tokio::net::TcpStream, opcode: u8, payload: &[u8]) {
    use tokio::io::AsyncWriteExt;
    let mut frame = vec![0x80 | opcode];
    match u8::try_from(payload.len()) {
        Ok(len) if len < 126 => frame.push(len),
        _ => {
            frame.push(126);
            frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        }
    }
    frame.extend_from_slice(payload);
    stream.write_all(&frame).await.unwrap();
}

async fn next_text(stream: &mut tokio::net::TcpStream) -> Option<Vec<u8>> {
    use tokio::io::AsyncReadExt;
    loop {
        let mut head = [0u8; 2];
        stream.read_exact(&mut head).await.ok()?;
        let len = match head[1] & 0x7f {
            126 => {
                let mut len = [0u8; 2];
                stream.read_exact(&mut len).await.ok()?;
                usize::from(u16::from_be_bytes(len))
            }
            127 => {
                let mut len = [0u8; 8];
                stream.read_exact(&mut len).await.ok()?;
                u64::from_be_bytes(len) as usize
            }
            len => usize::from(len),
        };
        let mut mask = [0u8; 4];
        stream.read_exact(&mut mask).await.ok()?;
        let mut payload = vec![0u8; len];
        stream.read_exact(&mut payload).await.ok()?;
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mask[i % 4];
        }
        match head[0] & 0x0f {
            0x1 => return Some(payload),
            0x9 => write_frame(stream, 0xA, &payload).await,
            _ => {}
        }
    }
}

async fn serve_ws(mut stream: tokio::net::TcpStream, subscribed: mpsc::UnboundedSender<()>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        let mut buf = [0u8; 1024];
        let n = stream.read(&mut buf).await.unwrap();
        if n == 0 {
            return;
        }
        request.extend_from_slice(&buf[..n]);
    }
    let key = String::from_utf8(request)
        .unwrap()
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("sec-websocket-key")
                .then(|| value.trim().to_string())
        })
        .unwrap();
    let accept = base64(&sha1(
        format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
    ));
    stream
        .write_all(
            format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    while let Some(payload) = next_text(&mut stream).await {
        let req: Value = serde_json::from_slice(&payload).unwrap();
        if req["method"] != "eth_subscribe" || req["params"][0] != SUB_NEW_PENDING {
            continue;
        }
        let reply = json!({"jsonrpc": "2.0", "id": req["id"], "result": format!("0x{}", "ab".repeat(32))})
            .to_string();
        write_frame(&mut stream, 0x1, reply.as_bytes()).await;
        subscribed.send(()).unwrap();
        break;
    }
    let session = async { while next_text(&mut stream).await.is_some() {} };
    let _ = tokio::time::timeout(Duration::from_mins(16), session).await;
}

pub(super) async fn ws_node(subscribed: mpsc::UnboundedSender<()>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let mut connections = 0;
        while let Ok((stream, _)) = listener.accept().await {
            connections += 1;
            if connections == 2 {
                continue;
            }
            tokio::spawn(serve_ws(stream, subscribed.clone()));
        }
    });
    format!("ws://{addr}")
}
