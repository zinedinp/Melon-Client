//! What the session makes of single packets.

use super::*;

#[test]
fn post_effects_are_identifiers_with_minecraft_as_default() {
    let mut body = Vec::new();
    varint::write_var_int(&mut body, 2).unwrap();
    packet::write_string(&mut body, "creeper").unwrap();
    packet::write_string(&mut body, "lumiere:fx/portal").unwrap();
    assert_eq!(
        read_post_effects(&body).unwrap(),
        ["minecraft:creeper", "lumiere:fx/portal"]
    );
    let mut bad = Vec::new();
    varint::write_var_int(&mut bad, 1).unwrap();
    packet::write_string(&mut bad, "Not Valid").unwrap();
    assert!(read_post_effects(&bad).is_err());
}

#[test]
fn a_read_that_waited_too_long_is_a_timeout() {
    let wait = std::io::Error::from(std::io::ErrorKind::WouldBlock);
    let e = timed_out(anyhow::Error::new(wait).context("packet length"));
    assert_eq!(e.to_string(), TIMEOUT_REASON);
    let other = timed_out(anyhow::anyhow!("implausible packet length 9"));
    assert_ne!(other.to_string(), TIMEOUT_REASON);
}

#[test]
fn a_ping_is_answered_with_the_same_number() {
    let mut listener = PlayListener::default();
    let (reply, play) = listener
        .handle(id::CB_PLAY_PING, &7_i32.to_be_bytes())
        .unwrap();
    let reply = reply.expect("a pong");
    assert_eq!(reply.id, id::SB_PLAY_PONG);
    assert_eq!(reply.body, 7_i32.to_be_bytes());
    assert!(matches!(play, Play::Nothing));
}

#[test]
fn a_play_transfer_takes_the_cookies_along() {
    use crate::login::transfer::tests::{request_body, store_body, transfer_body};
    let mut listener = PlayListener::default();
    let stored = store_body("lobby:token", b"secret");
    let (reply, play) = listener.handle(cb::STORE_COOKIE.0, &stored).unwrap();
    assert!(reply.is_none());
    assert!(matches!(play, Play::Nothing));
    let asked = request_body("lobby:token");
    let (reply, _) = listener.handle(cb::COOKIE_REQUEST.0, &asked).unwrap();
    let reply = reply.expect("a cookie response");
    assert_eq!(
        reply.id,
        pumpkin_data::packet::serverbound::play::COOKIE_RESPONSE.0
    );
    assert!(reply.body.ends_with(b"secret"));

    let body = transfer_body("play.example.org", 25570, &[]);
    let Err(error) = listener.handle(cb::TRANSFER.0, &body) else {
        panic!("a transfer ends the connection");
    };
    let login::Transferred(request) = error.downcast().expect("a transfer");
    assert_eq!(
        (request.host.as_str(), request.port),
        ("play.example.org", 25570)
    );
    assert_eq!(request.cookies.response(&asked).unwrap(), reply.body);
}

#[test]
fn a_payload_on_an_agreed_mod_channel_is_a_mod_packet() {
    use crate::play::mod_channels::tests::{echo, pong};
    let echo = echo();
    let data = pumpkin_mod::channel::encode(
        &echo.spec,
        &pong("hello"),
        echo.features,
        pumpkin_mod::channel::Sender::Server,
    )
    .unwrap();
    let mut listener = PlayListener::default();
    let payload = |channel: &str| {
        let mut body = Vec::new();
        packet::write_string(&mut body, channel).unwrap();
        body.extend_from_slice(&data);
        body
    };
    // Not agreed on: nothing.
    let (_, play) = listener
        .handle(cb::CUSTOM_PAYLOAD.0, &payload("net_test:echo"))
        .unwrap();
    assert!(matches!(play, Play::Nothing));
    listener.set_mod_channels(Arc::from([echo]));
    let (reply, play) = listener
        .handle(cb::CUSTOM_PAYLOAD.0, &payload("net_test:echo"))
        .unwrap();
    assert!(reply.is_none());
    let Play::Event(WorldEvent::ModPacket { channel, packet }) = play else {
        panic!("not a mod packet");
    };
    assert_eq!(channel, "net_test:echo");
    assert_eq!(packet, pong("hello"));
    // A payload that does not read is dropped, the connection stays.
    let mut broken = Vec::new();
    packet::write_string(&mut broken, "net_test:echo").unwrap();
    broken.push(0xFF);
    let (_, play) = listener.handle(cb::CUSTOM_PAYLOAD.0, &broken).unwrap();
    assert!(matches!(play, Play::Nothing));
}

#[test]
fn a_play_ping_waits_for_the_game_loop() {
    let mut listener = PlayListener {
        ack_teleports: false,
        ..PlayListener::default()
    };
    let (reply, play) = listener
        .handle(id::CB_PLAY_PING, &7_i32.to_be_bytes())
        .unwrap();
    assert!(reply.is_none());
    assert!(matches!(play, Play::Event(WorldEvent::Ping(7))));
}

#[test]
fn a_play_teleport_is_confirmed_after_it_is_applied() {
    let mut listener = PlayListener {
        ack_teleports: false,
        ..PlayListener::default()
    };
    let mut body = Vec::new();
    varint::write_var_int(&mut body, 3).unwrap();
    for v in [8.5_f64, 64.0, -12.25] {
        body.extend_from_slice(&v.to_be_bytes());
    }
    for v in [0.0_f64, 0.0, 0.0] {
        body.extend_from_slice(&v.to_be_bytes());
    }
    body.extend_from_slice(&0.0_f32.to_be_bytes());
    body.extend_from_slice(&0.0_f32.to_be_bytes());
    body.extend_from_slice(&0_i32.to_be_bytes());
    let (reply, play) = listener.handle(id::CB_PLAY_PLAYER_POSITION, &body).unwrap();
    assert!(reply.is_none());
    let Play::Event(WorldEvent::Teleport(teleport)) = play else {
        panic!("queued teleport");
    };
    assert_eq!(teleport.id, 3);
    assert!(!teleport.acked);
}

#[test]
fn accept_teleportation_echoes_the_id_and_resolved_feet() {
    let reply = confirm_teleport(3, (10.0, 64.0, -3.5), 90.0, 15.0).unwrap();
    assert_eq!(reply.id, id::SB_PLAY_CONFIRM_TELEPORT);
    let mut r = Reader::new(&reply.body);
    assert_eq!(r.var_int().unwrap(), 3);
    assert_eq!(r.vec3_f64().unwrap(), [10.0, 64.0, -3.5]);
    assert_eq!(r.f32_be().unwrap(), 90.0);
    assert_eq!(r.f32_be().unwrap(), 15.0);
    assert_eq!(*r.remaining(), [] as [u8; 0]);
}

#[test]
fn player_position_starts_with_the_teleport_id() {
    let mut body = Vec::new();
    varint::write_var_int(&mut body, 3).unwrap();
    for v in [8.5_f64, 64.0, -12.25] {
        body.extend_from_slice(&v.to_be_bytes());
    }
    for v in [0.0_f64, 0.0, 0.0] {
        body.extend_from_slice(&v.to_be_bytes());
    }
    body.extend_from_slice(&0.0_f32.to_be_bytes());
    body.extend_from_slice(&0.0_f32.to_be_bytes());
    body.extend_from_slice(&0_i32.to_be_bytes());
    let teleport = read_player_position(&mut Reader::new(&body)).unwrap();
    assert_eq!(teleport.id, 3);
    assert_eq!(teleport.pos, (8.5, 64.0, -12.25));
    assert!(!teleport.acked);
}
