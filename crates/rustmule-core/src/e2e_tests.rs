//! End-to-end tests against a fake eD2k server and a fake uploader that speak
//! the real wire format, obfuscation included.

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use bytes::{BufMut, Bytes, BytesMut};
use ed2k_proto::codec::{Ed2kCodec, RawPacket};
use ed2k_proto::hash::{PART_SIZE, hash_bytes};
use ed2k_proto::obfuscation::{self, DH_BYTES, DhServer};
use ed2k_proto::opcodes::{Protocol, client_server as cs, ft, server_client as sc};
use ed2k_proto::peer::{self, HelloInfo, PeerMessage, op};
use ed2k_proto::tag::{self, Tag, TagValue};
use ed2k_proto::{ClientId, FileHash, UserHash};
use futures::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio_util::codec::Framed;

use crate::crypt_stream::{self, CryptStream};
use crate::model::{
    AddDownload, ConnectionStatus, DownloadState, Event, SearchRequest, SearchState,
};
use crate::{Config, Engine, ObfuscationMode};

type Conn = Framed<CryptStream<TcpStream>, Ed2kCodec>;

const PEER_HASH: UserHash = UserHash([0x42; 16]);

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rustmule-e2e-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn config(dir: &Path) -> Config {
    Config {
        tcp_port: 0,
        udp_port: 0,
        data_dir: dir.join("config"),
        incoming_dir: dir.join("incoming"),
        temp_dir: dir.join("temp"),
        obfuscation: ObfuscationMode::Required,
        allow_private_peers: true,
        ..Config::default()
    }
}

/// eserver side of the DH handshake.
async fn server_handshake(mut s: TcpStream) -> CryptStream<TcpStream> {
    let mut marker = [0u8; 1];
    s.read_exact(&mut marker).await.unwrap();
    assert!(
        !obfuscation::is_protocol_marker(marker[0]),
        "client must not connect in plain"
    );
    let mut client_pub = [0u8; DH_BYTES];
    s.read_exact(&mut client_pub).await.unwrap();
    let mut padlen = [0u8; 1];
    s.read_exact(&mut padlen).await.unwrap();
    let mut pad = vec![0u8; usize::from(padlen[0])];
    s.read_exact(&mut pad).await.unwrap();

    let dh = DhServer::new(rand::random());
    s.write_all(&dh.public()).await.unwrap();
    let mut keys = dh.finish(&client_pub).unwrap();
    let mut head = obfuscation::MAGIC_SYNC.to_le_bytes().to_vec();
    head.extend_from_slice(&[0, 0, 0]);
    keys.send.apply(&mut head);
    s.write_all(&head).await.unwrap();

    let mut answer = [0u8; 6];
    s.read_exact(&mut answer).await.unwrap();
    keys.recv.apply(&mut answer);
    obfuscation::check_sync([answer[0], answer[1], answer[2], answer[3]]).unwrap();
    let mut pad = vec![0u8; usize::from(answer[5])];
    s.read_exact(&mut pad).await.unwrap();
    keys.recv.apply(&mut pad);
    CryptStream::encrypted(s, keys, Vec::new())
}

async fn next(conn: &mut Conn) -> RawPacket {
    tokio::time::timeout(Duration::from_secs(20), conn.next())
        .await
        .expect("timed out waiting for a packet")
        .expect("connection closed")
        .expect("bad packet")
}

async fn wait_for(
    events: &mut tokio::sync::broadcast::Receiver<Event>,
    pred: impl Fn(&Event) -> bool,
) {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Ok(ev) = events.recv().await
                && pred(&ev)
            {
                return;
            }
        }
    })
    .await
    .expect("timed out waiting for event");
}

/// Answers UDP status pings, advertising `obfu_port` for obfuscated TCP.
async fn udp_status_responder(sock: UdpSocket, obfu_port: u16) {
    let mut buf = [0u8; 64];
    loop {
        let Ok((n, from)) = sock.recv_from(&mut buf).await else {
            return;
        };
        if n < 6 || buf[1] != 0x96 {
            continue;
        }
        let mut r = vec![0xE3, 0x97];
        r.extend_from_slice(&buf[2..6]);
        for v in [10u32, 20, 30, 0, 0, 0x0400, 0] {
            r.extend_from_slice(&v.to_le_bytes());
        }
        r.extend_from_slice(&0u16.to_le_bytes());
        r.extend_from_slice(&obfu_port.to_le_bytes());
        r.extend_from_slice(&0u32.to_le_bytes());
        let _ = sock.send_to(&r, from).await;
    }
}

/// Fake server: obfuscated login, then serves sources for `file` pointing at
/// the fake peer.
async fn fake_server(listener: TcpListener, file: FileHash, peer_port: u16) {
    fake_server_with(listener, file, peer_port, PEER_HASH).await;
}

/// Same, with the source's user hash (the obfuscation key) given.
async fn fake_server_with(
    listener: TcpListener,
    file: FileHash,
    peer_port: u16,
    peer_hash: UserHash,
) {
    let (tcp, _) = listener.accept().await.unwrap();
    let mut conn = Framed::new(server_handshake(tcp).await, Ed2kCodec::default());
    let login = next(&mut conn).await;
    assert_eq!(login.opcode, cs::LOGIN_REQUEST);
    let id = ClientId::from_ip(Ipv4Addr::new(80, 1, 2, 3));
    // Like real servers: announce GETSOURCES_OBFU support in the TCP flags…
    let mut id_change = id.0.to_le_bytes().to_vec();
    id_change.extend_from_slice(&0x0400u32.to_le_bytes());
    conn.send(RawPacket::edonkey(sc::ID_CHANGE, id_change))
        .await
        .unwrap();
    loop {
        let Some(Ok(pkt)) = conn.next().await else {
            return;
        };
        // …and answer the plain request without crypt data, which a client
        // that requires obfuscation cannot use.
        if pkt.opcode == cs::GET_SOURCES && pkt.payload[..16] == file.0 {
            let mut b = BytesMut::new();
            b.put_slice(&file.0);
            b.put_u8(1);
            b.put_slice(&[127, 0, 0, 1]);
            b.put_u16_le(peer_port);
            conn.send(RawPacket::edonkey(sc::FOUND_SOURCES, b.freeze()))
                .await
                .unwrap();
        }
        if pkt.opcode == cs::GET_SOURCES_OBFU && pkt.payload[..16] == file.0 {
            let mut b = BytesMut::new();
            b.put_slice(&file.0);
            b.put_u8(1);
            b.put_slice(&[127, 0, 0, 1]);
            b.put_u16_le(peer_port);
            b.put_u8(0x80 | 0x07);
            b.put_slice(&peer_hash.0);
            conn.send(RawPacket::edonkey(sc::FOUND_SOURCES_OBFU, b.freeze()))
                .await
                .unwrap();
        }
    }
}

