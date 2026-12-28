//! The login against scripted servers, and what it reads.

use super::*;
use pumpkin_mod::channel::Offer;

#[test]
fn spawn_info_has_no_seed_or_debug_flag() {
    use melon_protocol::reader::{write_bool, write_string};
    use melon_protocol::varint::write_var_int;
    let mut body = Vec::new();
    write_var_int(&mut body, 2).unwrap();
    write_string(&mut body, "minecraft:the_nether").unwrap();
    write_var_int(&mut body, 1).unwrap();
    write_var_int(&mut body, 0).unwrap();
    write_bool(&mut body, true).unwrap();
    write_bool(&mut body, true).unwrap();
    write_string(&mut body, "minecraft:overworld").unwrap();
    body.extend_from_slice(&0x1234_i64.to_be_bytes());
    write_var_int(&mut body, 7).unwrap();
    write_var_int(&mut body, 32).unwrap();
    let mut r = Reader::new(&body);
    let spawn = read_spawn_info(&mut r).unwrap();
    assert_eq!(r.remaining(), b"");
    assert_eq!(spawn.dimension_id, 2);
    assert_eq!(spawn.dimension_name, "minecraft:the_nether");
    assert_eq!(spawn.game_mode, GameMode::from_id(1));
    assert_eq!(spawn.previous_game_mode, None);
    assert!(spawn.is_flat);
}

#[test]
fn a_server_mod_this_client_lacks_is_named() {
    let server = Hello {
        mods: vec![ModEntry {
            id: "join_test_needed".into(),
            version: "1.2.3".parse().expect("version"),
            side: pumpkin_mod::Side::Both,
            adds_ids: false,
            client_optional: false,
        }],
        channels: Vec::new(),
        fingerprint: 0,
    };
    let (answer, checked) = answer_mods_query(&server.encode());
    assert_eq!(Hello::decode(&answer), Ok(Hello::local()));
    let error = checked.expect_err("the mod is missing").to_string();
    assert!(error.contains("join_test_needed ^1.2.3"), "{error}");
    assert!(
        answer_mods_query(&[1]).1.is_err(),
        "a broken list is an error"
    );
}

fn entry(id: &str, version: &str, client_optional: bool) -> ModEntry {
    ModEntry {
        id: id.into(),
        version: version.parse().expect("version"),
        side: pumpkin_mod::Side::Both,
        adds_ids: false,
        client_optional,
    }
}

fn offer(name: &str, version: &str, required: bool, features: &[&str]) -> Offer {
    Offer {
        name: name.into(),
        version: version.parse().expect("version"),
        required,
        features: features.iter().map(|f| (*f).to_owned()).collect(),
        owner: name.split(':').next().unwrap_or_default().into(),
    }
}

