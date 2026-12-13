//! `ReportingContext` and `AbuseReportSender`: where reports go and the draft kept
//! meanwhile. It lives as long as the game, like vanilla's.

use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use melon_services::{
    AbuseReportLimits, AbuseReportRequest, ReportEnvironment, ReportSendError, ReportServer,
    UserApi,
};

use super::log::{LogSnapshot, LogView};
use super::model::{Built, Report};

static CONTEXT: Mutex<Option<ReportingContext>> = Mutex::new(None);

/// The game's reporting context, made on first use.
pub fn context() -> ContextGuard {
    let mut guard = CONTEXT.lock().unwrap_or_else(PoisonError::into_inner);
    guard.get_or_insert_with(|| ReportingContext::new(environment(None, None)));
    ContextGuard(guard)
}

/// [`context`]'s lock.
pub struct ContextGuard(MutexGuard<'static, Option<ReportingContext>>);

impl std::ops::Deref for ContextGuard {
    type Target = ReportingContext;

    fn deref(&self) -> &ReportingContext {
        self.0
            .as_ref()
            .unwrap_or_else(|| unreachable!("made by `context`"))
    }
}

impl std::ops::DerefMut for ContextGuard {
    fn deref_mut(&mut self) -> &mut ReportingContext {
        self.0
            .as_mut()
            .unwrap_or_else(|| unreachable!("made by `context`"))
    }
}

/// `AbuseReportSender`.
pub trait ReportSender: Send + Sync {
    /// `isEnabled`.
    fn is_enabled(&self) -> bool;

    /// `reportLimits`.
    fn limits(&self) -> AbuseReportLimits {
        AbuseReportLimits::DEFAULTS
    }

    /// `send`, blocking: run it off the main thread.
    ///
    /// # Errors
    ///
    /// The service's answer, as the error screen words it.
    fn send(&self, request: &AbuseReportRequest) -> Result<(), ReportSendError>;
}

/// `AbuseReportSender.Services`: the account's Minecraft services.
struct ServicesSender {
    access_token: String,
}

impl ReportSender for ServicesSender {
    /// `MinecraftServicesUserApiService.canSendReports`.
    fn is_enabled(&self) -> bool {
        true
    }

    fn send(&self, request: &AbuseReportRequest) -> Result<(), ReportSendError> {
        let api = UserApi::new(self.access_token.as_str(), melon_net::services::discovery());
        api.report_abuse(request)
            .map_err(|error| ReportSendError::from(&error))
    }
}

/// `ConnectScreen.startConnecting` / `Minecraft.doWorldLoad`: reports from here on say
/// they come from `address` (`None`: this computer's world), from `server_name`.
pub fn connecting(address: Option<&str>, server_name: String, game_language: &str) {
    let server = address.map(|ip| ReportServer::ThirdParty { ip: ip.to_owned() });
    connecting_to(server, server_name, game_language);
}

/// [`connecting`] for any place: `RealmsConnect`'s `ReportEnvironment.realm(server)` passes a
/// [`ReportServer::Realm`].
pub fn connecting_to(server: Option<ReportServer>, server_name: String, game_language: &str) {
    let mut reporting = context();
    reporting.update_environment(environment(server, Some(game_language)));
    reporting.set_server_name(server_name);
}

/// `ReportEnvironment.create`: this client's version, the system's language, and where.
///
/// Vanilla reads the JVM's default locale; Melon takes the system's from `LC_ALL`,
/// `LC_MESSAGES` or `LANG`, else the game's language, else `en-US`.
#[must_use]
pub fn environment(server: Option<ReportServer>, game_language: Option<&str>) -> ReportEnvironment {
    let version = env!("CARGO_PKG_VERSION");
    let minecraft = version.split_once("+mc").map_or(version, |(_, mc)| mc);
    let system = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|key| std::env::var(key).ok())
        .find(|value| !value.is_empty() && value != "C" && value != "POSIX");
    let locale = system
        .as_deref()
        .or(game_language)
        .map_or_else(|| "en-US".to_owned(), language_tag);
    ReportEnvironment {
        // `checkModStatus().shouldReportAsModified()`: Melon's brand isn't `vanilla`.
        client_version: format!("{minecraft} (modded)"),
        locale,
        server,
    }
}

