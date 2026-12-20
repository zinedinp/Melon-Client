//! Chat on the wire (vanilla `ClientPacketListener`'s chat handlers).

mod arguments;
pub mod command_suggestions;
pub mod commands;
pub mod secure;

use anyhow::{Result, bail};
use pumpkin_protocol::ser::NetworkReadSliceExt;
use pumpkin_util::version::JavaMinecraftVersion;
use serde::Deserialize;
use std::io::Write;

use melon_protocol::component::{self, Component, Style};
use melon_protocol::packet::{self, Reader};
use melon_protocol::signing::{LastSeenUpdate, MessageSignature, PackedSignature, PublicKeyData};
use melon_protocol::varint::write_var_int;
use miraculix::cast::Cast;

pub mod id {
    use pumpkin_data::packet::{clientbound::play as cb, serverbound::play as sb};

    pub(crate) const CB_COMMAND_SUGGESTIONS: i32 = cb::COMMAND_SUGGESTIONS.0;
    pub(crate) const CB_CUSTOM_CHAT_COMPLETIONS: i32 = cb::CUSTOM_CHAT_COMPLETIONS.0;
    pub(crate) const CB_DELETE_CHAT: i32 = cb::DELETE_CHAT.0;
    pub(crate) const CB_DISGUISED_CHAT: i32 = cb::DISGUISED_CHAT.0;
    pub(crate) const CB_PLAYER_CHAT: i32 = cb::PLAYER_CHAT.0;
    pub(crate) const CB_SET_ACTION_BAR_TEXT: i32 = cb::SET_ACTION_BAR_TEXT.0;
    pub(crate) const CB_SYSTEM_CHAT: i32 = cb::SYSTEM_CHAT.0;
    pub(crate) const CB_CLEAR_TITLES: i32 = cb::CLEAR_TITLES.0;
    pub(crate) const CB_SET_SUBTITLE_TEXT: i32 = cb::SET_SUBTITLE_TEXT.0;
    pub(crate) const CB_SET_TITLE_TEXT: i32 = cb::SET_TITLE_TEXT.0;
    pub(crate) const CB_SET_TITLES_ANIMATION: i32 = cb::SET_TITLES_ANIMATION.0;

    pub(crate) const SB_CHAT: i32 = sb::CHAT.0;
    pub(crate) const SB_CHAT_ACK: i32 = sb::CHAT_ACK.0;
    pub(crate) const SB_CHAT_COMMAND: i32 = sb::CHAT_COMMAND.0;
    pub(crate) const SB_CHAT_COMMAND_SIGNED: i32 = sb::CHAT_COMMAND_SIGNED.0;
    pub(crate) const SB_CHAT_SESSION_UPDATE: i32 = sb::CHAT_SESSION_UPDATE.0;
    pub(crate) const SB_COMMAND_SUGGESTION: i32 = sb::COMMAND_SUGGESTION.0;
}

/// The protocol version the components are read in.
const VERSION: JavaMinecraftVersion = pumpkin_data::packet::CURRENT_MC_VERSION;

/// `ChatType.chat()`: how a player message of this type is laid out, e.g.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ChatDecoration {
    pub translation_key: String,
    #[serde(default)]
    pub parameters: Vec<String>,
    #[serde(default, deserialize_with = "style_of")]
    pub style: Option<Style>,
}

/// A chat type's `style` compound.
fn style_of<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Style>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.map(|v| component::decode::style_of(&v)))
}

/// The `minecraft:chat_type` registry, by network id.
#[derive(Clone, Debug, Default)]
pub struct ChatTypes(Vec<ChatDecoration>);

impl ChatTypes {
    /// Vanilla's built-in types, for servers that leave the data out.
    fn vanilla(name: &str) -> ChatDecoration {
        let (key, params): (&str, &[&str]) = match name.trim_start_matches("minecraft:") {
            "emote_command" => ("chat.type.emote", &["sender", "content"]),
            "msg_command_incoming" => ("commands.message.display.incoming", &["sender", "content"]),
            "msg_command_outgoing" => ("commands.message.display.outgoing", &["target", "content"]),
            "say_command" => ("chat.type.announcement", &["sender", "content"]),
            "team_msg_command_incoming" => {
                ("chat.type.team.text", &["target", "sender", "content"])
            }
            "team_msg_command_outgoing" => {
                ("chat.type.team.sent", &["target", "sender", "content"])
            }
            _ => ("chat.type.text", &["sender", "content"]),
        };
        ChatDecoration {
            translation_key: key.to_owned(),
            parameters: params.iter().map(|p| (*p).to_owned()).collect(),
            style: None,
        }
    }

