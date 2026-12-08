//! A quick hasher for the engine's own lookup tables, asked many times a
//! frame. Their keys are entity and texture ids, random already, and the
//! project's asset paths: never chosen to collide, so std's SipHash and its
//! defense against such keys only cost time.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

/// FxHash's mixing, eight bytes at a time.
#[derive(Default)]
pub(crate) struct FastHasher(u64);

impl FastHasher {
    fn mix(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

impl Hasher for FastHasher {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.mix(u64::from_le_bytes(word));
        }
    }

    fn write_u64(&mut self, n: u64) {
        self.mix(n);
    }

    fn write_usize(&mut self, n: usize) {
        self.mix(n as u64);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

/// A `HashMap` hashed with [`FastHasher`].
pub(crate) type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<FastHasher>>;

/// A `HashSet` hashed with [`FastHasher`].
pub(crate) type FastSet<T> = HashSet<T, BuildHasherDefault<FastHasher>>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn test_maps_find_what_they_hold() {
        let mut paths: FastMap<PathBuf, usize> = FastMap::default();
        let names = ["a.png", "assets/images/a.png", "assets/images/b.png", ""];
        for (index, name) in names.iter().enumerate() {
            paths.insert(PathBuf::from(name), index);
        }
        for (index, name) in names.iter().enumerate() {
            assert_eq!(paths.get(&PathBuf::from(name)), Some(&index));
        }
        assert_eq!(paths.get(&PathBuf::from("assets/images/c.png")), None);

        let ids: FastSet<uuid::Uuid> = (0..1000).map(|_| uuid::Uuid::new_v4()).collect();
        assert_eq!(ids.len(), 1000);
        assert!(ids.iter().all(|id| ids.contains(id)));
    }
}
