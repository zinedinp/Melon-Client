//! The reporting rules without a screen: the chat log copy, `ChatSelectionLogFiller`,
//! the evidence a chat report sends, what blocks sending, the draft, and sending through
//! a fake service (never Mojang's).

use std::collections::BTreeSet;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use melon_net::play::chat::secure::VerifiedChat;
use melon_net::play::chat::{BoundChatType, FilterMask};
use melon_protocol::component::Component;
use melon_protocol::signing::{Body, Link};
use melon_services::{
    AbuseReportLimits, AbuseReportRequest, ReportEnvironment, ReportSendError, ReportServer,
    ReportType,
};
use uuid::Uuid;

use super::context::{ReportSender, ReportingContext, language_tag};
use super::log::{Filled, LogFiller, LogSnapshot, LogView};
use super::model::{CannotBuild, Report, ReportKind, ReportReason};
use super::player::skin_url;
use crate::overlay::chat::log::{ChatLog, Logged, Trust};

const REPORTED: Uuid = Uuid::from_u128(0x1111);
const OTHER: Uuid = Uuid::from_u128(0x2222);
const SESSION: Uuid = Uuid::from_u128(0x3333);
const LIMITS: AbuseReportLimits = AbuseReportLimits::DEFAULTS;

/// A signed message: `sender`'s `index`th in `session`, seeing `last_seen`.
fn message(
    sender: Uuid,
    session: Uuid,
    index: i32,
    signature: u8,
    last_seen: &[u8],
) -> VerifiedChat {
    VerifiedChat {
        link: Link {
            index,
            sender,
            session,
        },
        signature: Some(Box::new([signature; 256])),
        body: Body {
            content: format!("message {signature}"),
            timestamp_millis: 1_000 + i64::from(signature),
            salt: i64::from(signature),
            last_seen: last_seen.iter().map(|&s| Box::new([s; 256])).collect(),
        },
        unsigned_content: None,
        filter: FilterMask::PassThrough,
        bound: BoundChatType {
            chat_type: 0,
            sender_name: Component::text("someone"),
            target_name: None,
        },
    }
}

fn logged(name: &str, message: VerifiedChat) -> Logged {
    Logged::Player {
        name: name.to_owned(),
        message: Box::new(message),
        trust: Trust::Secure,
    }
}

/// The reporting context's copy of `entries`.
fn log_of(entries: Vec<Logged>) -> LogSnapshot {
    let mut chat = ChatLog::default();
    for entry in entries {
        chat.push(entry);
    }
    let mut log = LogSnapshot::default();
    log.sync(&chat);
    log
}

fn system(text: &str) -> Logged {
    Logged::System {
        message: Component::text(text),
        time_millis: 0,
    }
}

#[test]
fn the_context_log_follows_each_world_log_in_turn() {
    let mut world = ChatLog::default();
    world.push(system("a"));
    world.push(system("b"));
    let mut log = LogSnapshot::default();
    log.sync(&world);
    world.push(system("c"));
    log.sync(&world);
    log.sync(&world);
    assert_eq!((log.start(), log.next_id()), (0, 3));
    // A new connection: its log starts at 0 again, the context's goes on.
    let mut next = ChatLog::default();
    next.push(system("d"));
    log.attach();
    log.sync(&next);
    assert_eq!(log.next_id(), 4);
    assert!(matches!(log.lookup(3), Some(Logged::System { message, .. })
        if message.plain_text() == "d"));
    assert!(log.lookup(4).is_none());
}

#[test]
fn the_filler_folds_what_cant_be_reported_and_marks_a_new_chain() {
    let log = log_of(vec![
        logged("Reported", message(REPORTED, SESSION, 0, 1, &[])),
        logged("Other", message(OTHER, SESSION, 0, 2, &[])),
        logged("Other", message(OTHER, SESSION, 1, 3, &[])),
        logged("Reported", message(REPORTED, SESSION, 1, 4, &[])),
        // The same message logged twice is shown once (the newer of the two).
        logged("Reported", message(REPORTED, SESSION, 1, 4, &[])),
        // A new session: the chain starts anew.
        logged("Reported", message(REPORTED, Uuid::from_u128(9), 0, 5, &[])),
    ]);
    let mut filler = LogFiller::new(&log, REPORTED, LIMITS.leading_context_message_count);
    let mut out = Vec::new();
    filler.fill_next_page(&log, 10, &mut out);
    assert_eq!(
        out,
        vec![
            Filled::Message(5),
            Filled::Joined("Reported".to_owned()),
            Filled::Message(4),
            Filled::Folded(2),
            Filled::Message(0),
        ]
    );
}

