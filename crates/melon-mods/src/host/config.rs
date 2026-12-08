//! `mod-client:config/config`: the mod's own config values, as the mods
//! screen last saved them, and set by the module as that screen sets them.
//! Server counterpart: `wit/server/config` (read only).

use std::path::Path;

use miraculix::cast::Cast;
use pumpkin_mod::config::{CONFIG_SCHEMA, ConfigSchema, Value};

use crate::bindings::config;
use crate::runtime::state::HostState;

impl config::Host for HostState {
    fn get(&mut self, id: String) -> Option<config::Value> {
        pumpkin_mod::live::value(&self.id, &id).map(|v| to_wit(&v))
    }

    fn set(&mut self, id: String, value: config::Value) -> Result<(), String> {
        write(
            &self.game_dir,
            &self.mod_dir,
            &self.id,
            &id,
            &from_wit(value),
        )
    }
}

/// Lists of one kind become that list; mixed ones become text.
fn to_wit(value: &Value) -> config::Value {
    match value {
        Value::Bool(b) => config::Value::Boolean(*b),
        Value::Int(i) => config::Value::Integer(*i),
        Value::Float(f) => config::Value::Float(*f),
        Value::Text(s) => config::Value::Text(s.clone()),
        Value::List(items) => {
            if let Some(ints) = items
                .iter()
                .map(|v| {
                    if let Value::Int(i) = v {
                        Some(*i)
                    } else {
                        None
                    }
                })
                .collect::<Option<Vec<_>>>()
            {
                return config::Value::Integers(ints);
            }
            if let Some(floats) = items
                .iter()
                .map(|v| match v {
                    Value::Float(f) => Some(*f),
                    Value::Int(i) => Some(i.nearest_as::<f64>()),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()
            {
                return config::Value::Floats(floats);
            }
            config::Value::Texts(items.iter().map(pumpkin_mod::live::plain_text).collect())
        }
    }
}

fn from_wit(value: config::Value) -> Value {
    match value {
        config::Value::Boolean(b) => Value::Bool(b),
        config::Value::Integer(i) => Value::Int(i),
        config::Value::Float(f) => Value::Float(f),
        config::Value::Text(s) => Value::Text(s),
        config::Value::Texts(items) => Value::List(items.into_iter().map(Value::Text).collect()),
        config::Value::Integers(items) => Value::List(items.into_iter().map(Value::Int).collect()),
        config::Value::Floats(items) => Value::List(items.into_iter().map(Value::Float).collect()),
    }
}

/// `ModConfigScreen`'s Done for one option: checks `value` against option
/// `option` of mod `id` (extracted in `mod_dir`), saves the values under
/// `game_dir` and publishes them, so the `config` event follows.
fn write(
    game_dir: &Path,
    mod_dir: &Path,
    id: &str,
    option: &str,
    value: &Value,
) -> Result<(), String> {
    let text = std::fs::read_to_string(mod_dir.join(CONFIG_SCHEMA))
        .map_err(|_| format!("mod '{id}' has no config"))?;
    let schema = ConfigSchema::parse(&text).map_err(|e| format!("mod '{id}': {e}"))?;
    let spec = schema
        .option(option)
        .filter(|spec| spec.default_value().is_some())
        .ok_or_else(|| format!("mod '{id}' has no option '{option}'"))?;
    let value = spec.check_value(value)?;
    let mut values = pumpkin_mod::live::values(id).unwrap_or_else(|| schema.load(game_dir, id).0);
    if values.get(option) == Some(&value) {
        return Ok(());
    }
    values.insert(option.to_owned(), value);
    schema
        .save(game_dir, id, &values)
        .map_err(|e| format!("config/{id}.toml not saved: {e}"))?;
    pumpkin_mod::live::publish(id, values);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Value, write};

    const SCHEMA: &str = r#"
[[category]]
id = "general"
name = "General"

[[category.option]]
id = "cheat"
name = "Cheat mode"
type = "bool"
default = false

[[category.option]]
id = "rows"
name = "Rows"
type = "int"
default = 4
min = 1
max = 9

[[category.option]]
id = "mode"
name = "Mode"
type = "choice"
values = ["a", "b"]
default = "a"
"#;

    /// A mod folder with the schema, and an empty game folder.
    fn folders(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let root =
            std::env::temp_dir().join(format!("melon-mods-config-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (mod_dir, game_dir) = (root.join("mod"), root.join("game"));
        std::fs::create_dir_all(&mod_dir).unwrap();
        std::fs::create_dir_all(&game_dir).unwrap();
        std::fs::write(mod_dir.join("config.toml"), SCHEMA).unwrap();
        (mod_dir, game_dir)
    }

    #[test]
    fn a_value_that_fits_is_saved_and_published() {
        let (mod_dir, game_dir) = folders("fits");
        let id = "config-write-fits";
        write(&game_dir, &mod_dir, id, "rows", &Value::Int(6)).unwrap();
        write(&game_dir, &mod_dir, id, "cheat", &Value::Bool(true)).unwrap();
        assert_eq!(pumpkin_mod::live::value(id, "rows"), Some(Value::Int(6)));
        assert_eq!(
            pumpkin_mod::live::value(id, "cheat"),
            Some(Value::Bool(true))
        );
        let saved =
            std::fs::read_to_string(pumpkin_mod::config::values_path(&game_dir, id)).unwrap();
        assert!(saved.contains("rows = 6"), "{saved}");
        assert!(saved.contains("cheat = true"), "{saved}");
    }

    #[test]
    fn values_the_schema_refuses_change_nothing() {
        let (mod_dir, game_dir) = folders("refused");
        let id = "config-write-refused";
        for (option, value) in [
            ("rows", Value::Int(10)),
            ("rows", Value::Text("6".to_owned())),
            ("mode", Value::Text("c".to_owned())),
            ("missing", Value::Bool(true)),
        ] {
            assert!(
                write(&game_dir, &mod_dir, id, option, &value).is_err(),
                "{option}"
            );
        }
        assert_eq!(pumpkin_mod::live::values(id), None);
        assert!(!pumpkin_mod::config::values_path(&game_dir, id).exists());
        write(
            &game_dir,
            &mod_dir,
            id,
            "mode",
            &Value::Text("b".to_owned()),
        )
        .unwrap();
        assert_eq!(
            pumpkin_mod::live::value(id, "mode"),
            Some(Value::Text("b".to_owned()))
        );
        assert_eq!(
            pumpkin_mod::live::value(id, "rows"),
            Some(Value::Int(4)),
            "the others keep their defaults"
        );
    }

    #[test]
    fn a_mod_without_config_fails() {
        let (mod_dir, game_dir) = folders("none");
        std::fs::remove_file(mod_dir.join("config.toml")).unwrap();
        assert!(
            write(
                &game_dir,
                &mod_dir,
                "config-write-none",
                "rows",
                &Value::Int(2)
            )
            .is_err()
        );
    }
}
