//! The report a player fills in (`Report`, `ChatReport`, `SkinReport`, `NameReport`,
//! `ReportReason`, `Report.CannotBuildReason`).

use std::collections::BTreeSet;
use std::time::SystemTime;

use melon_services::{
    AbuseReport, AbuseReportLimits, ReportChatMessage, ReportEvidence, ReportType,
};
use uuid::Uuid;

use super::chat_context::ChatReportContextBuilder;
use super::log::LogView;
use crate::overlay::chat::log::Logged;

/// `ReportReason`, in its declaration order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReportReason {
    IWantToReportThem,
    HateSpeech,
    HarassmentOrBullying,
    SelfHarmOrSuicide,
    ImminentHarm,
    DefamationImpersonationFalseInformation,
    AlcoholTobaccoDrugs,
    ChildSexualExploitationOrAbuse,
    TerrorismOrViolentExtremism,
    NonConsensualIntimateImagery,
    SexuallyInappropriate,
}

/// Per reason: backend name, title key, description key.
type ReasonKeys = (&'static str, &'static str, &'static str);

impl ReportReason {
    /// `values()`.
    pub const ALL: [Self; 11] = [
        Self::IWantToReportThem,
        Self::HateSpeech,
        Self::HarassmentOrBullying,
        Self::SelfHarmOrSuicide,
        Self::ImminentHarm,
        Self::DefamationImpersonationFalseInformation,
        Self::AlcoholTobaccoDrugs,
        Self::ChildSexualExploitationOrAbuse,
        Self::TerrorismOrViolentExtremism,
        Self::NonConsensualIntimateImagery,
        Self::SexuallyInappropriate,
    ];

    /// The names vanilla derives its keys from. 26.3's language files have no
    /// `i_want_to_report_them` keys, so that reason shows its raw keys, as in vanilla.
    fn keys(self) -> ReasonKeys {
        match self {
            Self::IWantToReportThem => (
                "I_WANT_TO_REPORT_THEM",
                "gui.abuseReport.reason.i_want_to_report_them",
                "gui.abuseReport.reason.i_want_to_report_them.description",
            ),
            Self::HateSpeech => (
                "HATE_SPEECH",
                "gui.abuseReport.reason.hate_speech",
                "gui.abuseReport.reason.hate_speech.description",
            ),
            Self::HarassmentOrBullying => (
                "HARASSMENT_OR_BULLYING",
                "gui.abuseReport.reason.harassment_or_bullying",
                "gui.abuseReport.reason.harassment_or_bullying.description",
            ),
            Self::SelfHarmOrSuicide => (
                "SELF_HARM_OR_SUICIDE",
                "gui.abuseReport.reason.self_harm_or_suicide",
                "gui.abuseReport.reason.self_harm_or_suicide.description",
            ),
            Self::ImminentHarm => (
                "IMMINENT_HARM",
                "gui.abuseReport.reason.imminent_harm",
                "gui.abuseReport.reason.imminent_harm.description",
            ),
            Self::DefamationImpersonationFalseInformation => (
                "DEFAMATION_IMPERSONATION_FALSE_INFORMATION",
                "gui.abuseReport.reason.defamation_impersonation_false_information",
                "gui.abuseReport.reason.defamation_impersonation_false_information.description",
            ),
            Self::AlcoholTobaccoDrugs => (
                "ALCOHOL_TOBACCO_DRUGS",
                "gui.abuseReport.reason.alcohol_tobacco_drugs",
                "gui.abuseReport.reason.alcohol_tobacco_drugs.description",
            ),
            Self::ChildSexualExploitationOrAbuse => (
                "CHILD_SEXUAL_EXPLOITATION_OR_ABUSE",
                "gui.abuseReport.reason.child_sexual_exploitation_or_abuse",
                "gui.abuseReport.reason.child_sexual_exploitation_or_abuse.description",
            ),
            Self::TerrorismOrViolentExtremism => (
                "TERRORISM_OR_VIOLENT_EXTREMISM",
                "gui.abuseReport.reason.terrorism_or_violent_extremism",
                "gui.abuseReport.reason.terrorism_or_violent_extremism.description",
            ),
            Self::NonConsensualIntimateImagery => (
                "NON_CONSENSUAL_INTIMATE_IMAGERY",
                "gui.abuseReport.reason.non_consensual_intimate_imagery",
                "gui.abuseReport.reason.non_consensual_intimate_imagery.description",
            ),
            Self::SexuallyInappropriate => (
                "SEXUALLY_INAPPROPRIATE",
                "gui.abuseReport.reason.sexually_inappropriate",
                "gui.abuseReport.reason.sexually_inappropriate.description",
            ),
        }
    }

    /// `backendName`.
    #[must_use]
    pub fn backend_name(self) -> &'static str {
        self.keys().0
    }

    /// `title`'s key.
    #[must_use]
    pub fn title_key(self) -> &'static str {
        self.keys().1
    }

    /// `description`'s key.
    #[must_use]
    pub fn description_key(self) -> &'static str {
        self.keys().2
    }

    /// Not in `getIncompatibleCategories(report_type)`.
    #[must_use]
    pub fn fits(self, report_type: ReportType) -> bool {
        match report_type {
            ReportType::Chat => self != Self::SexuallyInappropriate,
            ReportType::Skin => !matches!(
                self,
                Self::ImminentHarm | Self::DefamationImpersonationFalseInformation
            ),
            ReportType::Username => true,
        }
    }
}