/// What the mod check knows goes out as vanilla's `minecraft:mod_list` too, and reads back
/// as the same mods.
#[test]
fn the_mod_list_reports_the_mods_of_the_check() {
    let hello = Hello {
        mods: vec![ModEntry {
            id: "bei".into(),
            version: "1.4.0".parse().expect("version"),
            side: pumpkin_mod::manifest::Side::Client,
            adds_ids: false,
            client_optional: false,
        }],
        channels: Vec::new(),
        fingerprint: 0,
    };
    let mut bytes = Vec::new();
    mod_list(&hello).write(&mut bytes).expect("written");
    let read = ModListPayload::read(&bytes).expect("a vanilla mod list");
    let ids: Vec<_> = read.entries.keys().map(ToString::to_string).collect();
    assert_eq!(ids, ["melon:bei", "melon:melon"]);
    let list = read
        .entries
        .iter()
        .map(|(id, properties)| {
            let properties = properties
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect();
            (id.to_string(), properties)
        })
        .collect();
    assert_eq!(pumpkin_mod::proto::mod_list::entries(&list), hello.mods);
    assert_eq!(
        pumpkin_mod::proto::mod_list::melon_version(&list),
        Some(env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn the_mod_check_agrees_on_channels_and_lets_optional_misfits_in() {
    let server = Hello {
        mods: vec![
            entry("machines", "1.2.0", false),
            entry("extras", "2.0.0", true),
        ],
        channels: vec![
            offer("machines:energy", "1.2.0", true, &["delta", "names"]),
            offer("extras:fx", "2.0.0", false, &[]),
        ],
        fingerprint: 0,
    };
    let ours = Hello {
        mods: vec![
            entry("machines", "1.3.1", false),
            // Optional, at a version that does not fit: joins, its channels off.
            entry("extras", "1.0.0", true),
        ],
        channels: vec![
            offer("machines:energy", "1.4.0", true, &["names"]),
            offer("extras:fx", "1.0.0", false, &[]),
        ],
        fingerprint: 0,
    };
    let channels = check_mods(&server, &ours).expect("fits");
    assert_eq!(channels.len(), 1, "{channels:?}");
    let energy = &channels[0];
    assert_eq!(energy.name, "machines:energy");
    assert_eq!(energy.owner, "machines");
    assert_eq!(energy.server_version.to_string(), "1.2.0");
    assert_eq!(energy.client_version.to_string(), "1.4.0");
    assert_eq!(energy.features, vec!["names".to_owned()]);
    // Without the required channel, the client is refused.
    let lacking = Hello {
        channels: Vec::new(),
        ..ours
    };
    let error = check_mods(&server, &lacking)
        .expect_err("a required channel is missing")
        .to_string();
    assert!(error.contains("machines:energy"), "{error}");
}

fn send(conn: &mut Connection, pid: i32, packet: &impl pumpkin_protocol::ClientPacket) {
    conn.write_packet(pid, |buf| {
        Ok(packet.write_packet_data(buf, &CURRENT_MC_VERSION)?)
    })
    .unwrap();
}

/// The login against a scripted server: Pumpkin's `SessionKeyExchange` and packet encoders,
/// in the order of vanilla's `ServerLoginPacketListenerImpl`.
#[test]
fn logs_in_through_the_key_exchange_encryption_and_compression() {
    use melon_base::util::crypto::cipher::StreamKey;
    use pumpkin::server::session_key_exchange::{SERVER_NAME, SessionKeyExchange};
    use pumpkin_protocol::codec::var_int::VarInt;
    use pumpkin_protocol::java::client::login::{CApplyOptions, CLoginSuccess, CSetCompression};

    let threshold = 64;
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let mut conn = Connection::new(listener.accept().unwrap().0);
        let (pid, body) = conn.read_packet().unwrap();
        assert_eq!(pid, id::SB_LOGIN_HELLO);
        let name = Reader::new(&body).string().unwrap();

        let exchange = SessionKeyExchange::new_server_side(PROTOCOL_VERSION, false);
        let salt = exchange.common_info.salt;
        send(
            &mut conn,
            id::CB_LOGIN_ENCRYPTION_REQUEST,
            &CEncryptionRequest::new(salt, SERVER_NAME, exchange.public_key(), &[], false),
        );
        let (pid, body) = conn.read_packet().unwrap();
        assert_eq!(pid, id::SB_LOGIN_ENCRYPTION_RESPONSE);
        let SEncryptionResponse::KeyExchange {
            client_key,
            signature,
        } = SEncryptionResponse::read(&mut body.as_slice(), &CURRENT_MC_VERSION).unwrap()
        else {
            panic!("not a key exchange");
        };
        let keys = exchange.create_session_keys(&client_key, &name).unwrap();
        keys.verify_integrity(&signature).expect("the signature");
        let stream = keys.stream_keys(&signature);

        send(
            &mut conn,
            id::CB_LOGIN_APPLY_OPTIONS,
            &CApplyOptions::new(FLAG_ENCRYPTION),
        );
        // In the clear: the client encrypts only after it.
        let applied = conn.read_packet().unwrap();
        assert_eq!(applied, (id::SB_LOGIN_OPTIONS_APPLIED, Vec::new()));
        conn.enable_inbound_encryption(&StreamKey {
            key: stream.inbound_key,
            iv: stream.inbound_iv,
        });
        conn.enable_outbound_encryption(&StreamKey {
            key: stream.outbound_key,
            iv: stream.outbound_iv,
        });

        send(
            &mut conn,
            id::CB_LOGIN_COMPRESSION,
            &CSetCompression::new(VarInt(threshold)),
        );
        let uuid = uuid::Uuid::new_v4();
        send(
            &mut conn,
            id::CB_LOGIN_SUCCESS,
            &CLoginSuccess::new(&uuid, &name, &[], false, uuid, FLAG_COMPRESSION),
        );
        // Encrypted, but not yet compressed.
        let acknowledged = conn.read_packet().unwrap();
        assert_eq!(acknowledged, (id::SB_LOGIN_ACKNOWLEDGED, Vec::new()));
        conn.enable_inbound_compression(threshold);
        conn.enable_outbound_compression(threshold);
        conn.write_packet(id::CB_CONFIG_KEEP_ALIVE, |buf| {
            buf.extend_from_slice(&[5; 200]);
            Ok(())
        })
        .unwrap();
        conn.read_packet().unwrap()
    });

    let mut conn = Connection::new(TcpStream::connect(addr).unwrap());
    let identity = Identity::Offline {
        username: "Notch".to_owned(),
    };
    login(&mut conn, &identity, Auth::Required, &Cookies::default()).expect("the login");
    let (mut reader, mut writer) = conn.into_split().unwrap();
    assert_eq!(
        reader.read_packet().unwrap(),
        (id::CB_CONFIG_KEEP_ALIVE, vec![5; 200])
    );
    writer
        .write_packet(id::SB_CONFIG_KEEP_ALIVE, |buf| {
            buf.extend_from_slice(&[6; 300]);
            Ok(())
        })
        .unwrap();
    assert_eq!(
        server.join().unwrap(),
        (id::SB_CONFIG_KEEP_ALIVE, vec![6; 300])
    );
}

/// A server that checks accounts, met with an offline profile: only a LAN world lets the
/// login go on to the key response, like vanilla's `serverData.isLan()` branch.
#[test]
fn only_a_lan_world_survives_a_failed_account_check() {
    use pumpkin::server::session_key_exchange::{SERVER_NAME, SessionKeyExchange};

    let attempt = |auth: Auth| {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let mut conn = Connection::new(listener.accept().unwrap().0);
            conn.read_packet().unwrap();
            let exchange = SessionKeyExchange::new_server_side(PROTOCOL_VERSION, true);
            send(
                &mut conn,
                id::CB_LOGIN_ENCRYPTION_REQUEST,
                &CEncryptionRequest::new(
                    exchange.common_info.salt,
                    SERVER_NAME,
                    exchange.public_key(),
                    &[],
                    true,
                ),
            );
            let answer = conn.read_packet().ok().map(|(pid, _)| pid);
            if answer.is_some() {
                send(
                    &mut conn,
                    id::CB_LOGIN_DISCONNECT,
                    &pumpkin_protocol::java::client::login::CLoginDisconnect::new(
                        "\"done\"".to_owned(),
                    ),
                );
            }
            answer
        });
        let mut conn = Connection::new(TcpStream::connect(addr).unwrap());
        let identity = Identity::Offline {
            username: "Notch".to_owned(),
        };
        let login = login(&mut conn, &identity, auth, &Cookies::default())
            .unwrap_err()
            .to_string();
        drop(conn);
        (login, server.join().unwrap())
    };

    let (error, answer) = attempt(Auth::Required);
    assert!(error.contains("signed-in account"), "{error}");
    assert_eq!(answer, None);

    let (error, answer) = attempt(Auth::Lan);
    assert!(error.contains("done"), "{error}");
    assert_eq!(answer, Some(id::SB_LOGIN_ENCRYPTION_RESPONSE));
}

/// `MELON_TEST_SERVER=host:port cargo test -- --ignored`.
#[test]
#[ignore = "needs a running server in MELON_TEST_SERVER"]
fn joins_a_real_server_and_streams_chunks() {
    let addr = std::env::var("MELON_TEST_SERVER").expect("MELON_TEST_SERVER");
    let identity = Identity::Offline {
        username: "MelonTest".to_owned(),
    };
    let mut session = join_server(&addr, &identity, &ClientInfo::default()).expect("join");
    let mut chunks = 0;
    let mut spawn = None;
    let until = std::time::Instant::now() + Duration::from_secs(60);
    while chunks < 50 && std::time::Instant::now() < until {
        for event in session.poll() {
            match event {
                WorldEvent::ChunkLoaded(_) => chunks += 1,
                WorldEvent::Teleport(t) => spawn = Some(t),
                _ => {}
            }
        }
        assert!(session.ended().is_none(), "kicked: {:?}", session.ended());
        let t = spawn.expect("the join waits for a spawn position");
        session.send_position(t.pos, t.yaw, t.pitch, true, false);
        std::thread::sleep(Duration::from_millis(50));
    }
    eprintln!("{chunks} chunks");
    assert!(chunks >= 50, "only {chunks} chunks arrived");
}
