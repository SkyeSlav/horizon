//! Decorated pots answer `ITEMS` as a one-slot container on every side, matching
//! hopper insertion. Pending-loot pots answer nothing until unpacked, the same
//! gate `saved_pot_view` uses for hoppers and comparators.
use super::*;
use crate::game::{api_values::TryIntoApi, spill};
use horizon_client::{chunk::Chunk, items::ItemStack, save};
use horizon_core::{geometry::Direction, nbt::Tag, position::BlockPos};
use horizon_world::level::LevelAccess;
use mod_api::{ItemResource, run_transaction};

const POS: [i32; 3] = [2, 64, 2];

fn wheat(count: u32) -> ItemResource {
    ItemResource::of(
        &ItemStack::new("minecraft:wheat", count)
            .try_into_api()
            .unwrap(),
    )
}

fn carrot(count: u32) -> ItemResource {
    ItemResource::of(
        &ItemStack::new("minecraft:carrot", count)
            .try_into_api()
            .unwrap(),
    )
}

fn setup(game: &mut Game<'_>) {
    game.build_registries();
    game.set_allow_commands(true);
    for (x, z) in (-1..=1).flat_map(|x| (-1..=1).map(move |z| (x, z))) {
        let mut chunk = Chunk::empty(x, z);
        chunk.lit = true;
        game.world.chunks.insert((x, z), std::sync::Arc::new(chunk));
    }
    game.block_ticks
        .add_empty_chunk(horizon_core::position::ChunkPos::new(0, 0))
        .unwrap();
    assert!(game.run_command("setblock 2 64 2 minecraft:decorated_pot"));
}

fn saved_item(game: &Game<'_>, pos: [i32; 3]) -> Option<ItemStack> {
    let tag = spill::saved_entity(&game.world, pos)?;
    tag.get("item").and_then(save::item_from_nbt)
}

fn signal(game: &mut Game<'_>, pos: Pos) -> i32 {
    let state = game.world.block(pos.0, pos.1, pos.2);
    game.with_level(|_, level, _| {
        level.block_entity_analog_signal(BlockPos::new(pos.0, pos.1, pos.2), state, Direction::West)
    })
}

#[test]
#[ignore = "daily"]
fn items_answers_a_decorated_pot_on_every_side() {
    crate::game::native_entity_refs::tests::with_game(|game| {
        setup(game);
        let level = game.level("minecraft:overworld").unwrap();
        for side in [
            None,
            Some(Direction::Up),
            Some(Direction::Down),
            Some(Direction::North),
            Some(Direction::South),
            Some(Direction::West),
            Some(Direction::East),
        ] {
            let items = level
                .capability(game, &mod_api::ITEMS, POS, side)
                .unwrap_or_else(|| panic!("ITEMS on {side:?}"));
            assert_eq!(items.size(game), 1, "{side:?}");
        }
    });
}

#[test]
#[ignore = "daily"]
fn capability_insert_extract_follow_the_pot_and_its_comparator() {
    crate::game::native_entity_refs::tests::with_game(|game| {
        setup(game);
        let level = game.level("minecraft:overworld").unwrap();
        let items = level.capability(game, &mod_api::ITEMS, POS, None).unwrap();
        let wheat = wheat(1);
        assert_eq!(signal(game, (POS[0], POS[1], POS[2])), 0);
        run_transaction(game, |game, tx| {
            assert_eq!(items.insert(game, tx, 0, &wheat, 40), 40);
            Ok::<_, ()>(())
        })
        .unwrap();
        assert_eq!(saved_item(game, POS).map(|s| s.count), Some(40));
        assert_eq!(items.amount(game, 0), 40);
        assert_eq!(
            items.resource(game, 0).map(|r| {
                r.matches(&ItemStack::new("minecraft:wheat", 1).try_into_api().unwrap())
            }),
            Some(true)
        );
        // Vanilla lerpDiscrete(40/64, 0, 15) = floor(8.75) + 1 = 9.
        assert_eq!(signal(game, (POS[0], POS[1], POS[2])), 9);
        run_transaction(game, |game, tx| {
            assert_eq!(items.extract(game, tx, 0, &wheat, 15), 15);
            Ok::<_, ()>(())
        })
        .unwrap();
        assert_eq!(saved_item(game, POS).map(|s| s.count), Some(25));
        // Vanilla lerpDiscrete(25/64, 0, 15) = floor(5.46875) + 1 = 6.
        assert_eq!(signal(game, (POS[0], POS[1], POS[2])), 6);
        run_transaction(game, |game, tx| {
            assert_eq!(items.extract(game, tx, 0, &wheat, 25), 25);
            Ok::<_, ()>(())
        })
        .unwrap();
        assert!(saved_item(game, POS).is_none());
        assert_eq!(items.amount(game, 0), 0);
        assert_eq!(signal(game, (POS[0], POS[1], POS[2])), 0);
    });
}

