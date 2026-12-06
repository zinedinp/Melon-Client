use super::*;
use melon_world::look::sources::ModNames;

fn entry(key: &'static str, lines: &[&str], tags: Vec<&'static str>) -> Entry {
    let item = Item::from_registry_key(key).expect(key);
    Entry::new(
        ItemStack::new(1, item),
        true,
        lines.iter().map(|l| (*l).to_owned()).collect(),
        tags,
        vec!["building blocks".to_owned()],
        &ModNames::default(),
    )
}


#[test]
fn vanilla_names_search_tooltips_and_ids() {
    let stone = entry("stone", &["stone"], vec!["minecraft:stone_tool_materials"]);
    assert!(stone.vanilla_name_match("ton"));
    assert!(!stone.vanilla_name_match("dirt"));
    assert!(stone.vanilla_name_match("minecraft:sto"));
    assert!(stone.vanilla_name_match("mine : sto"));
    assert!(!stone.vanilla_name_match("other:sto"));
    assert!(stone.vanilla_tag_match("tool_mat"));
    assert!(stone.vanilla_tag_match("minecraft:tool"));
    assert!(!stone.vanilla_tag_match("logs"));
}


#[test]
fn every_registered_item_is_listed_once() {
    let tabs = creative_tabs::tabs();
    let stacks = all_stacks(tabs);
    let search = tabs.iter().find(|t| t.kind == TabType::Search).unwrap();
    assert!(stacks.len() > search.items.len());
    assert!(
        stacks[..search.items.len()]
            .iter()
            .all(|(_, creative)| *creative)
    );
    let extra: FxHashSet<u16> = stacks
        .iter()
        .filter(|(_, creative)| !creative)
        .map(|(s, _)| s.item.id)
        .collect();
    assert_eq!(
        extra.len(),
        stacks.len() - search.items.len(),
        "no item twice"
    );
    assert!(item_tags()[&Item::OAK_LOG.id].contains(&"minecraft:logs"));
}
