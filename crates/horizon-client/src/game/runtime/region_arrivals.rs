//! The entities on their way through a portal, in one list for the whole server.
//!
//! An entity that goes through a portal has left one level and is not in the other yet. It waits in memory, in the
//! game that will land it or in a queue on the way to that game, so no chunk holds it. [`ArrivalList`] holds it as
//! saved data from the moment it leaves until it lands, whichever game or queue has it, and the server's game
//! writes the list to `data/horizon_portal_arrivals.dat` with every save and at a stop.
//!
//! Each entry has a ticket, which its arrival carries. A game lands an arrival only by taking its entry off the
//! list ([`ArrivalList::land`]), so it lands once. When the watchdog lets a region go, what that region held gets
//! new tickets for the server's game ([`ArrivalList::take_over`]): the old copies, in a game that may still wake up,
//! are worth nothing.
//!
//! The entries and the queues are under one lock, so an arrival is never between them. The lock order is that of
//! every queue: the queue's lock, then the map of merged regions ([`Tasks::goes_to`](super::region_tasks::Tasks)).
//! Nothing else is locked under it. A tick without arrivals takes neither.
use super::nether_portal::ArrivalParcel;
use super::region_map::RegionId;
use horizon_core::fast_hash::FxHashMap;
use horizon_core::nbt::Tag;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// An arrival's entry in the list. The default one is no entry's: its arrival never lands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Ticket(u64);

struct Entry {
    /// The entity and its trip as the file keeps them (None: an entity a mod keeps out of saves).
    saved: Option<Tag>,
    /// The game that has it (None: it is queued for one).
    holder: Option<RegionId>,
}

#[derive(Default)]
struct State {
    last: u64,
    entries: BTreeMap<Ticket, Entry>,
    /// Arrivals sent to a game that has not taken them yet, oldest first.
    queues: FxHashMap<RegionId, Vec<ArrivalParcel>>,
    /// What the file held that this build cannot read: written back as it was.
    unknown: Vec<Tag>,
}

impl State {
    fn enter(&mut self, holder: RegionId, saved: Option<Tag>) -> Ticket {
        self.last += 1;
        let ticket = Ticket(self.last);
        let holder = Some(holder);
        self.entries.insert(ticket, Entry { saved, holder });
        ticket
    }

    /// `parcel` without the arrivals that are no longer on the list; the others are `holder`'s now.
    fn pass(&mut self, parcel: &mut ArrivalParcel, holder: Option<RegionId>) {
        parcel.retain(|ticket| match self.entries.get_mut(&ticket) {
            Some(entry) => {
                entry.holder = holder;
                true
            }
            None => false,
        });
    }
}

#[derive(Default)]
pub(super) struct ArrivalList {
    state: Mutex<State>,
    /// Parcels in the queues: a tick with none takes no lock.
    queued: AtomicUsize,
    /// The list is not what the file holds. A write that fails sets it again.
    changed: Arc<AtomicBool>,
}

fn let_go(abandoned: Option<&AtomicBool>) -> bool {
    abandoned.is_some_and(|a| a.load(Ordering::Acquire))
}

