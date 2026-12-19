//! End-to-end test against a fake eD2k server speaking the real wire format.

use std::net::Ipv4Addr;
use std::time::Duration;

use bytes::{BufMut, BytesMut};
use ed2k_proto::codec::{Ed2kCodec, RawPacket};
use ed2k_proto::opcodes::{client_server as cs, ft, server_client as sc};
use ed2k_proto::tag::{self, Tag, TagValue};
use ed2k_proto::{ClientId, FileHash};
use futures::{SinkExt, StreamExt};
use rustmule_core::model::{AddDownload, ConnectionStatus, Event, SearchRequest, SearchState};
use rustmule_core::{Config, Engine};
use tokio::net::TcpListener;
use tokio_util::codec::Framed;

const FILE_HASH: [u8; 16] = [0xAB; 16];

async fn next_opcode(conn: &mut Framed<tokio::net::TcpStream, Ed2kCodec>) -> RawPacket {
    tokio::time::timeout(Duration::from_secs(5), conn.next())
        .await
        .expect("timed out waiting for a packet")
        .expect("connection closed")
        .expect("bad packet")
}

async fn wait_for(
    events: &mut tokio::sync::broadcast::Receiver<Event>,
    pred: impl Fn(&Event) -> bool,
) {
    tokio::time::timeout(Duration::from_secs(5), async {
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

#[tokio::test]
async fn login_search_and_sources() {
    let dir = std::env::temp_dir().join(format!("rustmule-it-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = server.local_addr().unwrap().port();

    let engine = Engine::start(Config {
        tcp_port: 0,
        data_dir: dir.join("config"),
        incoming_dir: dir.join("incoming"),
        temp_dir: dir.join("temp"),
        ..Config::default()
    })
    .await
    .unwrap();
    let mut events = engine.subscribe();

    let info = engine
        .add_server("127.0.0.1", port, Some("fake".into()))
        .unwrap();
    engine.connect(Some(&info.id)).unwrap();

    let (stream, _) = server.accept().await.unwrap();
    let mut conn = Framed::new(stream, Ed2kCodec::default());

    // Login.
    let login = next_opcode(&mut conn).await;
    assert_eq!(login.opcode, cs::LOGIN_REQUEST);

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

    let mut status = BytesMut::new();
    status.put_u32_le(1000);
    status.put_u32_le(50_000);
    conn.send(RawPacket::edonkey(sc::SERVER_STATUS, status.freeze()))
        .await
        .unwrap();

    wait_for(&mut events, |e| {
        matches!(e, Event::Status(s) if matches!(s.connection, ConnectionStatus::Connected { users: 1000, .. }))
    })
    .await;
    let ConnectionStatus::Connected {
        low_id, client_id, ..
    } = engine.status().connection
    else {
        panic!("not connected");
    };
    assert!(!low_id);
    assert_eq!(client_id, id.0);
    assert_eq!(engine.server_messages()[0].text, "welcome");

    // After login the client offers files and asks for the server list.
    assert_eq!(next_opcode(&mut conn).await.opcode, cs::OFFER_FILES);
    assert_eq!(next_opcode(&mut conn).await.opcode, cs::GET_SERVER_LIST);

    // Search.
    let search_id = engine
        .search(SearchRequest {
            text: "debian".into(),
            file_type: None,
            min_size: None,
            max_size: None,
            extension: None,
        })
        .unwrap();
    let req = next_opcode(&mut conn).await;
    assert_eq!(req.opcode, cs::SEARCH_REQUEST);

    let mut res = BytesMut::new();
    res.put_u32_le(1);
    res.put_slice(&FILE_HASH);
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
                result_count: 1,
                ..
            }
        )
    })
    .await;
    let search = engine.search_info(search_id).unwrap();
    assert_eq!(search.results[0].name, "debian-13.iso");
    assert_eq!(search.results[0].sources, 42);

    // Download → GetSources → FoundSources.
    let r = &search.results[0];
    engine
        .add_download(AddDownload::File {
            hash: r.hash,
            name: r.name.clone(),
            size: r.size,
        })
        .unwrap();
    let get = next_opcode(&mut conn).await;
    assert_eq!(get.opcode, cs::GET_SOURCES);
    assert_eq!(&get.payload[..16], &FILE_HASH);

    let mut found = BytesMut::new();
    found.put_slice(&FILE_HASH);
    found.put_u8(2);
    found.put_u32_le(ClientId::from_ip(Ipv4Addr::new(9, 9, 9, 9)).0);
    found.put_u16_le(4662);
    found.put_u32_le(77);
    found.put_u16_le(4662);
    conn.send(RawPacket::edonkey(sc::FOUND_SOURCES, found.freeze()))
        .await
        .unwrap();

    wait_for(&mut events, |e| matches!(e, Event::DownloadsChanged)).await;
    // Allow the event for add_download itself to pass; poll until sources land.
    tokio::time::timeout(Duration::from_secs(5), async {
        while engine.downloads()[0].sources != 2 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("sources never arrived");
    assert!(engine.search_info(search_id).unwrap().results[0].known);
    assert_eq!(FileHash(FILE_HASH), engine.downloads()[0].hash);

    // Server drops us → engine notices.
    drop(conn);
    wait_for(
        &mut events,
        |e| matches!(e, Event::Status(s) if matches!(s.connection, ConnectionStatus::Disconnected)),
    )
    .await;

    let _ = std::fs::remove_dir_all(&dir);
}
