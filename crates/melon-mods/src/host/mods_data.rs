//! `mod-client:mods/data`: the JSON files every extracted mod ships under
//! `data/<namespace>/<kind>/`, with live config values resolved.

use crate::bindings::data;
use crate::runtime::state::HostState;

impl data::Host for HostState {
    fn files(&mut self, kind: String) -> Vec<data::DataFile> {
        if kind.is_empty() || kind.contains("..") {
            return Vec::new();
        }
        melon_world::mod_data::files(&self.extracted, &kind)
            .into_iter()
            .map(|file| data::DataFile {
                owner: file.owner,
                id: file.id,
                json: file.json.to_string(),
            })
            .collect()
    }
}
