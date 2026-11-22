//! Which fabric worker serves a key.
//!
//! A registration belongs to one EFA device's domain, so a key served by one device and then another
//! registers its memory on both. Routing by key keeps a key's transfers on one device, and with them
//! its SET destinations, which the serving worker allocates in its own arena.

/// The device that owns `key`, one of `devices`.
///
/// valkey hands a module no hash of the key, so this hashes it with xxh3: on Graviton it measured
/// 2.5 ns for a 16-byte key and 3.6 ns at 17–32 bytes, ahead of an Fx multiply-rotate at every length.
/// Multiply-shift maps the hash onto the devices without a division.
pub(crate) fn owner(key: &[u8], devices: usize) -> usize {
    let hash = xxhash_rust::xxh3::xxh3_64(key);
    ((u128::from(hash) * devices as u128) >> 64) as usize
}

/// Walking from `owner`, the first of `servers` that isn't `busy`, or `owner` itself when every one
/// is: a deep backlog everywhere is no reason to give up the key's registrations.
pub(crate) fn pick<S>(servers: &[S], owner: usize, busy: impl Fn(&S) -> bool) -> Option<&S> {
    (0..servers.len())
        .filter_map(|step| servers.get((owner + step) % servers.len()))
        .find(|server| !busy(server))
        .or_else(|| servers.get(owner))
}

#[cfg(test)]
mod tests {
    use super::{owner, pick};

    /// Keys as cachecannon renders them: zero-padded hex ids.
    fn hex_key(id: usize) -> Vec<u8> {
        format!("{id:016x}").into_bytes()
    }

    #[test]
    fn a_key_always_lands_on_the_same_device() {
        for id in 0..1000 {
            let key = hex_key(id);
            assert_eq!(owner(&key, 2), owner(&key, 2));
            assert!(owner(&key, 3) < 3);
        }
        assert_eq!(0, owner(b"", 1));
    }

    /// Sequential ids differ only in their low hex digits, the case a weak hash fails.
    #[test]
    fn sequential_keys_spread_evenly() {
        for devices in [2usize, 3, 4] {
            let mut counts = vec![0usize; devices];
            for id in 0..12_000 {
                counts[owner(&hex_key(id), devices)] += 1;
            }
            let even = 12_000 / devices;
            for count in counts {
                assert!(
                    even * 9 / 10 < count && count < even * 11 / 10,
                    "{devices} devices: {count}"
                );
            }
        }
    }

    /// `(device, outstanding)`, busy past 4.
    fn chosen(devices: &[(usize, usize)], owner: usize) -> Option<usize> {
        pick(devices, owner, |(_, outstanding)| 4 < *outstanding).map(|(device, _)| *device)
    }

    #[test]
    fn a_busy_owner_hands_the_key_to_the_next_device() {
        let devices = [(0, 9), (1, 9), (2, 1), (3, 9)];
        assert_eq!(Some(2), chosen(&devices, 2), "an idle owner keeps its key");
        assert_eq!(Some(2), chosen(&devices, 0), "0 and 1 are busy, 2 is next");
        assert_eq!(
            Some(2),
            chosen(&devices, 3),
            "wraps from 3 through 0 and 1 to 2"
        );
        assert_eq!(
            Some(1),
            chosen(&[(0, 9), (1, 9)], 1),
            "all busy: the owner keeps it"
        );
        assert_eq!(None, chosen(&[], 0));
    }
}
