//! A server that speaks HTTP/3 is told to stop: its clients are told which
//! requests were handled, the response being sent is finished, and the
//! connections are closed without an error. A program of its own: stopping
//! is for the whole program.
#![cfg(feature = "http3")]

mod support;

use std::sync::Arc;
use std::time::Duration;

use facile::server::h3::{encode_field, varint, write_varint};
use facile::server::quic::Http3;
use support::secure::{self, Certificate};

const APP: &str = r#"
fn home(req) = "bonjour"
fn huge(req) = text(repeat("abcdefghij" 300000))

app("Stop") |> on_get("/" home) |> on_get("/huge" huge)
"#;

async fn connect(port: u16, cert: &Certificate) -> (quinn::Endpoint, quinn::Connection) {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(rustls::pki_types::CertificateDer::from(cert.der.clone())).unwrap();
    let mut tls = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.alpn_protocols = vec![b"h3".to_vec()];
    let config = quinn::ClientConfig::new(Arc::new(quinn::crypto::rustls::QuicClientConfig::try_from(tls).unwrap()));
    let mut endpoint = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
    endpoint.set_default_client_config(config);
    let connection = endpoint.connect(([127, 0, 0, 1], port).into(), "localhost").unwrap().await.expect("the QUIC handshake");
    let mut control = connection.open_uni().await.unwrap();
    control.write_all(&[0, 4, 0]).await.unwrap();
    // Kept open for the life of the connection.
    std::mem::forget(control);
    (endpoint, connection)
}

fn get(path: &str) -> Vec<u8> {
    let mut section = vec![0, 0];
    for (name, value) in [(":method", "GET"), (":scheme", "https"), (":path", path), (":authority", "localhost")] {
        encode_field(name.as_bytes(), value.as_bytes(), &mut section);
    }
    let mut frame = Vec::new();
    write_varint(1, &mut frame);
    write_varint(section.len() as u64, &mut frame);
    frame.extend_from_slice(&section);
    frame
}

/// The server's control stream, among the three it opens.
async fn control_of(connection: &quinn::Connection) -> quinn::RecvStream {
    for _ in 0..3 {
        let mut stream = connection.accept_uni().await.expect("a stream of the server");
        let mut kind = [0u8; 1];
        stream.read_exact(&mut kind).await.unwrap();
        if kind[0] == 0 {
            return stream;
        }
    }
    panic!("no control stream");
}

async fn code_of_the_close(connection: &quinn::Connection) -> u64 {
    match connection.closed().await {
        quinn::ConnectionError::ApplicationClosed(close) => close.error_code.into_inner(),
        other => panic!("the connection ended otherwise: {other:?}"),
    }
}

#[test]
fn the_server_stops_as_http_3_stops() {
    let (server, cert) = secure::serve_with("h3-stop", APP, 2, true, |config| {
        let acceptor = config.tls.as_ref().expect("a certificate");
        config.http3 = Some(Http3::new(acceptor, config).expect("HTTP/3 starts"));
    });
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(60), async {
            // A connection that asked something and waits, and one whose large response is not read yet.
            let (_a, idle) = connect(server.port, &cert).await;
            let (mut send, mut receive) = idle.open_bi().await.unwrap();
            send.write_all(&get("/")).await.unwrap();
            send.finish().unwrap();
            assert!(receive.read_to_end(1 << 20).await.unwrap().ends_with(b"bonjour"));
            let (_b, busy) = connect(server.port, &cert).await;
            let mut control = control_of(&busy).await;
            let (mut send, mut receive) = busy.open_bi().await.unwrap();
            send.write_all(&get("/huge")).await.unwrap();
            send.finish().unwrap();
            let mut first = vec![0u8; 100_000];
            receive.read_exact(&mut first).await.unwrap();
            // (3 MB is more than a stream's window: the rest waits in the server.)
            tokio::time::sleep(Duration::from_millis(300)).await;

            facile::server::stop();

            // The idle connection is closed without an error (H3_NO_ERROR).
            assert_eq!(code_of_the_close(&idle).await, 0x100);
            // The other is told which requests were handled (GOAWAY, after the settings), and its response arrives whole.
            let mut frames = [0u8; 64];
            let mut got = 0;
            let goaway = loop {
                let n = control.read(&mut frames[got..]).await.unwrap().expect("the control stream stays open");
                got += n;
                let mut at = 0;
                let mut found = None;
                while let (Some(kind), Some(len)) = (varint(&frames[..got], &mut at), varint(&frames[..got], &mut at)) {
                    if got < at + len as usize {
                        break;
                    }
                    if kind == 7 {
                        found = varint(&frames[at..got], &mut 0);
                    }
                    at += len as usize;
                }
                if let Some(id) = found {
                    break id;
                }
            };
            // The stream after the one that was handled (the first of the connection).
            assert_eq!(goaway, 4);
            let rest = receive.read_to_end(8 << 20).await.expect("the rest of the response");
            // The frames of the response: its header block, then its body.
            assert!(first.len() + rest.len() > 3_000_000 && first.len() + rest.len() < 3_000_200);
            assert!(rest.ends_with(b"abcdefghij"));
            assert_eq!(code_of_the_close(&busy).await, 0x100);
        })
        .await
        .expect("the test ends in time")
    });
    // Nobody is listening any more.
    support::sockets::eventually("the port is closed", || std::net::TcpStream::connect(("127.0.0.1", server.port)).is_err());
}