#[test]
fn the_filler_hands_out_a_page_at_a_time() {
    let log = log_of(
        (0..5u8)
            .map(|i| logged("Reported", message(REPORTED, SESSION, i32::from(i), i, &[])))
            .collect(),
    );
    let mut filler = LogFiller::new(&log, REPORTED, LIMITS.leading_context_message_count);
    let mut out = Vec::new();
    filler.fill_next_page(&log, 2, &mut out);
    assert_eq!(out, vec![Filled::Message(4), Filled::Message(3)]);
    out.clear();
    filler.fill_next_page(&log, 10, &mut out);
    assert_eq!(
        out,
        vec![Filled::Message(2), Filled::Message(1), Filled::Message(0)]
    );
}

#[test]
fn context_messages_are_kept_and_not_folded() {
    // The reported message saw the other player's first message: it is context.
    let log = log_of(vec![
        logged("Other", message(OTHER, SESSION, 0, 2, &[])),
        logged("Other", message(OTHER, SESSION, 1, 3, &[])),
        logged("Reported", message(REPORTED, SESSION, 0, 4, &[2])),
    ]);
    let mut filler = LogFiller::new(&log, REPORTED, LIMITS.leading_context_message_count);
    let mut out = Vec::new();
    filler.fill_next_page(&log, 10, &mut out);
    assert_eq!(
        out,
        vec![Filled::Message(2), Filled::Folded(1), Filled::Message(0)]
    );
}

fn chat_report(messages: &[usize]) -> Report {
    let mut report = Report::chat(REPORTED);
    for &id in messages {
        report.toggle_reported(id, &LIMITS);
    }
    report.reason = Some(ReportReason::HateSpeech);
    report.attested = true;
    report
}

#[test]
fn a_chat_report_sends_its_messages_with_their_context_oldest_first() {
    let log = log_of(vec![
        logged("Reported", message(REPORTED, SESSION, 0, 1, &[])),
        logged("Other", message(OTHER, SESSION, 0, 2, &[])),
        logged("Other", message(OTHER, SESSION, 1, 3, &[])),
        logged("Reported", message(REPORTED, SESSION, 1, 4, &[2])),
        system("not evidence"),
    ]);
    let report = chat_report(&[3]);
    let built = report.build(&log, &LIMITS).expect("buildable");
    assert_eq!(built.report_type, ReportType::Chat);
    assert_eq!(built.id, report.id);
    let abuse = &built.report;
    assert_eq!(abuse.reason.as_deref(), Some("HATE_SPEECH"));
    assert_eq!(abuse.reported_entity.profile_id, REPORTED);
    let evidence = abuse.evidence.as_ref().expect("a chat report has evidence");
    // The chain's earlier message and the message seen, then the reported one.
    let summary: Vec<(Uuid, i32, bool)> = evidence
        .messages
        .iter()
        .map(|m| (m.profile_id, m.index, m.message_reported))
        .collect();
    assert_eq!(
        summary,
        vec![(REPORTED, 0, false), (OTHER, 0, false), (REPORTED, 1, true)]
    );
    let reported = &evidence.messages[2];
    assert_eq!(reported.session_id, SESSION);
    assert_eq!(reported.message, "message 4");
    assert_eq!(reported.salt, 4);
    assert_eq!(reported.signature.as_deref(), Some(&[4u8; 256][..]));
    assert_eq!(reported.last_seen, vec![vec![2u8; 256]]);
    assert_eq!(
        reported.timestamp,
        std::time::UNIX_EPOCH + std::time::Duration::from_millis(1_004)
    );
}

#[test]
fn leading_context_stops_at_the_limit() {
    let mut entries: Vec<Logged> = (0..12u8)
        .map(|i| {
            logged(
                "Reported",
                message(REPORTED, SESSION, i32::from(i), i + 1, &[]),
            )
        })
        .collect();
    entries.push(logged("Reported", message(REPORTED, SESSION, 12, 100, &[])));
    let log = log_of(entries);
    let built = chat_report(&[12]).build(&log, &LIMITS).expect("buildable");
    let evidence = built.report.evidence.expect("evidence");
    // The reported message and nine before it.
    assert_eq!(evidence.messages.len(), 10);
    assert_eq!(evidence.messages[0].index, 3);
}

