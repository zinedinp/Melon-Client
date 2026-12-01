//! `DialogBodyHandlers`: an element for each kind of dialog body.

use super::element::{Element, ItemElement, TextElement};
use crate::screen::ScreenContext;
use melon_net::dialog::DialogBody;
use miraculix::cast::Cast;

/// `DialogBodyHandlers.createBodyElement`.
#[must_use]
pub fn element(body: &DialogBody, ctx: &ScreenContext) -> Box<dyn Element> {
    match body {
        DialogBody::PlainMessage(message) => Box::new(TextElement::new(
            &message.contents,
            message.width.nearest_as::<f32>(),
            ctx,
        )),
        DialogBody::Item(item) => Box::new(ItemElement::new(item, ctx)),
    }
}