/// `de_DE.UTF-8` or `de_de` as the BCP 47 tag `de-DE`.
pub(crate) fn language_tag(locale: &str) -> String {
    let base = locale.split(['.', '@']).next().unwrap_or(locale);
    match base.split_once(['_', '-']) {
        Some((language, region)) => {
            format!(
                "{}-{}",
                language.to_ascii_lowercase(),
                region.to_ascii_uppercase()
            )
        }
        None => base.to_ascii_lowercase(),
    }
}

/// `ReportingContext`.
pub struct ReportingContext {
    environment: ReportEnvironment,
    /// `ServerData.name` of the server joined, for the social screen's label.
    server_name: String,
    sender: Option<Arc<dyn ReportSender>>,
    /// `draftReport`.
    draft: Option<Report>,
    /// `chatLog`.
    log: LogSnapshot,
}

impl ReportingContext {
    #[must_use]
    pub fn new(environment: ReportEnvironment) -> Self {
        Self {
            environment,
            server_name: String::new(),
            sender: None,
            draft: None,
            log: LogSnapshot::default(),
        }
    }

    /// `Minecraft.updateReportEnvironment`: a new context, draft dropped, for another place.
    pub fn update_environment(&mut self, environment: ReportEnvironment) {
        if self.environment != environment {
            self.environment = environment;
            self.draft = None;
            self.log = LogSnapshot::default();
        }
    }

    /// `chatLog`.
    #[must_use]
    pub fn log(&self) -> &LogSnapshot {
        &self.log
    }

    /// A world's chat log starts: the next [`Self::sync_log`] reads it from its start.
    pub fn attach_log(&mut self) {
        self.log.attach();
    }

    /// Takes in what the world's chat log gained (`ChatListener` logging to the context).
    pub fn sync_log(&mut self, log: &impl LogView) {
        self.log.sync(log);
    }

    /// The name the server list gave the server joined.
    pub fn set_server_name(&mut self, name: String) {
        self.server_name = name;
    }

    #[must_use]
    pub fn server_name(&self) -> &str {
        &self.server_name
    }

    /// The account's services token; `None` offline (`OfflineUserApiService` can't report).
    pub fn set_account(&mut self, access_token: Option<&str>) {
        self.sender = access_token.map(|token| {
            Arc::new(ServicesSender {
                access_token: token.to_owned(),
            }) as Arc<dyn ReportSender>
        });
    }

    /// Sends through `sender` from now on (tests).
    pub fn set_sender(&mut self, sender: Option<Arc<dyn ReportSender>>) {
        self.sender = sender;
    }

    /// `sender().isEnabled()`.
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.sender
            .as_ref()
            .is_some_and(|sender| sender.is_enabled())
    }

    /// `sender().reportLimits()`.
    #[must_use]
    pub fn limits(&self) -> AbuseReportLimits {
        self.sender
            .as_ref()
            .map_or(AbuseReportLimits::DEFAULTS, |sender| sender.limits())
    }

    /// `sender().send(...)`: the request goes out on a thread; the answer comes on the channel.
    #[must_use]
    pub fn send(&self, built: Built) -> Receiver<Result<(), ReportSendError>> {
        let (tx, rx) = channel();
        let request =
            AbuseReportRequest::new(built.id, built.report_type, built.report, &self.environment);
        let Some(sender) = self.sender.clone() else {
            let _ = tx.send(Err(ReportSendError::Generic));
            return rx;
        };
        let spawned = std::thread::Builder::new()
            .name("abuse report".into())
            .spawn(move || {
                let _ = tx.send(sender.send(&request));
            });
        if let Err(error) = spawned {
            melon_base::warn!("Abuse report thread not started: {error}");
        }
        rx
    }

    /// `setReportDraft`.
    pub fn set_draft(&mut self, draft: Option<Report>) {
        self.draft = draft;
    }

    /// `getDraftReport`, copied (`draftReportHandled` keeps it until it is discarded).
    #[must_use]
    pub fn draft(&self) -> Option<Report> {
        self.draft.clone()
    }

    /// `hasDraftReport`.
    #[must_use]
    pub fn has_draft(&self) -> bool {
        self.draft.is_some()
    }

    /// Whom the draft reports.
    #[must_use]
    pub fn draft_player(&self) -> Option<uuid::Uuid> {
        self.draft.as_ref().map(|draft| draft.reported)
    }

    /// `hasDraftReportFor`.
    #[must_use]
    pub fn has_draft_for(&self, player: uuid::Uuid) -> bool {
        self.draft
            .as_ref()
            .is_some_and(|draft| draft.is_reported_player(player))
    }
}