#[test]
fn sending_is_held_back_for_vanillas_reasons_in_its_order() {
    let mut report = Report::chat(REPORTED);
    assert_eq!(
        report.check_buildable(&LIMITS),
        Some(CannotBuild::NoReportedMessages)
    );
    for id in 0..6 {
        report.toggle_reported(id, &LIMITS);
    }
    assert_eq!(
        report.reported_messages(),
        LIMITS.max_reported_message_count
    );
    assert!(report.is_reported(3) && !report.is_reported(4));
    report.toggle_reported(3, &LIMITS);
    assert!(!report.is_reported(3));
    assert_eq!(report.check_buildable(&LIMITS), Some(CannotBuild::NoReason));
    report.reason = Some(ReportReason::HarassmentOrBullying);
    // Java counts UTF-16 units: 500 emoji are 1000.
    report.comments = "\u{1F600}".repeat(500);
    assert_eq!(
        report.check_buildable(&LIMITS),
        Some(CannotBuild::NotAttested)
    );
    report.comments.push('x');
    assert_eq!(
        report.check_buildable(&LIMITS),
        Some(CannotBuild::CommentTooLong)
    );
    report.comments.clear();
    report.attested = true;
    assert_eq!(report.check_buildable(&LIMITS), None);

    let mut name = Report::name(REPORTED, "Name".to_owned());
    assert_eq!(
        name.check_buildable(&LIMITS),
        Some(CannotBuild::NotAttested)
    );
    name.attested = true;
    let built = name
        .build(&log_of(Vec::new()), &LIMITS)
        .expect("no reason needed");
    assert_eq!(built.report_type, ReportType::Username);
    assert_eq!(built.report.reason, None);

    let mut skin = Report::skin(REPORTED, Some("http://textures/skin".to_owned()));
    skin.attested = true;
    assert_eq!(skin.check_buildable(&LIMITS), Some(CannotBuild::NoReason));
    skin.reason = Some(ReportReason::HateSpeech);
    let built = skin.build(&log_of(Vec::new()), &LIMITS).expect("buildable");
    assert_eq!(
        built.report.skin_url.as_deref(),
        Some("http://textures/skin")
    );
}

#[test]
fn leaving_asks_first_only_with_something_filled_in() {
    let mut chat = Report::chat(REPORTED);
    assert!(!chat.has_content());
    chat.attested = true;
    assert!(!chat.has_content(), "ticking the box alone loses nothing");
    chat.toggle_reported(0, &LIMITS);
    assert!(chat.has_content());

    let mut name = Report::name(REPORTED, "Name".to_owned());
    name.reason = Some(ReportReason::HateSpeech);
    assert!(!name.has_content(), "a name report has no reason");
    name.comments.push('x');
    assert!(name.has_content());

    let mut skin = Report::skin(REPORTED, None);
    skin.reason = Some(ReportReason::HateSpeech);
    assert!(skin.has_content());
}

#[test]
fn each_report_type_lists_its_reasons() {
    let listed = |kind: ReportType| {
        ReportReason::ALL
            .into_iter()
            .filter(|reason| reason.fits(kind))
            .collect::<Vec<_>>()
    };
    let chat = listed(ReportType::Chat);
    assert_eq!(chat.len(), 10);
    assert!(!chat.contains(&ReportReason::SexuallyInappropriate));
    let skin = listed(ReportType::Skin);
    assert_eq!(skin.len(), 9);
    assert!(!skin.contains(&ReportReason::ImminentHarm));
    assert!(!skin.contains(&ReportReason::DefamationImpersonationFalseInformation));
    assert_eq!(listed(ReportType::Username).len(), 11);
    assert_eq!(chat[0], ReportReason::IWantToReportThem);
    assert_eq!(
        ReportReason::DefamationImpersonationFalseInformation.title_key(),
        "gui.abuseReport.reason.defamation_impersonation_false_information"
    );
}

fn environment(server: Option<&str>) -> ReportEnvironment {
    ReportEnvironment {
        client_version: "26.3 (modded)".to_owned(),
        locale: "en-US".to_owned(),
        server: server.map(|ip| ReportServer::ThirdParty { ip: ip.to_owned() }),
    }
}

#[test]
fn the_draft_stays_for_the_same_place_only() {
    let mut context = ReportingContext::new(environment(Some("a.example")));
    assert!(!context.has_draft());
    context.set_draft(Some(Report::name(REPORTED, "Name".to_owned())));
    assert!(context.has_draft_for(REPORTED) && !context.has_draft_for(OTHER));
    assert_eq!(context.draft_player(), Some(REPORTED));
    context.update_environment(environment(Some("a.example")));
    assert!(context.has_draft(), "the same server keeps it");
    context.update_environment(environment(Some("b.example")));
    assert!(!context.has_draft(), "another server drops it");

    context.set_draft(Some(Report::chat(REPORTED)));
    let draft = context.draft().expect("the draft");
    assert!(matches!(draft.kind, ReportKind::Chat { .. }));
    assert!(context.has_draft(), "only discarding the draft clears it");
}

