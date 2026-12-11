//! The look panel's data (`pumpkin-mod/docs/look-panel.md`): the rules and
//! panel file mods ship, the target's sources, and the server's answers.
//! Melon-gui draws the lines.

pub mod condition;
pub mod element;
pub mod panel;
pub mod rules;
pub mod server;
pub mod sources;
pub mod template;

use crate::entity::tracker::ClientEntity;
use element::Line;
use melon_protocol::component::Component;
use panel::{Panel, PanelSpec};
use pumpkin_data::item_stack::ItemStack;
use rules::{Rule, Subject};
use serde_json::Value;
use sources::{ModNames, Sources, Viewer};
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};

/// What the player looks at.
pub enum Looked<'a> {
    /// A block state, mined with `held`; `progress` how far the player
    /// broke it, while breaking it.
    Block {
        state: u16,
        held: &'a ItemStack,
        progress: Option<f32>,
    },
    /// The fluid in a block state.
    Fluid { state: u16 },
    /// An entity; `name` replaces the type's name (players), `owner` is
    /// the name of the player who tamed it, from the player list.
    Entity {
        entity: &'a ClientEntity,
        name: Option<Component>,
        owner: Option<&'a str>,
    },
}

/// Every mod's rules and the panel file.
#[derive(Debug, Default)]
pub struct Look {
    rules: Vec<Rule>,
    panel: PanelSpec,
    mods: ModNames,
    /// Mods with `server.remote`: their rules count on other servers too.
    remote: BTreeSet<String>,
}

static LOOK: RwLock<Option<Arc<Look>>> = RwLock::new(None);
/// Every extracted mod's name by namespace, rules or not.
static MOD_NAMES: RwLock<Option<Arc<ModNames>>> = RwLock::new(None);

/// The extracted mods' names by namespace.
#[must_use]
pub fn mod_names() -> Arc<ModNames> {
    MOD_NAMES
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .unwrap_or_default()
}

/// Reads the rules and panel file of the extracted mods; nothing shows
/// when no mod has rules.
pub fn install(extracted: &[PathBuf]) {
    let mut look = Look::default();
    let mut panel: Option<(String, PanelSpec)> = None;
    for dir in extracted {
        let Some((id, name, remote)) = mod_name(dir) else {
            continue;
        };
        if remote {
            look.remote.insert(id.clone());
        }
        for namespace in namespaces(dir) {
            look.mods.insert(&namespace, &name);
            let file = dir.join("data").join(&namespace).join("look_panel.json");
            if let Some(json) = file.is_file().then(|| rules::read_json(&file)).flatten() {
                match &panel {
                    Some((first, _)) if first.as_str() <= id.as_str() => {
                        melon_base::warn!(
                            "{}: the panel of {first} counts, this one not",
                            file.display()
                        );
                    }
                    _ => panel = Some((id.clone(), PanelSpec::parse(&id, &json))),
                }
            }
        }
        look.rules.extend(rules::load_dir(&id, dir));
    }
    look.panel = panel.map_or_default(|(_, spec)| spec);
    *MOD_NAMES.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(look.mods.clone()));
    let installed = (!look.rules.is_empty()).then(|| Arc::new(look));
    *LOOK.write().unwrap_or_else(PoisonError::into_inner) = installed;
}

/// The installed look data, when any mod adds lines.
#[must_use]
pub fn current() -> Option<Arc<Look>> {
    LOOK.read().unwrap_or_else(PoisonError::into_inner).clone()
}

impl Look {
    #[must_use]
    pub const fn mods(&self) -> &ModNames {
        &self.mods
    }

    /// The panel with the current option values.
    #[must_use]
    pub fn panel(&self) -> Panel {
        self.panel.resolve()
    }

    /// Whether any rule counts; `remote` on a server that is not the player's own.
    #[must_use]
    pub fn active(&self, remote: bool) -> bool {
        self.rules.iter().any(|rule| self.counts(rule, remote))
    }

    /// Whether a rule that counts is about fluids: only then does the panel
    /// look at a fluid rather than through it.
    #[must_use]
    pub fn wants_fluids(&self, remote: bool) -> bool {
        self.rules
            .iter()
            .any(|rule| rule.about_fluids() && self.counts(rule, remote))
    }

    /// A rule counts when on, and on another's server only with `server.remote`.
    fn counts(&self, rule: &Rule, remote: bool) -> bool {
        (!remote || self.remote.contains(&rule.owner)) && enabled(rule)
    }

