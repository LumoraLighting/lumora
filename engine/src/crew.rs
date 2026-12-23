//! Divides work among the cores, for rigs that are too big for one.

use std::sync::OnceLock;
use std::thread;

/// More does not help, and the rest of the computer has things to do too.
const MOST: usize = 8;

fn cores() -> usize {
    static CORES: OnceLock<usize> = OnceLock::new();
    *CORES.get_or_init(|| thread::available_parallelism().map_or(1, |n| n.get().min(MOST)))
}

/// Do `work` for parts of `items`, and give the results in order. No part has
/// fewer than `least` items, because a thread costs time too.
pub fn split<T: Sync, R: Send>(
    items: &[T],
    least: usize,
    work: impl Fn(&[T]) -> R + Sync,
) -> Vec<R> {
    let parts = cores().min(items.len() / least.max(1)).max(1);
    if parts == 1 {
        return vec![work(items)];
    }
    let mut chunks = items.chunks(items.len().div_ceil(parts));
    let mine = chunks.next().unwrap_or_default();
    let work = &work;
    thread::scope(|scope| {
        let others: Vec<_> = chunks
            .map(|part| {
                let thread = thread::Builder::new().spawn_scoped(scope, move || work(part));
                (part, thread)
            })
            .collect();
        let mut out = vec![work(mine)];
        for (part, thread) in others {
            out.push(match thread {
                Ok(thread) => thread
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
                // The system has no more of them.
                Err(_) => work(part),
            });
        }
        out
    })
}

/// Drop something big without waiting for it.
pub fn drop_later<T: Send + 'static>(old: T) {
    // If there is no thread, it is dropped here.
    let _ = thread::Builder::new().spawn(move || drop(old));
}

#[cfg(test)]
mod tests {
    #[test]
    fn parts_come_back_in_order() {
        let items: Vec<u32> = (0..10_001).collect();
        for least in [0, 1, 700, 20_000] {
            let parts = super::split(&items, least, <[u32]>::to_vec);
            assert_eq!(parts.concat(), items);
        }
        assert_eq!(super::split(&[] as &[u8], 1, <[u8]>::len), [0]);
    }
}