/// `Report.CannotBuildReason`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CannotBuild {
    NoReason,
    NoReportedMessages,
    TooManyMessages,
    CommentTooLong,
    NotAttested,
}

impl CannotBuild {
    /// `message`'s key.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::NoReason => "gui.abuseReport.send.no_reason",
            Self::NoReportedMessages => "gui.chatReport.send.no_reported_messages",
            Self::TooManyMessages => "gui.chatReport.send.too_many_messages",
            Self::CommentTooLong => "gui.abuseReport.send.comment_too_long",
            Self::NotAttested => "gui.abuseReport.send.not_attested",
        }
    }
}

/// What kind of report, with what only that kind has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReportKind {
    /// `ChatReport.reportedMessages`: chat log ids.
    Chat { messages: BTreeSet<usize> },
    /// `SkinReport`: the skin's download address (`DownloadedTexture.url`), none for a default skin.
    Skin { skin_url: Option<String> },
    /// `NameReport.reportedName`.
    Name { name: String },
}

/// `Report`: what is filled in so far.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub id: Uuid,
    pub created: SystemTime,
    pub reported: Uuid,
    pub comments: String,
    pub reason: Option<ReportReason>,
    pub attested: bool,
    pub kind: ReportKind,
}

/// `Report.Result`: a report ready to send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Built {
    pub id: Uuid,
    pub report_type: ReportType,
    pub report: AbuseReport,
}

impl Report {
    fn new(reported: Uuid, kind: ReportKind) -> Self {
        Self {
            id: Uuid::new_v4(),
            created: SystemTime::now(),
            reported,
            comments: String::new(),
            reason: None,
            attested: false,
            kind,
        }
    }

    /// `new ChatReport.Builder(reportedProfileId, limits)`.
    #[must_use]
    pub fn chat(reported: Uuid) -> Self {
        Self::new(
            reported,
            ReportKind::Chat {
                messages: BTreeSet::new(),
            },
        )
    }

    /// `new SkinReport.Builder(reportedProfileId, skin, limits)`.
    #[must_use]
    pub fn skin(reported: Uuid, skin_url: Option<String>) -> Self {
        Self::new(reported, ReportKind::Skin { skin_url })
    }

    /// `new NameReport.Builder(reportedProfileId, reportedName, limits)`.
    #[must_use]
    pub fn name(reported: Uuid, name: String) -> Self {
        Self::new(reported, ReportKind::Name { name })
    }

    /// The backend's `ReportType`.
    #[must_use]
    pub fn report_type(&self) -> ReportType {
        match self.kind {
            ReportKind::Chat { .. } => ReportType::Chat,
            ReportKind::Skin { .. } => ReportType::Skin,
            ReportKind::Name { .. } => ReportType::Username,
        }
    }

    /// `isReportedPlayer`.
    #[must_use]
    pub fn is_reported_player(&self, id: Uuid) -> bool {
        self.reported == id
    }

    /// `ChatReport.Builder.reportedMessages`; empty for other kinds.
    #[must_use]
    pub fn reported_messages(&self) -> usize {
        match &self.kind {
            ReportKind::Chat { messages } => messages.len(),
            _ => 0,
        }
    }