    /// The lines for `looked`, seen by `viewer`: the rules' and `server`'s,
    /// by order.
    #[must_use]
    pub fn lines_for<'a>(
        &self,
        looked: Looked,
        viewer: Viewer,
        remote: bool,
        server: impl Iterator<Item = (i32, &'a Line)>,
    ) -> Vec<Line> {
        // The number a rule's tags test: the block's, fluid's or entity type's.
        let (mut sources, number, kind) = match looked {
            Looked::Block {
                state,
                held,
                progress,
            } => {
                let Some(state) = pumpkin_data::BlockStateId::new(state) else {
                    return server_only(server);
                };
                let block = pumpkin_data::Block::from_state_id(state).id.as_u16();
                let mut sources = Sources::for_block(state.as_u16(), held, &self.mods);
                sources.set_break_progress(progress);
                (sources, block, Kind::Block)
            }
            Looked::Fluid { state } => {
                let (Some(sources), Some(fluid)) = (
                    Sources::for_fluid(state, &self.mods),
                    sources::fluid_number(state),
                ) else {
                    return server_only(server);
                };
                (sources, fluid, Kind::Fluid)
            }
            Looked::Entity {
                entity,
                name,
                owner,
            } => (
                Sources::for_entity(entity, name, owner, &self.mods),
                entity.ty.id,
                Kind::Entity,
            ),
        };
        sources.set_viewer(viewer);
        let Some(sources::SourceValue::Json(Value::String(id))) = sources.get("target.id") else {
            return server_only(server);
        };
        let subject = match kind {
            Kind::Block => Subject::Block { id, block: number },
            Kind::Fluid => Subject::Fluid { id, fluid: number },
            Kind::Entity => Subject::Entity { id, ty: number },
        };
        self.lines(subject, &sources, remote, server)
    }

    /// The lines for `subject`: the rules' and `server`'s, by order. A
    /// server line equal to a rule's is shown once: the server fills in
    /// what the client does not know (an owner who is not in the list).
    #[must_use]
    pub fn lines<'a>(
        &self,
        subject: Subject,
        sources: &Sources,
        remote: bool,
        server: impl Iterator<Item = (i32, &'a Line)>,
    ) -> Vec<Line> {
        let mut ordered: Vec<(i32, Line)> = self
            .rules
            .iter()
            .filter(|rule| self.counts(rule, remote) && rule.applies(subject, sources))
            .flat_map(|rule| {
                rule.lines(sources)
                    .into_iter()
                    .map(|line| (rule.order, line))
            })
            .collect();
        let rules = ordered.len();
        for (order, line) in server {
            if !ordered[..rules].iter().any(|(_, shown)| shown == line) {
                ordered.push((order, line.clone()));
            }
        }
        ordered.sort_by_key(|(order, _)| *order);
        ordered.into_iter().map(|(_, line)| line).collect()
    }
}

/// The server's lines alone, for a target no rule can read.
fn server_only<'a>(server: impl Iterator<Item = (i32, &'a Line)>) -> Vec<Line> {
    server.map(|(_, line)| line.clone()).collect()
}

/// What a target is, for its [`Subject`].
#[derive(Clone, Copy)]
enum Kind {
    Block,
    Fluid,
    Entity,
}

/// `enabled_if` holds over the owner's options; a test naming an option the
/// mod does not have holds.
fn enabled(rule: &Rule) -> bool {
    rule.enabled_if.as_ref().is_none_or(|condition| {
        condition.eval(&|key| option_source(&rule.owner, key).map(Cow::Owned), true)
    })
}

/// Option `key` of mod `owner` as a source value; lists are left out.
fn option_source(owner: &str, key: &str) -> Option<sources::SourceValue> {
    use pumpkin_mod::config::Value as OptionValue;
    let value = match pumpkin_mod::live::value(owner, key)? {
        OptionValue::Bool(b) => Value::Bool(b),
        OptionValue::Int(n) => Value::from(n),
        OptionValue::Float(n) => Value::from(n),
        OptionValue::Text(text) => Value::String(text),
        OptionValue::List(_) => return None,
    };
    Some(sources::SourceValue::Json(value))
}

/// The id, shown name and `server.remote` of the extracted mod in `dir`.
pub(crate) fn mod_name(dir: &Path) -> Option<(String, String, bool)> {
    let text = std::fs::read_to_string(dir.join("melon-mod.toml")).ok()?;
    let manifest = pumpkin_mod::Manifest::parse(&text).ok()?;
    let id = manifest.id().to_owned();
    let name = manifest.info.name.clone().unwrap_or_else(|| id.clone());
    let remote = manifest
        .info
        .permissions
        .iter()
        .any(|p| p.as_str() == "server.remote");
    Some((id, name, remote))
}

