//! Completing command arguments on the client, as vanilla's argument types do.

use std::collections::HashMap;
use std::sync::{LazyLock, OnceLock};

use anyhow::Result;

use super::arguments::{self, two_decimals};
use super::commands::{Argument, CustomSuggestion, Parser};
use melon_protocol::packet::Reader;
use melon_protocol::reader::initial_capacity;
use pumpkin_protocol::codec::registry_ids;
use pumpkin_protocol::ser::NetworkReadSliceExt;
use pumpkin_util::version::JavaMinecraftVersion;

const VERSION: JavaMinecraftVersion = pumpkin_data::packet::CURRENT_MC_VERSION;

/// `Permissions.COMMANDS_ENTITY_SELECTORS`.
pub const SELECTOR_LEVEL: u8 = 2;

/// The ids of the registries the server sent (`ClientboundRegistryDataPacket`).
#[derive(Clone, Debug, Default)]
pub struct Registries {
    synced: HashMap<String, Vec<String>>,
    /// `ClientPacketListener.serverBrand`, from the configuration phase.
    pub brand: Option<String>,
    /// The item ids, zip-mods' included, listed on first use this connection.
    items: OnceLock<Vec<String>>,
}

impl Registries {
    /// A `ClientboundCustomPayloadPacket`; only the brand is kept.
    pub(crate) fn read_payload(&mut self, body: &[u8]) -> Result<()> {
        let mut r = Reader::new(body);
        if r.string()? == "minecraft:brand" {
            self.brand = Some(r.string()?);
        }
        Ok(())
    }

    /// Records a registry data packet's entry ids.
    ///
    /// # Errors
    ///
    /// When the body or its NBT is malformed.
    pub fn read_packet(&mut self, body: &[u8]) -> Result<()> {
        let mut r = Reader::new(body);
        let registry = r.string()?;
        let count = r.list_count()?;
        let mut ids = Vec::with_capacity(initial_capacity(count));
        for _ in 0..count {
            ids.push(r.string()?);
            if r.bool()? {
                r.remaining()
                    .get_nbt(&VERSION)
                    .map_err(|e| anyhow::anyhow!("{registry} NBT: {e}"))?;
            }
        }
        self.synced.insert(registry, ids);
        Ok(())
    }

    /// The synced registries for Pumpkin's codecs, so item components
    /// name the server's own entries (datapacks included) by their ids.
    pub(crate) fn codec_registries(&self) -> std::sync::Arc<registry_ids::SyncedRegistries> {
        let mut synced = registry_ids::SyncedRegistries::new();
        for (registry, ids) in &self.synced {
            synced.insert(registry.clone(), ids.clone());
        }
        std::sync::Arc::new(synced)
    }

    /// Resolves item component ids through these registries on this thread.
    pub fn install_for_codecs(&self) {
        registry_ids::install(Some(self.codec_registries()));
    }

    /// A registry's ids, `None` when Melon doesn't know it.
    /// The network id of `id` in `registry`, as the server sent it.
    #[must_use]
    pub fn index_of(&self, registry: &str, id: &str) -> Option<i32> {
        let at = self
            .synced
            .get(registry)?
            .iter()
            .position(|entry| entry == id)?;
        i32::try_from(at).ok()
    }

    fn ids(&self, registry: &str) -> Option<&[String]> {
        if let Some(ids) = self.synced.get(registry) {
            return Some(ids);
        }
        if registry == ITEM_REGISTRY {
            return Some(self.items.get_or_init(all_items));
        }
        built_in(registry)
    }
}

const ITEM_REGISTRY: &str = "minecraft:item";

/// Every item `pumpkin_data` knows; zip-mod items sit after vanilla's ids and carry their namespace.
fn all_items() -> Vec<String> {
    (0..=u16::MAX)
        .filter_map(pumpkin_data::item::Item::from_id)
        .map(|item| {
            let key = item.registry_key;
            if key.contains(':') {
                key.to_owned()
            } else {
                format!("minecraft:{key}")
            }
        })
        .collect()
}

