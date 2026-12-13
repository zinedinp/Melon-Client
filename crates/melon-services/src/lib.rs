//! Mojang's Minecraft services as authlib 10.0.77 (Minecraft 26.3) calls them: discovery,
//! the profile key pair, the services' public keys, user attributes, the block list, abuse
//! reports, friends and presence; and authlib 13.0.85's (Minecraft 26.4) signaling push channel.
//! [`realms`] ports Minecraft 26.4's Realms service layer (`com.mojang.realmsclient` without
//! its screens): the Realms API, world downloads and uploads, and the polled data fetcher.
//!
//! Every call blocks (5 s connect and read timeouts); callers run them on their own threads.
//! [`SignalingService`] runs on a thread of its own.

mod client;
mod discovery;
mod error;
mod friends;
mod json;
mod keys;
pub mod realms;
mod report;
mod signaling;
mod time;
mod user;

pub use client::{
    CONNECT_TIMEOUT, MinecraftClient, READ_TIMEOUT, ServiceResponse, parse_retry_after,
};
pub use discovery::{
    Discovery, DiscoveryResponse, Endpoint, Endpoints, PROD_DISCOVERY_URL, STAGING_DISCOVERY_URL,
    Service, Services,
};
pub use error::{AuthenticationError, ClientError, ErrorResponse, ErrorType, HttpError};
pub use friends::{
    FriendActionRequest, FriendData, FriendDto, FriendUpdate, FriendUpdateType, FriendsService,
    PresenceResponse, PresenceStatus, PresenceStatusDto, ResultCode, UpdateType,
};
pub use keys::{
    KeyPairBody, KeyPairError, KeyPairResponse, ProfileKeyPair, ServicesKeySet, fetch_key_pair,
    fetch_services_key_set,
};
pub use melon_base::util::crypto::pem::{
    PEM_RSA_PRIVATE_KEY_FOOTER, PEM_RSA_PRIVATE_KEY_HEADER, PemError, RSA_PUBLIC_KEY_FOOTER,
    RSA_PUBLIC_KEY_HEADER, pem_to_der, private_key_der, public_key_der,
};
pub use report::{
    AbuseReport, AbuseReportLimits, AbuseReportRequest, ClientInfo, RealmInfo, ReportChatMessage,
    ReportEnvironment, ReportEvidence, ReportSendError, ReportServer, ReportType, ReportedEntity,
    ThirdPartyServerInfo,
};
pub use signaling::{FriendsListener, PresenceListener, SignalingListeners, SignalingService};
pub use time::{format_instant, parse_instant};
pub use user::{
    BanDetails, BanStatus, BlockList, ChatPreferences, ChatToggleValue, FriendsPreferences,
    Privilege, Privileges, ProfanityFilterPreferences, ToggleValue, UserApi, UserAttributesRequest,
    UserAttributesResponse, UserFlags, UserProperties,
};