#[test]
#[ignore = "daily"]
fn a_full_or_mismatched_pot_refuses_capability_inserts() {
    crate::game::native_entity_refs::tests::with_game(|game| {
        setup(game);
        assert!(
            game.run_command("data merge block 2 64 2 {item:{id:\"minecraft:wheat\",count:64}}")
        );
        let before = spill::saved_entity(&game.world, POS).unwrap();
        let level = game.level("minecraft:overworld").unwrap();
        let items = level.capability(game, &mod_api::ITEMS, POS, None).unwrap();
        let wheat = wheat(1);
        let carrot = carrot(1);
        run_transaction(game, |game, tx| {
            assert_eq!(items.insert(game, tx, 0, &wheat, 8), 0);
            assert_eq!(items.insert(game, tx, 0, &carrot, 8), 0);
            Ok::<_, ()>(())
        })
        .unwrap();
        assert_eq!(spill::saved_entity(&game.world, POS).unwrap(), before);
        assert_eq!(saved_item(game, POS).map(|s| s.count), Some(64));
        assert!(game.dropped.is_empty());
    });
}

#[test]
#[ignore = "daily"]
fn pot_fits_and_listing_reflect_the_saved_stack() {
    crate::game::native_entity_refs::tests::with_game(|game| {
        setup(game);
        assert!(
            game.run_command("data merge block 2 64 2 {item:{id:\"minecraft:wheat\",count:10}}")
        );
        let level = game.level("minecraft:overworld").unwrap();
        let items = level.capability(game, &mod_api::ITEMS, POS, None).unwrap();
        let wheat = wheat(1);
        let carrot = carrot(1);
        assert_eq!(items.capacity(game, 0, &wheat), 64);
        assert_eq!(items.amount(game, 0), 10);
        let storage = level
            .capability(game, &mod_api::STORAGE, POS, Some(Direction::East))
            .unwrap();
        assert_eq!(storage.amount(game, &wheat), Ok(10));
        assert_eq!(storage.space_for(game, &wheat), Ok(54));
        assert_eq!(storage.space_for(game, &carrot), Ok(0));
        let mut page = mod_api::StoragePage::new(8).unwrap();
        assert_eq!(storage.page(game, 0, &mut page), Ok(None));
        assert_eq!(page.entries().len(), 1);
        assert_eq!(page.entries()[0].1, 10);
        assert!(
            page.entries()[0]
                .0
                .matches(&ItemStack::new("minecraft:wheat", 1).try_into_api().unwrap())
        );
    });
}

#[test]
#[ignore = "daily"]
fn an_aborted_capability_write_restores_the_pot_stack() {
    crate::game::native_entity_refs::tests::with_game(|game| {
        setup(game);
        assert!(
            game.run_command("data merge block 2 64 2 {item:{id:\"minecraft:wheat\",count:7}}")
        );
        let before = spill::saved_entity(&game.world, POS).unwrap();
        let level = game.level("minecraft:overworld").unwrap();
        let items = level.capability(game, &mod_api::ITEMS, POS, None).unwrap();
        let wheat = wheat(1);
        let aborted: std::result::Result<(), ()> = run_transaction(game, |game, tx| {
            assert_eq!(items.insert(game, tx, 0, &wheat, 5), 5);
            assert_eq!(saved_item(game, POS).map(|s| s.count), Some(12));
            Err(())
        });
        assert!(aborted.is_err());
        assert_eq!(spill::saved_entity(&game.world, POS).unwrap(), before);
        assert_eq!(saved_item(game, POS).map(|s| s.count), Some(7));
    });
}

#[test]
#[ignore = "daily"]
fn a_pending_loot_pot_answers_no_item_capability_until_unpacked() {
    crate::game::native_entity_refs::tests::with_game(|game| {
        setup(game);
        assert!(game.run_command(
            "data merge block 2 64 2 {LootTable:\"minecraft:chests/spawn_bonus_chest\"}"
        ));
        let tag = spill::saved_entity(&game.world, POS).unwrap();
        assert!(matches!(tag.get("LootTable"), Some(Tag::String(_))));
        let level = game.level("minecraft:overworld").unwrap();
        for side in [None, Some(Direction::Up), Some(Direction::North)] {
            assert!(
                level.capability(game, &mod_api::ITEMS, POS, side).is_none(),
                "{side:?}"
            );
        }
        assert_eq!(
            game.level_has_item_capability(level, POS, None),
            Some(false),
            "presence follows the same pending-loot gate as lookup"
        );
        assert_eq!(signal(game, (POS[0], POS[1], POS[2])), 0);
    });
}

#[test]
#[ignore = "daily"]
fn storage_presence_and_coverage_agree_for_decorated_pots() {
    crate::game::native_entity_refs::tests::with_game(|game| {
        setup(game);
        assert!(
            game.run_command("data merge block 2 64 2 {item:{id:\"minecraft:wheat\",count:3}}")
        );
        let level = game.level("minecraft:overworld").unwrap();
        let storage = level
            .capability(game, &mod_api::STORAGE, POS, None)
            .unwrap();
        let wheat = wheat(1);
        assert_eq!(storage.amount(game, &wheat), Ok(3));
        let mut page = mod_api::StoragePage::new(8).unwrap();
        assert_eq!(storage.page(game, 0, &mut page), Ok(None));
        assert_eq!(page.entries()[0].1, 3);
        assert_eq!(game.level_has_item_capability(level, POS, None), Some(true));
        assert_eq!(
            game.level_has_item_capability(level, POS, Some(Direction::West)),
            Some(true)
        );
    });
}
