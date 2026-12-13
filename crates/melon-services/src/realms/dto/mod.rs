//! `com.mojang.realmsclient.dto`: what the Realms service sends and takes.
//!
//! The ones Gson reads by reflection derive serde with vanilla's lenience (missing and `null`
//! fields take their defaults, unknown enum names their fallback, then `finalize`); the ones
//! vanilla parses by hand (`JsonUtils`) have a `parse` that, like vanilla's, logs and falls
//! back rather than failing.

mod backup;
mod content;
mod invite;
mod misc;
mod notification;
mod region;
mod server;
mod template;

pub use backup::{Backup, BackupList};
pub use content::{
    DownloadSessionResponseDto, DownloadSessionResult, UploadProcessingStatus,
    UploadProcessingStatusResponseDto, UploadSessionResponseDto, UploadSessionResult,
};
pub use invite::{
    InviteCode, InviteCodeList, InviteCodeRequestDto, PendingInvite, PendingInvitesList,
};
pub use misc::{
    JoinRegionData, Ops, RealmTierConfigurationDto, RealmTierRangeDto, RealmsJoinInformation,
    RealmsNews, RealmsServerPlayerLists, Subscription, SubscriptionType, UploadInfo, WorldDownload,
};
pub use notification::{
    BUTTON_TEXT_FALLBACK_KEY, InfoPopup, NotificationKind, RealmsNotification, RealmsText,
    UrlButton, VISIT_URL_MESSAGE_FALLBACK_KEY, VisitUrl,
};
pub use region::{
    PingResult, PreferredRegionsDto, RealmsRegion, RegionDataDto, RegionPingResult,
    RegionSelectionPreference, RegionSelectionPreferenceDto, ServiceQuality,
};
pub use server::{
    Compatibility, OutboundPlayer, PlayerInfo, RealmsConfigurationDto, RealmsDescriptionDto,
    RealmsServer, RealmsServerList, RealmsSetting, RealmsSlot, RealmsSlotUpdateDto,
    RealmsWorldOptions, RealmsWorldResetDto, State, WorldType,
};
pub use template::{WorldTemplate, WorldTemplatePaginatedList, WorldTemplateType};
