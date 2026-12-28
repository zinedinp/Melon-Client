//! Transfers between scripted servers.

use std::net::TcpListener;
use std::thread::JoinHandle;

use melon_protocol::component::Component;
use melon_protocol::connection::Connection;
use melon_protocol::id;
use melon_protocol::packet::{self, Reader};
use pumpkin_data::packet::CURRENT_MC_VERSION;
use pumpkin_data::packet::clientbound::{config, login as login_cb};
use pumpkin_data::packet::serverbound::{config as config_sb, login as login_sb};
use pumpkin_protocol::ClientPacket as _;
use pumpkin_protocol::java::client::login::CLoginSuccess;

use super::*;
use crate::login::Cookies;
use crate::login::transfer::tests::{request_body, store_body, transfer_body};

/// A server on a local port that plays `script` for one client.
fn serve<T: Send + 'static>(
    script: impl FnOnce(&mut Connection) -> T + Send + 'static,
) -> (u16, JoinHandle<T>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let stream = listener.accept().unwrap().0;
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(20)))
            .unwrap();
        script(&mut Connection::new(stream))
    });
    (port, server)
}

fn send(conn: &mut Connection, pid: i32, body: &[u8]) {
    conn.write_packet(pid, |buf| {
        buf.extend_from_slice(body);
        Ok(())
    })
    .unwrap();
}

/// The next packet's body, which must be of id `pid`.
fn expect(conn: &mut Connection, pid: i32) -> Vec<u8> {
    let (got, body) = conn.read_packet().unwrap();
    assert_eq!(got, pid);
    body
}

/// The host, port and intent of a `ClientIntentionPacket`.
fn read_intention(conn: &mut Connection) -> (String, u16, i32) {
    let body = expect(conn, id::HANDSHAKE_INTENTION);
    let mut r = Reader::new(&body);
    assert_eq!(r.var_int().unwrap(), crate::PROTOCOL_VERSION);
    let host = r.string().unwrap();
    let port = u16::from_be_bytes(r.slice(2).unwrap().try_into().unwrap());
    (host, port, r.var_int().unwrap())
}

/// Lets the client in without encryption or compression, up to its configuration packets.
fn log_in(conn: &mut Connection) {
    let hello = expect(conn, id::SB_LOGIN_HELLO);
    let name = Reader::new(&hello).string().unwrap();
    let uuid = uuid::Uuid::new_v4();
    let mut body = Vec::new();
    CLoginSuccess::new(&uuid, &name, &[], false, uuid, 0)
        .write_packet_data(&mut body, &CURRENT_MC_VERSION)
        .unwrap();
    send(conn, id::CB_LOGIN_SUCCESS, &body);
    expect(conn, id::SB_LOGIN_ACKNOWLEDGED);
    expect(conn, id::SB_CONFIG_CUSTOM_PAYLOAD);
    expect(conn, id::SB_CONFIG_CUSTOM_PAYLOAD);
    expect(conn, id::SB_CONFIG_CLIENT_INFORMATION);
}

fn join_as_notch(target: Target) -> Result<Outcome> {
    let identity = Identity::Offline {
        username: "Notch".to_owned(),
    };
    join(target, &identity, &ClientInfo::default(), 5)
}

fn transferred(outcome: Result<Outcome>) -> Box<Transfer> {
    match outcome.expect("no error") {
        Outcome::Transferred(transfer) => transfer,
        Outcome::Joined(_) => panic!("not a transfer"),
    }
}

