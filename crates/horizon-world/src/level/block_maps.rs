//! NeoForge's built-in block data maps (`NeoForgeDataMaps`): `neoforge:flammable`,
//! `neoforge:oxidizables`, `neoforge:waxables` and `neoforge:transformables`, as
//! the open world's data packs give them, with the inverse maps `DataMapHooks`
//! builds for scraping and unwaxing. Installed on [`Behaviours`] for the open
//! world, as its live features are; without files nothing is installed and
//! every reader takes vanilla's own answer.
use super::Behaviours;
use crate::registry::BlockStateId;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

/// The four maps by block id (`minecraft:stone`), values decoded.
/// `transformables` is source block -> `(transformer id, target block)`. A later
/// pack's same block+tool replaces the earlier target; vanilla `block_transformer`
/// entries stay first in lookup, so a mod entry for a vanilla block+tool does
/// not clobber vanilla. `transform_errors` names refused transformable entries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlockMaps {
    flammable: HashMap<String, (i32, i32)>,
    oxidizes_to: HashMap<String, String>,
    scrapes_to: HashMap<String, String>,
    waxes_to: HashMap<String, String>,
    unwaxes_to: HashMap<String, String>,
    transformables: HashMap<String, Vec<(String, String)>>,
    transform_errors: Vec<String>,
}

/// `minecraft:` for an id written without a namespace.
fn full(id: &str) -> String {
    if id.contains(':') {
        id.to_owned()
    } else {
        format!("minecraft:{id}")
    }
}

/// Record that `from` comes back to `to` in an inverse map, keeping the lowest
/// `rank` where several blocks share `from`.
fn inverse(map: &mut HashMap<String, String>, from: String, to: &str, rank: &impl Fn(&str) -> u32) {
    match map.get(&from) {
        Some(kept) if (rank(kept), kept.as_str()) <= (rank(to), to) => {}
        _ => {
            map.insert(from, to.to_owned());
        }
    }
}

/// The loops of a map from each block to one other, each listed once in walk
/// order, sorted for a stable error.
fn cycles(map: &HashMap<String, String>) -> Vec<Vec<String>> {
    let mut starts: Vec<&String> = map.keys().collect();
    starts.sort();
    let mut done = std::collections::HashSet::new();
    let mut found = Vec::new();
    for start in starts {
        let mut path: Vec<&String> = Vec::new();
        let mut at = start;
        while !done.contains(at) {
            if let Some(i) = path.iter().position(|p| *p == at) {
                found.push(path[i..].iter().map(|p| (*p).clone()).collect());
                break;
            }
            path.push(at);
            match map.get(at) {
                Some(next) => at = next,
                None => break,
            }
        }
        done.extend(path);
    }
    found
}

