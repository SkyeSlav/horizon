use super::*;
use std::fs;

fn write(root: &Path, rel: &str, body: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

fn item_table(item: &str) -> String {
    format!(
        r#"{{"pools":[{{"rolls":1,"entries":[{{"type":"minecraft:item","name":"{item}"}}]}}]}}"#
    )
}

fn ids(stacks: &[LootStack]) -> Vec<&str> {
    stacks.iter().map(|s| s.item.as_str()).collect()
}

fn load_root(tag: &str, files: &[(&str, &str)]) -> (std::path::PathBuf, LootData) {
    let root = std::env::temp_dir().join(format!(
        "horizon-glm-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    write(&root, "items.json", "{}");
    for (rel, body) in files {
        write(&root, rel, body);
    }
    let defaults = crate::item_defaults::read(&root).unwrap();
    let data = LootData::load(&root, &PackOverlay::NONE, &defaults).unwrap();
    (root, data)
}

fn pig_fixture(tag: &str, extra: &[(&str, &str)]) -> (std::path::PathBuf, LootData) {
    let pig = item_table("minecraft:porkchop");
    let ham = item_table("minecraft:cooked_porkchop");
    let mut files = vec![
        ("data/minecraft/loot_table/entities/pig.json", pig.as_str()),
        ("data/test/loot_table/ham.json", ham.as_str()),
        (
            "data/test/loot_modifiers/pig_ham.json",
            r#"{"type":"neoforge:add_table","table":"test:ham"}"#,
        ),
        (
            "data/neoforge/loot_modifiers/global_loot_modifiers.json",
            r#"{"replace":false,"entries":["test:pig_ham"]}"#,
        ),
    ];
    files.extend_from_slice(extra);
    load_root(tag, &files)
}

#[test]
fn add_table_on_an_entity_roll_adds_the_item_and_keeps_base_drops() {
    let (root, data) = pig_fixture("entity", &[]);
    let items = data.roll_entity(
        "minecraft:entities/pig",
        &mut LegacyRandom::new(1),
        &EntityLootParams::default(),
    );
    assert_eq!(
        ids(&items),
        ["minecraft:porkchop", "minecraft:cooked_porkchop"]
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn add_table_on_a_chest_roll_adds_the_item() {
    let (root, data) = load_root(
        "chest",
        &[
            (
                "data/minecraft/loot_table/chests/simple_dungeon.json",
                &item_table("minecraft:bone"),
            ),
            (
                "data/test/loot_table/tome.json",
                &item_table("minecraft:book"),
            ),
            (
                "data/test/loot_modifiers/dungeon_tome.json",
                r#"{"type":"neoforge:add_table","table":"test:tome"}"#,
            ),
            (
                "data/neoforge/loot_modifiers/global_loot_modifiers.json",
                r#"{"entries":["test:dungeon_tome"]}"#,
            ),
        ],
    );
    let items = data
        .roll_container_with(
            "minecraft:chests/simple_dungeon",
            &mut LegacyRandom::new(2),
            ContainerLootContext::default(),
        )
        .unwrap();
    assert_eq!(ids(&items), ["minecraft:bone", "minecraft:book"]);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn add_table_on_a_fishing_root_roll_adds_the_item() {
    let (root, data) = load_root(
        "fish",
        &[
            (
                "data/minecraft/loot_table/gameplay/fishing.json",
                &item_table("minecraft:cod"),
            ),
            (
                "data/test/loot_table/hook.json",
                &item_table("minecraft:nautilus_shell"),
            ),
            (
                "data/test/loot_modifiers/fishing_shell.json",
                r#"{"type":"neoforge:add_table","table":"test:hook"}"#,
            ),
            (
                "data/neoforge/loot_modifiers/global_loot_modifiers.json",
                r#"{"entries":["test:fishing_shell"]}"#,
            ),
        ],
    );
    let items = data.roll(
        "minecraft:gameplay/fishing",
        &mut LegacyRandom::new(3),
        0.0,
        None,
        Some(true),
    );
    assert_eq!(ids(&items), ["minecraft:cod", "minecraft:nautilus_shell"]);
    let vault = data.roll_split("minecraft:gameplay/fishing", &mut LegacyRandom::new(3));
    assert_eq!(ids(&vault), ["minecraft:cod", "minecraft:nautilus_shell"]);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn two_modifiers_apply_once_each_in_global_list_order() {
    let (root, data) = load_root(
        "order",
        &[
            (
                "data/minecraft/loot_table/entities/pig.json",
                &item_table("minecraft:porkchop"),
            ),
            (
                "data/test/loot_table/first.json",
                &item_table("minecraft:diamond"),
            ),
            (
                "data/test/loot_table/second.json",
                &item_table("minecraft:emerald"),
            ),
            (
                "data/test/loot_modifiers/first.json",
                r#"{"type":"neoforge:add_table","table":"test:first"}"#,
            ),
            (
                "data/test/loot_modifiers/second.json",
                r#"{"type":"neoforge:add_table","table":"test:second"}"#,
            ),
            (
                "data/neoforge/loot_modifiers/global_loot_modifiers.json",
                r#"{"entries":["test:first","test:second"]}"#,
            ),
        ],
    );
    let items = data.roll_entity(
        "minecraft:entities/pig",
        &mut LegacyRandom::new(4),
        &EntityLootParams::default(),
    );
    assert_eq!(
        ids(&items),
        [
            "minecraft:porkchop",
            "minecraft:diamond",
            "minecraft:emerald"
        ]
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_nested_table_roll_does_not_retrigger_modifiers() {
    let (root, data) = load_root(
        "nested",
        &[
            (
                "data/minecraft/loot_table/chests/simple_dungeon.json",
                r#"{"pools":[{"rolls":1,"entries":[{"type":"minecraft:loot_table","value":"test:inner"}]}]}"#,
            ),
            (
                "data/test/loot_table/inner.json",
                &item_table("minecraft:bone"),
            ),
            (
                "data/test/loot_table/extra.json",
                &item_table("minecraft:gold_ingot"),
            ),
            (
                "data/test/loot_modifiers/extra.json",
                r#"{"type":"neoforge:add_table","table":"test:extra"}"#,
            ),
            (
                "data/neoforge/loot_modifiers/global_loot_modifiers.json",
                r#"{"entries":["test:extra"]}"#,
            ),
        ],
    );
    let items = data
        .roll_container_with(
            "minecraft:chests/simple_dungeon",
            &mut LegacyRandom::new(5),
            ContainerLootContext::default(),
        )
        .unwrap();
    assert_eq!(
        ids(&items)
            .iter()
            .filter(|id| **id == "minecraft:gold_ingot")
            .count(),
        1
    );
    assert!(ids(&items).contains(&"minecraft:bone"));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn an_unknown_modifier_type_names_the_file_and_other_modifiers_still_apply() {
    let (root, data) = load_root(
        "unknown",
        &[
            (
                "data/minecraft/loot_table/entities/pig.json",
                &item_table("minecraft:porkchop"),
            ),
            (
                "data/test/loot_table/ham.json",
                &item_table("minecraft:cooked_porkchop"),
            ),
            (
                "data/test/loot_modifiers/bad.json",
                r#"{"type":"neoforge:not_a_real_modifier"}"#,
            ),
            (
                "data/test/loot_modifiers/pig_ham.json",
                r#"{"type":"neoforge:add_table","table":"test:ham"}"#,
            ),
            (
                "data/neoforge/loot_modifiers/global_loot_modifiers.json",
                r#"{"entries":["test:bad","test:pig_ham"]}"#,
            ),
        ],
    );
    assert!(
        data.global_loot_modifiers()
            .errors
            .iter()
            .any(|e| e.contains("data/test/loot_modifiers/bad.json") && e.contains("unknown type")),
        "{:?}",
        data.global_loot_modifiers().errors
    );
    let items = data.roll_entity(
        "minecraft:entities/pig",
        &mut LegacyRandom::new(6),
        &EntityLootParams::default(),
    );
    assert_eq!(
        ids(&items),
        ["minecraft:porkchop", "minecraft:cooked_porkchop"]
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_missing_modifier_table_names_the_file_and_other_modifiers_still_apply() {
    let (root, data) = load_root(
        "missing",
        &[
            (
                "data/minecraft/loot_table/entities/pig.json",
                &item_table("minecraft:porkchop"),
            ),
            (
                "data/test/loot_table/ham.json",
                &item_table("minecraft:cooked_porkchop"),
            ),
            (
                "data/test/loot_modifiers/gone.json",
                r#"{"type":"neoforge:add_table","table":"test:does_not_exist"}"#,
            ),
            (
                "data/test/loot_modifiers/pig_ham.json",
                r#"{"type":"neoforge:add_table","table":"test:ham"}"#,
            ),
            (
                "data/neoforge/loot_modifiers/global_loot_modifiers.json",
                r#"{"entries":["test:gone","test:pig_ham"]}"#,
            ),
        ],
    );
    assert!(
        data.global_loot_modifiers()
            .errors
            .iter()
            .any(|e| e.contains("data/test/loot_modifiers/gone.json")
                && e.contains("does not exist")),
        "{:?}",
        data.global_loot_modifiers().errors
    );
    let items = data.roll_entity(
        "minecraft:entities/pig",
        &mut LegacyRandom::new(7),
        &EntityLootParams::default(),
    );
    assert_eq!(
        ids(&items),
        ["minecraft:porkchop", "minecraft:cooked_porkchop"]
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn reload_without_the_modifier_pack_stops_additions_and_keeps_base_loot() {
    let (root, data) = pig_fixture("reload", &[]);
    let before = data.roll_entity(
        "minecraft:entities/pig",
        &mut LegacyRandom::new(8),
        &EntityLootParams::default(),
    );
    assert_eq!(
        ids(&before),
        ["minecraft:porkchop", "minecraft:cooked_porkchop"]
    );
    fs::remove_file(root.join("data/test/loot_modifiers/pig_ham.json")).unwrap();
    fs::remove_file(root.join("data/neoforge/loot_modifiers/global_loot_modifiers.json")).unwrap();
    let defaults = crate::item_defaults::read(&root).unwrap();
    let reloaded = LootData::load(&root, &PackOverlay::NONE, &defaults).unwrap();
    let after = reloaded.roll_entity(
        "minecraft:entities/pig",
        &mut LegacyRandom::new(8),
        &EntityLootParams::default(),
    );
    assert_eq!(ids(&after), ["minecraft:porkchop"]);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_failing_condition_adds_nothing_and_a_matching_condition_adds() {
    let (root, data) = load_root(
        "cond",
        &[
            (
                "data/minecraft/loot_table/entities/pig.json",
                &item_table("minecraft:porkchop"),
            ),
            (
                "data/test/loot_table/ham.json",
                &item_table("minecraft:cooked_porkchop"),
            ),
            (
                "data/test/loot_modifiers/never.json",
                r#"{"type":"neoforge:add_table","conditions":[{"type":"minecraft:random_chance","chance":0.0}],"table":"test:ham"}"#,
            ),
            (
                "data/test/loot_modifiers/always.json",
                r#"{"type":"neoforge:add_table","conditions":[{"type":"minecraft:random_chance","chance":1.0}],"table":"test:ham"}"#,
            ),
            (
                "data/neoforge/loot_modifiers/global_loot_modifiers.json",
                r#"{"entries":["test:never"]}"#,
            ),
        ],
    );
    let none = data.roll_entity(
        "minecraft:entities/pig",
        &mut LegacyRandom::new(9),
        &EntityLootParams::default(),
    );
    assert_eq!(ids(&none), ["minecraft:porkchop"]);
    write(
        &root,
        "data/neoforge/loot_modifiers/global_loot_modifiers.json",
        r#"{"replace":true,"entries":["test:always"]}"#,
    );
    let defaults = crate::item_defaults::read(&root).unwrap();
    let matched = LootData::load(&root, &PackOverlay::NONE, &defaults).unwrap();
    let some = matched.roll_entity(
        "minecraft:entities/pig",
        &mut LegacyRandom::new(9),
        &EntityLootParams::default(),
    );
    assert_eq!(
        ids(&some),
        ["minecraft:porkchop", "minecraft:cooked_porkchop"]
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn entity_roll_output_is_the_combined_list_the_loot_drops_hook_receives() {
    let (root, data) = pig_fixture("hook", &[]);
    let items = data.roll_entity(
        "minecraft:entities/pig",
        &mut LegacyRandom::new(10),
        &EntityLootParams::default(),
    );
    // Death loot converts this list and then calls native_loot_drops.
    assert!(ids(&items).contains(&"minecraft:porkchop"));
    assert!(ids(&items).contains(&"minecraft:cooked_porkchop"));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn malformed_modifier_json_names_the_file_and_other_modifiers_still_load() {
    let (root, data) = load_root(
        "malformed",
        &[
            (
                "data/minecraft/loot_table/entities/pig.json",
                &item_table("minecraft:porkchop"),
            ),
            (
                "data/test/loot_table/ham.json",
                &item_table("minecraft:cooked_porkchop"),
            ),
            ("data/test/loot_modifiers/broken.json", "{"),
            (
                "data/test/loot_modifiers/pig_ham.json",
                r#"{"type":"neoforge:add_table","table":"test:ham"}"#,
            ),
            (
                "data/neoforge/loot_modifiers/global_loot_modifiers.json",
                r#"{"entries":["test:broken","test:pig_ham"]}"#,
            ),
        ],
    );
    assert!(
        data.global_loot_modifiers()
            .errors
            .iter()
            .any(|e| e.contains("data/test/loot_modifiers/broken.json")),
        "{:?}",
        data.global_loot_modifiers().errors
    );
    let items = data.roll_entity(
        "minecraft:entities/pig",
        &mut LegacyRandom::new(11),
        &EntityLootParams::default(),
    );
    assert_eq!(
        ids(&items),
        ["minecraft:porkchop", "minecraft:cooked_porkchop"]
    );
    let _ = fs::remove_dir_all(root);
}