/// The lobby stores a cookie and sends the player on while configuring; the next server is told
/// it is a transfer, reads the properties and the cookie, and refuses.
#[test]
fn a_transfer_brings_the_cookies_and_properties_to_the_next_server() {
    let (game_port, game) = serve(|conn| {
        let intention = read_intention(conn);
        expect(conn, id::SB_LOGIN_HELLO);
        send(
            conn,
            login_cb::COOKIE_REQUEST.0,
            &request_body("lobby:token"),
        );
        let cookie = expect(conn, login_sb::COOKIE_RESPONSE.0);
        let mut reason = Vec::new();
        packet::write_string(
            &mut reason,
            r#"{"translate":"multiplayer.disconnect.transfers_disabled"}"#,
        )
        .unwrap();
        send(conn, id::CB_LOGIN_DISCONNECT, &reason);
        (intention, cookie)
    });
    let (lobby_port, lobby) = serve(move |conn| {
        let intention = read_intention(conn);
        log_in(conn);
        send(conn, config::COOKIE_REQUEST.0, &request_body("lobby:token"));
        let before = expect(conn, config_sb::COOKIE_RESPONSE.0);
        send(
            conn,
            config::STORE_COOKIE.0,
            &store_body("lobby:token", b"abc"),
        );
        let properties = [("from", "the lobby")];
        send(
            conn,
            config::TRANSFER.0,
            &transfer_body("127.0.0.1", i32::from(game_port), &properties),
        );
        let end = conn
            .read_packet()
            .expect_err("nothing comes after a transfer");
        let end = end
            .downcast_ref::<std::io::Error>()
            .map(std::io::Error::kind);
        assert_eq!(
            end,
            Some(std::io::ErrorKind::UnexpectedEof),
            "the client closes the connection"
        );
        (intention, before)
    });

    let address = format!("127.0.0.1:{lobby_port}");
    let transfer = transferred(join_as_notch(Target::Remote(Remote::Lan(address.clone()))));
    assert!(matches!(&transfer.from, Remote::Lan(from) if *from == address));
    let (intention, before) = lobby.join().unwrap();
    assert_eq!(intention, ("127.0.0.1".to_owned(), lobby_port, 2));
    let mut none = request_body("lobby:token");
    none.push(0);
    assert_eq!(before, none);

    let Err(error) = join_as_notch(Target::Transfer(transfer)) else {
        panic!("the second server refuses");
    };
    assert_eq!(
        login::disconnection_details(&error).reason,
        Component::translatable("multiplayer.disconnect.transfers_disabled", Vec::new())
    );
    let (intention, cookie) = game.join().unwrap();
    assert_eq!(
        intention,
        ("127.0.0.1?from=the+lobby".to_owned(), game_port, 3)
    );
    assert!(cookie.ends_with(&[1, 3, b'a', b'b', b'c']), "{cookie:?}");
}

/// A `TransferRequest` as an error, as a login ends with one.
fn sent_to(host: &str, port: i32) -> anyhow::Error {
    let request =
        TransferRequest::read(&transfer_body(host, port, &[]), Cookies::default()).unwrap();
    anyhow::Error::from(Transferred(Box::new(request))).context("joining")
}

#[test]
fn a_transfer_from_singleplayer_is_an_error() {
    let Err(error) = Outcome::of(Err(sent_to("localhost", 25565)), None, None) else {
        panic!("there is no server to go on from");
    };
    assert!(error.to_string().contains("singleplayer"), "{error}");
}

#[test]
fn a_transfer_to_no_address_cannot_be_resolved() {
    let from = Remote::Server("localhost".to_owned());
    let outcome = Outcome::of(Err(sent_to("localhost:25565", 25565)), None, Some(from));
    let Err(error) = join_as_notch(Target::Transfer(transferred(outcome))) else {
        panic!("a host with a port of its own is no host");
    };
    assert!(error.is::<crate::status::CannotResolve>(), "{error:#}");
}

#[test]
fn any_other_failure_stays_what_it_is() {
    let failed = Err(anyhow::anyhow!("refused").context("joining"));
    let from = Remote::Server("localhost".to_owned());
    let Err(error) = Outcome::of(failed, None, Some(from)) else {
        panic!("not a transfer");
    };
    assert_eq!(format!("{error:#}"), "joining: refused");
}