/// The built-in registries `pumpkin_data` can list.
fn built_in(registry: &str) -> Option<&'static [String]> {
    use pumpkin_data::data_component_impl::IDSetContent;
    static BLOCKS: LazyLock<Vec<String>> = LazyLock::new(|| {
        let mut names: Vec<String> = (0..pumpkin_data::BlockStateId::COUNT)
            .filter_map(pumpkin_data::BlockStateId::new)
            .map(|id| format!("minecraft:{}", pumpkin_data::Block::from_state_id(id).name))
            .collect();
        names.dedup();
        names
    });
    static ENTITY_TYPES: LazyLock<Vec<String>> = LazyLock::new(|| {
        pumpkin_data::entity::EntityType::ALL
            .iter()
            .map(|t| format!("minecraft:{}", t.resource_name))
            .collect()
    });
    static EFFECTS: LazyLock<Vec<String>> = LazyLock::new(|| {
        (0..=u16::from(u8::MAX))
            .filter_map(<pumpkin_data::effect::StatusEffect as IDSetContent>::from_id)
            .map(|e| e.minecraft_name.to_owned())
            .collect()
    });
    static ENCHANTMENTS: LazyLock<Vec<String>> = LazyLock::new(|| {
        pumpkin_data::Enchantment::ALL
            .iter()
            .map(|e| e.name.to_owned())
            .collect()
    });
    let ids: &'static Vec<String> = match registry {
        "minecraft:block" => &BLOCKS,
        "minecraft:entity_type" => &ENTITY_TYPES,
        "minecraft:mob_effect" => &EFFECTS,
        "minecraft:enchantment" => &ENCHANTMENTS,
        _ => return None,
    };
    Some(ids)
}

/// What the world adds to completions (`ClientSuggestionProvider`), gathered when asked.
#[derive(Clone, Debug, Default)]
pub struct Known {
    /// The listed players' names (`getOnlinePlayerNames`).
    pub players: Vec<String>,
    /// The server's words for Tab outside commands (`customCompletionSuggestions`).
    pub custom: Vec<String>,
    /// `getAllTeams`.
    pub teams: Vec<String>,
    /// `levels`: the dimensions the server named at login.
    pub levels: Vec<String>,
    /// `getSelectedEntities`: the looked-at entity's UUID.
    pub selected_entity: Option<String>,
    /// The looked-at block and the hit point on it (`getRelevantCoordinates`,
    /// `getAbsoluteCoordinates`).
    pub target_block: Option<([i32; 3], [f64; 3])>,
}

/// What completing on the client may draw on.
pub struct Source<'a> {
    pub registries: &'a Registries,
    pub known: &'a Known,
    /// Whether `@` selectors are allowed (permission level 2).
    pub selectors: bool,
}

/// One completion of the word, with its tooltip's translation key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub text: String,
    pub tooltip: Option<&'static str>,
    /// Where it starts, in bytes into the word (`SuggestionsBuilder.createOffset`).
    pub offset: usize,
}

impl Suggestion {
    fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tooltip: None,
            offset: 0,
        }
    }
}

/// `SharedSuggestionProvider.suggest`: the values whose part matches `word`.
fn suggest_values<'v>(values: impl IntoIterator<Item = &'v str>, word: &str) -> Vec<Suggestion> {
    let lower = word.to_lowercase();
    values
        .into_iter()
        .filter(|v| matches_sub_str(&lower, &v.to_lowercase()))
        .map(Suggestion::plain)
        .collect()
}

/// `SharedSuggestionProvider.matchesSubStr`.
#[must_use]
pub fn matches_sub_str(pattern: &str, input: &str) -> bool {
    let mut index = 0;
    loop {
        if input[index..].starts_with(pattern) {
            return true;
        }
        match input[index..].find(['.', '_', '/']) {
            Some(i) => index += i + 1,
            None => return false,
        }
    }
}

/// `SharedSuggestionProvider.filterResources`.
fn matches_resource(typed: &str, id: &str) -> bool {
    if typed.contains(':') {
        return matches_sub_str(typed, id);
    }
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    matches_sub_str(typed, namespace) || matches_sub_str(typed, path)
}