/// Fake uploader holding `content`. With `corrupt`, part 1 is served with a
/// flipped byte.
async fn fake_peer(listener: TcpListener, content: Bytes, corrupt: bool) {
    let digest = hash_bytes(&content);
    loop {
        let Ok((tcp, _)) = listener.accept().await else {
            return;
        };
        let content = content.clone();
        let parts = digest.parts.clone();
        let file = digest.file;
        tokio::spawn(async move {
            // Must be obfuscated: refuse plain.
            let Ok(stream) = crypt_stream::accept(tcp, &PEER_HASH, false).await else {
                return;
            };
            let mut conn = Framed::new(stream, Ed2kCodec::with_max_packet(1 << 20));
            let Some(Ok(hello)) = conn.next().await else {
                return;
            };
            let Ok(PeerMessage::Hello(h)) = PeerMessage::from_packet(&hello) else {
                return;
            };
            assert!(
                h.crypt & peer::crypt_flags::REQUIRED != 0,
                "client announces required obfuscation"
            );
            let me = HelloInfo::ours(
                PEER_HASH,
                ClientId(0x0101_0101),
                4662,
                "uploader",
                "0.0.0.0:0".parse().unwrap(),
                0x07,
            );
            conn.send(me.to_answer()).await.unwrap();

            while let Some(Ok(pkt)) = conn.next().await {
                match (pkt.protocol, pkt.opcode) {
                    (Protocol::Edonkey, op::REQUEST_FILENAME) => {
                        let mut b = BytesMut::new();
                        b.put_slice(&file.0);
                        b.put_u16_le(7);
                        b.put_slice(b"x/../..");
                        conn.send(RawPacket::edonkey(op::REQ_FILENAME_ANSWER, b.freeze()))
                            .await
                            .unwrap();
                    }
                    (Protocol::Edonkey, op::SET_REQ_FILE_ID) => {
                        let mut b = BytesMut::new();
                        b.put_slice(&file.0);
                        b.put_u16_le(0); // complete file
                        conn.send(RawPacket::edonkey(op::FILE_STATUS, b.freeze()))
                            .await
                            .unwrap();
                    }
                    (Protocol::Edonkey, op::HASHSET_REQUEST) => {
                        let mut b = BytesMut::new();
                        b.put_slice(&file.0);
                        b.put_u16_le(u16::try_from(parts.len()).unwrap());
                        for p in &parts {
                            b.put_slice(&p.0);
                        }
                        conn.send(RawPacket::edonkey(op::HASHSET_ANSWER, b.freeze()))
                            .await
                            .unwrap();
                    }
                    (Protocol::Edonkey, op::START_UPLOAD_REQ) => {
                        conn.send(RawPacket::edonkey(op::ACCEPT_UPLOAD_REQ, Bytes::new()))
                            .await
                            .unwrap();
                    }
                    (Protocol::Edonkey, op::REQUEST_PARTS) => {
                        let p = &pkt.payload[16..];
                        let v: Vec<u64> = (0..6)
                            .map(|i| {
                                u64::from(u32::from_le_bytes(
                                    p[i * 4..i * 4 + 4].try_into().unwrap(),
                                ))
                            })
                            .collect();
                        for i in 0..3 {
                            let (s, e) = (v[i], v[i + 3]);
                            let mut pos = s;
                            while pos < e {
                                let end = (pos + 10_240).min(e);
                                let mut data = content
                                    [usize::try_from(pos).unwrap()..usize::try_from(end).unwrap()]
                                    .to_vec();
                                if corrupt && (PART_SIZE..2 * PART_SIZE).contains(&pos) {
                                    data[0] ^= 0xFF;
                                }
                                let mut b = BytesMut::new();
                                b.put_slice(&file.0);
                                b.put_u32_le(u32::try_from(pos).unwrap());
                                b.put_u32_le(u32::try_from(end).unwrap());
                                b.put_slice(&data);
                                if conn
                                    .send(RawPacket::edonkey(op::SENDING_PART, b.freeze()))
                                    .await
                                    .is_err()
                                {
                                    return;
                                }
                                pos = end;
                            }
                        }
                    }
                    (Protocol::Edonkey, op::CANCEL_TRANSFER) => return,
                    _ => {}
                }
            }
        });
    }
}

fn test_content() -> Bytes {
    // Three parts: two full, one short; deterministic pseudo-random bytes.
    let len = usize::try_from(2 * PART_SIZE + 12_345).unwrap();
    let mut x: u32 = 0x1234_5678;
    Bytes::from(
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x >> 24) as u8
            })
            .collect::<Vec<u8>>(),
    )
}

