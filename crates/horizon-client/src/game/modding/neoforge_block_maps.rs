//! NeoForge's built-in block data maps (`NeoForgeDataMaps`): `neoforge:flammable`,
//! `neoforge:oxidizables`, `neoforge:waxables` and `neoforge:transformables`,
//! merged from the world's data packs and mods' files as a mod's own data maps
//! are, and installed on the world's behaviours for fire spread, weathering,
//! scraping, waxing and tool transforms.
use super::Game;
use super::native_data_maps::{DataMapType, DataMaps, MapRegistries, WorldRegistries};
use horizon_world::level::BlockMaps;
use mod_api::{DataMapEntryKey, DataMapSync};
use serde_json::Value;
use std::sync::Arc;

/// The four maps' ids, all on `minecraft:block`.
const MAPS: [&str; 4] = [
    "neoforge:flammable",
    "neoforge:oxidizables",
    "neoforge:waxables",
    "neoforge:transformables",
];

/// The transformables type: literal keys so a `#tag` is refused rather than
/// expanded, and Optional sync so a remote client plays the same table.
pub(crate) fn transformables_type() -> DataMapType {
    DataMapType::new(MAPS[3], "minecraft:block")
        .entry_key(DataMapEntryKey::Literal)
        .sync(DataMapSync::Optional)
}

fn map_types() -> [DataMapType; 4] {
    [
        DataMapType::new(MAPS[0], "minecraft:block"),
        DataMapType::new(MAPS[1], "minecraft:block"),
        DataMapType::new(MAPS[2], "minecraft:block"),
        transformables_type(),
    ]
}

/// The maps of a world's tables' files; none where no pack gives a value. `rank` is a block's
/// registry id, which picks the block an inverse map gives back. `known` is
/// whether a block id is in the registry, for transformable source and target.
fn load(
    overlay: &horizon_world::loot::PackOverlay<'_>,
    registries: &dyn MapRegistries,
    rank: impl Fn(&str) -> u32,
    known: impl Fn(&str) -> bool,
) -> Option<Arc<BlockMaps>> {
    let types = map_types();
    let maps = DataMaps::load(&types, overlay, registries);
    maps_from_loaded(&maps, rank, known)
}

fn maps_from_loaded(
    maps: &DataMaps,
    rank: impl Fn(&str) -> u32,
    known: impl Fn(&str) -> bool,
) -> Option<Arc<BlockMaps>> {
    let values = |id| maps.json_values("minecraft:block", id);
    let json_transformables: Vec<_> = values(MAPS[3]).collect();
    let decoded_transformables;
    let transformables: Vec<(&str, &Value)> = if json_transformables.is_empty() {
        decoded_transformables = maps.json_values_from_decoded("minecraft:block", MAPS[3]);
        decoded_transformables
            .iter()
            .map(|(k, v)| (k.as_str(), v))
            .collect()
    } else {
        json_transformables
    };
    let block_maps = BlockMaps::from_loaded(
        values(MAPS[0]),
        values(MAPS[1]),
        values(MAPS[2]),
        transformables,
        rank,
        known,
    );
    (!block_maps.is_empty() || !block_maps.transform_errors().is_empty())
        .then(|| Arc::new(block_maps))
}

/// Merge a remote transformables sync into the locally installed maps:
/// transformables (and refused-entry errors) come from `synced`, siblings stay.
fn merged_remote_block_maps(
    local: Option<Arc<BlockMaps>>,
    synced: Option<Arc<BlockMaps>>,
) -> Option<Arc<BlockMaps>> {
    let merged = match (local, synced) {
        (Some(local), synced) => local.with_transformables_of(synced.as_deref()),
        (None, Some(synced)) => (*synced).clone(),
        (None, None) => return None,
    };
    (!merged.is_empty() || !merged.transform_errors().is_empty()).then(|| Arc::new(merged))
}

/// Decode installed maps from a client store that received synced data maps.
pub(crate) fn maps_from_synced(
    maps: &DataMaps,
    rank: impl Fn(&str) -> u32,
    known: impl Fn(&str) -> bool,
) -> Option<Arc<BlockMaps>> {
    maps_from_loaded(maps, rank, known)
}