impl BlockMaps {
    /// The maps from their merged values (block id to the value a file gave
    /// it). A value of another shape is skipped with a warning, as a codec
    /// error leaves the entry out. The inverse maps are derived here, never
    /// declared: where several blocks share a next stage or a waxed twin, the
    /// one with the lowest `rank` (its block registry id) is the one scraping
    /// or unwaxing gives back, a Horizon choice where NeoForge keeps whichever
    /// its map iteration met last. An oxidation chain that loops (a block its
    /// own next stage included) is refused with an error naming the map and the
    /// blocks: its scraping steps are left out, so no walk back can hang.
    pub fn from_values<'a>(
        flammable: impl IntoIterator<Item = (&'a str, &'a Value)>,
        oxidizables: impl IntoIterator<Item = (&'a str, &'a Value)>,
        waxables: impl IntoIterator<Item = (&'a str, &'a Value)>,
        rank: impl Fn(&str) -> u32,
    ) -> Self {
        let mut maps = Self::default();
        let int = |v: &Value| v.as_i64().and_then(|n| i32::try_from(n).ok());
        for (block, value) in flammable {
            match (int(&value["ignite_odds"]), int(&value["burn_odds"])) {
                (Some(ignite), Some(burn)) => {
                    maps.flammable.insert(block.to_owned(), (ignite, burn));
                }
                _ => log::warn!("Horizon: neoforge:flammable {block}: not a Flammable, skipped"),
            }
        }
        for (block, value) in oxidizables {
            match value["next_oxidation_stage"].as_str() {
                Some(next) => {
                    inverse(&mut maps.scrapes_to, full(next), block, &rank);
                    maps.oxidizes_to.insert(block.to_owned(), full(next));
                }
                None => {
                    log::warn!("Horizon: neoforge:oxidizables {block}: not an Oxidizable, skipped")
                }
            }
        }
        for (block, value) in waxables {
            match value["waxed"].as_str() {
                Some(waxed) => {
                    inverse(&mut maps.unwaxes_to, full(waxed), block, &rank);
                    maps.waxes_to.insert(block.to_owned(), full(waxed));
                }
                None => log::warn!("Horizon: neoforge:waxables {block}: not a Waxable, skipped"),
            }
        }
        for cycle in cycles(&maps.scrapes_to) {
            log::error!(
                "Horizon: neoforge:oxidizables: the oxidation chain loops through {}; scraping is left out for those blocks",
                cycle.join(" -> ")
            );
            for block in &cycle {
                maps.scrapes_to.remove(block);
            }
        }
        maps
    }
    /// The three sibling maps plus `neoforge:transformables`. Tag keys and
    /// tag-shaped values are refused (NeoForge forbids attaching Transformable
    /// through tags). A refused entry is a load error naming the entry; other
    /// entries still load. `known` is whether a block id is in the registry.
    pub fn from_loaded<'a>(
        flammable: impl IntoIterator<Item = (&'a str, &'a Value)>,
        oxidizables: impl IntoIterator<Item = (&'a str, &'a Value)>,
        waxables: impl IntoIterator<Item = (&'a str, &'a Value)>,
        transformables: impl IntoIterator<Item = (&'a str, &'a Value)>,
        rank: impl Fn(&str) -> u32,
        known: impl Fn(&str) -> bool,
    ) -> Self {
        let mut maps = Self::from_values(flammable, oxidizables, waxables, rank);
        maps.decode_transformables(transformables, &known);
        maps
    }
    /// Whether no map gives any block a value.
    pub fn is_empty(&self) -> bool {
        self.flammable.is_empty()
            && self.oxidizes_to.is_empty()
            && self.waxes_to.is_empty()
            && self.transformables.is_empty()
    }
    /// `neoforge:flammable`: the block's ignite and burn odds.
    pub fn flammable(&self, block: &str) -> Option<(i32, i32)> {
        self.flammable.get(block).copied()
    }
    /// `DataMapHooks.getNextOxidizedStage`: the block one oxidation step on.
    pub fn next_oxidation(&self, block: &str) -> Option<&str> {
        self.oxidizes_to.get(block).map(String::as_str)
    }
    /// `DataMapHooks.getPreviousOxidizedStage`: the block one step back (scraping).
    pub fn previous_oxidation(&self, block: &str) -> Option<&str> {
        self.scrapes_to.get(block).map(String::as_str)
    }
    /// `DataMapHooks.getBlockWaxed`: the block's waxed twin.
    pub fn waxed(&self, block: &str) -> Option<&str> {
        self.waxes_to.get(block).map(String::as_str)
    }
    /// `DataMapHooks.getBlockUnwaxed`: the block a waxed one unwaxes to.
    pub fn unwaxed(&self, block: &str) -> Option<&str> {
        self.unwaxes_to.get(block).map(String::as_str)
    }
    /// `neoforge:transformables`: the block `transformer` (`minecraft:axe`,
    /// `minecraft:hoe` or `minecraft:shovel`) turns `block` into, if a pack
    /// declared one. Lookup after vanilla is the caller's job.
    pub fn transformed(&self, block: &str, transformer: &str) -> Option<&str> {
        self.transformables.get(block).and_then(|entries| {
            entries
                .iter()
                .find(|(tool, _)| tool == transformer)
                .map(|(_, target)| target.as_str())
        })
    }
    /// Load errors from refused `neoforge:transformables` entries, each naming
    /// the entry. Empty when every entry decoded.
    pub fn transform_errors(&self) -> &[String] {
        &self.transform_errors
    }
    /// The first load error `decode_transformable` would record for this
    /// entry, or `None` when every tool in it is valid. Does not mutate
    /// any maps.
    pub fn transformable_error(
        key: &str,
        value: &Value,
        known: impl Fn(&str) -> bool,
    ) -> Option<String> {
        Self::default()
            .decode_transformable(key, value, &known)
            .into_iter()
            .next()
    }

    /// Validate one merged entry tool by tool, removing the tools that
    /// cannot load from a `{transformers: {...}}` value in place. Returns
    /// whether any tool survives, with one entry-naming error per refused
    /// tool: a later pack's broken hoe must not drop an earlier pack's
    /// valid axe for the same block from the synced snapshot.
    pub fn prune_invalid_transformable(
        key: &str,
        value: &mut Value,
        known: impl Fn(&str) -> bool,
    ) -> (bool, Vec<String>) {
        if tag_shaped(key) {
            return (
                false,
                vec![format!(
                    "neoforge:transformables {key}: tags cannot hold a Transformable"
                )],
            );
        }
        let source = full(key);
        if !known(&source) {
            return (
                false,
                vec![format!(
                    "neoforge:transformables {key}: source block is missing"
                )],
            );
        }
        let pairs = match transform_pairs(value, &source) {
            Ok(pairs) if !pairs.is_empty() => pairs,
            Ok(_) => {
                return (
                    false,
                    vec![format!(
                        "neoforge:transformables {key}: not a Transformable"
                    )],
                );
            }
            Err(why) => {
                return (false, vec![format!("neoforge:transformables {key}: {why}")]);
            }
        };
        let mut errors = Vec::new();
        let mut valid_tools = Vec::new();
        for (tool, target) in pairs {
            match validate_transform_pair(key, &tool, target, &known) {
                Ok(_) => valid_tools.push(tool),
                Err(why) => errors.push(why),
            }
        }
        if let Some(map) = value.get_mut("transformers").and_then(Value::as_object_mut) {
            map.retain(|tool, _| valid_tools.contains(tool));
        }
        (!valid_tools.is_empty(), errors)
    }

    /// These maps with `neoforge:transformables` (and its refused-entry
    /// errors) replaced by `other`'s, or cleared where `other` is none: the
    /// sibling maps stay, so a remote transformables sync cannot drop the
    /// locally installed flammable, oxidizables or waxables.
    pub fn with_transformables_of(&self, other: Option<&BlockMaps>) -> Self {
        let mut merged = self.clone();
        merged.transformables =
            other.map_or_else(Default::default, |other| other.transformables.clone());
        merged.transform_errors =
            other.map_or_else(Default::default, |other| other.transform_errors.clone());
        merged
    }

    fn decode_transformables<'a>(
        &mut self,
        transformables: impl IntoIterator<Item = (&'a str, &'a Value)>,
        known: &impl Fn(&str) -> bool,
    ) {
        for (key, value) in transformables {
            for why in self.decode_transformable(key, value, known) {
                log::error!("Horizon: {why}");
                self.transform_errors.push(why);
            }
        }
    }
    /// Decode one entry tool by tool: valid tools load, refused tools
    /// return one error each, so a merged entry keeps its valid tools.
    fn decode_transformable(
        &mut self,
        key: &str,
        value: &Value,
        known: &impl Fn(&str) -> bool,
    ) -> Vec<String> {
        if tag_shaped(key) {
            return vec![format!(
                "neoforge:transformables {key}: tags cannot hold a Transformable"
            )];
        }
        let source = full(key);
        if !known(&source) {
            return vec![format!(
                "neoforge:transformables {key}: source block is missing"
            )];
        }
        let pairs = match transform_pairs(value, &source) {
            Ok(pairs) if !pairs.is_empty() => pairs,
            Ok(_) => {
                return vec![format!(
                    "neoforge:transformables {key}: not a Transformable"
                )];
            }
            Err(why) => return vec![format!("neoforge:transformables {key}: {why}")],
        };
        let mut errors = Vec::new();
        let mut decoded = Vec::new();
        for (tool, target) in pairs {
            match validate_transform_pair(key, &tool, target, known) {
                Ok(pair) => decoded.push(pair),
                Err(why) => errors.push(why),
            }
        }
        if !decoded.is_empty() {
            let slot = self.transformables.entry(source).or_default();
            for (transformer, target) in decoded {
                if let Some(existing) = slot.iter_mut().find(|(held, _)| *held == transformer) {
                    existing.1 = target;
                } else {
                    slot.push((transformer, target));
                }
            }
        }
        errors
    }
}

