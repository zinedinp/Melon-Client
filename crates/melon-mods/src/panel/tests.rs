//! Hover ops and menu hiding, decided on the main thread from the held panels.

use std::sync::Arc;

use super::prepared::{Op, Prepared};
use super::{PanelNode, PanelPart, Panels, Shown, hovered_in};
use crate::bindings::panel::{self, Content, FillOp, HoverOp, Region, SpriteOp};
use crate::bindings::types::Rect;

const fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn sprite(name: &str) -> panel::Op {
    panel::Op::Sprite(SpriteOp {
        sprite: name.to_owned(),
        rect: rect(0.0, 0.0, 10.0, 10.0),
    })
}

fn hover(region: u32, hovered: bool, count: u32) -> panel::Op {
    panel::Op::Hover(HoverOp {
        region,
        hovered,
        count,
    })
}

fn region(id: u32, area: Rect) -> Region {
    Region {
        id,
        rect: area,
        scroll: false,
        hover: None,
        nav: None,
        nav_skip: false,
    }
}

fn content(ops: Vec<panel::Op>, regions: Vec<Region>, modal: bool, hides_menu: bool) -> Content {
    Content {
        ops,
        regions,
        keys: Vec::new(),
        modal,
        hides_menu,
    }
}

fn shown(module: usize, layer: usize, content: Content) -> Shown {
    Shown {
        module,
        layer,
        panel: Arc::new(Prepared::new(&content)),
        source: Arc::new(content),
    }
}

/// The sprite ids and fills shown while `hovered` is under the mouse.
fn names(panel: &Prepared, hovered: Option<u32>) -> Vec<String> {
    panel
        .visible(hovered)
        .map(|op| match op {
            Op::Sprite { id, .. } => id.clone(),
            _ => "fill".to_owned(),
        })
        .collect()
}

#[test]
fn hover_ops_show_the_ops_after_them_by_the_region_under_the_mouse() {
    let fill = panel::Op::Fill(FillOp {
        rect: rect(0.0, 0.0, 1.0, 1.0),
        color: 0,
    });
    let panel = Prepared::new(&content(
        vec![
            hover(1, false, 1),
            sprite("button"),
            hover(1, true, 1),
            sprite("button_highlight"),
            sprite("slot"),
            hover(2, true, 2),
            sprite("highlight_back"),
            fill,
        ],
        Vec::new(),
        false,
        false,
    ));
    assert_eq!(names(&panel, None), ["button", "slot"]);
    assert_eq!(names(&panel, Some(1)), ["button_highlight", "slot"]);
    assert_eq!(
        names(&panel, Some(2)),
        ["button", "slot", "highlight_back", "fill"]
    );
}

#[test]
fn only_the_region_a_click_would_reach_counts_as_hovered() {
    let beside = content(
        Vec::new(),
        vec![region(1, rect(0.0, 0.0, 10.0, 10.0))],
        false,
        false,
    );
    let over = content(
        Vec::new(),
        vec![region(5, rect(5.0, 5.0, 10.0, 10.0))],
        false,
        false,
    );
    let mut panels = Panels {
        shown: vec![shown(0, 0, beside.clone()), shown(1, 1, over)],
        revision: 0,
    };
    let hit = panels.region_hit((2.0, 2.0), false);
    assert_eq!((hovered_in(hit, 0), hovered_in(hit, 1)), (Some(1), None));
    // The later panel's region covers the first one's.
    let hit = panels.region_hit((7.0, 7.0), false);
    assert_eq!((hovered_in(hit, 0), hovered_in(hit, 1)), (None, Some(5)));
    // A modal panel keeps the others from being hovered.
    let modal = content(
        Vec::new(),
        vec![region(9, rect(20.0, 20.0, 5.0, 5.0))],
        true,
        false,
    );
    panels.shown[1] = shown(1, 1, modal);
    assert_eq!(panels.region_hit((2.0, 2.0), false), None);
    assert_eq!(panels.region_hit((21.0, 21.0), false), Some((1, 9)));
}

