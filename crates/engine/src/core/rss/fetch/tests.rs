//! Tests that user feeds can't reach private addresses and oversize bodies are cut off.

use std::io::{Read, Write};
use std::net::TcpListener;

use rmlx_types::Role;

use super::{Fetch, FetchError, MAX_BODY, Net};

fn serve(body: Vec<u8>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let _ = stream.read(&mut [0; 4096]);
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&body));
        }
    });
    format!("http://127.0.0.1:{port}/feed")
}

#[tokio::test]
async fn a_users_feed_never_reaches_a_private_or_local_address() {
    for url in [
        "http://127.0.0.1:9/f",
        "http://[::1]:9/f",
        "http://10.1.2.3/f",
        "http://192.168.0.9/f",
        "http://localhost:9/f",
    ] {
        let refused = Net.get(url, Role::User, false).await;
        assert!(matches!(refused, Err(FetchError::Failed(_))), "{url}: {refused:?}");
    }
}

#[tokio::test]
async fn a_feed_over_the_cap_is_cut_off_and_one_under_it_is_read() {
    let big = serve(vec![b'x'; MAX_BODY + 1]);
    assert!(matches!(Net.get(&big, Role::Owner, true).await, Err(FetchError::TooBig)));
    let small = serve(b"<rss/>".to_vec());
    assert_eq!(Net.get(&small, Role::Owner, true).await.unwrap(), "<rss/>");
}