impl Game<'_> {
    /// Install the open world's tables' block maps, replacing the last
    /// load's: none for a world without tables.
    pub(in crate::game) fn install_block_maps(&self) {
        let maps = self.world_tables.as_ref().and_then(|tables| {
            let overlay = horizon_world::loot::PackOverlay {
                conditions: &tables.conditions,
                files: &tables.files,
                hidden: &tables.filters,
            };
            let table = &self.res.behaviours().table;
            let rank = |block: &str| {
                table
                    .block_by_name(block)
                    .map_or(u32::MAX, |b| u32::from(b.0))
            };
            let known = |block: &str| table.block_by_name(block).is_some();
            // Tables and the registry generation are installed together before this call.
            // Use the same membership boundary as their staged data-map load.
            let registries = WorldRegistries::new(
                self.ui
                    .registries
                    .by_registry
                    .iter()
                    .map(|(registry, entries)| (registry.as_str(), entries.ids.as_slice())),
                self.mods.datapack_registries.as_deref(),
                &tables.items,
                &self.options.resources,
                &overlay,
            );
            load(&overlay, &registries, rank, known)
        });
        self.res.behaviours().set_block_maps(maps);
    }

    /// Install transformables a remote client received with the synced data
    /// maps: transformables replace, siblings stay. A joined server that
    /// sent no data-map sync clears the last world's transformables instead
    /// of leaving them stale.
    pub(in crate::game) fn install_remote_block_maps(&self) {
        let local = self.res.behaviours().block_maps();
        let table = &self.res.behaviours().table;
        let rank = |block: &str| {
            table
                .block_by_name(block)
                .map_or(u32::MAX, |b| u32::from(b.0))
        };
        let known = |block: &str| table.block_by_name(block).is_some();
        let synced = self
            .remote
            .as_ref()
            .and_then(|remote| remote.data_maps.as_ref())
            .and_then(|data_maps| maps_from_synced(data_maps, rank, known));
        self.res
            .behaviours()
            .set_block_maps(merged_remote_block_maps(local, synced));
    }

    /// Clear the installed transformables, keeping the sibling maps: on
    /// disconnect and world close, so no stale table outlives its world.
    pub(in crate::game) fn clear_transformables(&self) {
        let local = self.res.behaviours().block_maps();
        self.res
            .behaviours()
            .set_block_maps(merged_remote_block_maps(local, None));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn overlay_files(entries: Vec<(String, Vec<Vec<u8>>)>) -> Vec<(String, Vec<Vec<u8>>)> {
        entries
    }

    fn load_files(files: &[(String, Vec<Vec<u8>>)], ids: &[String]) -> Option<Arc<BlockMaps>> {
        let overlay = horizon_world::loot::PackOverlay {
            files,
            ..horizon_world::loot::PackOverlay::NONE
        };
        let items = horizon_client::items::Items::empty();
        let registries = WorldRegistries::new(
            [("minecraft:block", ids)],
            None,
            &items,
            std::path::Path::new(""),
            &overlay,
        );
        let known_ids: Vec<String> = ids.to_vec();
        load(
            &overlay,
            &registries,
            |_| 0,
            |block| known_ids.iter().any(|id| id == block),
        )
    }

    #[test]
    fn pack_files_give_the_block_maps() {
        let file = |value: serde_json::Value| vec![serde_json::to_vec(&value).unwrap()];
        let files = overlay_files(vec![
            (
                "data_maps/neoforge:block/flammable".to_owned(),
                file(json!({"values": {"minecraft:stone": {"ignite_odds": 5, "burn_odds": 20}}})),
            ),
            (
                "data_maps/neoforge:block/waxables".to_owned(),
                file(json!({"values": {"test:tin": {"waxed": "test:waxed_tin"}}})),
            ),
            (
                "data_maps/neoforge:block/transformables".to_owned(),
                file(
                    json!({"values": {"test:example_log": {"block": "test:stripped_example_log", "item": "minecraft:axe"}}}),
                ),
            ),
        ]);
        let ids = [
            "minecraft:stone",
            "test:tin",
            "test:waxed_tin",
            "test:example_log",
            "test:stripped_example_log",
        ]
        .map(String::from);
        let block_maps = load_files(&files, &ids).unwrap();
        assert_eq!(block_maps.flammable("minecraft:stone"), Some((5, 20)));
        assert_eq!(block_maps.waxed("test:tin"), Some("test:waxed_tin"));
        assert_eq!(block_maps.next_oxidation("test:tin"), None);
        assert_eq!(
            block_maps.transformed("test:example_log", "minecraft:axe"),
            Some("test:stripped_example_log")
        );
        let none = load(
            &horizon_world::loot::PackOverlay::NONE,
            &WorldRegistries::new(
                [("minecraft:block", ids.as_slice())],
                None,
                &horizon_client::items::Items::empty(),
                std::path::Path::new(""),
                &horizon_world::loot::PackOverlay::NONE,
            ),
            |_| 0,
            |_| true,
        );
        assert!(none.is_none());
    }

    #[test]
    fn later_pack_file_wins_the_same_block_and_tool() {
        let file = |value: serde_json::Value| serde_json::to_vec(&value).unwrap();
        let files = overlay_files(vec![(
            "data_maps/neoforge:block/transformables".to_owned(),
            vec![
                file(
                    json!({"values": {"test:example_log": {"block": "test:stripped_example_log", "item": "minecraft:axe"}}}),
                ),
                file(
                    json!({"values": {"test:example_log": {"block": "test:other_stripped", "item": "minecraft:axe"}}}),
                ),
            ],
        )]);
        let ids = [
            "test:example_log",
            "test:stripped_example_log",
            "test:other_stripped",
        ]
        .map(String::from);
        let block_maps = load_files(&files, &ids).unwrap();
        assert_eq!(
            block_maps.transformed("test:example_log", "minecraft:axe"),
            Some("test:other_stripped")
        );
    }

    #[test]
    fn a_tag_key_is_refused_and_other_transformables_load() {
        let file = |value: serde_json::Value| vec![serde_json::to_vec(&value).unwrap()];
        let files = overlay_files(vec![(
            "data_maps/neoforge:block/transformables".to_owned(),
            file(json!({"values": {
                "#minecraft:logs": {"block": "test:stripped_example_log", "item": "minecraft:axe"},
                "test:example_log": {"block": "test:stripped_example_log", "item": "minecraft:axe"}
            }})),
        )]);
        let ids = [
            "minecraft:oak_log",
            "test:example_log",
            "test:stripped_example_log",
        ]
        .map(String::from);
        let block_maps = load_files(&files, &ids).unwrap();
        assert_eq!(
            block_maps.transformed("test:example_log", "minecraft:axe"),
            Some("test:stripped_example_log")
        );
        assert_eq!(
            block_maps.transformed("minecraft:oak_log", "minecraft:axe"),
            None
        );
        assert!(
            block_maps
                .transform_errors()
                .iter()
                .any(|e| e.contains("#minecraft:logs")),
            "{:?}",
            block_maps.transform_errors()
        );
    }

    #[test]
    fn a_missing_target_is_refused_and_other_transformables_load() {
        let file = |value: serde_json::Value| vec![serde_json::to_vec(&value).unwrap()];
        let files = overlay_files(vec![(
            "data_maps/neoforge:block/transformables".to_owned(),
            file(json!({"values": {
                "test:example_dirt": {"block": "test:no_such_block", "item": "minecraft:hoe"},
                "test:example_log": {"block": "test:stripped_example_log", "item": "minecraft:axe"}
            }})),
        )]);
        let ids = [
            "test:example_dirt",
            "test:example_log",
            "test:stripped_example_log",
        ]
        .map(String::from);
        let block_maps = load_files(&files, &ids).unwrap();
        assert_eq!(
            block_maps.transformed("test:example_log", "minecraft:axe"),
            Some("test:stripped_example_log")
        );
        assert_eq!(
            block_maps.transformed("test:example_dirt", "minecraft:hoe"),
            None
        );
        assert!(
            block_maps
                .transform_errors()
                .iter()
                .any(|e| e.contains("test:example_dirt")),
            "{:?}",
            block_maps.transform_errors()
        );
    }

    #[test]
    fn reload_without_the_pack_drops_transformables() {
        let file = |value: serde_json::Value| vec![serde_json::to_vec(&value).unwrap()];
        let files = overlay_files(vec![(
            "data_maps/neoforge:block/transformables".to_owned(),
            file(
                json!({"values": {"test:example_log": {"block": "test:stripped_example_log", "item": "minecraft:axe"}}}),
            ),
        )]);
        let ids = ["test:example_log", "test:stripped_example_log"].map(String::from);
        let first = load_files(&files, &ids).unwrap();
        assert_eq!(
            first.transformed("test:example_log", "minecraft:axe"),
            Some("test:stripped_example_log")
        );
        let second = load_files(&[], &ids);
        assert!(second.is_none());
    }

    #[test]
    fn synced_transformables_match_the_server_table() {
        let file = |value: serde_json::Value| vec![serde_json::to_vec(&value).unwrap()];
        let files = overlay_files(vec![(
            "data_maps/neoforge:block/transformables".to_owned(),
            file(
                json!({"values": {"test:example_log": {"block": "test:stripped_example_log", "item": "minecraft:axe"}}}),
            ),
        )]);
        let overlay = horizon_world::loot::PackOverlay {
            files: &files,
            ..horizon_world::loot::PackOverlay::NONE
        };
        let ids = ["test:example_log", "test:stripped_example_log"].map(String::from);
        let items = horizon_client::items::Items::empty();
        let registries = WorldRegistries::new(
            [("minecraft:block", ids.as_slice())],
            None,
            &items,
            std::path::Path::new(""),
            &overlay,
        );
        let types = [transformables_type()];
        let server = DataMaps::load(&types, &overlay, &registries)
            .prepare_sync()
            .expect("sync");
        let snapshot = server.sync_snapshot().unwrap().expect("published");
        let encoded = snapshot.encode().expect("encodes");
        let client = DataMaps::from_synced(
            horizon_client::data_maps_net::SyncedDataMaps::decode(&encoded).unwrap(),
        );
        let known = |block: &str| ids.iter().any(|id| id == block);
        let server_maps = maps_from_loaded(&server, |_| 0, known).unwrap();
        let client_maps = maps_from_synced(&client, |_| 0, known).unwrap();
        assert_eq!(
            server_maps.transformed("test:example_log", "minecraft:axe"),
            Some("test:stripped_example_log")
        );
        assert_eq!(
            client_maps.transformed("test:example_log", "minecraft:axe"),
            server_maps.transformed("test:example_log", "minecraft:axe")
        );
    }

    #[test]
    fn sibling_maps_survive_a_remote_transformables_sync() {
        let file = |value: serde_json::Value| vec![serde_json::to_vec(&value).unwrap()];
        let local_files = overlay_files(vec![
            (
                "data_maps/neoforge:block/flammable".to_owned(),
                file(json!({"values": {"minecraft:stone": {"ignite_odds": 5, "burn_odds": 20}}})),
            ),
            (
                "data_maps/neoforge:block/oxidizables".to_owned(),
                file(json!({"values": {"test:tin": {"next_oxidation_stage": "test:tin_dull"}}})),
            ),
            (
                "data_maps/neoforge:block/waxables".to_owned(),
                file(json!({"values": {"test:tin": {"waxed": "test:waxed_tin"}}})),
            ),
            (
                "data_maps/neoforge:block/transformables".to_owned(),
                file(
                    json!({"values": {"test:example_log": {"block": "test:stripped_example_log", "item": "minecraft:axe"}}}),
                ),
            ),
        ]);
        let ids = [
            "minecraft:stone",
            "test:tin",
            "test:tin_dull",
            "test:waxed_tin",
            "test:example_log",
            "test:stripped_example_log",
            "test:other_log",
            "test:stripped_other_log",
        ]
        .map(String::from);
        let local = load_files(&local_files, &ids).unwrap();

        let synced_files = overlay_files(vec![(
            "data_maps/neoforge:block/transformables".to_owned(),
            file(
                json!({"values": {"test:other_log": {"block": "test:stripped_other_log", "item": "minecraft:axe"}}}),
            ),
        )]);
        let overlay = horizon_world::loot::PackOverlay {
            files: &synced_files,
            ..horizon_world::loot::PackOverlay::NONE
        };
        let items = horizon_client::items::Items::empty();
        let registries = WorldRegistries::new(
            [("minecraft:block", ids.as_slice())],
            None,
            &items,
            std::path::Path::new(""),
            &overlay,
        );
        let types = [transformables_type()];
        let server = DataMaps::load(&types, &overlay, &registries)
            .prepare_sync()
            .expect("sync");
        let snapshot = server.sync_snapshot().unwrap().expect("published");
        let encoded = snapshot.encode().expect("encodes");
        let client = DataMaps::from_synced(
            horizon_client::data_maps_net::SyncedDataMaps::decode(&encoded).unwrap(),
        );
        let known = |block: &str| ids.iter().any(|id| id == block);
        let synced = maps_from_synced(&client, |_| 0, known);

        let merged = merged_remote_block_maps(Some(local.clone()), synced).unwrap();
        assert_eq!(merged.flammable("minecraft:stone"), Some((5, 20)));
        assert_eq!(merged.next_oxidation("test:tin"), Some("test:tin_dull"));
        assert_eq!(merged.previous_oxidation("test:tin_dull"), Some("test:tin"));
        assert_eq!(merged.waxed("test:tin"), Some("test:waxed_tin"));
        assert_eq!(merged.unwaxed("test:waxed_tin"), Some("test:tin"));
        assert_eq!(
            merged.transformed("test:other_log", "minecraft:axe"),
            Some("test:stripped_other_log")
        );
        assert_eq!(
            merged.transformed("test:example_log", "minecraft:axe"),
            None
        );

        let kept = merged_remote_block_maps(Some(local), None).unwrap();
        assert_eq!(kept.flammable("minecraft:stone"), Some((5, 20)));
        assert_eq!(kept.next_oxidation("test:tin"), Some("test:tin_dull"));
        assert_eq!(kept.previous_oxidation("test:tin_dull"), Some("test:tin"));
        assert_eq!(kept.waxed("test:tin"), Some("test:waxed_tin"));
        assert_eq!(kept.unwaxed("test:waxed_tin"), Some("test:tin"));
        assert_eq!(kept.transformed("test:example_log", "minecraft:axe"), None);
    }

    #[test]
    fn a_refused_only_transformables_file_still_installs() {
        let file = |value: serde_json::Value| vec![serde_json::to_vec(&value).unwrap()];
        let tag_files = overlay_files(vec![(
            "data_maps/neoforge:block/transformables".to_owned(),
            file(json!({"values": {
                "#minecraft:logs": {"block": "test:stripped_example_log", "item": "minecraft:axe"}
            }})),
        )]);
        let ids = [
            "minecraft:oak_log",
            "test:example_dirt",
            "test:stripped_example_log",
        ]
        .map(String::from);
        let tag_maps = load_files(&tag_files, &ids).unwrap();
        assert_eq!(
            tag_maps.transformed("minecraft:oak_log", "minecraft:axe"),
            None
        );
        assert!(
            tag_maps
                .transform_errors()
                .iter()
                .any(|e| e.contains("#minecraft:logs")),
            "{:?}",
            tag_maps.transform_errors()
        );

        let missing_files = overlay_files(vec![(
            "data_maps/neoforge:block/transformables".to_owned(),
            file(json!({"values": {
                "test:example_dirt": {"block": "test:no_such_block", "item": "minecraft:hoe"}
            }})),
        )]);
        let missing_maps = load_files(&missing_files, &ids).unwrap();
        assert_eq!(
            missing_maps.transformed("test:example_dirt", "minecraft:hoe"),
            None
        );
        assert!(
            missing_maps
                .transform_errors()
                .iter()
                .any(|e| e.contains("test:example_dirt")),
            "{:?}",
            missing_maps.transform_errors()
        );
    }

    #[test]
    fn pack_files_merge_transformables_by_source_and_tool() {
        let file = |value: serde_json::Value| serde_json::to_vec(&value).unwrap();
        let files = overlay_files(vec![(
            "data_maps/neoforge:block/transformables".to_owned(),
            vec![
                file(
                    json!({"values": {"test:example_log": {"block": "test:stripped_example_log", "item": "minecraft:axe"}}}),
                ),
                file(
                    json!({"values": {"test:example_log": {"block": "test:example_farmland", "item": "minecraft:hoe"}}}),
                ),
                file(
                    json!({"values": {"test:example_log": {"block": "test:other_stripped", "item": "minecraft:axe"}}}),
                ),
            ],
        )]);
        let ids = [
            "test:example_log",
            "test:stripped_example_log",
            "test:other_stripped",
            "test:example_farmland",
        ]
        .map(String::from);
        let block_maps = load_files(&files, &ids).unwrap();
        assert_eq!(
            block_maps.transformed("test:example_log", "minecraft:axe"),
            Some("test:other_stripped")
        );
        assert_eq!(
            block_maps.transformed("test:example_log", "minecraft:hoe"),
            Some("test:example_farmland")
        );
        // The staged store and the synced snapshot carry the same merge.
        let overlay = horizon_world::loot::PackOverlay {
            files: &files,
            ..horizon_world::loot::PackOverlay::NONE
        };
        let items = horizon_client::items::Items::empty();
        let registries = WorldRegistries::new(
            [("minecraft:block", ids.as_slice())],
            None,
            &items,
            std::path::Path::new(""),
            &overlay,
        );
        let types = [transformables_type()];
        let server = DataMaps::load(&types, &overlay, &registries)
            .prepare_sync()
            .expect("sync");
        let snapshot = server.sync_snapshot().unwrap().expect("published");
        let encoded = snapshot.encode().expect("encodes");
        let client = DataMaps::from_synced(
            horizon_client::data_maps_net::SyncedDataMaps::decode(&encoded).unwrap(),
        );
        let known = |block: &str| ids.iter().any(|id| id == block);
        let server_maps = maps_from_loaded(&server, |_| 0, known).unwrap();
        let client_maps = maps_from_synced(&client, |_| 0, known).unwrap();
        for maps in [&server_maps, &client_maps] {
            assert_eq!(
                maps.transformed("test:example_log", "minecraft:axe"),
                Some("test:other_stripped")
            );
            assert_eq!(
                maps.transformed("test:example_log", "minecraft:hoe"),
                Some("test:example_farmland")
            );
        }
    }

    #[test]
    fn transformable_block_keys_normalize_before_packs_conflict() {
        let file = |value: serde_json::Value| serde_json::to_vec(&value).unwrap();
        let files = overlay_files(vec![(
            "data_maps/neoforge:block/transformables".to_owned(),
            vec![
                file(
                    json!({"values": {"example_log": {"block": "test:stripped_example_log", "item": "minecraft:axe"}}}),
                ),
                file(
                    json!({"values": {"minecraft:example_log": {"block": "test:example_farmland", "item": "minecraft:hoe"}}}),
                ),
            ],
        )]);
        let ids = [
            "minecraft:example_log",
            "test:stripped_example_log",
            "test:example_farmland",
        ]
        .map(String::from);
        let block_maps = load_files(&files, &ids).unwrap();
        assert_eq!(
            block_maps.transformed("minecraft:example_log", "minecraft:axe"),
            Some("test:stripped_example_log")
        );
        assert_eq!(
            block_maps.transformed("minecraft:example_log", "minecraft:hoe"),
            Some("test:example_farmland")
        );
        // A remove in either spelling takes the entry out.
        let removed = overlay_files(vec![(
            "data_maps/neoforge:block/transformables".to_owned(),
            vec![
                file(
                    json!({"values": {"minecraft:example_log": {"block": "test:stripped_example_log", "item": "minecraft:axe"}}}),
                ),
                file(json!({"values": {}, "remove": ["example_log"]})),
            ],
        )]);
        assert!(load_files(&removed, &ids).is_none());
    }

    #[test]
    fn a_broken_later_tool_keeps_the_valid_merged_tool() {
        // An earlier pack's valid axe merges with a later pack's hoe
        // whose target is missing: the hoe is refused alone, and the axe
        // survives on the server table and in the synced snapshot.
        let file = |value: serde_json::Value| serde_json::to_vec(&value).unwrap();
        let files = overlay_files(vec![(
            "data_maps/neoforge:block/transformables".to_owned(),
            vec![
                file(
                    json!({"values": {"test:example_log": {"block": "test:stripped_example_log", "item": "minecraft:axe"}}}),
                ),
                file(
                    json!({"values": {"test:example_log": {"block": "test:missing_farmland", "item": "minecraft:hoe"}}}),
                ),
            ],
        )]);
        let ids = ["test:example_log", "test:stripped_example_log"].map(String::from);
        let block_maps = load_files(&files, &ids).unwrap();
        assert_eq!(
            block_maps.transformed("test:example_log", "minecraft:axe"),
            Some("test:stripped_example_log")
        );
        assert_eq!(
            block_maps.transformed("test:example_log", "minecraft:hoe"),
            None
        );
        assert!(
            block_maps
                .transform_errors()
                .iter()
                .any(|e| e.contains("test:missing_farmland")),
            "{:?}",
            block_maps.transform_errors()
        );
        let overlay = horizon_world::loot::PackOverlay {
            files: &files,
            ..horizon_world::loot::PackOverlay::NONE
        };
        let items = horizon_client::items::Items::empty();
        let registries = WorldRegistries::new(
            [("minecraft:block", ids.as_slice())],
            None,
            &items,
            std::path::Path::new(""),
            &overlay,
        );
        let types = [transformables_type()];
        let mut server = DataMaps::load(&types, &overlay, &registries);
        let known = |block: &str| ids.iter().any(|id| id == block);
        let errors = server.retain_valid_transformables(known);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("test:missing_farmland"), "{errors:?}");
        let server_maps = maps_from_loaded(&server, |_| 0, known).unwrap();
        let server = server.prepare_sync().expect("sync");
        let snapshot = server.sync_snapshot().unwrap().expect("published");
        let encoded = snapshot.encode().expect("encodes");
        let client = DataMaps::from_synced(
            horizon_client::data_maps_net::SyncedDataMaps::decode(&encoded).unwrap(),
        );
        let client_maps = maps_from_synced(&client, |_| 0, known).unwrap();
        for maps in [&server_maps, &client_maps] {
            assert_eq!(
                maps.transformed("test:example_log", "minecraft:axe"),
                Some("test:stripped_example_log")
            );
            assert_eq!(maps.transformed("test:example_log", "minecraft:hoe"), None);
        }
    }

    #[test]
    fn invalid_transformables_drop_before_the_synced_snapshot() {
        let file = |value: serde_json::Value| vec![serde_json::to_vec(&value).unwrap()];
        let files = overlay_files(vec![(
            "data_maps/neoforge:block/transformables".to_owned(),
            file(json!({"values": {
                "test:example_log": {"block": "test:stripped_example_log", "item": "minecraft:axe"},
                "test:example_dirt": {"block": null, "item": "minecraft:hoe"},
                "test:other_log": {"block": "test:stripped_other_log", "item": "minecraft:axe", "extra": {"x": null}},
                "#minecraft:logs": {"block": "test:stripped_example_log", "item": "minecraft:axe"}
            }})),
        )]);
        let ids = [
            "minecraft:oak_log",
            "test:example_log",
            "test:stripped_example_log",
            "test:example_dirt",
            "test:other_log",
            "test:stripped_other_log",
        ]
        .map(String::from);
        let overlay = horizon_world::loot::PackOverlay {
            files: &files,
            ..horizon_world::loot::PackOverlay::NONE
        };
        let items = horizon_client::items::Items::empty();
        let registries = WorldRegistries::new(
            [("minecraft:block", ids.as_slice())],
            None,
            &items,
            std::path::Path::new(""),
            &overlay,
        );
        let types = [transformables_type()];
        let mut server = DataMaps::load(&types, &overlay, &registries);
        let known = |block: &str| ids.iter().any(|id| id == block);
        let errors = server.retain_valid_transformables(known);
        assert_eq!(errors.len(), 3, "{errors:?}");
        for key in ["test:example_dirt", "test:other_log", "#minecraft:logs"] {
            assert!(errors.iter().any(|e| e.contains(key)), "{errors:?}");
        }
        let server = server.prepare_sync().expect("sync after dropping invalid");
        let snapshot = server.sync_snapshot().unwrap().expect("published");
        let encoded = snapshot.encode().expect("encodes");
        let client = DataMaps::from_synced(
            horizon_client::data_maps_net::SyncedDataMaps::decode(&encoded).unwrap(),
        );
        let client_maps = maps_from_synced(&client, |_| 0, known).unwrap();
        assert_eq!(
            client_maps.transformed("test:example_log", "minecraft:axe"),
            Some("test:stripped_example_log")
        );
        assert_eq!(
            client_maps.transformed("test:other_log", "minecraft:axe"),
            None
        );
        assert_eq!(
            client_maps.transformed("test:example_dirt", "minecraft:hoe"),
            None
        );
    }
}
