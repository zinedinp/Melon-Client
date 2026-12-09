//! The client runtime's test module: on each tick it shows a panel beside the menu with the
//! config value `greeting`.

use pumpkin_mod_client::PanelBuilder;
use pumpkin_mod_client::config::{self, Value};
use pumpkin_mod_client::events::Event;
use pumpkin_mod_client::panel::{self, Layer};

#[derive(Default)]
struct Hello;

impl pumpkin_mod_client::Module for Hello {
    fn init(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn handle(&mut self, events: Vec<Event>) {
        if events.iter().any(|event| matches!(event, Event::Tick)) {
            let greeting = match config::get("greeting") {
                Some(Value::Text(text)) => text,
                _ => "hello".into(),
            };
            let content = PanelBuilder::new()
                .text(&greeting, 0.0, 0.0, 0xFFFF_FFFF)
                .build();
            panel::set(Layer::BesideMenu, &content);
        }
    }
}

pumpkin_mod_client::register_module!(Hello);