/// `EntitySelectorParser.fillSelectorSuggestions`.
const SELECTORS: [(&str, &str); 6] = [
    ("@p", "argument.entity.selector.nearestPlayer"),
    ("@a", "argument.entity.selector.allPlayers"),
    ("@r", "argument.entity.selector.randomPlayer"),
    ("@s", "argument.entity.selector.self"),
    ("@e", "argument.entity.selector.allEntities"),
    ("@n", "argument.entity.selector.nearestEntity"),
];

/// `EntityArgument`/`GameProfileArgument.listSuggestions`; entities also complete
/// the looked-at one's UUID.
fn entity(word: &str, source: &Source, entities: bool) -> Option<Vec<Suggestion>> {
    let known = source.known;
    let selected = known.selected_entity.iter().filter(|_| entities);
    let names = || {
        suggest_values(
            known
                .players
                .iter()
                .chain(selected.clone())
                .map(String::as_str),
            word,
        )
    };
    let selectors = || {
        SELECTORS.iter().map(|&(text, tooltip)| Suggestion {
            text: text.to_owned(),
            tooltip: Some(tooltip),
            offset: 0,
        })
    };
    if word.is_empty() {
        let mut out = names();
        if source.selectors {
            out.extend(selectors());
        }
        return Some(out);
    }
    if let Some(rest) = word.strip_prefix('@') {
        if !source.selectors {
            return Some(Vec::new());
        }
        return match rest.len() {
            0 => Some(selectors().collect()),
            1 if SELECTORS.iter().any(|&(s, _)| s == word) => {
                Some(vec![Suggestion::plain(format!("{word}["))])
            }
            1 => Some(Vec::new()),
            _ => None,
        };
    }
    Some(names())
}

/// The coordinates `BlockPosArgument` and the others suggest.
fn coordinates(kind: arguments::Coordinates, word: &str, known: &Known) -> Vec<Suggestion> {
    let all = if word.starts_with('^') {
        ["^", "^", "^"].map(str::to_owned)
    } else {
        match known.target_block {
            Some((pos, _)) if kind.relevant() => pos.map(|v| v.to_string()),
            Some((_, point)) if !kind.relevant() => point.map(two_decimals),
            _ => ["~", "~", "~"].map(str::to_owned),
        }
    };
    let found = kind.suggest(word, &[all]);
    suggest_values(found.iter().map(String::as_str), word)
}

/// `Identifier.isAllowedInIdentifier`.
const fn identifier_char(c: char) -> bool {
    matches!(c, '0'..='9' | 'a'..='z' | '_' | ':' | '/' | '.' | '-')
}

/// `ItemParser.fillSuggestions`, and the type part of `item_predicate`'s grammar:
/// item ids until one is typed, then `[`. Components and tags go to the server.
fn item(word: &str, predicate: bool, registries: &Registries) -> Option<Vec<Suggestion>> {
    if predicate && word.starts_with('#') {
        return None;
    }
    let ids = registries.ids(ITEM_REGISTRY)?;
    let end = if predicate && word.starts_with('*') {
        1
    } else {
        let end = word.find(|c| !identifier_char(c)).unwrap_or(word.len());
        let id = &word[..end];
        let full = match id.split_once(':') {
            Some(("", path)) => format!("minecraft:{path}"),
            Some(_) => id.to_owned(),
            None => format!("minecraft:{id}"),
        };
        if !ids.contains(&full) {
            let lower = word.to_lowercase();
            let mut found: Vec<Suggestion> = ids
                .iter()
                .filter(|id| matches_resource(&lower, id))
                .map(|id| Suggestion::plain(id.clone()))
                .collect();
            if predicate {
                found.extend(suggest_values(["#", "*"], word));
            }
            return Some(found);
        }
        end
    };
    match &word[end..] {
        "" => Some(vec![Suggestion {
            text: "[".to_owned(),
            tooltip: None,
            offset: end,
        }]),
        rest if rest.starts_with('[') => None,
        _ => Some(Vec::new()),
    }
}

