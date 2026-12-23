//! Portal arrivals between the games of a server with regions, and their file: what a world opened again after the
//! server died, or stopped, still has. The regions take their turns on the test's thread.
use super::*;
use crate::game::region_tasks::SERVER;
use crate::game::regions::{ResidentSet, SetShared, Slot, tests as regions_tests};
use horizon_client::chunk::Chunk;
use horizon_client::mobs::Mob;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

type Uuid = [i32; 4];
const REGION: super::super::region_map::RegionId = 7;

/// A server's game, and region 7 with the ground around chunk (0, 0).
fn with_region(
    test: impl FnOnce(&mut Game<'_>, Box<Game<'static>>, Arc<SetShared>) + Send + 'static,
) {
    crate::game::region_teleport_tests::on_server_stack(|| {
        regions_tests::region_of_two_far_players(|server, mut region, shared, _| {
            let world = tempfile::tempdir().unwrap();
            server.world_root = world.path().to_path_buf();
            region.dim = server.dim;
            region.save = Arc::clone(&server.save);
            region.world_root = server.world_root.clone();
            region.regions.tasks = Arc::clone(&server.regions.tasks);
            region.regions.global = Arc::clone(&server.regions.global);
            region.regions.link = server.regions.link.take();
            region.regions.worker = true;
            server.regions.worker = false;
            assert_eq!(server.regions.tasks.owner(server.dim, (0, 0)), SERVER);
            test(server, region, shared);
        });
    });
}

/// A new cow of `game` leaves through an End portal for the block (8, 70, 8) of `dim`: its UUID.
fn cow_leaves(game: &mut Game<'_>, id: u32, dim: Dim) -> Uuid {
    let uuid = [25473, 0, 0, id as i32];
    let cow = game.res.mob_types().get("minecraft:cow").unwrap().clone();
    let from = Vec3::new(40.5, 64.0, -24.5);
    game.mobs.push(Mob::new(id, cow, from, 0.0));
    game.persist.uuids.insert(id, uuid);
    let plan = Plan::end_portal(Dim::End, dim, BlockPos::new(8, 70, 8), 0.9, 1.4);
    let (tag, state) = game.take_vehicle_tree_transfer(id).unwrap();
    game.remove_portal_vehicle_tree(id);
    let state = TransferredArrivalState::VehicleTree(state);
    game.queue_arrival(plan, tag, Some(state), None, false);
    uuid
}

/// The server's save of the list, on the disk.
fn save(server: &mut Game<'_>) {
    server.save_portal_arrivals(true);
}

/// Which of these entities a game that opens the world now has on their way.
fn on_their_way(server: &mut Game<'_>, all: &[Uuid]) -> Vec<bool> {
    let mut opened = regions_tests::spare_game(server);
    opened.world_root = server.world_root.clone();
    opened.load_portal_arrivals();
    assert!(
        opened.portals.arrivals.len() <= all.len(),
        "one is there twice"
    );
    all.iter().map(|&u| opened.arrival_pending(u)).collect()
}

fn cows(game: &Game<'_>, uuid: Uuid) -> usize {
    let has = |m: &&Mob| game.persist.uuids.get(&m.id) == Some(&uuid);
    game.mobs.iter().filter(has).count()
}

/// How many copies of it the saved chunk of the exit has.
fn on_the_disk(game: &Game<'_>, uuid: Uuid) -> usize {
    game.save.flush().unwrap();
    let saved = game.save.try_load_entities(0, 0).unwrap();
    let same = |tag: &&Tag| horizon_client::entity_nbt::uuid(tag) == Some(uuid);
    saved.iter().filter(same).count()
}

/// The chunks around the exit are there and lit.
fn light_the_exit(game: &mut Game<'_>) {
    for z in -1..=1 {
        for x in -1..=1 {
            game.streaming
                .insert_remote(&mut game.world, Chunk::empty(x, z));
        }
    }
}

fn file(game: &Game<'_>) -> std::path::PathBuf {
    game.world_root.join("data/horizon_portal_arrivals.dat")
}

#[test]
#[ignore = "daily"]
fn an_arrival_a_region_waits_to_land_survives_a_crash_after_the_autosave() {
    with_region(|server, mut region, shared| {
        let uuid = cow_leaves(server, 930, server.dim);
        save(server);
        assert_eq!(on_their_way(server, &[uuid]), [true]);
        server.route_portal_arrivals(Some(&shared));
        region.run_region_tasks();
        assert!(!server.arrival_pending(uuid) && region.arrival_pending(uuid));
        save(server);
        assert_eq!(on_their_way(server, &[uuid]), [true]);
        // The region writes its part of a save, the cow lands, and only then the server writes the list.
        light_the_exit(&mut region);
        region.save_entities(true).unwrap();
        region.land_portal_arrivals();
        assert_eq!(cows(&region, uuid), 1);
        save(server);
        assert_eq!(on_the_disk(server, uuid), 0);
        assert_eq!(on_their_way(server, &[uuid]), [true]);
        // The next save has it with the region's entities.
        let set = ResidentSet {
            games: vec![Slot::new(region, REGION)],
            lent: Default::default(),
            shared,
        };
        server.regions.resident.insert(server.dim, set);
        server.save_game().unwrap();
        assert_eq!(on_the_disk(server, uuid), 1);
        assert_eq!(on_their_way(server, &[uuid]), [false]);
    });
}