    /// `isReported`.
    #[must_use]
    pub fn is_reported(&self, id: usize) -> bool {
        matches!(&self.kind, ReportKind::Chat { messages } if messages.contains(&id))
    }

    /// `ChatReport.toggleReported`: no more than the limit.
    pub fn toggle_reported(&mut self, id: usize, limits: &AbuseReportLimits) {
        if let ReportKind::Chat { messages } = &mut self.kind
            && !messages.remove(&id)
            && messages.len() < limits.max_reported_message_count
        {
            messages.insert(id);
        }
    }

    /// `Builder.hasContent`: whether leaving asks first.
    #[must_use]
    pub fn has_content(&self) -> bool {
        let comments = !self.comments.is_empty();
        match &self.kind {
            ReportKind::Chat { messages } => {
                comments || !messages.is_empty() || self.reason.is_some()
            }
            ReportKind::Skin { .. } => comments || self.reason.is_some(),
            ReportKind::Name { .. } => comments,
        }
    }

    /// `Builder.checkBuildable`.
    #[must_use]
    pub fn check_buildable(&self, limits: &AbuseReportLimits) -> Option<CannotBuild> {
        if let ReportKind::Chat { messages } = &self.kind {
            if messages.is_empty() {
                return Some(CannotBuild::NoReportedMessages);
            }
            if messages.len() > limits.max_reported_message_count {
                return Some(CannotBuild::TooManyMessages);
            }
        }
        if self.reason.is_none() && !matches!(self.kind, ReportKind::Name { .. }) {
            return Some(CannotBuild::NoReason);
        }
        // Java's `String.length`: UTF-16 units.
        if self.comments.encode_utf16().count() > limits.max_opinion_comments_length {
            return Some(CannotBuild::CommentTooLong);
        }
        (!self.attested).then_some(CannotBuild::NotAttested)
    }

    /// `Builder.build`: the chat report's evidence from `log`.
    ///
    /// # Errors
    ///
    /// Why the report can't be sent yet.
    pub fn build(
        &self,
        log: &impl LogView,
        limits: &AbuseReportLimits,
    ) -> Result<Built, CannotBuild> {
        if let Some(reason) = self.check_buildable(limits) {
            return Err(reason);
        }
        let comments = self.comments.clone();
        let reason = || {
            self.reason
                .map_or_else(String::new, |r| r.backend_name().to_owned())
        };
        let report = match &self.kind {
            ReportKind::Chat { messages } => AbuseReport::chat(
                comments,
                reason(),
                evidence(log, messages, limits),
                self.reported,
                self.created,
            ),
            ReportKind::Skin { skin_url } => AbuseReport::skin(
                comments,
                reason(),
                skin_url.clone(),
                self.reported,
                self.created,
            ),
            ReportKind::Name { .. } => AbuseReport::name(comments, self.reported, self.created),
        };
        Ok(Built {
            id: self.id,
            report_type: self.report_type(),
            report,
        })
    }
}

/// `ChatReport.Builder.buildEvidence`: the reported messages and their context, oldest first.
fn evidence(
    log: &impl LogView,
    reported: &BTreeSet<usize>,
    limits: &AbuseReportLimits,
) -> ReportEvidence {
    let mut messages = Vec::new();
    let mut context = ChatReportContextBuilder::new(limits.leading_context_message_count);
    context.collect_all_context(log, reported, |id, logged| {
        if let Some(message) = report_message(logged, reported.contains(&id)) {
            messages.push(message);
        }
    });
    messages.reverse();
    ReportEvidence { messages }
}

/// `buildReportedChatMessage`.
fn report_message(logged: &Logged, reported: bool) -> Option<ReportChatMessage> {
    let Logged::Player { message, .. } = logged else {
        return None;
    };
    let millis = u64::try_from(message.body.timestamp_millis).unwrap_or(0);
    Some(ReportChatMessage {
        index: message.link.index,
        profile_id: message.link.sender,
        session_id: message.link.session,
        timestamp: SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(millis),
        salt: message.body.salt,
        last_seen: message
            .body
            .last_seen
            .iter()
            .map(|signature| signature.to_vec())
            .collect(),
        message: message.body.content.clone(),
        signature: message
            .signature
            .as_ref()
            .map(|signature| signature.to_vec()),
        message_reported: reported,
    })
}
