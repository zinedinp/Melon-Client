//! `mod-client:items/icons`: icons made ahead on the client's icon threads.

use crate::bindings::icons;
use crate::runtime::state::HostState;
use crate::shared::lock;

impl icons::Host for HostState {
    fn warm(&mut self, stacks: Vec<icons::ItemStack>) {
        let stacks = stacks.iter().filter_map(super::stack::from_wit);
        lock(&self.shared.warm).extend(stacks);
    }
}
