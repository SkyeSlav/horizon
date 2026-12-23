//! Entities of a chunk's stored record that are somewhere else now, taken out of it one by one: a vehicle and its
//! riders are one tree there, and only some of them may have moved on.
use super::{Tag, entity_nbt};
use horizon_client::fast_hash::FxHashSet;

/// The `stored` entities that are none of `elsewhere`, each UUID once: `elsewhere` then has theirs too.
///
/// Whoever rode an entity that is taken out stays, as an entity of its own with its own riders: vanilla saves a
/// rider's `Pos` in the world, not on its vehicle, and a vehicle that goes away only makes its riders get off
/// (`Entity.setRemoved`). An entity whose UUID does not read is kept.
pub(super) fn without(stored: Vec<Tag>, elsewhere: &mut FxHashSet<[i32; 4]>) -> Vec<Tag> {
    let mut out = Vec::with_capacity(stored.len());
    for tree in stored {
        let mut got_off = Vec::new();
        out.extend(rest_of(tree, elsewhere, &mut got_off));
        out.append(&mut got_off);
    }
    out
}

/// What is left of `tree` with its root, if that stays. The riders of those who do not are added to `got_off`.
fn rest_of(
    mut tree: Tag,
    elsewhere: &mut FxHashSet<[i32; 4]>,
    got_off: &mut Vec<Tag>,
) -> Option<Tag> {
    let stays = entity_nbt::uuid(&tree).is_none_or(|uuid| elsewhere.insert(uuid));
    if let Tag::Compound(c) = &mut tree
        && let Some(Tag::List(riders)) = c.get_mut(&"Passengers".into())
        && !riders.is_empty()
    {
        let mut rest = Vec::with_capacity(riders.len());
        for rider in std::mem::take(riders) {
            rest.extend(rest_of(rider, elsewhere, got_off));
        }
        if !stays {
            got_off.append(&mut rest);
        } else if rest.is_empty() {
            c.remove(&"Passengers".into());
        } else {
            *riders = rest;
        }
    }
    stays.then_some(tree)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HORSE: i32 = 1;
    const ZOMBIE: i32 = 2;
    const CHICKEN: i32 = 3;
    const COW: i32 = 4;

    /// A stored entity, with a field this code knows nothing of.
    fn entity(n: i32, riders: Vec<Tag>) -> Tag {
        let mut tag = Tag::compound([
            ("UUID", Tag::IntArray(vec![0, 0, 0, n])),
            ("kept", Tag::Int(n * 10)),
        ]);
        if let Tag::Compound(c) = &mut tag
            && !riders.is_empty()
        {
            c.insert("Passengers".into(), Tag::List(riders));
        }
        tag
    }

    /// A cow by itself, and a chicken on a zombie on a horse.
    fn record() -> Vec<Tag> {
        let zombie = entity(ZOMBIE, vec![entity(CHICKEN, vec![])]);
        vec![entity(COW, vec![]), entity(HORSE, vec![zombie])]
    }

    fn record_without(elsewhere: &[i32]) -> Vec<Tag> {
        without(
            record(),
            &mut elsewhere.iter().map(|&n| [0, 0, 0, n]).collect(),
        )
    }

    #[test]
    fn a_rider_that_moved_on_leaves_its_vehicles_stored() {
        let horse = entity(HORSE, vec![entity(ZOMBIE, vec![])]);
        assert_eq!(record_without(&[CHICKEN]), [entity(COW, vec![]), horse]);
    }

    #[test]
    fn a_vehicle_that_moved_on_leaves_its_riders_stored() {
        let zombie = entity(ZOMBIE, vec![entity(CHICKEN, vec![])]);
        assert_eq!(record_without(&[HORSE]), [entity(COW, vec![]), zombie]);
    }

    #[test]
    fn the_middle_of_a_stack_that_moved_on_leaves_the_other_two_stored() {
        assert_eq!(
            record_without(&[ZOMBIE]),
            [COW, HORSE, CHICKEN].map(|n| entity(n, vec![]))
        );
        // The chicken still rides the zombie, elsewhere.
        assert_eq!(
            record_without(&[ZOMBIE, CHICKEN]),
            [COW, HORSE].map(|n| entity(n, vec![]))
        );
    }

    #[test]
    fn a_record_nobody_left_stays_as_it_is() {
        assert_eq!(record_without(&[]), record());
        assert_eq!(record_without(&[99]), record());
        let mut no_uuid = record();
        no_uuid.push(Tag::compound([("kept", Tag::Int(1))]));
        no_uuid.push(Tag::compound([("Passengers", Tag::List(vec![]))]));
        assert_eq!(without(no_uuid.clone(), &mut FxHashSet::default()), no_uuid);
    }

    #[test]
    fn a_uuid_is_in_the_record_once() {
        let mut twice = record();
        twice.push(entity(ZOMBIE, vec![]));
        assert_eq!(without(twice, &mut FxHashSet::default()), record());
    }
}