    /// `ClientboundRegistryDataPacket`, if it is the chat type registry.
    pub(crate) fn from_registry_packet(body: &[u8]) -> Result<Option<Self>> {
        let mut r = Reader::new(body);
        if r.string()? != "minecraft:chat_type" {
            return Ok(None);
        }
        let count = r.list_count()?;
        let mut types = Vec::with_capacity(count.min(256));
        for _ in 0..count {
            let name = r.string()?;
            let decoration = if r.bool()? {
                let tag = r
                    .remaining()
                    .get_nbt(&VERSION)
                    .map_err(|e| anyhow::anyhow!("chat type NBT: {e}"))?;
                tag.and_then(|tag| {
                    let json = pumpkin_protocol::ser::nbt_tag_to_json(&tag);
                    serde_json::from_value::<ChatDecoration>(json.get("chat")?.clone()).ok()
                })
                .unwrap_or_else(|| Self::vanilla(&name))
            } else {
                Self::vanilla(&name)
            };
            types.push(decoration);
        }
        Ok(Some(Self(types)))
    }

    /// A `ChatType.Bound`'s type.
    pub fn get(&self, holder_id: i32) -> std::borrow::Cow<'_, ChatDecoration> {
        usize::try_from(holder_id - 1)
            .ok()
            .and_then(|i| self.0.get(i))
            .map_or_else(
                || std::borrow::Cow::Owned(Self::vanilla("chat")),
                std::borrow::Cow::Borrowed,
            )
    }
}

/// `ChatType.Bound`: the type and the names it fills in.
#[derive(Clone, Debug)]
pub struct BoundChatType {
    pub chat_type: i32,
    pub sender_name: Component,
    pub target_name: Option<Component>,
}

/// A chat packet from the server, decoded.
#[derive(Clone, Debug)]
pub enum ChatEvent {
    /// `ClientboundSystemChatPacket`: `overlay` puts it above the hotbar.
    System { content: Component, overlay: bool },
    /// `ClientboundPlayerChatPacket`: a player's message, not yet checked.
    Player(Box<PlayerChat>),
    /// `ClientboundDisguisedChatPacket`.
    Disguised {
        message: Component,
        bound: BoundChatType,
    },
    /// `ClientboundSetActionBarTextPacket`.
    ActionBar(Component),
    /// `ClientboundSetTitleTextPacket`.
    Title(Component),
    /// `ClientboundSetSubtitleTextPacket`.
    Subtitle(Component),
    /// `ClientboundSetTitlesAnimationPacket`, in ticks.
    TitleTimes {
        fade_in: i32,
        stay: i32,
        fade_out: i32,
    },
    /// `ClientboundClearTitlesPacket`: `reset` also restores the times.
    ClearTitles { reset: bool },
    /// `ClientboundDeleteChatPacket`.
    Delete(PackedSignature),
    /// `ClientboundCommandSuggestionsPacket`.
    Suggestions(Suggestions),
    /// `ClientboundCustomChatCompletionsPacket`: words Tab completes in chat.
    CustomCompletions {
        action: CompletionAction,
        entries: Vec<String>,
    },
}

/// `FilterMask`: which characters the server's filter hid.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum FilterMask {
    #[default]
    PassThrough,
    FullyFiltered,
    /// `PARTIALLY_FILTERED`: a `BitSet` of hidden characters, as longs.
    Partial(Vec<i64>),
}

