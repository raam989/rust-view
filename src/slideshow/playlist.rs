//! The play order: which source index comes next, forwards and backwards.
//!
//! The playlist holds indices into the source list (the grid selection, the folder or the
//! search results), so the viewer can map them to files. Random order is a Fisher-Yates shuffle
//! with a tiny own xorshift generator (no `rand` crate): every item once per round, and the
//! first item of a new round never equals the last of the previous one.

/// Small xorshift64* generator. Not for cryptography, only for shuffling.
#[derive(Debug, Clone)]
pub struct XorShift {
    state: u64,
}

impl XorShift {
    pub fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 {
                0x9E37_79B9_7F4A_7C15
            } else {
                seed
            },
        }
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A number in `0..n` (n > 0). The tiny modulo bias is irrelevant for a slideshow.
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }
}

/// A seed from the clock (nanoseconds since the epoch).
pub fn time_seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1)
}

/// Fisher-Yates shuffle in place.
pub fn shuffle(items: &mut [usize], rng: &mut XorShift) {
    for i in (1..items.len()).rev() {
        let j = rng.below(i + 1);
        items.swap(i, j);
    }
}

#[derive(Debug, Clone)]
pub struct Playlist {
    /// The current round: source indices in play order.
    round: Vec<usize>,
    /// Position inside `round`.
    pos: usize,
    /// The next round, prepared as soon as the current one reaches its last item,
    /// so `peek_next` (for the preloader) tells the truth across the round boundary.
    next_round: Option<Vec<usize>>,
    random: bool,
    looping: bool,
    rng: XorShift,
}

impl Playlist {
    /// `len` items, starting at source index `start` (clamped). Sorted order plays
    /// `start, start+1, ...` and wraps to 0 when looping; random order shows `start` first and
    /// then the others shuffled.
    pub fn new(len: usize, start: usize, random: bool, looping: bool, seed: u64) -> Self {
        let mut rng = XorShift::new(seed);
        let start = if len == 0 { 0 } else { start.min(len - 1) };
        let (round, pos) = if random {
            let mut rest: Vec<usize> = (0..len).filter(|&i| i != start).collect();
            shuffle(&mut rest, &mut rng);
            let mut round = Vec::with_capacity(len);
            if len > 0 {
                round.push(start);
            }
            round.extend(rest);
            (round, 0)
        } else {
            ((0..len).collect(), start)
        };
        let mut list = Self {
            round,
            pos,
            next_round: None,
            random,
            looping,
            rng,
        };
        list.prepare_next_round();
        list
    }

    /// The source index shown now.
    pub fn current(&self) -> Option<usize> {
        self.round.get(self.pos).copied()
    }

    /// What `next` would give, without moving.
    pub fn peek_next(&self) -> Option<usize> {
        if self.pos + 1 < self.round.len() {
            return Some(self.round[self.pos + 1]);
        }
        if !self.looping || self.round.is_empty() {
            return None;
        }
        match &self.next_round {
            Some(r) => r.first().copied(),
            None => self.round.first().copied(),
        }
    }

    /// Moves forward. `None` at the end when not looping (the position stays).
    pub fn next(&mut self) -> Option<usize> {
        if self.pos + 1 < self.round.len() {
            self.pos += 1;
        } else if self.looping && !self.round.is_empty() {
            if let Some(r) = self.next_round.take() {
                self.round = r;
            }
            self.pos = 0;
        } else {
            return None;
        }
        self.prepare_next_round();
        self.current()
    }

    /// Moves back. `None` at the start when not looping. At the start of a looping random round
    /// it goes to the end of the same round (the history of earlier rounds is not kept).
    pub fn prev(&mut self) -> Option<usize> {
        if self.round.is_empty() {
            return None;
        }
        if self.pos > 0 {
            self.pos -= 1;
        } else if self.looping {
            self.pos = self.round.len() - 1;
            // The prepared next round was computed from this round's last item: still valid.
        } else {
            return None;
        }
        self.prepare_next_round();
        self.current()
    }

    /// Builds the next round once the current one stands on its last item.
    fn prepare_next_round(&mut self) {
        if !self.looping || self.round.is_empty() || self.pos + 1 != self.round.len() {
            return;
        }
        if self.next_round.is_some() {
            return;
        }
        let last = self.round[self.pos];
        let mut r = self.round.clone();
        if self.random {
            shuffle(&mut r, &mut self.rng);
            if r.len() > 1 && r[0] == last {
                let j = 1 + self.rng.below(r.len() - 1);
                r.swap(0, j);
            }
        } else {
            r.sort_unstable();
        }
        self.next_round = Some(r);
    }
}