async fn start_download_scenario(name: &str, corrupt: bool) -> (Engine, PathBuf, Bytes, FileHash) {
    let dir = temp_dir(name);
    let content = test_content();
    let file = hash_bytes(&content).file;

    let peer_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let peer_port = peer_listener.local_addr().unwrap().port();
    tokio::spawn(fake_peer(peer_listener, content.clone(), corrupt));

    let server_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server_port = server_listener.local_addr().unwrap().port();
    if let Ok(udp) = UdpSocket::bind(("127.0.0.1", server_port + 4)).await {
        tokio::spawn(udp_status_responder(udp, server_port));
    }
    tokio::spawn(fake_server(server_listener, file, peer_port));

    let engine = Engine::start(config(&dir)).await.unwrap();
    let mut events = engine.subscribe();
    let s = engine.add_server("127.0.0.1", server_port, None).unwrap();
    engine.connect(Some(&s.id)).unwrap();
    wait_for(&mut events, |e| {
        matches!(e, Event::Status(s) if matches!(s.connection, ConnectionStatus::Connected { obfuscated: true, .. }))
    })
    .await;

    engine
        .add_download(AddDownload::File {
            hash: file,
            name: "../../escape.bin".into(),
            size: content.len() as u64,
        })
        .unwrap();
    (engine, dir, content, file)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn obfuscated_download_end_to_end() {
    let (engine, dir, content, _) = start_download_scenario("download", false).await;

    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let d = &engine.downloads()[0];
            if d.state == DownloadState::Complete {
                break;
            }
            assert_ne!(
                d.state,
                DownloadState::Error,
                "download failed: {:?}",
                d.error
            );
            if std::env::var("E2E_DEBUG").is_ok() {
                eprintln!(
                    "{:?} {} {} src={} act={} q={} parts={}",
                    d.state,
                    d.transferred,
                    d.speed,
                    d.sources,
                    d.active_sources,
                    d.queued_sources,
                    d.parts
                );
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    })
    .await
    .expect("download did not finish");

    let d = &engine.downloads()[0];
    let name = d.file_name.clone().unwrap();
    assert_eq!(name, "_.._escape.bin", "name was sanitised");
    let got = std::fs::read(dir.join("incoming").join(&name)).unwrap();
    assert!(got == content, "downloaded file matches byte for byte");
    // Nothing escaped the incoming folder.
    assert!(!dir.join("escape.bin").exists());
    assert!(!dir.parent().unwrap().join("escape.bin").exists());
    // Temp is clean.
    assert_eq!(std::fs::read_dir(dir.join("temp")).unwrap().count(), 0);
    assert!(engine.security_status().bans.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn corrupt_peer_gets_banned() {
    let (engine, dir, _, _) = start_download_scenario("corrupt", true).await;

    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            if !engine.security_status().bans.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("corrupt peer was never banned");

    let sec = engine.security_status();
    assert_eq!(sec.bans[0].ip, "127.0.0.1");
    assert!(sec.counters.corrupt_parts >= 1);
    let d = &engine.downloads()[0];
    assert_ne!(d.state, DownloadState::Complete);
    assert_ne!(
        d.parts.chars().nth(1),
        Some('3'),
        "corrupt part never verified"
    );
    // The good parts from the same peer did pass their check: the ban is
    // about part 1 only, not a broken hash routine.
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let p = engine.downloads()[0].parts.clone();
            if p.starts_with('3') && p.ends_with('3') {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("good parts should verify");
    assert_eq!(
        std::fs::read_dir(dir.join("incoming")).unwrap().count(),
        0,
        "nothing reached incoming"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn obfuscated_login_and_search() {
    let dir = temp_dir("search");
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = server.local_addr().unwrap().port();
    if let Ok(udp) = UdpSocket::bind(("127.0.0.1", port + 4)).await {
        tokio::spawn(udp_status_responder(udp, port));
    }

    let engine = Engine::start(config(&dir)).await.unwrap();
    let mut events = engine.subscribe();
    let info = engine
        .add_server("127.0.0.1", port, Some("fake".into()))
        .unwrap();
    engine.connect(Some(&info.id)).unwrap();

    let (tcp, _) = server.accept().await.unwrap();
    let mut conn = Framed::new(server_handshake(tcp).await, Ed2kCodec::default());
    let login = next(&mut conn).await;
    assert_eq!(login.opcode, cs::LOGIN_REQUEST);
    let flags = {
        let mut p = &login.payload[22..];
        tag::decode_list(&mut p)
            .unwrap()
            .into_iter()
            .find(|t| t.is(0x20))
            .and_then(|t| t.as_u64())
            .unwrap()
    };
    assert_eq!(
        flags & 0x0E00,
        0x0E00,
        "login asks for required obfuscation"
    );

    let mut msg = BytesMut::new();
    msg.put_u16_le(7);
    msg.put_slice(b"welcome");
    conn.send(RawPacket::edonkey(sc::SERVER_MESSAGE, msg.freeze()))
        .await
        .unwrap();
    let id = ClientId::from_ip(Ipv4Addr::new(80, 1, 2, 3));
    conn.send(RawPacket::edonkey(
        sc::ID_CHANGE,
        id.0.to_le_bytes().to_vec(),
    ))
    .await
    .unwrap();
    wait_for(&mut events, |e| {
        matches!(e, Event::Status(s) if matches!(s.connection, ConnectionStatus::Connected { obfuscated: true, .. }))
    })
    .await;
    assert_eq!(engine.server_messages()[0].text, "welcome");

    // Shared files are not announced while uploads are off.
    let offer = next(&mut conn).await;
    assert_eq!(offer.opcode, cs::OFFER_FILES);
    assert_eq!(&offer.payload[..4], &[0, 0, 0, 0]);
    assert_eq!(next(&mut conn).await.opcode, cs::GET_SERVER_LIST);

    let search_id = engine
        .search(SearchRequest {
            text: "debian".into(),
            file_type: None,
            min_size: None,
            max_size: None,
            extension: None,
            global: false,
            kad: false,
        })
        .unwrap();
    assert_eq!(next(&mut conn).await.opcode, cs::SEARCH_REQUEST);
    let mut res = BytesMut::new();
    res.put_u32_le(1);
    res.put_slice(&[0xAB; 16]);
    res.put_u32_le(0);
    res.put_u16_le(0);
    tag::encode_list(
        &[
            Tag::id(ft::FILENAME, TagValue::Str("debian-13.iso".into())),
            Tag::id(ft::FILESIZE, TagValue::U32(700_000_000)),
            Tag::id(ft::SOURCES, TagValue::U32(42)),
        ],
        &mut res,
    );
    res.put_u8(0);
    conn.send(RawPacket::edonkey(sc::SEARCH_RESULT, res.freeze()))
        .await
        .unwrap();
    wait_for(&mut events, |e| {
        matches!(
            e,
            Event::SearchUpdated {
                state: SearchState::Finished,
                ..
            }
        )
    })
    .await;
    assert_eq!(
        engine.search_info(search_id).unwrap().results[0].sources,
        42
    );
    // Not downloaded before; once it is in the history, the result says so
    // (the web shows it in red).
    assert!(!engine.search_info(search_id).unwrap().results[0].downloaded);
    engine.add_history_for_test(crate::model::HistoryEntry {
        hash: FileHash([0xAB; 16]),
        name: "debian-13.iso".into(),
        size: 700_000_000,
        added_at: 0,
        completed_at: 0,
        link: String::new(),
        my_rating: 0,
        comments: 0,
    });
    assert!(engine.search_info(search_id).unwrap().results[0].downloaded);

    // The UDP probe taught us the obfuscation port.
    assert_eq!(engine.servers()[0].obfuscation_port, Some(port));

    drop(conn);
    wait_for(
        &mut events,
        |e| matches!(e, Event::Status(s) if matches!(s.connection, ConnectionStatus::Disconnected)),
    )
    .await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// Status reply advertising `udp_flags`, an obfuscated UDP port and a key.
fn status_reply(challenge: &[u8], udp_flags: u32, udp_obfu_port: u16, udp_key: u32) -> Vec<u8> {
    let mut r = vec![0xE3, 0x97];
    r.extend_from_slice(challenge);
    // users, files, max users, soft, hard, UDP flags, low-ID users
    for v in [10u32, 20, 1000, 0, 0, udp_flags, 0] {
        r.extend_from_slice(&v.to_le_bytes());
    }
    r.extend_from_slice(&udp_obfu_port.to_le_bytes());
    r.extend_from_slice(&0u16.to_le_bytes());
    r.extend_from_slice(&udp_key.to_le_bytes());
    r
}

fn global_result(hash: u8, name: &str) -> Vec<u8> {
    let mut b = BytesMut::new();
    b.put_slice(&[0xE3, 0x99]);
    b.put_slice(&[hash; 16]);
    b.put_u32_le(0);
    b.put_u16_le(0);
    tag::encode_list(
        &[
            Tag::id(ft::FILENAME, TagValue::Str(name.into())),
            Tag::id(ft::FILESIZE, TagValue::U32(5_684_479)),
            Tag::id(ft::SOURCES, TagValue::U32(3)),
        ],
        &mut b,
    );
    b.to_vec()
}

/// Ports `p` with `p + 4` and `p + 12` free for UDP.
async fn udp_port_pair() -> (u16, UdpSocket, UdpSocket) {
    loop {
        let probe = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let base = probe.local_addr().unwrap().port().saturating_sub(4);
        drop(probe);
        if !(1024..=60_000).contains(&base) {
            continue;
        }
        if let (Ok(a), Ok(b)) = (
            UdpSocket::bind(("127.0.0.1", base + 4)).await,
            UdpSocket::bind(("127.0.0.1", base + 12)).await,
        ) {
            return (base, a, b);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn global_search_is_obfuscated_and_skips_servers_without_udp_crypto() {
    use ed2k_proto::obfuscation::server_role;
    use ed2k_proto::opcodes::srv_flag;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    const KEY: u32 = 0xC0FF_EE11;
    let dir = temp_dir("global");

    // Server A: obfuscated UDP. Status on +4, encrypted searches on +12.
    let (port_a, status_a, crypt_a) = udp_port_pair().await;
    let crypt_port = port_a + 12;
    tokio::spawn(async move {
        let mut buf = [0u8; 64];
        while let Ok((n, from)) = status_a.recv_from(&mut buf).await {
            if n >= 6 && buf[1] == 0x96 {
                let flags = srv_flag::UDP_EXT_GETFILES
                    | srv_flag::UDP_LARGEFILES
                    | srv_flag::UDP_OBFUSCATION;
                let _ = status_a
                    .send_to(&status_reply(&buf[2..6], flags, crypt_port, KEY), from)
                    .await;
            } else {
                panic!("server A got a plain request on its open port");
            }
        }
    });
    let saw_words = Arc::new(AtomicBool::new(false));
    let saw = saw_words.clone();
    tokio::spawn(async move {
        let mut buf = [0u8; 2048];
        while let Ok((n, from)) = crypt_a.recv_from(&mut buf).await {
            assert_ne!(buf[0], 0xE3, "search must not travel in clear");
            let plain =
                server_role::decrypt_request(KEY, &buf[..n]).expect("decrypts with the server key");
            assert_eq!(&plain[..2], &[0xE3, 0x90]);
            let text = String::from_utf8_lossy(&plain);
            // Two keywords, not one "aliados peligrosos" string.
            if text.contains("aliados")
                && text.contains("peligrosos")
                && !text.contains("aliados peligrosos")
            {
                saw.store(true, Ordering::SeqCst);
            }
            let mut reply =
                global_result(0xD0, "La Senda de los Dragones 10) Aliados peligrosos.epub");
            reply.extend_from_slice(&global_result(0xD1, "Aliados peligrosos (otra).epub"));
            let _ = crypt_a
                .send_to(&server_role::encrypt_reply(KEY, &reply, 0x4242, 9), from)
                .await;
        }
    });

    // Server B: no obfuscated UDP. Must never get the query.
    let (port_b, plain_b, _unused) = udp_port_pair().await;
    let leaked = Arc::new(AtomicBool::new(false));
    let leak = leaked.clone();
    tokio::spawn(async move {
        let mut buf = [0u8; 2048];
        while let Ok((n, from)) = plain_b.recv_from(&mut buf).await {
            if n >= 6 && buf[1] == 0x96 {
                let _ = plain_b
                    .send_to(
                        &status_reply(&buf[2..6], srv_flag::UDP_EXT_GETFILES, 0, 0),
                        from,
                    )
                    .await;
            } else {
                leak.store(true, Ordering::SeqCst);
            }
        }
    });

    let engine = Engine::start(config(&dir)).await.unwrap();
    engine
        .add_server("127.0.0.1", port_a, Some("A".into()))
        .unwrap();
    engine
        .add_server("127.0.0.1", port_b, Some("B".into()))
        .unwrap();
    let mut events = engine.subscribe();

    // Not connected to any server: the global search runs on its own.
    let id = engine
        .search(SearchRequest {
            text: "aliados  peligrosos".into(),
            file_type: None,
            min_size: None,
            max_size: None,
            extension: None,
            global: true,
            kad: false,
        })
        .unwrap();
    wait_for(&mut events, |e| {
        matches!(e, Event::SearchUpdated { id: i, state: SearchState::Finished, .. } if *i == id)
    })
    .await;

    let info = engine.search_info(id).unwrap();
    assert_eq!(info.results.len(), 2, "both chained results arrive");
    assert!(
        info.results
            .iter()
            .any(|r| r.name.contains("La Senda de los Dragones"))
    );
    assert_eq!((info.global_servers, info.global_skipped), (1, 1));
    assert!(
        saw_words.load(Ordering::SeqCst),
        "query split into keywords"
    );
    assert!(
        !leaked.load(Ordering::SeqCst),
        "server without UDP crypto got the query"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// -- Kad -----------------------------------------------------------------------

/// What a fake Kad node saw.
#[derive(Default)]
struct KadNodeLog {
    plain_datagrams: usize,
    requests: Vec<u8>,
    /// Bodies of the publish requests received, with their opcode.
    published: Vec<(u8, Vec<u8>)>,
}

/// A fake Kad node: decrypts with its own ID, answers encrypted with the
/// verify key the client sent, and serves keyword results and one source.
async fn kad_node(
    id: ed2k_proto::kad::KadId,
    sock: UdpSocket,
    all: Vec<ed2k_proto::kad::KadContact>,
    keyword: ed2k_proto::kad::KadId,
    file: ed2k_proto::kad::KadId,
    log: std::sync::Arc<std::sync::Mutex<KadNodeLog>>,
) {
    use ed2k_proto::kad::{self, KadKey, op};
    let mut buf = vec![0u8; 65536];
    loop {
        let Ok((n, from)) = sock.recv_from(&mut buf).await else {
            return;
        };
        let data = &buf[..n];
        let Some(d) = kad::decrypt(data, id, 0) else {
            log.lock().unwrap().plain_datagrams += 1;
            continue;
        };
        let opcode = d.datagram[1];
        let body = &d.datagram[2..];
        log.lock().unwrap().requests.push(opcode);
        let contacts_bytes = |target: kad::KadId, max: usize| {
            let mut sorted = all.clone();
            sorted.sort_by_key(|c| c.id.distance(target));
            let mut b = Vec::new();
            for c in sorted.into_iter().take(max) {
                b.extend_from_slice(&c.id.to_wire());
                b.extend_from_slice(&u32::from(c.ip).to_le_bytes());
                b.extend_from_slice(&c.udp_port.to_le_bytes());
                b.extend_from_slice(&c.tcp_port.to_le_bytes());
                b.push(c.version);
            }
            b
        };
        let reply = match opcode {
            op::BOOTSTRAP_REQ => {
                let mut b = id.to_wire().to_vec();
                b.extend_from_slice(&4662u16.to_le_bytes());
                b.push(8);
                let n = all.len().min(20);
                b.extend_from_slice(&u16::try_from(n).unwrap().to_le_bytes());
                b.extend_from_slice(&contacts_bytes(id, n));
                kad::packet(op::BOOTSTRAP_RES, &b)
            }
            op::REQ => {
                let target = kad::KadId::from_wire(body[1..17].try_into().unwrap());
                assert_eq!(
                    kad::KadId::from_wire(body[17..33].try_into().unwrap()),
                    id,
                    "REQ names the receiver"
                );
                let mut b = target.to_wire().to_vec();
                let n = all.len().min(11);
                b.push(u8::try_from(n).unwrap());
                b.extend_from_slice(&contacts_bytes(target, n));
                kad::packet(op::RES, &b)
            }
            op::SEARCH_NOTES_REQ => {
                let target = kad::KadId::from_wire(body[..16].try_into().unwrap());
                let mut b = id.to_wire().to_vec();
                b.extend_from_slice(&target.to_wire());
                let mut answers = BytesMut::new();
                let mut count = 0u16;
                if target == file {
                    answers.put_slice(&kad::KadId(0xC0FFEE).to_wire());
                    answers.put_u8(3);
                    Tag::id(ft::FILENAME, TagValue::Str("otro nombre.pdf".into()))
                        .encode(&mut answers);
                    Tag::id(kad::tag_id::FILE_RATING, TagValue::U8(5)).encode(&mut answers);
                    Tag::id(
                        kad::tag_id::DESCRIPTION,
                        TagValue::Str("perfecto, gracias".into()),
                    )
                    .encode(&mut answers);
                    count = 1;
                }
                b.extend_from_slice(&count.to_le_bytes());
                b.extend_from_slice(&answers);
                kad::packet(op::SEARCH_RES, &b)
            }
            op::SEARCH_KEY_REQ | op::SEARCH_SOURCE_REQ => {
                let target = kad::KadId::from_wire(body[..16].try_into().unwrap());
                let mut b = id.to_wire().to_vec();
                b.extend_from_slice(&target.to_wire());
                let mut answers = BytesMut::new();
                let mut count = 0u16;
                if opcode == op::SEARCH_KEY_REQ && target == keyword {
                    for (h, name) in [
                        (
                            0xD0u8,
                            "La Senda de los Dragones 10) Aliados peligrosos.epub",
                        ),
                        (0xD1, "Aliados peligrosos (otra edición).epub"),
                    ] {
                        answers.put_slice(&kad::KadId::from_hash([h; 16]).to_wire());
                        answers.put_u8(3);
                        Tag::id(ft::FILENAME, TagValue::Str(name.into())).encode(&mut answers);
                        Tag::id(ft::FILESIZE, TagValue::U32(5_684_479)).encode(&mut answers);
                        Tag::id(ft::SOURCES, TagValue::U32(4)).encode(&mut answers);
                        count += 1;
                    }
                }
                if opcode == op::SEARCH_SOURCE_REQ && target == file {
                    // One source the client can reach, one that needs a buddy.
                    for kind in [1u8, 3] {
                        answers.put_slice(&kad::KadId::from_hash([0xAB; 16]).to_wire());
                        answers.put_u8(4);
                        Tag::id(kad::tag_id::SOURCE_TYPE, TagValue::U8(kind)).encode(&mut answers);
                        Tag::id(
                            kad::tag_id::SOURCE_IP,
                            TagValue::U32(u32::from(Ipv4Addr::LOCALHOST)),
                        )
                        .encode(&mut answers);
                        Tag::id(kad::tag_id::SOURCE_PORT, TagValue::U16(9)).encode(&mut answers);
                        Tag::id(kad::tag_id::ENCRYPTION, TagValue::U8(0x01)).encode(&mut answers);
                        count += 1;
                    }
                }
                b.extend_from_slice(&count.to_le_bytes());
                b.extend_from_slice(&answers);
                kad::packet(op::SEARCH_RES, &b)
            }
            op::PUBLISH_SOURCE_REQ | op::PUBLISH_KEY_REQ | op::PUBLISH_NOTES_REQ => {
                log.lock().unwrap().published.push((opcode, body.to_vec()));
                let mut b = body[..16].to_vec();
                b.push(10); // load
                kad::packet(op::PUBLISH_RES, &b)
            }
            _ => continue,
        };
        // Answer the way eMule does: with the client's verify key.
        let wire = kad::encrypt(
            &reply,
            KadKey::ReceiverKey(d.sender_verify_key),
            d.sender_verify_key,
            0x1234_5678,
            rand::random(),
            rand::random(),
        );
        let _ = sock.send_to(&wire, from).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn kad_finds_keywords_and_sources_obfuscated_only() {
    use ed2k_proto::kad::{self, KadContact, KadId};
    use std::sync::{Arc, Mutex};

    let dir = temp_dir("kad");
    let keyword = KadId::keyword("aliados");
    let file_hash = FileHash([0x5A; 16]);
    let file = KadId::from_hash(file_hash.0);

    // Twelve nodes: six close to the keyword, six close to the file. Plus one
    // old node without obfuscation that must never be contacted.
    let mut socks = Vec::new();
    let mut contacts = Vec::new();
    for i in 0..12u128 {
        let near = if i < 6 { keyword } else { file };
        let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = sock.local_addr().unwrap().port();
        contacts.push(KadContact {
            id: KadId(near.0 ^ (i + 1)),
            ip: Ipv4Addr::LOCALHOST,
            udp_port: port,
            tcp_port: 4662,
            version: 8,
        });
        socks.push(sock);
    }
    let old_sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let old = KadContact {
        id: KadId(keyword.0 ^ 0xFF),
        ip: Ipv4Addr::LOCALHOST,
        udp_port: old_sock.local_addr().unwrap().port(),
        tcp_port: 4662,
        version: 5,
    };
    let log = Arc::new(Mutex::new(KadNodeLog::default()));
    for (sock, c) in socks.into_iter().zip(contacts.clone()) {
        tokio::spawn(kad_node(
            c.id,
            sock,
            contacts.clone(),
            keyword,
            file,
            log.clone(),
        ));
    }
    let old_log = Arc::new(Mutex::new(KadNodeLog::default()));
    tokio::spawn(kad_node(
        old.id,
        old_sock,
        contacts.clone(),
        keyword,
        file,
        old_log.clone(),
    ));

    let engine = Engine::start(config(&dir)).await.unwrap();
    let mut all = contacts.clone();
    all.push(old);
    let added = engine
        .import_nodes_dat(&kad::write_nodes_dat(&all))
        .unwrap();
    assert_eq!(added, 12, "the node without obfuscation is left out");
    assert!(engine.import_nodes_dat(b"not a nodes.dat").is_err());

    // Joins once enough nodes answer.
    tokio::time::timeout(Duration::from_secs(15), async {
        while engine.kad_status().state != crate::model::KadState::Connected {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("Kad connects");

    // Keyword search, with no eD2k server at all.
    let id = engine
        .search(SearchRequest {
            text: "Aliados peligrosos".into(),
            file_type: None,
            min_size: None,
            max_size: None,
            extension: None,
            global: false,
            kad: true,
        })
        .unwrap();
    let info = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let info = engine.search_info(id).unwrap();
            if info.results.len() >= 2 {
                return info;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("Kad keyword results");
    assert!(info.kad_running || info.kad_results >= 2);
    assert!(
        info.results
            .iter()
            .any(|r| r.name.contains("Senda de los Dragones"))
    );

    // Source search starts by itself when a download is added.
    engine
        .add_download(AddDownload::File {
            hash: file_hash,
            name: "libro.epub".into(),
            size: 5_684_479,
        })
        .unwrap();
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let found = log
                .lock()
                .unwrap()
                .requests
                .contains(&kad::op::SEARCH_SOURCE_REQ);
            let sources = engine
                .downloads()
                .iter()
                .find(|d| d.hash == file_hash)
                .map_or(0, |d| d.sources);
            if found && sources >= 1 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("a Kad source is added to the download");

    let log = log.lock().unwrap();
    assert_eq!(
        log.plain_datagrams, 0,
        "everything sent to Kad is obfuscated"
    );
    assert!(log.requests.contains(&kad::op::SEARCH_KEY_REQ));
    assert!(
        !log.requests.contains(&kad::op::HELLO_REQ),
        "client only: no hello"
    );
    let old_log = old_log.lock().unwrap();
    assert_eq!(
        old_log.plain_datagrams + old_log.requests.len(),
        0,
        "old node never contacted"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

async fn free_tcp_port() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    l.local_addr().unwrap().port()
}

/// A rustmule sharing `content` as `name`, listening on a real port.
async fn start_sharer(
    dir: &Path,
    name: &str,
    content: &[u8],
    obfuscation: ObfuscationMode,
) -> Engine {
    std::fs::create_dir_all(dir.join("incoming")).unwrap();
    std::fs::write(dir.join("incoming").join(name), content).unwrap();
    let sharer = Engine::start(Config {
        tcp_port: free_tcp_port().await,
        upload_limit_kbps: 0,
        obfuscation,
        kad_enabled: false,
        ..config(dir)
    })
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(60), async {
        while sharer.shared().is_empty() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("the shared file was hashed");
    // Give the listener a moment to bind.
    tokio::time::sleep(Duration::from_millis(200)).await;
    sharer
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rustmule_uploads_to_rustmule_obfuscated() {
    let dir = temp_dir("upload");
    let content = test_content();
    let digest = hash_bytes(&content);
    let sharer = start_sharer(
        &dir.join("sharer"),
        "libro compartido.epub",
        &content,
        ObfuscationMode::Required,
    )
    .await;
    assert_eq!(sharer.shared()[0].hash, digest.file);
    // The sharer rates it like eMule users do with fakes.
    sharer
        .set_comment(digest.file, 1, "no es lo que dice: es un fake")
        .unwrap();

    // The downloader learns about the sharer from a fake server.
    let server_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server_port = server_listener.local_addr().unwrap().port();
    if let Ok(udp) = UdpSocket::bind(("127.0.0.1", server_port + 4)).await {
        tokio::spawn(udp_status_responder(udp, server_port));
    }
    tokio::spawn(fake_server_with(
        server_listener,
        digest.file,
        sharer.tcp_port(),
        sharer.user_hash(),
    ));
    let downloader = Engine::start(Config {
        kad_enabled: false,
        ..config(&dir.join("downloader"))
    })
    .await
    .unwrap();
    let mut events = downloader.subscribe();
    let s = downloader
        .add_server("127.0.0.1", server_port, None)
        .unwrap();
    downloader.connect(Some(&s.id)).unwrap();
    wait_for(&mut events, |e| {
        matches!(e, Event::Status(s) if matches!(s.connection, ConnectionStatus::Connected { obfuscated: true, .. }))
    })
    .await;
    downloader
        .add_download(AddDownload::File {
            hash: digest.file,
            name: "libro compartido.epub".into(),
            size: content.len() as u64,
        })
        .unwrap();

    let mut saw_upload = false;
    tokio::time::timeout(Duration::from_secs(90), async {
        loop {
            let d = &downloader.downloads()[0];
            if d.state == DownloadState::Complete {
                break;
            }
            assert_ne!(
                d.state,
                DownloadState::Error,
                "download failed: {:?}",
                d.error
            );
            let up = sharer.uploads_view();
            if let Some(u) = up.active.first() {
                saw_upload = true;
                assert_eq!(u.file_name, "libro compartido.epub");
                assert_eq!(u.peer, "rustmule");
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("download from the sharer did not finish");
    assert!(saw_upload, "the sharer showed the upload");

    let got = std::fs::read(dir.join("downloader/incoming/libro compartido.epub")).unwrap();
    assert!(got == content, "uploaded file matches byte for byte");

    // The sharer's comment reached the downloader.
    let c = downloader.comments(digest.file);
    assert_eq!(c.others.len(), 1);
    assert_eq!(c.others[0].origin, crate::model::NoteOrigin::Peer);
    assert_eq!(c.others[0].rating, 1);
    assert_eq!(c.others[0].comment, "no es lo que dice: es un fake");
    assert_eq!(c.others[0].from, "rustmule");
    assert_eq!(downloader.downloads()[0].comments, 1);

    // History: recorded when it finished, and kept after clearing the list.
    tokio::time::timeout(Duration::from_secs(5), async {
        while downloader.history().is_empty() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the finished download is in the history");
    assert_eq!(downloader.history()[0].hash, digest.file);
    assert_eq!(downloader.clear_completed(), 1);
    assert!(downloader.downloads().is_empty());
    assert!(
        dir.join("downloader/incoming/libro compartido.epub")
            .exists(),
        "clearing does not touch the file"
    );
    assert_eq!(downloader.history().len(), 1);
    assert_eq!(downloader.remove_history(&[digest.file]), 1);
    assert!(downloader.history().is_empty());
    let up = sharer.uploads_view();
    assert!(up.total_uploaded >= content.len() as u64);
    let f = &sharer.shared()[0];
    assert!(f.uploaded >= content.len() as u64 && f.requests >= 1);
    assert!(sharer.security_status().bans.is_empty());
    assert!(downloader.security_status().bans.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn uploads_only_to_obfuscated_clients() {
    let dir = temp_dir("upload-plain");
    let content = Bytes::from_static(b"contenido que solo se sirve cifrado");
    let digest = hash_bytes(&content);
    // Even with obfuscation only "preferred", a plain client gets nothing.
    let sharer = start_sharer(&dir, "doc.txt", &content, ObfuscationMode::Preferred).await;

    let tcp = TcpStream::connect(("127.0.0.1", sharer.tcp_port()))
        .await
        .unwrap();
    let mut conn = Framed::new(CryptStream::plain(tcp, Vec::new()), Ed2kCodec::default());
    let me = HelloInfo::ours(
        PEER_HASH,
        ClientId(0x0101_0101),
        4662,
        "curioso",
        "0.0.0.0:0".parse().unwrap(),
        0,
    );
    conn.send(me.to_hello()).await.unwrap();
    assert_eq!(next(&mut conn).await.opcode, op::HELLO_ANSWER);
    conn.send(peer::request_filename(&digest.file))
        .await
        .unwrap();
    let reply = next(&mut conn).await;
    assert_eq!(
        reply.opcode,
        op::FILE_REQ_ANS_NO_FIL,
        "no file over plain TCP"
    );
    conn.send(peer::start_upload_req(&digest.file))
        .await
        .unwrap();
    assert_eq!(next(&mut conn).await.opcode, op::FILE_REQ_ANS_NO_FIL);
    assert!(sharer.uploads_view().active.is_empty());
    assert!(sharer.uploads_view().queue.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn kad_publishes_shared_files_when_reachable() {
    use ed2k_proto::kad::{self, KadContact, KadId, tag_id};
    use std::sync::{Arc, Mutex};

    let dir = temp_dir("kad-publish");
    let content = b"un manual que compartimos por Kad".to_vec();
    let digest = hash_bytes(&content);
    let file = KadId::from_hash(digest.file.0);
    let keyword = KadId::keyword("manual");
    std::fs::create_dir_all(dir.join("incoming")).unwrap();
    std::fs::write(dir.join("incoming/manual rustmule.pdf"), &content).unwrap();
    // The VPN forwarded a port: we are reachable without a server.
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("forwarded_port"), "45678\n").unwrap();

    let mut socks = Vec::new();
    let mut contacts = Vec::new();
    for i in 0..12u128 {
        let near = if i < 6 { keyword } else { file };
        let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        contacts.push(KadContact {
            id: KadId(near.0 ^ (i + 1)),
            ip: Ipv4Addr::LOCALHOST,
            udp_port: sock.local_addr().unwrap().port(),
            tcp_port: 4662,
            version: 8,
        });
        socks.push(sock);
    }
    let log = Arc::new(Mutex::new(KadNodeLog::default()));
    for (sock, c) in socks.into_iter().zip(contacts.clone()) {
        tokio::spawn(kad_node(
            c.id,
            sock,
            contacts.clone(),
            keyword,
            file,
            log.clone(),
        ));
    }

    let engine = Engine::start(Config {
        port_file: Some(dir.join("forwarded_port")),
        ..config(&dir)
    })
    .await
    .unwrap();
    engine
        .import_nodes_dat(&kad::write_nodes_dat(&contacts))
        .unwrap();
    engine.set_comment(digest.file, 4, "buen manual").unwrap();

    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let (source, key) = {
                let l = log.lock().unwrap();
                let source = l.published.iter().any(|(op, b)| {
                    *op == kad::op::PUBLISH_SOURCE_REQ
                        && KadId::from_wire(b[..16].try_into().unwrap()) == file
                });
                let key = l.published.iter().any(|(op, b)| {
                    *op == kad::op::PUBLISH_KEY_REQ
                        && KadId::from_wire(b[..16].try_into().unwrap()) == keyword
                });
                (source, key)
            };
            if source && key {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("the shared file is published as a source and under its keyword");

    {
        let l = log.lock().unwrap();
        assert_eq!(l.plain_datagrams, 0, "every datagram was obfuscated");
        assert!(
            !l.requests.contains(&kad::op::HELLO_REQ),
            "still never says hello"
        );
        let (_, src) = l
            .published
            .iter()
            .find(|(op, _)| *op == kad::op::PUBLISH_SOURCE_REQ)
            .unwrap();
        // Source ID: our user hash (the key a downloader obfuscates with).
        assert_eq!(
            KadId::from_wire(src[16..32].try_into().unwrap()),
            KadId::from_hash(engine.user_hash().0)
        );
        let mut p = &src[32..];
        let n = p[0];
        p = &p[1..];
        let tags: Vec<Tag> = (0..n).map(|_| Tag::decode(&mut p).unwrap()).collect();
        let get = |id| tags.iter().find(|t| t.is(id)).and_then(Tag::as_u64);
        assert_eq!(get(tag_id::SOURCE_TYPE), Some(1), "a reachable source");
        assert_eq!(get(tag_id::SOURCE_PORT), Some(45678), "the forwarded port");
        assert_eq!(get(tag_id::ENCRYPTION), Some(0x07), "encryption required");
        assert_eq!(get(ft::FILESIZE), Some(content.len() as u64));
        let (_, key) = l
            .published
            .iter()
            .find(|(op, b)| {
                *op == kad::op::PUBLISH_KEY_REQ
                    && KadId::from_wire(b[..16].try_into().unwrap()) == keyword
            })
            .unwrap();
        assert_eq!(u16::from_le_bytes([key[16], key[17]]), 1, "one file");
        assert_eq!(KadId::from_wire(key[18..34].try_into().unwrap()), file);
    }

    // Our rating and comment are published as notes…
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let found = log.lock().unwrap().published.iter().any(|(op, b)| {
                *op == kad::op::PUBLISH_NOTES_REQ
                    && KadId::from_wire(b[..16].try_into().unwrap()) == file
            });
            if found {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("our note is published in Kad");
    {
        let l = log.lock().unwrap();
        let (_, notes) = l
            .published
            .iter()
            .find(|(op, _)| *op == kad::op::PUBLISH_NOTES_REQ)
            .unwrap();
        let mut p = &notes[32..];
        let n = p[0];
        p = &p[1..];
        let tags: Vec<Tag> = (0..n).map(|_| Tag::decode(&mut p).unwrap()).collect();
        let note = kad::note_result(&kad::SearchAnswer {
            answer: KadId(1),
            tags,
        })
        .unwrap();
        assert_eq!((note.rating, note.comment.as_str()), (4, "buen manual"));
    }

    // …and other people's are found on request.
    engine
        .search_comments(digest.file, content.len() as u64)
        .unwrap();
    let c = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let c = engine.comments(digest.file);
            if !c.others.is_empty() {
                return c;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("a Kad note is found");
    assert_eq!(c.others[0].origin, crate::model::NoteOrigin::Kad);
    assert_eq!(c.others[0].rating, 5);
    assert_eq!(c.others[0].comment, "perfecto, gracias");
    assert_eq!(c.mine.as_ref().map(|m| m.rating), Some(4));
    assert_eq!(c.average, Some(5.0));

    // Sharing off: nothing more is published.
    engine
        .update_settings(crate::settings::SettingsUpdate {
            share_files: Some(false),
            ..Default::default()
        })
        .unwrap();
    assert!(engine.kad_publishing().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}