impl FilterMask {
    /// `isEmpty`: nothing was filtered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::PassThrough
    }

    /// `applyWithFormatting`: hidden characters as dark gray `#`s, `None` when all is.
    /// Indices count UTF-16 units, as Java's do.
    #[must_use]
    pub fn apply_with_formatting(&self, message: &str) -> Option<Component> {
        use melon_protocol::component::{HoverEvent, Style, TextColor};
        let mask = match self {
            Self::PassThrough => return Some(Component::text(message)),
            Self::FullyFiltered => return None,
            Self::Partial(mask) => mask,
        };
        let hidden = |i: usize| {
            mask.get(i / 64)
                .is_some_and(|word| word.cast_unsigned() >> (i % 64) & 1 == 1)
        };
        let units: Vec<u16> = message.encode_utf16().collect();
        let filtered_style = Style {
            color: Some(TextColor::DARK_GRAY),
            hover_event: Some(HoverEvent::ShowText(Box::new(Component::translatable(
                "chat.filtered",
                Vec::new(),
            )))),
            ..Style::default()
        };
        let mut result = Component::empty();
        let mut start = 0;
        while start < units.len() {
            let filtered = hidden(start);
            let end = (start..units.len())
                .find(|&i| hidden(i) != filtered)
                .unwrap_or(units.len());
            result = result.append(if filtered {
                Component::text("#".repeat(end - start)).with_style(filtered_style.clone())
            } else {
                Component::text(String::from_utf16_lossy(&units[start..end]))
            });
            start = end;
        }
        Some(result)
    }
}

/// `ClientboundPlayerChatPacket` as it came, before the signature cache and the
/// sender's session are applied.
#[derive(Clone, Debug)]
pub struct PlayerChat {
    pub global_index: i32,
    pub sender: uuid::Uuid,
    /// The sender's chain index.
    pub index: i32,
    pub signature: Option<MessageSignature>,
    pub content: String,
    pub timestamp_millis: i64,
    pub salt: i64,
    pub last_seen: Vec<PackedSignature>,
    pub unsigned_content: Option<Component>,
    pub filter: FilterMask,
    pub bound: BoundChatType,
}

/// `ClientboundCustomChatCompletionsPacket.Action`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionAction {
    Add,
    Remove,
    Set,
}

/// Tab completions for the text the client asked about.
#[derive(Clone, Debug, Default)]
pub struct Suggestions {
    pub transaction: i32,
    pub start: usize,
    pub length: usize,
    pub matches: Vec<(String, Option<Component>)>,
}

fn signature(r: &mut Reader<'_>) -> Result<MessageSignature> {
    let bytes = r.bytes(256)?;
    Ok(Box::new(
        bytes.try_into().map_err(|_| anyhow::anyhow!("signature"))?,
    ))
}

/// `ClientboundPlayerChatPacket`.
fn player_chat(r: &mut Reader<'_>) -> Result<PlayerChat> {
    let global_index = r.var_int()?;
    let sender = r.uuid()?;
    let index = r.var_int()?;
    let signature = if r.bool()? { Some(signature(r)?) } else { None };
    let content = r.string_max(256)?;
    let timestamp_millis = r.i64_be()?;
    let salt = r.i64_be()?;
    let count = r.count(20)?;
    let last_seen = (0..count)
        .map(|_| PackedSignature::read(r))
        .collect::<Result<_>>()?;
    let unsigned_content = if r.bool()? {
        Some(r.component()?)
    } else {
        None
    };
    let filter = match r.var_int()? {
        0 => FilterMask::PassThrough,
        1 => FilterMask::FullyFiltered,
        2 => {
            let max = r.remaining().len() / 8;
            let longs = r.count(max)?;
            FilterMask::Partial((0..longs).map(|_| r.i64_be()).collect::<Result<_>>()?)
        }
        other => bail!("filter mask type {other}"),
    };
    Ok(PlayerChat {
        global_index,
        sender,
        index,
        signature,
        content,
        timestamp_millis,
        salt,
        last_seen,
        unsigned_content,
        filter,
        bound: bound_chat_type(r)?,
    })
}

fn bound_chat_type(r: &mut Reader<'_>) -> Result<BoundChatType> {
    let chat_type = r.var_int()?;
    let sender_name = r.component()?;
    let target_name = if r.bool()? {
        Some(r.component()?)
    } else {
        None
    };
    Ok(BoundChatType {
        chat_type,
        sender_name,
        target_name,
    })
}