fn tag_shaped(id: &str) -> bool {
    id.starts_with('#')
}

/// The transformer an `item` or transformer id names: `minecraft:axe` /
/// `axe`, or a tool item whose path ends in `_axe` / `_hoe` / `_shovel`.
fn transformer_of(item: &str) -> Option<&'static str> {
    let id = full(item);
    match id.as_str() {
        "minecraft:axe" => Some("minecraft:axe"),
        "minecraft:hoe" => Some("minecraft:hoe"),
        "minecraft:shovel" => Some("minecraft:shovel"),
        other if other.ends_with("_axe") => Some("minecraft:axe"),
        other if other.ends_with("_hoe") => Some("minecraft:hoe"),
        other if other.ends_with("_shovel") => Some("minecraft:shovel"),
        _ => None,
    }
}

/// One `(tool, target)` pair validated: the base transformer and the
/// full target id, or the entry-naming refusal for this tool alone.
fn validate_transform_pair(
    key: &str,
    tool: &str,
    target: Result<String, String>,
    known: &impl Fn(&str) -> bool,
) -> Result<(String, String), String> {
    let target = target.map_err(|why| format!("neoforge:transformables {key}: {why}"))?;
    if tag_shaped(tool) || tag_shaped(&target) {
        return Err(format!(
            "neoforge:transformables {key}: tags cannot hold a Transformable"
        ));
    }
    let Some(transformer) = transformer_of(tool) else {
        return Err(format!(
            "neoforge:transformables {key}: tool {tool} is not an axe, hoe or shovel"
        ));
    };
    let target = full(&target);
    if !known(&target) {
        return Err(format!(
            "neoforge:transformables {key}: target block {target} is missing"
        ));
    }
    Ok((transformer.to_owned(), target))
}

