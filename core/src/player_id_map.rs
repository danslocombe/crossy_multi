use serde::{Deserialize, Serialize};

use crate::PlayerId;

// The most players in a game, from anywhere (any mix of machines, bots included).
pub const MAX_PLAYERS : usize = 8;

// Something for each player in the game, by id. A player's id is whatever the layer above gives it (an owner: which
// machine and which of its players, packed into a byte), so ids are sparse; there are at most MAX_PLAYERS of them.
//
// MAX_PLAYERS buckets of (id, value), found by looking through them. A player keeps their bucket while they're in
// the map, a newcomer takes the first free one, and iteration is in bucket order: the order players step in, which
// decides who wins when two hop into the same place on the same tick.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerIdMap<T> {
    inner : Vec<Option<(PlayerId, T)>>,
}

impl<T> Default for PlayerIdMap<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> PlayerIdMap<T> {
    pub fn new() -> Self {
        let mut inner = Vec::with_capacity(MAX_PLAYERS);
        for _ in 0..MAX_PLAYERS {
            inner.push(None);
        }
        PlayerIdMap { inner }
    }

    pub fn from_definition(definition : Vec<(PlayerId, T)>) -> Self {
        let mut map = Self::new();
        for (id, x) in definition {
            map.set(id, x);
        }
        map
    }

    // The bucket a player is in, while they're in the map: 0 to MAX_PLAYERS - 1, the same for as long as they stay.
    pub fn bucket_of(&self, id : PlayerId) -> Option<usize> {
        for i in 0..self.inner.len() {
            if let Some((bucket_id, _)) = &self.inner[i] {
                if *bucket_id == id {
                    return Some(i);
                }
            }
        }
        None
    }

    // Replaces a player's value, or adds them in the first free bucket. Panics if the map is full: the rules
    // refuse players past MAX_PLAYERS before they get here (is_full).
    pub fn set(&mut self, id : PlayerId, x : T) {
        if let Some(i) = self.bucket_of(id) {
            self.inner[i] = Some((id, x));
            return;
        }
        for i in 0..self.inner.len() {
            if self.inner[i].is_none() {
                self.inner[i] = Some((id, x));
                return;
            }
        }
        panic!("more than {} players: can't add {:?}", MAX_PLAYERS, id);
    }

    pub fn remove(&mut self, id : PlayerId) {
        if let Some(i) = self.bucket_of(id) {
            self.inner[i] = None;
        }
    }

    pub fn get_mut(&mut self, id : PlayerId) -> Option<&mut T> {
        let i = self.bucket_of(id)?;
        match &mut self.inner[i] {
            Some((_, x)) => Some(x),
            None => None,
        }
    }

    pub fn get(&self, id : PlayerId) -> Option<&T> {
        let i = self.bucket_of(id)?;
        match &self.inner[i] {
            Some((_, x)) => Some(x),
            None => None,
        }
    }

    pub fn contains(&self, id : PlayerId) -> bool {
        self.bucket_of(id).is_some()
    }

    pub fn is_full(&self) -> bool {
        self.count_populated() >= MAX_PLAYERS
    }

    // The players' ids, in bucket order.
    pub fn valid_ids(&self) -> Vec<PlayerId> {
        let mut vec = Vec::with_capacity(MAX_PLAYERS);
        for bucket in self.inner.iter() {
            if let Some((id, _)) = bucket {
                vec.push(*id);
            }
        }
        vec
    }

    pub fn count_populated(&self) -> usize {
        let mut count = 0;
        for bucket in self.inner.iter() {
            if bucket.is_some() {
                count += 1;
            }
        }
        count
    }

    // In bucket order.
    pub fn iter(&self) -> PlayerIdMapIterator<'_, T> {
        self.into_iter()
    }
}

impl<T> PlayerIdMap<T> where T : Clone {
    // In bucket order.
    pub fn get_populated(&self) -> Vec<T> {
        let mut vec = Vec::with_capacity(MAX_PLAYERS);
        for bucket in self.inner.iter() {
            if let Some((_, x)) = bucket {
                vec.push(x.clone());
            }
        }
        vec
    }

    // A map with the same players in the same buckets as another, each with x.
    pub fn seed_from<U>(other : &PlayerIdMap<U>, x : T) -> PlayerIdMap<T> {
        let mut inner = Vec::with_capacity(MAX_PLAYERS);
        for bucket in other.inner.iter() {
            match bucket {
                Some((id, _)) => inner.push(Some((*id, x.clone()))),
                None => inner.push(None),
            }
        }
        PlayerIdMap { inner }
    }

    // Adds x for each player in another map but not in this one.
    pub fn seed_missing<U>(&mut self, other : &PlayerIdMap<U>, x : T) {
        for (id, _) in other.iter() {
            if !self.contains(id) {
                self.set(id, x.clone());
            }
        }
    }

    // Removes the players not in another map.
    pub fn intersect<U>(&mut self, other : &PlayerIdMap<U>) {
        for i in 0..self.inner.len() {
            let mut keep = false;
            if let Some((id, _)) = &self.inner[i] {
                keep = other.contains(*id);
            }
            if !keep {
                self.inner[i] = None;
            }
        }
    }
}

impl<T> PlayerIdMap<T> where T : Copy {
    pub fn get_copy(&self, id : PlayerId) -> Option<T> {
        match self.get(id) {
            Some(x) => Some(*x),
            None => None,
        }
    }
}

pub struct PlayerIdMapIterator<'a, T>
{
    i : usize,
    map : &'a PlayerIdMap<T>,
}

impl<'a, T> Iterator for PlayerIdMapIterator<'a, T> {
    type Item = (PlayerId, &'a T);

    fn next(&mut self) -> Option<Self::Item> {
        while self.i < self.map.inner.len() {
            let cur = self.i;
            self.i += 1;
            if let Some((id, x)) = &self.map.inner[cur] {
                return Some((*id, x));
            }
        }
        None
    }
}

impl<'a, T> IntoIterator for &'a PlayerIdMap<T> {
    type Item = (PlayerId, &'a T);
    type IntoIter = PlayerIdMapIterator<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        PlayerIdMapIterator {
            i : 0,
            map : self,
        }
    }
}

#[cfg(test)]
mod tests;
