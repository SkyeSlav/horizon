//! Content mods' data files as this game's tables can read them. Vanilla refuses a load with a
//! broken file in it, which stays right for a world's packs. A player can't repair a mod: a file
//! that isn't JSON is left out, and the names 26.4 changed are given as 26.4 writes them.
use horizon_assets::resource_source::Resource;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// The registries whose files hold loot conditions or item ids.
const KINDS: [&str; 5] = [
    "advancement",
    "item_modifier",
    "loot_table",
    "predicate",
    "recipe",
];
const OLD_NAMES: [&str; 3] = ["block_state_property", "reference", "minecraft:chain"];

enum Change {
    None,
    Updated(Vec<u8>),
    Invalid(String),
}

/// Leaves the broken files out of `files`, each with a log line, and replaces those that use an
/// old name. One that can't be read stays as it is.
pub(super) fn repair(files: &mut BTreeMap<String, Resource>) {
    let json: Vec<_> = (files.iter())
        .filter(|(name, _)| name.ends_with(".json"))
        .collect();
    let lanes = crate::parallel::helper_lanes().min(8);
    let changes = crate::parallel::par_map_on(&json, 64, lanes, |part, out| {
        out.extend(part.iter().map(|(name, file)| match file.read() {
            Ok(bytes) => change(name, &bytes),
            Err(_) => Change::None,
        }));
    });
    let changes: Vec<_> = (json.into_iter().zip(changes))
        .filter(|(_, change)| !matches!(change, Change::None))
        .map(|((name, _), change)| (name.clone(), change))
        .collect();
    for (name, change) in changes {
        match change {
            Change::None => {}
            Change::Updated(bytes) => {
                let file = files[&name].with_bytes(bytes);
                files.insert(name, file);
            }
            Change::Invalid(why) => {
                let file = files.remove(&name);
                let owner = file
                    .as_ref()
                    .and_then(Resource::owner)
                    .unwrap_or("(unknown)");
                log::error!("mod {owner}: invalid data file {name} skipped: {why}");
            }
        }
    }
}

fn change(name: &str, bytes: &[u8]) -> Change {
    if let Err(error) = serde_json::from_slice::<serde::de::IgnoredAny>(bytes) {
        return Change::Invalid(error.to_string());
    }
    let kind = (name.strip_prefix("data/")).and_then(|rest| rest.split('/').nth(1));
    if !kind.is_some_and(|kind| KINDS.contains(&kind)) {
        return Change::None;
    }
    let Some(mut value) = (std::str::from_utf8(bytes).ok())
        .filter(|text| OLD_NAMES.iter().any(|name| text.contains(name)))
        .and_then(|text| serde_json::from_str(text).ok())
    else {
        return Change::None;
    };
    let mut changed = false;
    rename(&mut value, true, &mut changed);
    match changed {
        true => Change::Updated(value.to_string().into_bytes()),
        false => Change::None,
    }
}

/// Renames in `value` and all it holds; `root` is the file itself, which no name can stand for.
fn rename(value: &mut Value, root: bool, changed: &mut bool) {
    if let Some(new) = renamed(value, root) {
        *value = new;
        *changed = true;
    }
    match value {
        Value::Array(values) => values.iter_mut().for_each(|v| rename(v, false, changed)),
        Value::Object(fields) => (fields.values_mut()).for_each(|v| rename(v, false, changed)),
        _ => {}
    }
}

fn renamed(value: &Value, root: bool) -> Option<Value> {
    if value == "minecraft:chain" {
        return Some("minecraft:iron_chain".into());
    }
    let kind = value.get("type")?.as_str()?;
    match kind.strip_prefix("minecraft:").unwrap_or(kind) {
        "block_state_property" => {
            let mut new = json!({"type": "minecraft:match_block", "blocks": value.get("block")?});
            if let Some(properties) = value.get("properties") {
                new["state"] = properties.clone();
            }
            Some(new)
        }
        // A condition's place takes a predicate's name itself.
        "reference" if !root => value.get("name").filter(|name| name.is_string()).cloned(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The new forms are those of vanilla 26.4's own `blocks/oak_door` and `blocks/stone_slab`
    /// tables, and `"condition": "minecraft:tool/can_silk_touch"` for a named predicate.
    #[test]
    fn old_loot_conditions_and_the_chain_get_their_26_4_form() {
        let file = |text: &str| Resource::bytes(text.into()).owned_by("doors".into());
        let door = r#"{"pools":[{"rolls":1,"entries":[{"type":"minecraft:item","name":"minecraft:chain",
            "condition":{"type":"minecraft:block_state_property","block":"doors:oak",
            "properties":{"half":"lower"}}}],
            "condition":{"type":"minecraft:all_of","terms":[{"type":"minecraft:reference","name":"doors:open"}]}}]}"#;
        let broken = r#"{"minecraft:chain" "#;
        let mut files = BTreeMap::from([
            (
                "data/doors/loot_table/blocks/oak.json".to_owned(),
                file(door),
            ),
            ("data/doors/loot_table/broken.json".to_owned(), file(broken)),
            (
                "data/doors/tags/item/chains.json".to_owned(),
                file("[\"minecraft:chain\"]"),
            ),
        ]);
        repair(&mut files);
        let read = |name: &str| String::from_utf8(files[name].read().unwrap()).unwrap();
        let new: Value =
            serde_json::from_str(&read("data/doors/loot_table/blocks/oak.json")).unwrap();
        assert_eq!(
            new,
            json!({"pools":[{"rolls":1,"entries":[{"type":"minecraft:item","name":"minecraft:iron_chain",
                "condition":{"type":"minecraft:match_block","blocks":"doors:oak","state":{"half":"lower"}}}],
                "condition":{"type":"minecraft:all_of","terms":["doors:open"]}}]})
        );
        assert!(!files.contains_key("data/doors/loot_table/broken.json"));
        assert_eq!(
            read("data/doors/tags/item/chains.json"),
            "[\"minecraft:chain\"]"
        );
    }
}