/// `(tool, target)` pairs from a Transformable value: the issue's
/// `{block, item}`, NeoForge's `{transformer, transform_data}`, or
/// `{transformers: {id: transform_data}}`. A target that cannot be read
/// refuses its own tool only, never the merged entry's other tools.
fn transform_pairs(
    value: &Value,
    source: &str,
) -> Result<Vec<(String, Result<String, String>)>, String> {
    if let (Some(block), Some(item)) = (value["block"].as_str(), value["item"].as_str()) {
        return Ok(vec![(item.to_owned(), Ok(block.to_owned()))]);
    }
    if let (Some(transformer), Some(data)) =
        (value["transformer"].as_str(), value.get("transform_data"))
    {
        let target = provider_target(&data["block_state_provider"], source);
        return Ok(vec![(transformer.to_owned(), target)]);
    }
    if let Some(map) = value["transformers"].as_object() {
        let mut pairs = Vec::new();
        for (transformer, data) in map {
            let target = provider_target(&data["block_state_provider"], source);
            pairs.push((transformer.clone(), target));
        }
        return Ok(pairs);
    }
    Err("not a Transformable".into())
}

fn provider_target(provider: &Value, source: &str) -> Result<String, String> {
    if let Some(id) = provider.as_str() {
        return Ok(id.to_owned());
    }
    if let Some(id) = provider.get("id").and_then(Value::as_str) {
        return Ok(id.to_owned());
    }
    if let Some(id) = provider
        .get("Name")
        .or_else(|| provider.get("name"))
        .and_then(Value::as_str)
    {
        return Ok(id.to_owned());
    }
    let kind = provider.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "minecraft:simple" | "simple" | "minecraft:simple_state_provider" => {
            let state = provider
                .get("state")
                .ok_or_else(|| "transform_data has no target block".to_owned())?;
            provider_target(state, source)
        }
        "minecraft:copy_properties" | "copy_properties" => {
            let inner = provider
                .get("source")
                .or_else(|| provider.get("state"))
                .ok_or_else(|| "transform_data has no target block".to_owned())?;
            provider_target(inner, source)
        }
        "minecraft:rule_based" | "rule_based" | "minecraft:rule_based_state_provider" => {
            rule_based_target(provider, source)
        }
        "" if provider.get("type").is_none() => Err("transform_data has no target block".into()),
        other => Err(format!("unsupported block_state_provider type {other}")),
    }
}

fn rule_based_target(provider: &Value, source: &str) -> Result<String, String> {
    let conditional = || "conditional block_state_provider is not supported".to_owned();
    let Some(rules) = provider.get("rules").and_then(Value::as_array) else {
        return Err(conditional());
    };
    if rules.is_empty() {
        return Err(conditional());
    }
    for rule in rules {
        let Some(predicate) = rule.get("if_true") else {
            return Err(conditional());
        };
        if !predicate_provably_true(predicate, source) {
            return Err(conditional());
        }
    }
    let then = rules[0]
        .get("then")
        .ok_or_else(|| "transform_data has no target block".to_owned())?;
    provider_target(then, source)
}

fn predicate_provably_true(predicate: &Value, source: &str) -> bool {
    let kind = predicate.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "minecraft:true" | "true" => true,
        "minecraft:matching_blocks" | "matching_blocks" => {
            if predicate.get("properties").is_some() || predicate.get("state").is_some() {
                return false;
            }
            // An offset tests a neighbouring block, which the source block
            // alone cannot prove; only an absent or zero offset is provable.
            if let Some(offset) = predicate.get("offset") {
                let zero = offset.as_array().is_some_and(|parts| {
                    parts.len() == 3 && parts.iter().all(|part| part.as_i64() == Some(0))
                });
                if !zero {
                    return false;
                }
            }
            blocks_include(predicate.get("blocks"), source)
        }
        "minecraft:any_of" | "any_of" => predicate_terms(predicate).is_some_and(|terms| {
            terms
                .iter()
                .any(|term| predicate_provably_true(term, source))
        }),
        "minecraft:all_of" | "all_of" => predicate_terms(predicate).is_some_and(|terms| {
            !terms.is_empty()
                && terms
                    .iter()
                    .all(|term| predicate_provably_true(term, source))
        }),
        _ => false,
    }
}

fn predicate_terms(predicate: &Value) -> Option<&Vec<Value>> {
    predicate
        .get("predicates")
        .or_else(|| predicate.get("terms"))
        .and_then(Value::as_array)
}

fn blocks_include(blocks: Option<&Value>, source: &str) -> bool {
    match blocks {
        Some(Value::String(id)) => full(id) == source,
        Some(Value::Array(ids)) => ids
            .iter()
            .any(|id| id.as_str().is_some_and(|id| full(id) == source)),
        _ => false,
    }
}

/// The open world's maps on [`Behaviours`]: replaced whole by each data load.
#[derive(Default)]
pub(super) struct Slot(RwLock<Option<Arc<BlockMaps>>>);