/// Fails as the first entity joins the level.
#[derive(Default)]
struct FailsOnJoin(Arc<AtomicU32>);
#[mod_api::horizon_mod]
impl mod_api::Hooks for FailsOnJoin {
    fn entity_join_level(
        &self,
        _: &mut dyn mod_api::ServerHost,
        _: &mut mod_api::EntityJoinLevelEvent<'_>,
    ) -> mod_api::Flow {
        assert!(
            self.0.fetch_add(1, Ordering::Relaxed) > 0,
            "test: the region fails"
        );
        mod_api::Flow::Continue
    }
}

#[test]
#[ignore = "daily"]
fn an_arrival_whose_region_fails_as_it_lands_is_the_servers_again() {
    with_region(|server, mut region, shared| {
        let uuid = cow_leaves(server, 930, server.dim);
        server.route_portal_arrivals(Some(&shared));
        region.run_region_tasks();
        light_the_exit(&mut region);
        let calls = Arc::new(AtomicU32::new(0));
        let failing = Box::new(FailsOnJoin(Arc::clone(&calls)));
        let mods: mod_api::Mods = vec![mod_api::ModEntry::new("fails-on-join", failing)].into();
        mod_platform::testing::with_mods(mods, || {
            mod_api::__private::mark_game_thread();
            let lands = std::panic::AssertUnwindSafe(|| region.land_portal_arrivals());
            std::panic::catch_unwind(lands).unwrap_err();
        });
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        let slot = Slot::new(region, REGION);
        let mut set = ResidentSet {
            games: vec![slot],
            lent: Default::default(),
            shared,
        };
        let failed = set.games[0].game.take();
        server.let_region_go(&mut set, 0, failed, "its tick failed (test)");
        save(server);
        assert_eq!(on_their_way(server, &[uuid]), [true]);
        light_the_exit(server);
        server.land_portal_arrivals();
        assert_eq!(cows(server, uuid), 1);
    });
}

#[test]
#[ignore = "daily"]
fn a_save_whose_arrivals_file_is_not_written_fails() {
    with_region(|server, _region, _| {
        server.load_portal_arrivals();
        let uuid = cow_leaves(server, 930, Dim::Nether);
        // No rename replaces a folder.
        std::fs::create_dir_all(file(server).join("in the way")).unwrap();
        for _ in 0..2 {
            let error = server.save_game().unwrap_err().to_string();
            assert!(error.contains("horizon_portal_arrivals.dat"), "{error}");
        }
        assert!(server.world_root.join("level.dat").exists());
        std::fs::remove_dir_all(file(server)).unwrap();
        server.save_game().unwrap();
        assert_eq!(on_their_way(server, &[uuid]), [true]);
    });
}

/// What the last ticks before a stop sent to a region and to the server, which neither will take in a tick.
#[test]
#[ignore = "daily"]
fn a_stop_keeps_the_arrivals_and_runs_the_tasks_still_queued() {
    with_region(|server, mut region, shared| {
        let to_region = cow_leaves(server, 930, server.dim);
        server.route_portal_arrivals(Some(&shared));
        let to_server = cow_leaves(&mut region, 931, Dim::Nether);
        region.route_portal_arrivals(None);
        assert!(!server.has_portal_arrivals() && !region.has_portal_arrivals());
        let ran = Arc::new(AtomicU32::new(0));
        for game in [REGION, SERVER] {
            let ran = Arc::clone(&ran);
            server.regions.tasks.region(game, move |w| {
                assert_eq!(w.queue_id(), game);
                ran.fetch_add(1, Ordering::Relaxed);
            });
        }
        let set = ResidentSet {
            games: vec![Slot::new(region, REGION)],
            lent: Default::default(),
            shared,
        };
        server.regions.resident.insert(server.dim, set);
        server.stop_regions();
        save(server);
        assert_eq!(on_their_way(server, &[to_region, to_server]), [true; 2]);
        assert_eq!(ran.load(Ordering::Relaxed), 2);
    });
}

