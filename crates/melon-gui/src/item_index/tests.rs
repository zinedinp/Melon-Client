use super::*;
use melon_world::look::sources::ModNames;

fn entry(key: &'static str, lines: &[&str], tags: Vec<&'static str>) -> Entry {
    let item = Item::from_registry_key(key).expect(key);
    Entry::new(
        ItemStack::new(1, item),
        true,
        lines.iter().map(|l| (*l).to_owned()).collect(),
        tags.into_iter().map(Cow::Borrowed).collect(),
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
    assert!(item_tags()[&Item::OAK_LOG.id].contains(&Cow::Borrowed("minecraft:logs")));
}

#[test]
fn tags_mods_add_are_listed() {
    use pumpkin_data::tag::RegistryKey;
    pumpkin_data::extra::tags::add(
        RegistryKey::Item,
        "item_index_test:gems",
        &[Item::DIAMOND.id],
    );
    // Already a member: added again, it stays one tag.
    pumpkin_data::extra::tags::add(RegistryKey::Item, "minecraft:logs", &[Item::OAK_LOG.id]);
    let tags = &item_tags()[&Item::DIAMOND.id];
    assert!(
        tags.contains(&Cow::Borrowed("item_index_test:gems")),
        "{tags:?}"
    );
    let oak = &item_tags()[&Item::OAK_LOG.id];
    assert_eq!(
        oak.iter().filter(|t| *t == "minecraft:logs").count(),
        1,
        "a vanilla member is listed once"
    );
}