impl Behaviours {
    /// Install the open world's NeoForge block maps, replacing the last
    /// load's; `None` where its packs give none.
    pub fn set_block_maps(&self, maps: Option<Arc<BlockMaps>>) {
        *self
            .block_maps
            .0
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = maps;
    }
    /// The installed maps. Take them once per operation and reuse them.
    pub fn block_maps(&self) -> Option<Arc<BlockMaps>> {
        self.block_maps
            .0
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
    /// `read` over the installed maps without taking a reference count: the
    /// per-block readers' path, one uncontended lock read when none are installed.
    pub(crate) fn read_block_maps<R>(
        &self,
        read: impl FnOnce(&BlockMaps) -> Option<R>,
    ) -> Option<R> {
        self.block_maps
            .0
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_deref()
            .and_then(read)
    }
    /// `HoneycombItem.getWaxed` through `DataMapHooks.getBlockWaxed`: the
    /// `neoforge:waxables` twin of `state`'s block, its properties kept; none
    /// where the installed maps give the block none.
    pub fn mapped_waxed(&self, state: BlockStateId) -> Option<BlockStateId> {
        self.mapped(state, BlockMaps::waxed)
    }
    /// The axe's scrape through `DataMapHooks.getPreviousOxidizedStage`: the
    /// stage before `state`'s block in the derived `neoforge:oxidizables`
    /// inverse, its properties kept.
    pub fn mapped_scraped(&self, state: BlockStateId) -> Option<BlockStateId> {
        self.mapped(state, BlockMaps::previous_oxidation)
    }
    /// The axe's wax-off through `DataMapHooks.getBlockUnwaxed`: the block the
    /// derived `neoforge:waxables` inverse unwaxes `state`'s block to, its
    /// properties kept.
    pub fn mapped_unwaxed(&self, state: BlockStateId) -> Option<BlockStateId> {
        self.mapped(state, BlockMaps::unwaxed)
    }
    /// `neoforge:transformables`: the block `transformer` turns `state`'s block
    /// into, its properties kept. None where the installed maps leave it out.
    /// Vanilla `block_transformer` lookup runs first, so this is the append.
    pub fn mapped_transformed(
        &self,
        state: BlockStateId,
        transformer: &str,
    ) -> Option<BlockStateId> {
        self.read_block_maps(|maps| {
            let name = maps.transformed(self.table.name(state), transformer)?;
            let block = self.table.block_by_name(name)?;
            Some(self.table.with_properties_of(block, state))
        })
    }
    fn mapped(
        &self,
        state: BlockStateId,
        to: impl for<'m> Fn(&'m BlockMaps, &str) -> Option<&'m str>,
    ) -> Option<BlockStateId> {
        self.read_block_maps(|maps| {
            let block = self
                .table
                .block_by_name(to(maps, self.table.name(state))?)?;
            Some(self.table.with_properties_of(block, state))
        })
    }
    /// Whether `state` is a waxed block: vanilla's `waxed_` blocks, and every
    /// block the installed `neoforge:waxables` map waxes to.
    pub fn is_waxed(&self, state: BlockStateId) -> bool {
        let name = self.table.name(state);
        name.starts_with("minecraft:waxed_")
            || self
                .read_block_maps(|maps| maps.unwaxed(name).map(drop))
                .is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn values_decode_and_the_inverse_maps_follow() {
        let flammable = json!({"ignite_odds": 5, "burn_odds": 20});
        let bad = json!({"ignite_odds": 5});
        let oxidizes = json!({"next_oxidation_stage": "test:tin_dull"});
        let waxes = json!({"waxed": "test:waxed_tin"});
        let maps = BlockMaps::from_values(
            [("minecraft:stone", &flammable), ("minecraft:dirt", &bad)],
            [("test:tin", &oxidizes)],
            [("test:tin", &waxes)],
            |_| 0,
        );
        assert_eq!(maps.flammable("minecraft:stone"), Some((5, 20)));
        assert_eq!(maps.flammable("minecraft:dirt"), None);
        assert_eq!(maps.next_oxidation("test:tin"), Some("test:tin_dull"));
        assert_eq!(maps.previous_oxidation("test:tin_dull"), Some("test:tin"));
        assert_eq!(maps.waxed("test:tin"), Some("test:waxed_tin"));
        assert_eq!(maps.unwaxed("test:waxed_tin"), Some("test:tin"));
        assert!(!maps.is_empty() && BlockMaps::default().is_empty());
    }

    fn known_test_block(id: &str) -> bool {
        matches!(
            id,
            "test:example_log"
                | "test:stripped_example_log"
                | "test:other_stripped"
                | "test:example_dirt"
                | "test:example_farmland"
                | "test:example_path"
                | "minecraft:oak_log"
                | "minecraft:stripped_oak_log"
        )
    }

    #[test]
    fn transformable_values_decode_for_axe_hoe_and_shovel() {
        let axe = json!({"block": "test:stripped_example_log", "item": "minecraft:axe"});
        let hoe = json!({"block": "test:example_farmland", "item": "minecraft:hoe"});
        let shovel = json!({"block": "test:example_path", "item": "minecraft:shovel"});
        let maps = BlockMaps::from_loaded(
            [],
            [],
            [],
            [
                ("test:example_log", &axe),
                ("test:example_dirt", &hoe),
                ("test:example_dirt", &shovel),
            ],
            |_| 0,
            known_test_block,
        );
        assert_eq!(
            maps.transformed("test:example_log", "minecraft:axe"),
            Some("test:stripped_example_log")
        );
        assert_eq!(
            maps.transformed("test:example_dirt", "minecraft:hoe"),
            Some("test:example_farmland")
        );
        assert_eq!(
            maps.transformed("test:example_dirt", "minecraft:shovel"),
            Some("test:example_path")
        );
        assert!(maps.transform_errors().is_empty());
        assert!(!maps.is_empty());
    }

    #[test]
    fn a_later_transformable_for_the_same_block_and_tool_replaces_the_earlier() {
        let first = json!({"block": "test:stripped_example_log", "item": "minecraft:axe"});
        let later = json!({"block": "test:other_stripped", "item": "minecraft:axe"});
        let maps = BlockMaps::from_loaded(
            [],
            [],
            [],
            [("test:example_log", &first), ("test:example_log", &later)],
            |_| 0,
            known_test_block,
        );
        assert_eq!(
            maps.transformed("test:example_log", "minecraft:axe"),
            Some("test:other_stripped")
        );
        assert_eq!(
            maps.transformables.get("test:example_log").map(Vec::len),
            Some(1)
        );
    }

    #[test]
    fn a_tag_transformable_is_refused_and_other_entries_load() {
        let good = json!({"block": "test:stripped_example_log", "item": "minecraft:axe"});
        let tagged = json!({"block": "test:stripped_example_log", "item": "minecraft:axe"});
        let maps = BlockMaps::from_loaded(
            [],
            [],
            [],
            [("#minecraft:logs", &tagged), ("test:example_log", &good)],
            |_| 0,
            known_test_block,
        );
        assert_eq!(
            maps.transformed("test:example_log", "minecraft:axe"),
            Some("test:stripped_example_log")
        );
        assert_eq!(maps.transformed("minecraft:oak_log", "minecraft:axe"), None);
        assert!(
            maps.transform_errors()
                .iter()
                .any(|e| e.contains("#minecraft:logs")),
            "{:?}",
            maps.transform_errors()
        );
    }

    #[test]
    fn a_missing_transformable_target_is_refused_and_other_entries_load() {
        let good = json!({"block": "test:stripped_example_log", "item": "minecraft:axe"});
        let missing = json!({"block": "test:no_such_block", "item": "minecraft:hoe"});
        let maps = BlockMaps::from_loaded(
            [],
            [],
            [],
            [("test:example_dirt", &missing), ("test:example_log", &good)],
            |_| 0,
            known_test_block,
        );
        assert_eq!(
            maps.transformed("test:example_log", "minecraft:axe"),
            Some("test:stripped_example_log")
        );
        assert_eq!(maps.transformed("test:example_dirt", "minecraft:hoe"), None);
        assert!(
            maps.transform_errors()
                .iter()
                .any(|e| e.contains("test:example_dirt") && e.contains("test:no_such_block")),
            "{:?}",
            maps.transform_errors()
        );
    }

    #[test]
    fn reload_without_transformables_drops_mod_transforms() {
        let axe = json!({"block": "test:stripped_example_log", "item": "minecraft:axe"});
        let loaded = BlockMaps::from_loaded(
            [],
            [],
            [],
            [("test:example_log", &axe)],
            |_| 0,
            known_test_block,
        );
        assert_eq!(
            loaded.transformed("test:example_log", "minecraft:axe"),
            Some("test:stripped_example_log")
        );
        let reloaded = BlockMaps::from_loaded([], [], [], [], |_| 0, known_test_block);
        assert_eq!(
            reloaded.transformed("test:example_log", "minecraft:axe"),
            None
        );
        assert!(reloaded.is_empty());
    }

    #[test]
    fn neoforge_transformer_transform_data_shape_decodes() {
        let value = json!({
            "transformer": "minecraft:axe",
            "transform_data": {
                "block_state_provider": {
                    "type": "minecraft:rule_based",
                    "rules": [{
                        "if_true": {"type": "minecraft:matching_blocks", "blocks": "test:example_log"},
                        "then": {"type": "minecraft:copy_properties", "source": "test:stripped_example_log"}
                    }]
                }
            }
        });
        let maps = BlockMaps::from_loaded(
            [],
            [],
            [],
            [("test:example_log", &value)],
            |_| 0,
            known_test_block,
        );
        assert_eq!(
            maps.transformed("test:example_log", "minecraft:axe"),
            Some("test:stripped_example_log")
        );
    }

    #[test]
    fn a_rule_based_predicate_for_a_different_block_is_refused() {
        let value = json!({
            "transformer": "minecraft:axe",
            "transform_data": {
                "block_state_provider": {
                    "type": "minecraft:rule_based",
                    "rules": [{
                        "if_true": {"type": "minecraft:matching_blocks", "blocks": "test:example_dirt"},
                        "then": {"type": "minecraft:copy_properties", "source": "test:stripped_example_log"}
                    }]
                }
            }
        });
        let maps = BlockMaps::from_loaded(
            [],
            [],
            [],
            [("test:example_log", &value)],
            |_| 0,
            known_test_block,
        );
        assert_eq!(maps.transformed("test:example_log", "minecraft:axe"), None);
        assert!(
            maps.transform_errors()
                .iter()
                .any(|e| e.contains("test:example_log")),
            "{:?}",
            maps.transform_errors()
        );
    }

    #[test]
    fn a_rule_based_predicate_with_a_nonzero_offset_is_refused() {
        // The predicate names the source block, but the offset tests the
        // block above it, so it is not provably true for the source.
        let value = json!({
            "transformer": "minecraft:axe",
            "transform_data": {
                "block_state_provider": {
                    "type": "minecraft:rule_based",
                    "rules": [{
                        "if_true": {
                            "type": "minecraft:matching_blocks",
                            "blocks": "test:example_log",
                            "offset": [0, 1, 0]
                        },
                        "then": {"type": "minecraft:copy_properties", "source": "test:stripped_example_log"}
                    }]
                }
            }
        });
        let maps = BlockMaps::from_loaded(
            [],
            [],
            [],
            [("test:example_log", &value)],
            |_| 0,
            known_test_block,
        );
        assert_eq!(maps.transformed("test:example_log", "minecraft:axe"), None);
        assert!(
            maps.transform_errors()
                .iter()
                .any(|e| e.contains("test:example_log")),
            "{:?}",
            maps.transform_errors()
        );
    }

    #[test]
    fn a_rule_based_fallback_does_not_accept_a_non_provable_predicate() {
        let value = json!({
            "transformer": "minecraft:axe",
            "transform_data": {
                "block_state_provider": {
                    "type": "minecraft:rule_based",
                    "rules": [{
                        "if_true": {"type": "minecraft:matching_blocks", "blocks": "test:example_dirt"},
                        "then": {"type": "minecraft:copy_properties", "source": "test:stripped_example_log"}
                    }],
                    "fallback": "test:other_stripped"
                }
            }
        });
        let maps = BlockMaps::from_loaded(
            [],
            [],
            [],
            [("test:example_log", &value)],
            |_| 0,
            known_test_block,
        );
        assert_eq!(maps.transformed("test:example_log", "minecraft:axe"), None);
        assert!(
            maps.transform_errors()
                .iter()
                .any(|e| e.contains("test:example_log")),
            "{:?}",
            maps.transform_errors()
        );
    }

    #[test]
    fn a_weighted_or_unknown_provider_wrapping_a_state_is_refused() {
        let weighted = json!({
            "transformer": "minecraft:axe",
            "transform_data": {
                "block_state_provider": {
                    "type": "minecraft:weighted",
                    "entries": [{"data": {"Name": "test:stripped_example_log"}, "weight": 1}]
                }
            }
        });
        let unknown = json!({
            "transformer": "minecraft:axe",
            "transform_data": {
                "block_state_provider": {
                    "type": "minecraft:noise",
                    "state": {"Name": "test:stripped_example_log"}
                }
            }
        });
        for (key, value) in [
            ("test:example_log", &weighted),
            ("test:example_dirt", &unknown),
        ] {
            let maps = BlockMaps::from_loaded([], [], [], [(key, value)], |_| 0, known_test_block);
            assert_eq!(maps.transformed(key, "minecraft:axe"), None);
            assert!(
                maps.transform_errors().iter().any(|e| e.contains(key)),
                "{:?}",
                maps.transform_errors()
            );
        }
    }

    #[test]
    fn transformable_error_is_none_for_a_valid_entry_and_names_a_conditional_one() {
        let valid = json!({"block": "test:stripped_example_log", "item": "minecraft:axe"});
        let conditional = json!({
            "transformer": "minecraft:axe",
            "transform_data": {
                "block_state_provider": {
                    "type": "minecraft:rule_based",
                    "rules": [{
                        "if_true": {"type": "minecraft:matching_blocks", "blocks": "test:example_dirt"},
                        "then": {"type": "minecraft:copy_properties", "source": "test:stripped_example_log"}
                    }]
                }
            }
        });
        assert_eq!(
            BlockMaps::transformable_error("test:example_log", &valid, known_test_block),
            None
        );
        let error =
            BlockMaps::transformable_error("test:example_log", &conditional, known_test_block)
                .expect("conditional entry");
        assert!(error.contains("test:example_log"), "{error}");
    }

    #[test]
    fn a_shared_stage_scrapes_back_to_the_lowest_registry_id() {
        let to_dull = json!({"next_oxidation_stage": "test:dull"});
        let to_waxed = json!({"waxed": "test:waxed"});
        let rank = |block: &str| match block {
            "test:tin" => 7,
            "test:zinc" => 3,
            _ => 100,
        };
        // Whichever order the files list them, zinc (id 3) wins over tin (id 7).
        for (first, second) in [("test:tin", "test:zinc"), ("test:zinc", "test:tin")] {
            let maps = BlockMaps::from_values(
                [],
                [(first, &to_dull), (second, &to_dull)],
                [(first, &to_waxed), (second, &to_waxed)],
                rank,
            );
            assert_eq!(maps.previous_oxidation("test:dull"), Some("test:zinc"));
            assert_eq!(maps.unwaxed("test:waxed"), Some("test:zinc"));
            assert_eq!(maps.next_oxidation("test:tin"), Some("test:dull"));
        }
    }

    #[test]
    fn a_looping_oxidation_chain_loses_its_scraping_steps_at_load() {
        let next = |to: &str| json!({ "next_oxidation_stage": to });
        let (b, c, a, s) = (
            next("test:b"),
            next("test:c"),
            next("test:a"),
            next("test:self"),
        );
        // test:a -> b -> c -> a loops, test:self is its own next stage, test:d -> a does not.
        let maps = BlockMaps::from_values(
            [],
            [
                ("test:a", &b),
                ("test:b", &c),
                ("test:c", &a),
                ("test:self", &s),
                ("test:d", &a),
            ],
            [],
            |_| 0,
        );
        for block in ["test:a", "test:b", "test:c", "test:self"] {
            assert_eq!(maps.previous_oxidation(block), None, "{block}");
        }
        // Oxidizing still moves one step, so the loop only alternates.
        assert_eq!(maps.next_oxidation("test:c"), Some("test:a"));
        assert_eq!(maps.next_oxidation("test:self"), Some("test:self"));
        let (a, b) = ("test:a".to_owned(), "test:b".to_owned());
        let loops = cycles(&HashMap::from([(a.clone(), b.clone()), (b, a)]));
        assert_eq!(loops, [["test:a", "test:b"]]);
    }

    #[test]
    fn with_transformables_of_keeps_siblings_and_replaces_transformables() {
        let flammable = json!({"ignite_odds": 5, "burn_odds": 20});
        let oxidizes = json!({"next_oxidation_stage": "test:tin_dull"});
        let waxes = json!({"waxed": "test:waxed_tin"});
        let local_axe = json!({"block": "test:stripped_example_log", "item": "minecraft:axe"});
        let local_tag = json!({"block": "test:stripped_example_log", "item": "minecraft:axe"});
        let other_axe = json!({"block": "test:other_stripped", "item": "minecraft:axe"});
        let other_missing = json!({"block": "test:no_such_block", "item": "minecraft:hoe"});
        let local = BlockMaps::from_loaded(
            [("minecraft:stone", &flammable)],
            [("test:tin", &oxidizes)],
            [("test:tin", &waxes)],
            [
                ("test:example_log", &local_axe),
                ("#minecraft:logs", &local_tag),
            ],
            |_| 0,
            known_test_block,
        );
        let other = BlockMaps::from_loaded(
            [],
            [],
            [],
            [
                ("test:example_log", &other_axe),
                ("test:example_dirt", &other_missing),
            ],
            |_| 0,
            known_test_block,
        );
        let merged = local.with_transformables_of(Some(&other));
        assert_eq!(merged.flammable("minecraft:stone"), Some((5, 20)));
        assert_eq!(merged.next_oxidation("test:tin"), Some("test:tin_dull"));
        assert_eq!(merged.previous_oxidation("test:tin_dull"), Some("test:tin"));
        assert_eq!(merged.waxed("test:tin"), Some("test:waxed_tin"));
        assert_eq!(merged.unwaxed("test:waxed_tin"), Some("test:tin"));
        assert_eq!(
            merged.transformed("test:example_log", "minecraft:axe"),
            Some("test:other_stripped")
        );
        assert!(
            merged
                .transform_errors()
                .iter()
                .any(|e| e.contains("test:example_dirt")),
            "{:?}",
            merged.transform_errors()
        );
        assert!(
            !merged
                .transform_errors()
                .iter()
                .any(|e| e.contains("#minecraft:logs")),
            "{:?}",
            merged.transform_errors()
        );
        let cleared = local.with_transformables_of(None);
        assert_eq!(cleared.flammable("minecraft:stone"), Some((5, 20)));
        assert_eq!(cleared.next_oxidation("test:tin"), Some("test:tin_dull"));
        assert_eq!(
            cleared.previous_oxidation("test:tin_dull"),
            Some("test:tin")
        );
        assert_eq!(cleared.waxed("test:tin"), Some("test:waxed_tin"));
        assert_eq!(cleared.unwaxed("test:waxed_tin"), Some("test:tin"));
        assert_eq!(
            cleared.transformed("test:example_log", "minecraft:axe"),
            None
        );
        assert!(cleared.transform_errors().is_empty());
    }
}