/// The region a raid was sent to is gone, and the server stops with another level in place.
#[test]
#[ignore = "daily"]
fn a_raid_still_queued_at_the_stop_goes_back_to_its_own_level() {
    with_region(|server, _region, shared| {
        let level = server.dim;
        server.load_raids();
        let raids = &mut server.raiding.raids;
        raids.create_or_extend([8, 64, 8], 2, None, 1);
        server.offer_level_owned(&shared);
        assert!(server.raiding.raids.map.is_empty(), "sent to its region");
        server.regions.tasks.merge_region(REGION, SERVER);

        server.enter_level(Dim::Nether).unwrap();
        server.stop_regions();
        assert_eq!(server.dim, Dim::Nether);
        assert!(server.raiding.raids.map.is_empty(), "a raid in the Nether");
        server.enter_level(level).unwrap();
        let raids = server.raiding.raids.map.values();
        assert_eq!(raids.map(|r| r.center).collect::<Vec<_>>(), [[8, 64, 8]]);
    });
}

#[test]
#[ignore = "daily"]
fn arrivals_of_a_region_the_watchdog_lets_go_land_once_though_it_wakes_up() {
    with_region(|server, mut region, shared| {
        let held = cow_leaves(server, 930, server.dim);
        server.route_portal_arrivals(Some(&shared));
        region.run_region_tasks();
        let queued = cow_leaves(server, 931, server.dim);
        server.route_portal_arrivals(Some(&shared));
        // Its thread holds its game: the slot has none.
        let mut slot = Slot::new(region, REGION);
        let mut region = slot.game.take().unwrap();
        let mut set = ResidentSet {
            games: vec![slot],
            lent: Default::default(),
            shared,
        };
        server.let_region_go(&mut set, 0, None, "its tick hangs (test)");
        save(server);
        assert_eq!(on_their_way(server, &[held, queued]), [true; 2]);

        // It wakes up in the middle of its tick, with its copy of the first and the exit's chunks lit.
        light_the_exit(&mut region);
        region.run_region_tasks();
        region.land_portal_arrivals();
        region.route_portal_arrivals(None);
        assert_eq!((cows(&region, held), cows(&region, queued)), (0, 0));

        server.run_region_tasks();
        light_the_exit(server);
        for _ in 0..2 {
            server.land_portal_arrivals();
            assert_eq!((cows(server, held), cows(server, queued)), (1, 1));
        }
        server.save_game().unwrap();
        assert_eq!(on_their_way(server, &[held, queued]), [false; 2]);
        std::mem::forget(region);
    });
}

/// A file from before the source fields loads, an entry whose level does not read or is not there goes back into the
/// file, and a file that does not read is kept beside the new one.
#[test]
#[ignore = "daily"]
fn the_arrivals_file_is_never_replaced_by_one_with_less() {
    with_region(|server, _region, _| {
        let old = cow_leaves(server, 930, server.dim);
        let mut entry = arrival_tag(&server.portals.arrivals[0]);
        let known = entry.clone();
        let mut elsewhere = entry.clone();
        if let (Tag::Compound(a), Tag::Compound(b)) = (&mut entry, &mut elsewhere) {
            a.insert("dimension".into(), Tag::Int(3));
            b.insert("dimension".into(), Tag::String("removed_mod:moon".into()));
        }
        let entries = Tag::List(vec![known, entry.clone(), elsewhere.clone()]);
        let root = Tag::compound([("arrivals", entries)]);
        horizon_client::save::write_dat(&file(server), root).unwrap();

        let mut opened = regions_tests::spare_game(server);
        opened.world_root = server.world_root.clone();
        let new = cow_leaves(&mut opened, 931, Dim::Nether);
        save(&mut opened);
        assert_eq!(on_their_way(server, &[old, new]), [true; 2]);
        let saved = horizon_client::save::read_dat(&file(server)).unwrap();
        let Some(Tag::List(entries)) = saved.get("arrivals") else {
            panic!("no list");
        };
        assert!(entries.contains(&entry), "the unknown entry is gone");
        assert!(entries.contains(&elsewhere), "the removed level's is gone");
        let left = entries
            .iter()
            .find(|e| e.get("from_dimension").is_some())
            .unwrap();
        assert_eq!(left.get("from_chunk_x"), Some(&Tag::Int(2)));
        assert_eq!(left.get("from_chunk_z"), Some(&Tag::Int(-2)));

        std::fs::write(file(server), b"not NBT").unwrap();
        let mut opened = regions_tests::spare_game(server);
        opened.world_root = server.world_root.clone();
        opened.load_portal_arrivals();
        save(&mut opened);
        assert_eq!(std::fs::read(file(server)).unwrap(), b"not NBT");
        let new = cow_leaves(&mut opened, 932, Dim::Nether);
        save(&mut opened);
        assert_eq!(on_their_way(server, &[new]), [true]);
        let kept = file(server).with_extension("dat.corrupt");
        assert_eq!(std::fs::read(kept).unwrap(), b"not NBT");
    });
}
