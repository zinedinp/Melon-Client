//! `mod-client:config/config`: the mod's own config values, as the mods
//! screen last saved them. Server counterpart: `wit/server/config`.

use miraculix::cast::Cast;
use pumpkin_mod::config::Value;

use crate::bindings::config;
use crate::runtime::state::HostState;

impl config::Host for HostState {
    fn get(&mut self, id: String) -> Option<config::Value> {
        pumpkin_mod::live::value(&self.id, &id).map(|v| to_wit(&v))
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
                .map(|v| if let Value::Int(i) = v { Some(*i) } else { None })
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