impl ArrivalList {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self) {
        self.changed.store(true, Ordering::Release);
    }

    /// An entity left its level in the game `holder`. A game the watchdog let go (`abandoned`) enters nothing: the
    /// ground it left is read from disk again, with the entity.
    pub(super) fn leave(
        &self,
        holder: RegionId,
        saved: Option<Tag>,
        abandoned: Option<&AtomicBool>,
    ) -> Ticket {
        let mut state = self.lock();
        if let_go(abandoned) {
            return Ticket::default();
        }
        self.change();
        state.enter(holder, saved)
    }

    /// The arrival with this ticket lands now, in the game that asks. False when it is not that game's to land.
    pub(super) fn land(&self, ticket: Ticket, abandoned: Option<&AtomicBool>) -> bool {
        let mut state = self.lock();
        // Read under the lock: `take_over` comes after the watchdog's mark, so what is left here is taken over.
        if let_go(abandoned) || state.entries.remove(&ticket).is_none() {
            return false;
        }
        self.change();
        true
    }

    /// `parcel` handed to the game `holder` directly, with both games at rest.
    pub(super) fn hold(&self, holder: RegionId, parcel: &mut ArrivalParcel) {
        self.lock().pass(parcel, Some(holder));
    }

    /// `parcel` queued for the game `to` names, which is asked under the lock.
    pub(super) fn send(&self, mut parcel: ArrivalParcel, to: impl FnOnce() -> RegionId) {
        let mut state = self.lock();
        state.pass(&mut parcel, None);
        if parcel.len() > 0 {
            state.queues.entry(to()).or_default().push(parcel);
            self.queued.fetch_add(1, Ordering::Release);
        }
    }

    /// The parcels queued for `game`, which holds them from now on.
    pub(super) fn take(&self, game: RegionId) -> Vec<ArrivalParcel> {
        if self.queued.load(Ordering::Acquire) == 0 {
            return Vec::new();
        }
        let mut state = self.lock();
        let mut parcels = state.queues.remove(&game).unwrap_or_default();
        self.queued.fetch_sub(parcels.len(), Ordering::Release);
        for parcel in &mut parcels {
            state.pass(parcel, Some(game));
        }
        parcels
    }

    /// What is queued for `from` is `to`'s now: the region merged into it, or is gone.
    pub(super) fn merge(&self, from: RegionId, to: RegionId) {
        let mut state = self.lock();
        if let Some(mut parcels) = state.queues.remove(&from) {
            state.queues.entry(to).or_default().append(&mut parcels);
        }
    }

    /// The watchdog let the region `gone` go: what it still held, as saved, with new tickets for the game `to`.
    /// Called after [`Self::merge`], when nothing can be queued for `gone` any more.
    pub(super) fn take_over(&self, gone: RegionId, to: RegionId) -> Vec<(Ticket, Tag)> {
        let mut state = self.lock();
        let held: Vec<Ticket> = (state.entries.iter())
            .filter(|(_, entry)| entry.holder == Some(gone))
            .map(|(&ticket, _)| ticket)
            .collect();
        let mut out = Vec::new();
        for ticket in held {
            // One a mod keeps out of saves is only in the lost game: it goes with it.
            if let Some(saved) = state.entries.remove(&ticket).and_then(|e| e.saved) {
                out.push((state.enter(to, Some(saved.clone())), saved));
            }
        }
        out
    }

    /// The saved arrivals `known`, read from the file for the game `holder`, and those this build cannot read.
    pub(super) fn load(&self, holder: RegionId, known: Vec<Tag>, unknown: Vec<Tag>) -> Vec<Ticket> {
        let mut state = self.lock();
        state.unknown.extend(unknown);
        (known.into_iter())
            .map(|saved| state.enter(holder, Some(saved)))
            .collect()
    }

    /// Everything the file has to hold, when that has changed since the last call.
    pub(super) fn to_save(&self) -> Option<Vec<Tag>> {
        if !self.changed.swap(false, Ordering::AcqRel) {
            return None;
        }
        let state = self.lock();
        let entries = state.entries.values().filter_map(|e| e.saved.as_ref());
        Some(entries.chain(&state.unknown).cloned().collect())
    }

    /// Set again by a write that failed, so that the next save tries again.
    pub(super) fn changed(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.changed)
    }

    /// The world starts over: nobody is on their way any more.
    pub(super) fn clear(&self) {
        let mut state = self.lock();
        state.entries.clear();
        state.queues.clear();
        state.unknown.clear();
        self.queued.store(0, Ordering::Release);
        self.change();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The watchdog marks a region before it takes over what it held: a region that wakes up in between may not
    /// land its arrival, nor enter one.
    #[test]
    fn a_region_marked_as_let_go_leaves_its_arrival_to_the_one_that_takes_over() {
        let list = ArrivalList::default();
        let abandoned = AtomicBool::new(false);
        let saved = Tag::Int(1);
        let old = list.leave(7, Some(saved.clone()), Some(&abandoned));
        abandoned.store(true, Ordering::Release);
        assert!(!list.land(old, Some(&abandoned)));
        let late = list.leave(7, Some(Tag::Int(2)), Some(&abandoned));
        list.merge(7, 0);
        let taken = list.take_over(7, 0);
        let [(new, tag)] = &taken[..] else {
            panic!("{taken:?}");
        };
        assert_eq!(tag, &saved);
        for ticket in [old, late] {
            assert!(!list.land(ticket, None), "a copy of the region's landed");
        }
        assert_eq!(list.to_save(), Some(vec![saved]));
        assert!(list.land(*new, None));
        assert!(!list.land(*new, None), "it landed twice");
        assert_eq!(list.to_save(), Some(Vec::new()));
    }
}
