use super::*;
use crate::realms::http::TransportError;
use crate::realms::testing::FakeTransport;

fn session() -> RealmsSession {
    RealmsSession::new(
        "Steve",
        Uuid::parse_str("0123456789abcdef0123456789abcdef").unwrap(),
        "access-token",
    )
}

fn client(transport: &Arc<FakeTransport>, flags: &[&str]) -> RealmsClient {
    RealmsClient::with_transport(
        session(),
        Arc::clone(transport) as Arc<dyn HttpTransport>,
        Environment::Production,
    )
    .with_feature_flags(flags.iter().map(|flag| (*flag).to_owned()))
}

#[test]
fn environments_and_urls() {
    assert_eq!(Environment::by_name("STAGING"), Some(Environment::Stage));
    assert_eq!(Environment::by_name("Local"), Some(Environment::Local));
    assert_eq!(Environment::by_name("moon"), None);
    assert_eq!(
        Environment::Production.url("worlds", None, false),
        "https://pc.realms.minecraft.net/worlds"
    );
    assert_eq!(
        Environment::Production.url("worlds/templates/NORMAL", Some("page=1&pageSize=10"), true),
        "https://java.frontendlegacy.realms.minecraft-services.net/worlds/templates/NORMAL?page=1&pageSize=10"
    );
    assert_eq!(
        Environment::Stage.frontend_v2("api/v1.0/invite/codes", Some("realmId=5")),
        "https://java.frontend.stage-c2a40e62.realms.minecraft-services.net/api/v1.0/invite/codes?realmId=5"
    );
    assert_eq!(
        Environment::Local.url("mco/available", None, false),
        "http://localhost:8080/mco/available"
    );
    assert_eq!(
        session().session_id(),
        "token:access-token:0123456789abcdef0123456789abcdef"
    );
    assert!(!format!("{:?}", session()).contains("access-token"));
}

