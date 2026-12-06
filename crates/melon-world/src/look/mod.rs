//! The look panel's data (`pumpkin-mod/docs/look-panel.md`): the rules and
//! panel file mods ship, the target's sources, and the server's answers.
//! Melon-gui draws the lines.

pub mod element;
pub mod panel;
pub mod rules;
pub mod server;
pub mod sources;
pub mod template;

use element::Line;
use panel::{Panel, PanelSpec};
use rules::{Rule, Subject};
use sources::{ModNames, Sources};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};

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
                        melon_base::warn!("{}: the panel of {first} counts, this one not", file.display());
                    }
                    _ => panel = Some((id.clone(), PanelSpec::parse(&id, &json))),
                }
            }
        }
        look.rules.extend(rules::load_dir(&id, dir));
    }
    look.panel = panel.map_or_default(|(_, spec)| spec);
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

    /// A rule counts when on, and on another's server only with `server.remote`.
    fn counts(&self, rule: &Rule, remote: bool) -> bool {
        (!remote || self.remote.contains(&rule.owner)) && enabled(rule)
    }

    /// The lines for `subject`: the rules' and `server`'s, by order.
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
            .flat_map(|rule| rule.lines(sources).into_iter().map(|line| (rule.order, line)))
            .collect();
        ordered.extend(server.map(|(order, line)| (order, line.clone())));
        ordered.sort_by_key(|(order, _)| *order);
        ordered.into_iter().map(|(_, line)| line).collect()
    }
}

/// `enabled_if` holds, or names no bool option that is off.
fn enabled(rule: &Rule) -> bool {
    rule.enabled_if.as_deref().is_none_or(|option| {
        !matches!(pumpkin_mod::live::value(&rule.owner, option), Some(pumpkin_mod::config::Value::Bool(false)))
    })
}

/// The id, shown name and `server.remote` of the extracted mod in `dir`.
fn mod_name(dir: &Path) -> Option<(String, String, bool)> {
    let text = std::fs::read_to_string(dir.join("melon-mod.toml")).ok()?;
    let manifest = pumpkin_mod::Manifest::parse(&text).ok()?;
    let id = manifest.id().to_owned();
    let name = manifest.info.name.clone().unwrap_or_else(|| id.clone());
    let remote = manifest.info.permissions.iter().any(|p| p.as_str() == "server.remote");
    Some((id, name, remote))
}

/// The namespaces under `dir/data`.
fn namespaces(dir: &Path) -> Vec<String> {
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
        let rule = json!({"blocks": ["*"], "order": 300, "lines": [[{"text": {"value": "target.mod"}}]]});
        std::fs::write(root.join("data/look_t/look/a.json"), rule.to_string()).unwrap();
        install(std::slice::from_ref(&root));
        let look = current().unwrap();
        assert_eq!(look.mods().name("look_t"), "Look Test");
        let sources = Sources::for_block(pumpkin_data::Block::STONE.default_state.id.as_u16(), pumpkin_data::item_stack::ItemStack::EMPTY, look.mods());
        let server = vec![element::Element::Space(1)];
        let lines = look.lines(
            Subject::Block { id: "minecraft:stone", block: pumpkin_data::Block::STONE.id.as_u16() },
            &sources,
            false,
            [(200, &server)].into_iter(),
        );
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], server);
        assert_eq!(lines[1], [element::Element::Text(melon_protocol::component::Component::text("Minecraft"))]);
        assert!(look.active(false) && !look.active(true));
    }
}