#[test]
fn another_place_starts_a_new_chat_log() {
    let mut context = ReportingContext::new(environment(None));
    let mut chat = ChatLog::default();
    chat.push(system("hello"));
    context.sync_log(&chat);
    assert_eq!(context.log().next_id(), 1);
    context.update_environment(environment(None));
    assert_eq!(context.log().next_id(), 1);
    context.update_environment(environment(Some("a.example")));
    assert_eq!(context.log().next_id(), 0);
}

/// A reporting service that answers `answer` and keeps what it was sent.
struct FakeSender {
    answer: Result<(), ReportSendError>,
    sent: Mutex<Sender<AbuseReportRequest>>,
}

impl ReportSender for FakeSender {
    fn is_enabled(&self) -> bool {
        true
    }

    fn send(&self, request: &AbuseReportRequest) -> Result<(), ReportSendError> {
        let _ = self
            .sent
            .lock()
            .expect("not poisoned")
            .send(request.clone());
        self.answer.clone()
    }
}

#[test]
fn a_report_goes_to_the_sender_with_where_it_came_from() {
    let (tx, sent) = std::sync::mpsc::channel();
    let mut context = ReportingContext::new(environment(Some("play.example:25565")));
    assert!(!context.enabled(), "no account: no reports");
    context.set_sender(Some(Arc::new(FakeSender {
        answer: Ok(()),
        sent: Mutex::new(tx),
    })));
    assert!(context.enabled());
    let mut name = Report::name(REPORTED, "Name".to_owned());
    name.attested = true;
    name.comments = "why".to_owned();
    let built = name.build(&log_of(Vec::new()), &LIMITS).expect("buildable");
    let answer = context.send(built);
    assert_eq!(answer.recv().expect("an answer"), Ok(()));
    let request = sent.recv().expect("the request");
    assert_eq!(request.id, name.id);
    assert_eq!(request.report_type, "USERNAME");
    assert_eq!(request.client_info.client_version, "26.3 (modded)");
    assert_eq!(
        request
            .third_party_server_info
            .map(|info| info.address)
            .as_deref(),
        Some("play.example:25565")
    );
    assert_eq!(request.report.opinion_comments, "why");
}

#[test]
fn a_failed_send_brings_the_services_answer() {
    let (tx, _sent) = std::sync::mpsc::channel();
    let mut context = ReportingContext::new(environment(None));
    context.set_sender(Some(Arc::new(FakeSender {
        answer: Err(ReportSendError::ErrorMessage("too many".to_owned())),
        sent: Mutex::new(tx),
    })));
    let mut name = Report::name(REPORTED, "Name".to_owned());
    name.attested = true;
    let built = name.build(&log_of(Vec::new()), &LIMITS).expect("buildable");
    let answer = context.send(built).recv().expect("an answer");
    assert_eq!(
        answer,
        Err(ReportSendError::ErrorMessage("too many".to_owned()))
    );

    // No sender at all: the generic error, nothing sent anywhere.
    let mut offline = ReportingContext::new(environment(None));
    offline.set_sender(None);
    let mut name = Report::name(REPORTED, "Name".to_owned());
    name.attested = true;
    let built = name.build(&log_of(Vec::new()), &LIMITS).expect("buildable");
    assert_eq!(
        offline.send(built).recv().expect("an answer"),
        Err(ReportSendError::Generic)
    );
}

#[test]
fn locales_become_language_tags() {
    assert_eq!(language_tag("de_DE.UTF-8"), "de-DE");
    assert_eq!(language_tag("en_us"), "en-US");
    assert_eq!(language_tag("fr"), "fr");
}

#[test]
fn a_skin_report_names_the_skins_address() {
    let json = r#"{"textures":{"SKIN":{"url":"http://textures.minecraft.net/texture/abc"}}}"#;
    let textures = melon_base::util::base64::encode(json.as_bytes());
    assert_eq!(
        skin_url(&textures).as_deref(),
        Some("http://textures.minecraft.net/texture/abc")
    );
    let default_skin = melon_base::util::base64::encode(br#"{"textures":{}}"#);
    assert_eq!(skin_url(&default_skin), None);
}

#[test]
fn reported_messages_stay_sorted_and_unique() {
    let report = chat_report(&[7, 2, 7, 5]);
    let ReportKind::Chat { messages } = &report.kind else {
        unreachable!("a chat report");
    };
    assert_eq!(messages, &BTreeSet::from([2, 5]));
}

/// 26.4 `isUnreportableLater`: a chat report is always lost on leaving, another one
/// only when whom it reports is no friend.
#[test]
fn a_chat_draft_is_never_reportable_later() {
    use super::draft::unreportable_later;
    assert!(unreportable_later(&Report::chat(REPORTED)));
    assert!(
        unreportable_later(&Report::name(REPORTED, "Name".to_owned())),
        "no friend: lost too"
    );
}