#[test]
fn execute_sends_the_session_and_version() {
    let transport = Arc::new(FakeTransport::ok(r#"{"servers":[{"id":3}]}"#));
    let list = client(&transport, &[]).list_realms().unwrap();
    assert_eq!(list.servers.len(), 1);
    let request = &transport.requests()[0];
    assert_eq!(request.method, HttpMethod::Get);
    assert_eq!(request.url, "https://pc.realms.minecraft.net/worlds");
    assert_eq!(
        request.header("Cookie"),
        Some("sid=token:access-token:0123456789abcdef0123456789abcdef;user=Steve;version=26.4.1")
    );
    assert_eq!(request.header("Client-Ref"), Some("26.4.1"));
    assert_eq!(request.header("X-NetworkProtocolVersion"), Some("779"));
    assert_eq!(request.header("Is-Prerelease"), Some("false"));
    assert_eq!(request.header("Content-Type"), None);
    assert_eq!(request.connect_timeout, Some(Duration::from_secs(5)));
    assert_eq!(request.read_timeout, Some(Duration::from_secs(60)));
    assert!(request.follow_redirects);
}

#[test]
fn alternative_host_and_snapshot_listing() {
    let transport = Arc::new(FakeTransport::ok(r#"{"servers":[]}"#));
    let snapshot = ClientVersion {
        snapshot: true,
        ..ClientVersion::default()
    };
    client(&transport, &[ALTERNATIVE_URL_FLAG])
        .with_version(snapshot)
        .list_realms()
        .unwrap();
    assert_eq!(
        transport.requests()[0].url,
        "https://java.frontendlegacy.realms.minecraft-services.net/worlds/listUserWorldsOfType/any"
    );
    assert_eq!(
        transport.requests()[0].header("Is-Prerelease"),
        Some("true")
    );
}

#[test]
fn feature_flags_are_fetched_once() {
    let transport = Arc::new(FakeTransport::new(|request| {
        Ok(if request.url.ends_with("feature/v1") {
            HttpResponse::new(200, r#"["v2upload","realms_in_aks"]"#)
        } else {
            HttpResponse::new(200, "true")
        })
    }));
    let client = RealmsClient::with_transport(
        session(),
        Arc::clone(&transport) as Arc<dyn HttpTransport>,
        Environment::Production,
    );
    assert!(client.is_content_v2_upload_enabled());
    assert!(!client.is_content_v2_download_enabled());
    assert!(client.trial_available().unwrap());
    let requests = transport.requests();
    assert_eq!(requests.len(), 2);
    // The flags always come from the base host, with their own timeouts.
    assert_eq!(
        requests[0].url,
        "https://pc.realms.minecraft.net/feature/v1"
    );
    assert_eq!(requests[0].read_timeout, Some(Duration::from_secs(10)));
    assert_eq!(
        requests[1].url,
        "https://java.frontendlegacy.realms.minecraft-services.net/trial"
    );

    let failing = Arc::new(FakeTransport::new(|_| {
        Err(TransportError::Io("offline".into()))
    }));
    let client = RealmsClient::with_transport(
        session(),
        Arc::clone(&failing) as Arc<dyn HttpTransport>,
        Environment::Production,
    );
    assert!(client.feature_flags().is_empty());
}

#[test]
fn endpoints_build_vanilla_urls_and_bodies() {
    let transport = Arc::new(FakeTransport::ok("true"));
    let client = client(&transport, &[]);
    let profile = Uuid::parse_str("11111111-2222-3333-4444-555555555555").unwrap();
    client.uninvite(5, profile).unwrap();
    client.op(5, profile).unwrap();
    client.restore_world(5, "backup 1").unwrap();
    client
        .fetch_world_templates(2, 10, WorldType::Minigame)
        .unwrap();
    client.notifications_seen(&[profile]).unwrap();
    assert!(client.switch_slot(5, 2).unwrap());
    client.reset_world_with_template(5, "42").unwrap();
    assert!(client.reset_world_with_template(5, "x").is_err());
    client.redeem_invite_code("  ABC/1 ").unwrap();
    client.create_invite_code(5, true, None).unwrap();
    let requests = transport.requests();
    let urls: Vec<_> = requests
        .iter()
        .map(|r| (r.method, r.url.as_str()))
        .collect();
    assert_eq!(
        urls,
        [
            (
                HttpMethod::Delete,
                "https://pc.realms.minecraft.net/invites/5/invite/11111111222233334444555555555555"
            ),
            (
                HttpMethod::Post,
                "https://pc.realms.minecraft.net/ops/5/11111111222233334444555555555555"
            ),
            (
                HttpMethod::Put,
                "https://pc.realms.minecraft.net/worlds/5/backups?backupId=backup%201"
            ),
            (
                HttpMethod::Get,
                "https://pc.realms.minecraft.net/worlds/templates/MINIGAME?page=2&pageSize=10"
            ),
            (
                HttpMethod::Post,
                "https://pc.realms.minecraft.net/notifications/seen"
            ),
            (
                HttpMethod::Put,
                "https://pc.realms.minecraft.net/worlds/5/slot/2"
            ),
            (
                HttpMethod::Post,
                "https://pc.realms.minecraft.net/worlds/5/reset"
            ),
            (
                HttpMethod::Post,
                "https://java.frontend.realms.minecraft-services.net/api/v1.0/invite/codes/use/ABC%2F1"
            ),
            (
                HttpMethod::Post,
                "https://java.frontend.realms.minecraft-services.net/api/v1.0/invite/codes"
            ),
        ]
    );
    assert_eq!(requests[2].read_timeout, Some(Duration::from_secs(600)));
    assert_eq!(
        requests[2].header("Content-Type"),
        Some("application/json; charset=utf-8")
    );
    assert_eq!(
        requests[4].body_text(),
        r#"["11111111-2222-3333-4444-555555555555"]"#
    );
    assert_eq!(
        requests[6].body_text(),
        r#"{"worldTemplateId":42,"levelType":-1,"generateStructures":false,"experiments":[]}"#
    );
    assert_eq!(requests[6].read_timeout, Some(Duration::from_secs(80)));
    assert_eq!(requests[7].header("x-mojangauth"), Some("access-token"));
    assert_eq!(requests[7].header("Accept"), Some("application/json"));
    assert_eq!(requests[7].header("X-Realms-Platform"), None);
    assert_eq!(requests[8].body_text(), r#"{"realmId":5,"enabled":true}"#);
}

#[test]
fn update_slot_resolves_the_slot_name() {
    let transport = Arc::new(FakeTransport::ok(""));
    let options = RealmsWorldOptions::create_defaults_with(0, 2, "26.4", "  ");
    client(&transport, &[])
        .update_slot(9, 3, &options, &[RealmsSetting::hardcore_setting(true)])
        .unwrap();
    let body = transport.requests()[0].body_text();
    assert!(body.contains(r#""slotName":"World 3""#), "{body}");
    assert!(body.contains(r#""hardcore":true"#), "{body}");
}

#[test]
fn pending_invites_drop_blocked_owners() {
    let transport = Arc::new(FakeTransport::ok(
        r#"{"invites":[
            {"invitationId":"a","worldOwnerUuid":"11111111222233334444555555555555"},
            {"invitationId":"b","worldOwnerUuid":"11111111222233334444666666666666"}
        ]}"#,
    ));
    let blocked = Uuid::parse_str("11111111222233334444555555555555").unwrap();
    let client = client(&transport, &[]).with_block_list(Arc::new(move |id| id == blocked));
    let invites = client.pending_invites().unwrap();
    assert_eq!(invites.pending_invites.len(), 1);
    assert_eq!(invites.pending_invites[0].invitation_id, "b");
    assert_eq!(client.pending_invites_count().unwrap(), 1);
}

#[test]
fn compatibility_and_tier() {
    let transport = Arc::new(FakeTransport::new(|request| {
        Ok(HttpResponse::new(
            200,
            if request.url.ends_with("compatible") {
                "OUTDATED"
            } else {
                r#"{"renderDistance":{"min":2,"max":12,"defaultValue":10}}"#
            },
        ))
    }));
    let client = client(&transport, &[]);
    assert_eq!(
        client.client_compatible().unwrap(),
        CompatibleVersionResponse::Outdated
    );
    let error = client.get_realm_tier_configuration(1).unwrap_err();
    assert_eq!(error.error, RealmsError::configuration_error());

    let odd = Arc::new(FakeTransport::ok("MAYBE"));
    let error = self::client(&odd, &[]).client_compatible().unwrap_err();
    assert_eq!(
        error.error,
        RealmsError::unknown_compatibility_response("MAYBE")
    );
}

#[test]
fn content_v2_download() {
    let transport = Arc::new(FakeTransport::ok(
        r#"{"result":{"status":"Ready","downloadUrl":"https://blob/w.tar.gz","resourcePackHash":"abc"}}"#,
    ));
    let download = client(&transport, &[CONTENT_V2_DOWNLOAD_FLAG])
        .request_download_info(7, 2)
        .unwrap();
    assert_eq!(download.download_link, "https://blob/w.tar.gz");
    assert_eq!(download.resource_pack_url, "");
    assert_eq!(download.resource_pack_hash, "abc");
    let request = &transport.requests()[0];
    assert_eq!(request.method, HttpMethod::Post);
    assert_eq!(
        request.url,
        "https://java.frontend.realms.minecraft-services.net/api/v1.0/realms/7/slots/2/download/latest?type=Vanilla"
    );
    assert_eq!(request.header("Client-Version"), Some("26.4.1"));
    assert_eq!(request.header("X-Realms-Platform"), Some("Java"));
    assert_eq!(request.header("x-mojangauth"), Some("access-token"));
    assert!(!request.follow_redirects);

    let pending = Arc::new(FakeTransport::ok(r#"{"result":{"status":"Pending"}}"#));
    let error = client(&pending, &[CONTENT_V2_DOWNLOAD_FLAG])
        .request_download_info(7, 2)
        .unwrap_err();
    assert_eq!(error.error, RealmsError::download_failed());

    // ContentV2 needs a 2xx: a redirect is an error carrying Retry-After.
    let redirect = Arc::new(FakeTransport::new(|_| {
        Ok(HttpResponse::new(302, "").with_header("Retry-After", "7"))
    }));
    let error = client(&redirect, &[CONTENT_V2_DOWNLOAD_FLAG])
        .request_download_info(7, 2)
        .unwrap_err();
    assert_eq!(error.error, RealmsError::no_payload(302));
    assert_eq!(error.retry_after_header.as_deref(), Some("7"));

    let legacy = Arc::new(FakeTransport::ok(r#"{"downloadLink":"https://dl"}"#));
    let download = client(&legacy, &[]).request_download_info(7, 2).unwrap();
    assert_eq!(download.download_link, "https://dl");
    assert_eq!(
        legacy.requests()[0].url,
        "https://pc.realms.minecraft.net/worlds/7/slot/2/download"
    );
}

#[test]
fn upload_info_caches_the_token() {
    let transport = Arc::new(FakeTransport::ok(
        r#"{"worldClosed":true,"token":"tok-1","uploadEndpoint":"up.net"}"#,
    ));
    let client = client(&transport, &[]);
    let realm = 0x5eed_0001;
    token_cache::invalidate(realm);
    let info = client.request_upload_info(realm).unwrap().unwrap();
    assert_eq!(info.token.as_deref(), Some("tok-1"));
    client.request_upload_info(realm).unwrap();
    let requests = transport.requests();
    assert_eq!(requests[0].body_text(), "{}");
    assert_eq!(requests[1].body_text(), r#"{"token":"tok-1"}"#);
    assert_eq!(requests[1].method, HttpMethod::Put);
    token_cache::invalidate(realm);
}

#[test]
fn content_v2_upload_session_request() {
    let transport = Arc::new(FakeTransport::ok(r#"{"result":{}}"#));
    let body = client(&transport, &[])
        .create_content_v2_upload_session(3, 1, "tar.gz")
        .unwrap();
    assert_eq!(body, r#"{"result":{}}"#);
    let request = &transport.requests()[0];
    assert_eq!(
        request.url,
        "https://java.frontend.realms.minecraft-services.net/api/v1.0/realms/3/slots/1/upload"
    );
    assert_eq!(request.body_text(), r#"{"archiveFormat":"tar.gz"}"#);
}

fn response(status: u16, body: &str) -> HttpResponse {
    HttpResponse::new(status, body)
}

#[test]
fn map_response_like_execute() {
    assert_eq!(map_response(&response(200, "ok"), false), Ok("ok".into()));
    assert_eq!(map_response(&response(204, ""), true), Ok(String::new()));

    // 503 and 277: retry after the header's seconds, else 5, at most 120.
    let retry =
        map_response(&response(503, "").with_header("Retry-After", "12"), false).unwrap_err();
    assert_eq!(retry.retry_delay_seconds, Some(12));
    assert_eq!(retry.retry_after_header, None);
    assert_eq!(retry.error, RealmsError::retry(503));
    let retry = map_response(&response(277, ""), false).unwrap_err();
    assert_eq!(retry.retry_delay_seconds, Some(5));
    let retry =
        map_response(&response(503, "").with_header("Retry-After", "999"), true).unwrap_err();
    assert_eq!(retry.retry_delay_seconds, Some(5));
    assert_eq!(retry.retry_after_header.as_deref(), Some("999"));
    let retry =
        map_response(&response(503, "").with_header("Retry-After", " 3"), false).unwrap_err();
    assert_eq!(retry.retry_delay_seconds, Some(5));

    // 401: the WWW-Authenticate header.
    let auth = map_response(
        &response(401, "{}").with_header("WWW-Authenticate", "Bearer error=\"expired\""),
        false,
    )
    .unwrap_err();
    assert_eq!(
        auth.error,
        RealmsError::Authentication {
            message: Some("Bearer error=\"expired\"".into())
        }
    );
    assert_eq!(auth.error_code(), 401);

    // requireOk: anything not 2xx, even a JSON error, is a bare error with Retry-After.
    let required = map_response(
        &response(429, r#"{"errorCode":1}"#).with_header("Retry-After", "30"),
        true,
    )
    .unwrap_err();
    assert_eq!(required.error, RealmsError::no_payload(429));
    assert_eq!(required.retry_after_header.as_deref(), Some("30"));
    assert!(!required.is_retry_call());

    // Not required: HTML, JSON, raw, busy, nothing.
    let html = map_response(
        &response(502, "<html><body>Bad gateway</body></html>")
            .with_header("Content-Type", "text/html; charset=UTF-8"),
        false,
    )
    .unwrap_err();
    assert_eq!(html.error_message(), RealmsMessage::literal("Bad gateway"));
    let json = map_response(
        &response(403, r#"{"errorCode":6002,"errorMsg":"Terms"}"#),
        false,
    )
    .unwrap_err();
    assert_eq!(json.error_code(), 6002);
    assert_eq!(
        map_response(&response(429, "x"), false).unwrap_err().error,
        RealmsError::service_busy()
    );
    assert_eq!(
        map_response(&response(404, ""), false).unwrap_err().error,
        RealmsError::no_payload(404)
    );
    assert_eq!(
        map_response(&response(500, "oops"), false)
            .unwrap_err()
            .error,
        RealmsError::RawPayload {
            http_code: 500,
            payload: "oops".into()
        }
    );
}

#[test]
fn transport_failures_are_connectivity_errors() {
    let transport = Arc::new(FakeTransport::new(|_| {
        Err(TransportError::Io("Connection refused".into()))
    }));
    let error = client(&transport, &[]).trial_available().unwrap_err();
    assert_eq!(
        error.error,
        RealmsError::connectivity_error("Connection refused")
    );
    assert_eq!(error.error_code(), 500);
}

#[test]
fn live_stats_leave_out_the_local_player() {
    let transport = Arc::new(FakeTransport::ok(
        r#"{"lists":[{"serverId":1,"playerList":"[{\"playerId\":\"0123456789abcdef0123456789abcdef\"},{\"playerId\":\"11111111222233334444555555555555\"}]"}]}"#,
    ));
    let lists = client(&transport, &[]).get_live_stats().unwrap();
    assert_eq!(lists.players_for(1).len(), 1);
}