/// The namespaces under `dir/data`.
pub(crate) fn namespaces(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir.join("data"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rules_and_server_lines_sort_by_order() {
        let dir = std::env::temp_dir().join(format!("melon-look-{}", std::process::id()));
        let root = dir.join("look_t-1.0.0");
        std::fs::create_dir_all(root.join("data/look_t/look")).unwrap();
        std::fs::write(
            root.join("melon-mod.toml"),
            "[mod]\nid = \"look_t\"\nversion = \"1.0.0\"\nname = \"Look Test\"\napi = 1\n[provides]\ndatapack = true\n[origin]\nai = \"none\"\nkind = \"original\"\n",
        )
        .unwrap();
        let rule =
            json!({"blocks": ["*"], "order": 300, "lines": [[{"text": {"value": "target.mod"}}]]});
        std::fs::write(root.join("data/look_t/look/a.json"), rule.to_string()).unwrap();
        install(std::slice::from_ref(&root));
        let look = current().unwrap();
        assert_eq!(look.mods().name("look_t"), "Look Test");
        let sources = Sources::for_block(
            pumpkin_data::Block::STONE.default_state.id.as_u16(),
            pumpkin_data::item_stack::ItemStack::EMPTY,
            look.mods(),
        );
        let server = vec![element::Element::Space(1)];
        let lines = look.lines(
            Subject::Block {
                id: "minecraft:stone",
                block: pumpkin_data::Block::STONE.id.as_u16(),
            },
            &sources,
            false,
            [(200, &server)].into_iter(),
        );
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], server);
        assert_eq!(
            lines[1],
            [element::Element::Text(
                melon_protocol::component::Component::text("Minecraft")
            )]
        );
        assert!(look.active(false) && !look.active(true));
    }

    #[test]
    fn enabled_if_reads_options_and_fluid_rules_see_fluids() {
        use pumpkin_mod::config::Value as OptionValue;
        let rule = |json: Value| Rule::parse("look_opts", &json).unwrap();
        let gated = |condition: &str| {
            rule(json!({"blocks": ["*"], "enabled_if": condition, "lines": [[{"text": "x"}]]}))
        };
        pumpkin_mod::live::publish(
            "look_opts",
            pumpkin_mod::config::Values::from([
                ("on".to_owned(), OptionValue::Bool(true)),
                ("mode".to_owned(), OptionValue::Text("full".into())),
                ("level".to_owned(), OptionValue::Int(3)),
            ]),
        );
        assert!(enabled(&gated("on && mode == 'full' && level >= 2")));
        assert!(!enabled(&gated("!on")));
        assert!(!enabled(&gated("on && level > 3")));
        assert!(enabled(&gated("not_an_option")));
        assert!(enabled(&gated("!not_an_option && on")));

        let water = rule(json!({
            "fluids": ["minecraft:water"],
            "lines": [[{"text": {"value": "target.fluid"}, "if": "look.details && fluid.source"}]]
        }));
        let look = Look {
            rules: vec![gated("on"), water],
            ..Look::default()
        };
        assert!(look.wants_fluids(false) && !look.wants_fluids(true));
        let state = pumpkin_data::Block::WATER.default_state.id.as_u16();
        let viewer = Viewer {
            sneaking: false,
            details: true,
        };
        let lines = look.lines_for(Looked::Fluid { state }, viewer, false, std::iter::empty());
        assert_eq!(
            lines,
            [vec![element::Element::Text(Component::text(
                "minecraft:water"
            ))]]
        );
        let lines = look.lines_for(
            Looked::Fluid { state },
            Viewer::default(),
            false,
            std::iter::empty(),
        );
        assert_eq!(lines, Vec::<Line>::new());
    }

    #[test]
    fn a_server_line_a_rule_already_shows_is_left_out() {
        let rule = Rule::parse(
            "look_owner",
            &json!({
                "entities": ["minecraft:wolf"],
                "order": 500,
                "lines": [[{"text": {"translate": "look.t.owner", "with": [{"value": "entity.owner"}]}}]]
            }),
        )
        .unwrap();
        let look = Look {
            rules: vec![rule],
            ..Look::default()
        };
        let mut wolf = ClientEntity::spawn(&crate::entity::wire::AddEntity {
            id: 1,
            uuid: uuid::Uuid::nil(),
            kind: i32::from(pumpkin_data::entity::EntityType::WOLF.id),
            pos: [0.0; 3],
            velocity: [0.0; 3],
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            data: 0,
        })
        .unwrap();
        wolf.tame_owner = Some(Box::new(uuid::Uuid::from_u128(7)));
        let owner = element::parse_line(
            &json!([{"text": {"translate": "look.t.owner", "with": ["Alex"]}}]),
        );
        let other = element::parse_line(&json!([{"text": "armor"}]));
        let server = [(500, &owner), (500, &other)];
        let looked = |owner| Looked::Entity {
            entity: &wolf,
            name: None,
            owner,
        };
        let viewer = Viewer::default();
        let lines = look.lines_for(looked(Some("Alex")), viewer, false, server.into_iter());
        assert_eq!(lines, [owner.clone(), other.clone()]);
        // The client has no name: the server's line stands in.
        let lines = look.lines_for(looked(None), viewer, false, server.into_iter());
        assert_eq!(lines, [owner.clone(), other.clone()]);
        let lines = look.lines_for(looked(Some("Steve")), viewer, false, server.into_iter());
        assert_eq!(lines.len(), 3);
    }
}