/// Completes `word` as `argument` on the client.
pub fn suggest(argument: &Argument, word: &str, source: &Source) -> Option<Vec<Suggestion>> {
    let lower = word.to_lowercase();
    match &argument.suggestions {
        Some(CustomSuggestion::SummonableEntities) => {
            return Some(
                pumpkin_data::entity::EntityType::ALL
                    .iter()
                    .filter(|t| t.summonable)
                    .map(|t| format!("minecraft:{}", t.resource_name))
                    .filter(|id| matches_resource(&lower, id))
                    .map(Suggestion::plain)
                    .collect(),
            );
        }
        // 26.4 `SuggestLiteralString`: `SuggestionContext.suggest`.
        Some(CustomSuggestion::Literal(values)) => {
            return Some(suggest_values(values.iter().map(|v| &**v), word));
        }
        Some(_) => return None,
        None => {}
    }
    match &argument.parser {
        Parser::Bool => Some(
            ["true", "false"]
                .into_iter()
                .filter(|v| v.starts_with(&lower))
                .map(Suggestion::plain)
                .collect(),
        ),
        Parser::GameMode => Some(
            ["survival", "creative", "adventure", "spectator"]
                .into_iter()
                .filter(|v| matches_sub_str(&lower, v))
                .map(Suggestion::plain)
                .collect(),
        ),
        Parser::Entity { players_only } => entity(word, source, !players_only),
        Parser::GameProfile => entity(word, source, false),
        &Parser::Coordinates(kind) => Some(coordinates(kind, word, source.known)),
        Parser::Choice(choice) => Some(suggest_values(choice.values(), word)),
        Parser::Team => Some(suggest_values(
            source.known.teams.iter().map(String::as_str),
            word,
        )),
        Parser::Dimension => Some(
            source
                .known
                .levels
                .iter()
                .filter(|id| matches_resource(&lower, id))
                .map(|id| Suggestion::plain(id.clone()))
                .collect(),
        ),
        Parser::Time { .. } => {
            let Some((offset, units)) = arguments::time_units(word) else {
                return Some(Vec::new());
            };
            let mut found = suggest_values(units, &word[offset..]);
            for unit in &mut found {
                unit.offset = offset;
            }
            Some(found)
        }
        Parser::Registry { registry, tags } => {
            if lower.starts_with('#') {
                return if *tags { None } else { Some(Vec::new()) };
            }
            let ids = source.registries.ids(registry)?;
            Some(
                ids.iter()
                    .filter(|id| matches_resource(&lower, id))
                    .map(|id| Suggestion::plain(id.clone()))
                    .collect(),
            )
        }
        &Parser::Item { predicate } => item(word, predicate, source.registries),
        // Brigadier's number types suggest nothing (`ArgumentType.listSuggestions`).
        Parser::Integer { .. } | Parser::Float { .. } | Parser::Silent => Some(Vec::new()),
        Parser::Other(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argument(parser: Parser) -> Argument {
        Argument {
            name: "x".into(),
            parser,
            parser_id: -1,
            greedy: false,
            words: 1,
            suggestions: None,
        }
    }

    fn texts(suggestions: Option<Vec<Suggestion>>) -> Vec<String> {
        suggestions.unwrap().into_iter().map(|s| s.text).collect()
    }

    #[test]
    fn sub_strings_match_after_separators() {
        assert!(matches_sub_str("eff", "efficiency"));
        assert!(matches_sub_str("prot", "fire_protection"));
        assert!(matches_sub_str("", "anything"));
        assert!(!matches_sub_str("ency", "efficiency"));
        assert!(matches_resource("eff", "minecraft:efficiency"));
        assert!(matches_resource("mine", "minecraft:efficiency"));
        assert!(matches_resource("minecraft:eff", "minecraft:efficiency"));
        assert!(!matches_resource("minecraft:prot", "minecraft:efficiency"));
    }

    #[test]
    fn enchantments_complete_with_one_namespace() {
        let registries = Registries::default();
        let source = Source {
            registries: &registries,
            known: &Known::default(),
            selectors: true,
        };
        let enchantment = argument(Parser::Registry {
            registry: "minecraft:enchantment".into(),
            tags: false,
        });
        let found = texts(suggest(&enchantment, "minecraft:effi", &source));
        assert_eq!(found, ["minecraft:efficiency"]);
        assert_eq!(
            texts(suggest(&enchantment, "effi", &source)),
            ["minecraft:efficiency"]
        );
        let unknown = argument(Parser::Registry {
            registry: "minecraft:loot_table".into(),
            tags: false,
        });
        assert_eq!(suggest(&unknown, "", &source), None);
    }

    #[test]
    fn synced_registries_win_over_built_in_ones() {
        let mut registries = Registries::default();
        registries.synced.insert(
            "minecraft:enchantment".to_owned(),
            vec!["minecraft:efficiency".to_owned(), "custom:zap".to_owned()],
        );
        let source = Source {
            registries: &registries,
            known: &Known::default(),
            selectors: true,
        };
        let enchantment = argument(Parser::Registry {
            registry: "minecraft:enchantment".into(),
            tags: true,
        });
        assert_eq!(texts(suggest(&enchantment, "z", &source)), ["custom:zap"]);
        assert_eq!(suggest(&enchantment, "#", &source), None);
    }

    #[test]
    fn items_complete_on_the_client_like_item_parser() {
        let modded = pumpkin_data::extra::add_item(
            "melon_test:suggested_blade",
            pumpkin_data::extra::ItemTraits::default(),
            |id| {
                Box::leak(Box::new(pumpkin_data::item::Item {
                    id,
                    registry_key: "melon_test:suggested_blade",
                    ..pumpkin_data::item::Item::IRON_SWORD.clone()
                }))
            },
        )
        .unwrap();
        let registries = Registries::default();
        let source = Source {
            registries: &registries,
            known: &Known::default(),
            selectors: true,
        };
        let stack = argument(Parser::Item { predicate: false });
        let all = texts(suggest(&stack, "", &source));
        assert!(all.contains(&"minecraft:air".to_owned()), "{all:?}");
        assert!(all.contains(&"minecraft:stone".to_owned()));
        assert!(all.contains(&modded.registry_key.to_owned()), "{all:?}");
        for typed in ["diamond_sw", "minecraft:diamond_sw", "Diamond_Sw"] {
            assert_eq!(
                texts(suggest(&stack, typed, &source)),
                ["minecraft:diamond_sword"],
                "{typed}"
            );
        }
        let minecraft = texts(suggest(&stack, "minecraft:", &source));
        assert!(minecraft.contains(&"minecraft:stone".to_owned()));
        assert!(!minecraft.iter().any(|id| id.starts_with("melon_test:")));
        assert_eq!(
            texts(suggest(&stack, "suggested", &source)),
            ["melon_test:suggested_blade"]
        );
        assert_eq!(
            texts(suggest(&stack, "melon_test:sugg", &source)),
            ["melon_test:suggested_blade"]
        );
        let open = suggest(&stack, "minecraft:stone", &source).unwrap();
        assert_eq!(
            open.iter()
                .map(|s| (s.text.as_str(), s.offset))
                .collect::<Vec<_>>(),
            [("[", 15)]
        );
        assert_eq!(texts(suggest(&stack, "stone", &source)), ["["]);
        assert_eq!(texts(suggest(&stack, ":stone", &source)), ["["]);
        assert_eq!(suggest(&stack, "stone[", &source), None);
        assert_eq!(texts(suggest(&stack, "stone{", &source)).len(), 0);

        let predicate = argument(Parser::Item { predicate: true });
        let all = texts(suggest(&predicate, "", &source));
        assert!(all.contains(&"#".to_owned()) && all.contains(&"*".to_owned()));
        assert_eq!(
            texts(suggest(&predicate, "diamond_sw", &source)),
            ["minecraft:diamond_sword"]
        );
        assert_eq!(texts(suggest(&predicate, "*", &source)), ["["]);
        assert_eq!(suggest(&predicate, "#", &source), None);
        assert_eq!(suggest(&predicate, "stick[", &source), None);
    }

    #[test]
    fn entities_complete_names_and_selectors() {
        let registries = Registries::default();
        let known = Known {
            players: vec!["Steve".to_owned(), "Alex".to_owned()],
            selected_entity: Some("dd12be42-52a9-4a91-a8a1-11c01849e498".to_owned()),
            ..Known::default()
        };
        let mut source = Source {
            registries: &registries,
            known: &known,
            selectors: true,
        };
        let target = argument(Parser::Entity {
            players_only: false,
        });
        let all = suggest(&target, "", &source).unwrap();
        assert_eq!(
            all.len(),
            3 + 6,
            "the players, the looked-at entity and the selectors"
        );
        assert_eq!(texts(suggest(&target, "dd1", &source)).len(), 1);
        let player = argument(Parser::Entity { players_only: true });
        assert_eq!(suggest(&player, "", &source).unwrap().len(), 2 + 6);
        assert_eq!(texts(suggest(&target, "st", &source)), ["Steve"]);
        assert_eq!(texts(suggest(&target, "@", &source)).len(), 6);
        assert_eq!(texts(suggest(&target, "@a", &source)), ["@a["]);
        assert_eq!(suggest(&target, "@a[l", &source), None);
        source.selectors = false;
        assert_eq!(texts(suggest(&player, "", &source)), ["Steve", "Alex"]);
        assert_eq!(
            texts(suggest(&target, "@", &source)),
            [] as [std::string::String; 0]
        );
    }

    #[test]
    fn only_ask_server_arguments_go_to_the_server() {
        let registries = Registries::default();
        let source = Source {
            registries: &registries,
            known: &Known::default(),
            selectors: true,
        };
        let mut asked = argument(Parser::Bool);
        asked.suggestions = Some(CustomSuggestion::AskServer);
        assert_eq!(suggest(&asked, "", &source), None);
        assert_eq!(
            texts(suggest(&argument(Parser::Bool), "t", &source)),
            ["true"]
        );
        assert_eq!(
            texts(suggest(&argument(Parser::GameMode), "c", &source)),
            ["creative"]
        );
        assert_eq!(suggest(&argument(Parser::Other(12)), "", &source), None);
        assert_eq!(
            suggest(&argument(Parser::Silent), "", &source),
            Some(Vec::new())
        );
        let mut summon = argument(Parser::Registry {
            registry: "minecraft:entity_type".into(),
            tags: false,
        });
        summon.suggestions = Some(CustomSuggestion::SummonableEntities);
        let found = texts(suggest(&summon, "zomb", &source));
        assert!(found.contains(&"minecraft:zombie".to_owned()), "{found:?}");
        assert!(!found.iter().any(|id| id.contains("player")));
        let mut literal = argument(Parser::Silent);
        literal.suggestions = Some(CustomSuggestion::Literal(
            ["alpha".into(), "beta".into()].into(),
        ));
        assert_eq!(texts(suggest(&literal, "be", &source)), ["beta"]);
    }

    #[test]
    fn the_looked_at_block_fills_coordinates() {
        let registries = Registries::default();
        let known = Known {
            target_block: Some(([12, 64, -3], [12.5, 64.0, -2.125])),
            levels: vec![
                "minecraft:overworld".to_owned(),
                "minecraft:the_nether".to_owned(),
            ],
            ..Known::default()
        };
        let source = Source {
            registries: &registries,
            known: &known,
            selectors: true,
        };
        let pos = argument(Parser::Coordinates(arguments::Coordinates::BlockPos));
        assert_eq!(
            texts(suggest(&pos, "", &source)),
            ["12", "12 64", "12 64 -3"]
        );
        let vec = argument(Parser::Coordinates(arguments::Coordinates::Vec3));
        assert_eq!(
            texts(suggest(&vec, "1 ", &source)),
            ["1 64.00", "1 64.00 -2.13"]
        );
        assert_eq!(texts(suggest(&vec, "^", &source)), ["^ ^", "^ ^ ^"]);
        let dimension = argument(Parser::Dimension);
        assert_eq!(
            texts(suggest(&dimension, "neth", &source)),
            ["minecraft:the_nether"]
        );
        let time = suggest(
            &argument(Parser::Time {
                min: 0,
                max: i32::MAX,
            }),
            "10",
            &source,
        )
        .unwrap();
        assert_eq!(
            time.iter()
                .map(|s| (s.text.as_str(), s.offset))
                .collect::<Vec<_>>(),
            [("d", 2), ("s", 2), ("t", 2), ("", 2)]
        );
    }
}
