//! Keep scheduled work charged while a VM boots or a model is still
//! loading. Two passes can easily see the same host sample. A subsequent
//! sample may already include a completed allocation, so charging the
//! full hold against that reading again would count it twice.
use super::*;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Load {
    pub memory_mib: u64,
    pub disk_mib: u64,
}

#[derive(Debug, Clone, Default)]
struct Pool {
    held: u64,
    left: u64,
}

impl Pool {
    fn usable(&self, live: u64) -> u64 {
        // Bound by both the most recent reading and the unassigned
        // part of the budget that admitted the existing jobs.
        if self.held == 0 {
            live
        } else {
            live.min(self.left)
        }
    }
    fn debit(&mut self, live: u64, amount: u64) {
        if amount == 0 {
            return;
        }
        self.left = self.usable(live) - amount;
        self.held += amount;
    }
    fn credit(&mut self, amount: u64) {
        self.held -= amount;
        self.left += amount;
    }
}

#[derive(Clone, Default)]
pub(crate) struct Reservations {
    held: Map<Load>,
    memory: Pool,
    disk: Pool,
}

impl Reservations {
    pub fn fits(&self, key: &str, live: Load, need: Load) -> bool {
        !self.held.contains_key(key)
            && self.memory.usable(live.memory_mib) >= need.memory_mib
            && self.disk.usable(live.disk_mib) >= need.disk_mib
    }

    pub fn acquire(&mut self, key: &str, live: Load, need: Load) -> bool {
        if !self.fits(key, live, need) {
            return false;
        }
        if need != Load::default() {
            self.memory.debit(live.memory_mib, need.memory_mib);
            self.disk.debit(live.disk_mib, need.disk_mib);
            self.held.insert(key.into(), need);
        }
        true
    }
    pub fn release(&mut self, key: &str) {
        if let Some(need) = self.held.remove(key) {
            self.memory.credit(need.memory_mib);
            self.disk.credit(need.disk_mib);
        }
    }
    pub fn for_job(&self, key: &str) -> Option<Load> {
        self.held.get(key).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn load(memory_mib: u64, disk_mib: u64) -> Load {
        Load {
            memory_mib,
            disk_mib,
        }
    }

    #[test]
    fn unchanged_sample_cannot_fund_two_boots() {
        let mut pool = Reservations::default();
        let sample = load(4096, 8192);
        let job = load(3000, 5000);
        assert!(pool.acquire("first", sample, job));
        assert_eq!(pool.for_job("first"), Some(job));
        assert!(!pool.acquire("first", sample, load(1, 1)));
        assert!(!pool.acquire("second", sample, job));
        assert!(!pool.acquire("second", sample, load(1000, 3193)));
        assert!(!pool.acquire("second", sample, load(1097, 2000)));
        // A new sample that reflects the VM's actual allocations does not
        // charge them again. Neither failed request consumed any capacity.
        let after = load(1096, 3192);
        assert!(pool.acquire("second", after, after));
        assert!(pool.acquire("publisher", after, Load::default()));
        assert!(!pool.acquire("third", sample, load(1, 0)));
        pool.release("second");
        pool.release("second");
        assert!(!pool.acquire("third", sample, load(1097, 0)));
        pool.release("first");
        assert!(pool.acquire("third", load(8192, 16384), load(8192, 16384)));
    }

    #[test]
    fn live_shortfall_blocks_and_model_only_jobs_leave_disk_untouched() {
        let mut pool = Reservations::default();
        assert!(pool.acquire("connecting", load(6000, 0), load(1200, 0)));
        assert!(!pool.acquire("check", load(1200, 16000), load(1500, 1000)));
        assert!(pool.acquire("check", load(1500, 16000), load(1500, 12000)));
        assert!(!pool.acquire("next", load(9000, 16000), load(1, 1)));
        pool.release("connecting");
        assert!(!pool.acquire("next", load(4000, 16000), load(1000, 4001)));
        assert!(pool.acquire("next", load(4000, 16000), load(1000, 4000)));
        pool.release("check");
        pool.release("next");
        assert!(pool.held.is_empty());
    }
}