/// Decodes `pid` if it is a chat packet.
///
/// # Errors
///
/// When the body is malformed.
pub fn decode(pid: i32, body: &[u8]) -> Result<Option<ChatEvent>> {
    let mut r = Reader::new(body);
    Ok(Some(match pid {
        id::CB_SYSTEM_CHAT => ChatEvent::System {
            content: r.component()?,
            overlay: r.bool()?,
        },
        id::CB_SET_ACTION_BAR_TEXT => ChatEvent::ActionBar(r.component()?),
        id::CB_SET_TITLE_TEXT => ChatEvent::Title(r.component()?),
        id::CB_SET_SUBTITLE_TEXT => ChatEvent::Subtitle(r.component()?),
        id::CB_SET_TITLES_ANIMATION => ChatEvent::TitleTimes {
            fade_in: r.i32_be()?,
            stay: r.i32_be()?,
            fade_out: r.i32_be()?,
        },
        id::CB_CLEAR_TITLES => ChatEvent::ClearTitles { reset: r.bool()? },
        id::CB_DISGUISED_CHAT => ChatEvent::Disguised {
            message: r.component()?,
            bound: bound_chat_type(&mut r)?,
        },
        id::CB_PLAYER_CHAT => ChatEvent::Player(Box::new(player_chat(&mut r)?)),
        id::CB_DELETE_CHAT => ChatEvent::Delete(PackedSignature::read(&mut r)?),
        id::CB_COMMAND_SUGGESTIONS => {
            let transaction = r.var_int()?;
            let start = r.var_int()?.max(0).wrapping_as::<usize>();
            let length = r.var_int()?.max(0).wrapping_as::<usize>();
            let count = r.list_count()?;
            let mut matches = Vec::with_capacity(count.min(1024));
            for _ in 0..count {
                let text = r.string()?;
                let tooltip = if r.bool()? {
                    Some(r.component()?)
                } else {
                    None
                };
                matches.push((text, tooltip));
            }
            ChatEvent::Suggestions(Suggestions {
                transaction,
                start,
                length,
                matches,
            })
        }
        id::CB_CUSTOM_CHAT_COMPLETIONS => {
            // `ByIdMap.continuous` with `ZERO`: an unknown id is `ADD`.
            let action = match r.var_int()? {
                1 => CompletionAction::Remove,
                2 => CompletionAction::Set,
                _ => CompletionAction::Add,
            };
            let count = r.list_count()?;
            let entries = (0..count).map(|_| r.string()).collect::<Result<_>>()?;
            ChatEvent::CustomCompletions { action, entries }
        }
        _ => return Ok(None),
    }))
}

/// `ServerboundChatPacket`.
pub(crate) fn write_chat(
    buf: &mut Vec<u8>,
    message: &str,
    timestamp_millis: i64,
    salt: i64,
    signature: Option<&MessageSignature>,
    last_seen: &LastSeenUpdate,
) -> Result<()> {
    if message.encode_utf16().count() > 256 {
        bail!("chat message longer than 256");
    }
    packet::write_string(buf, message)?;
    buf.write_all(&timestamp_millis.to_be_bytes())?;
    buf.write_all(&salt.to_be_bytes())?;
    packet::write_bool(buf, signature.is_some())?;
    if let Some(signature) = signature {
        buf.write_all(&signature[..])?;
    }
    last_seen.write(buf)
}

/// `ServerboundChatCommandSignedPacket`: `arguments` are `(name, signature)`.
pub(crate) fn write_signed_command(
    buf: &mut Vec<u8>,
    command: &str,
    timestamp_millis: i64,
    salt: i64,
    arguments: &[(Box<str>, MessageSignature)],
    last_seen: &LastSeenUpdate,
) -> Result<()> {
    packet::write_string(buf, command)?;
    buf.write_all(&timestamp_millis.to_be_bytes())?;
    buf.write_all(&salt.to_be_bytes())?;
    write_var_int(buf, arguments.len().wrapping_as::<i32>())?;
    for (name, signature) in arguments {
        packet::write_string(buf, name)?;
        buf.write_all(&signature[..])?;
    }
    last_seen.write(buf)
}

/// `ServerboundChatSessionUpdatePacket`.
pub(crate) fn write_session_update(
    buf: &mut Vec<u8>,
    session: uuid::Uuid,
    key: &PublicKeyData,
) -> Result<()> {
    buf.write_all(session.as_bytes())?;
    key.write(buf)
}