#[test]
fn only_a_modal_panel_on_top_hides_the_menu() {
    let mut panels = Panels::default();
    assert!(!panels.hides_menu());
    panels.shown = vec![shown(0, 1, content(Vec::new(), Vec::new(), false, true))];
    assert!(!panels.hides_menu(), "not modal: the flag does nothing");
    panels.shown = vec![shown(0, 1, content(Vec::new(), Vec::new(), true, true))];
    assert!(panels.hides_menu());
    panels
        .shown
        .push(shown(1, 1, content(Vec::new(), Vec::new(), true, false)));
    assert!(!panels.hides_menu(), "the modal panel on top decides");
}

#[test]
fn a_fluid_op_draws_its_still_texture_in_its_colour() {
    let fluid = |id: &str| {
        panel::Op::Fluid(panel::FluidOp {
            fluid: id.to_owned(),
            x: 4.0,
            y: 8.0,
            tooltip: true,
            extra: vec!["1000 mB".to_owned()],
        })
    };
    let panel = Prepared::new(&content(
        vec![fluid("minecraft:water"), fluid("minecraft:lava")],
        Vec::new(),
        false,
        false,
    ));
    let ids: Vec<_> = panel.texture_ids().collect();
    assert_eq!(
        ids,
        [
            "minecraft:block/water_still.png",
            "minecraft:block/lava_still.png"
        ]
    );
    let Op::Fluid { tint, at, .. } = &panel.ops[0] else {
        panic!("not a fluid op");
    };
    assert_eq!(*at, (4.0, 8.0));
    assert!(tint[2] > tint[0], "water is blue: {tint:?}");
    let Op::Fluid { tint, .. } = &panel.ops[1] else {
        panic!("not a fluid op");
    };
    assert_eq!(*tint, [1.0; 4], "lava keeps its texture's colour");
    let lines = super::draw::fluid_lines(
        &melon_assets::i18n::Lang::empty(),
        "minecraft:water",
        &[melon_gui::text::StyledText::plain("1000 mB")],
    );
    let plain: Vec<_> = lines
        .iter()
        .map(melon_gui::text::StyledText::to_plain)
        .collect();
    assert_eq!(plain.last().map(String::as_str), Some("1000 mB"));
    assert!(
        plain.contains(&"Minecraft".to_owned()),
        "the mod: {plain:?}"
    );
}

#[test]
fn the_keys_find_regions_in_their_group_and_only_the_modal_panels() {
    use crate::bindings::panel::NavGroup;
    use melon_gui::nav::GroupHint;

    let mut named = region(2, rect(40.0, 0.0, 20.0, 20.0));
    named.nav = Some(NavGroup {
        name: "bookmarks".to_owned(),
        order: 3,
    });
    let mut skipped = region(3, rect(80.0, 0.0, 20.0, 20.0));
    skipped.nav_skip = true;
    let beside = content(
        Vec::new(),
        vec![region(1, rect(0.0, 0.0, 18.0, 18.0)), named, skipped],
        false,
        false,
    );
    let mut panels = Panels {
        shown: vec![shown(7, 0, beside)],
        revision: 0,
    };
    let nodes = panels.nav_nodes();
    let parts: Vec<_> = nodes.iter().map(|node| node.id.part).collect();
    assert_eq!(parts, [PanelPart::Region(1), PanelPart::Region(2)]);
    assert_eq!(nodes[0].group, GroupHint::Auto);
    assert_eq!(
        nodes[1].group,
        GroupHint::Named {
            name: "7:bookmarks".to_owned(),
            order: 3,
        }
    );
    assert_eq!((nodes[1].id.module, nodes[1].id.layer), (7, 0));
    // A modal panel takes the keys alone.
    let over = content(
        Vec::new(),
        vec![region(9, rect(0.0, 0.0, 10.0, 10.0))],
        true,
        false,
    );
    panels.shown.push(shown(8, 1, over));
    let parts: Vec<_> = panels.nav_nodes().iter().map(|n| n.id).collect();
    assert_eq!(
        parts,
        [PanelNode {
            module: 8,
            layer: 1,
            part: PanelPart::Region(9),
        }]
    );
}