/// `ServerboundChatCommandPacket`: a command without the slash.
pub(crate) fn write_command(buf: &mut Vec<u8>, command: &str) -> Result<()> {
    packet::write_string(buf, command)
}

/// `ServerboundChatAckPacket`.
pub(crate) fn write_ack(buf: &mut Vec<u8>, offset: i32) -> Result<()> {
    Ok(write_var_int(buf, offset)?)
}

/// `ServerboundCommandSuggestionPacket`.
pub(crate) fn write_suggestion_request(
    buf: &mut Vec<u8>,
    transaction: i32,
    text: &str,
) -> Result<()> {
    write_var_int(buf, transaction)?;
    packet::write_string(buf, text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_assets::text::Format;

    /// A compound of string entries as the network writes it (no root name).
    fn compound(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut out = vec![0x0A];
        for (name, value) in entries {
            out.push(8);
            out.extend((name.len().wrapping_as::<u16>()).to_be_bytes());
            out.extend(name.as_bytes());
            out.extend((value.len().wrapping_as::<u16>()).to_be_bytes());
            out.extend(value.as_bytes());
        }
        out.push(0);
        out
    }

    #[test]
    fn reads_a_system_chat_with_its_colour() {
        let mut body = compound(&[("text", "Hallo"), ("color", "yellow")]);
        body.push(1);
        let Some(ChatEvent::System { content, overlay }) =
            decode(id::CB_SYSTEM_CHAT, &body).unwrap()
        else {
            panic!("not a system message");
        };
        assert!(overlay);
        assert_eq!(content.plain_text(), "Hallo");
        assert_eq!(content.style.color, Some(component::TextColor::YELLOW));
    }

    #[test]
    fn compact_components_are_expanded() {
        let json = serde_json::json!({
            "color": "yellow",
            "translate": "multiplayer.player.joined",
            "with": ["Chatter", 3]
        });
        let component = component::decode::component(&json);
        let lang =
            melon_assets::i18n::Lang::from_pairs(&[("multiplayer.player.joined", "%s joined %s")]);
        let text = melon_assets::text::StyledText::from_component(&component, &lang);
        assert_eq!(text.to_plain(), "Chatter joined 3");
        let list = component::decode::component(&serde_json::json!(["a", {"text": "b"}]));
        assert_eq!(
            melon_assets::text::StyledText::from_component(&list, &lang).to_plain(),
            "ab"
        );
    }

    #[test]
    fn byte_flags_keep_the_colours() {
        let mut bold = pumpkin_nbt::compound::NbtCompound::new();
        bold.put_string("text", "Coins".to_owned());
        bold.put("bold", pumpkin_nbt::tag::NbtTag::Byte(1));
        bold.put_string("color", "gold".to_owned());
        let mut line = pumpkin_nbt::compound::NbtCompound::new();
        line.put_string("text", String::new());
        line.put("italic", pumpkin_nbt::tag::NbtTag::Byte(0));
        line.put(
            "extra",
            pumpkin_nbt::tag::NbtTag::List(vec![
                pumpkin_nbt::tag::NbtTag::Compound(bold),
                pumpkin_nbt::tag::NbtTag::String(": 5".into()),
            ]),
        );
        let json =
            pumpkin_protocol::ser::nbt_tag_to_json(&pumpkin_nbt::tag::NbtTag::Compound(line));
        let component = component::decode::component(&json);
        let text = melon_assets::text::StyledText::from_component(
            &component,
            &melon_assets::i18n::Lang::empty(),
        );
        assert_eq!(text.to_plain(), "Coins: 5");
        assert!(text.spans[0].style.formats.on(Format::Bold));
        assert_eq!(
            text.spans[0].style.color,
            Some(melon_assets::text::colors::GOLD)
        );
    }

    #[test]
    fn chat_type_holders_count_from_one() {
        let types = ChatTypes(vec![
            ChatTypes::vanilla("chat"),
            ChatTypes::vanilla("say_command"),
        ]);
        assert_eq!(types.get(2).translation_key, "chat.type.announcement");
        assert_eq!(types.get(99).translation_key, "chat.type.text");
    }
}
