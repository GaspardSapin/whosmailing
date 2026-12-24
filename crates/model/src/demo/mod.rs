//! Deterministic demo generator (spec §6): realistic fake mailbox metadata for
//! up to millions of messages, bit-identical for the same seed and binary,
//! with or without feature `parallel`.

mod catalog;
mod dist;
mod rng;
mod rows;

use crate::attach::AttachTable;
use crate::model::Model;

/// Demo generation parameters.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase", default))]
pub struct DemoConfig {
    /// RNG seed.
    pub seed: u64,
    /// Number of messages.
    pub count: u32,
    /// "Today" as a UTC day number: last possible message day.
    pub today: u32,
    /// Account address (metadata for the store/CLI; the model does not use it).
    pub account: String,
}

/// Default demo seed: a fixed 64-bit constant (the demo data depends on it, so it never changes).
pub const DEFAULT_SEED: u64 = 0x4D41_494C_5343_414E;
/// Default "today": 2026-11-30.
pub const DEFAULT_TODAY: u32 = 20_787;
/// Name of the single demo mailbox (`src = 0`).
pub const DEMO_MAILBOX: &str = "[Gmail]/All Mail";

impl Default for DemoConfig {
    /// Seed [`DEFAULT_SEED`], 1,000,000 messages, today [`DEFAULT_TODAY`], `demo@gmail.com`.
    fn default() -> Self {
        Self {
            seed: DEFAULT_SEED,
            count: 1_000_000,
            today: DEFAULT_TODAY,
            account: "demo@gmail.com".to_owned(),
        }
    }
}

/// Generates a demo model: one mailbox (`src = 0`, [`DEMO_MAILBOX`]), `cfg.count`
/// rows, generation 0.
///
/// Distribution: 48 brands, ~52k long-tail senders and 30k personal contacts;
/// Zipf–Mandelbrot sender popularity; volume growing 22 %/year from 2011 to
/// `today`; ~10 % sent mail; ~15 % unread; ~19 % with attachments. Never panics.
pub fn generate(cfg: &DemoConfig) -> Model {
    generate_exec(cfg, true)
}

/// `generate` with an explicit execution mode (`parallel = false` forces the
/// sequential path; parity tests).
pub(crate) fn generate_exec(cfg: &DemoConfig, parallel: bool) -> Model {
    let count = cfg.count as usize;
    let mut model = Model::with_capacity(count);
    let mut rng = rng::Rng::new(cfg.seed);
    let cat = catalog::build(&mut model.dict, &mut rng);

    let ranked = dist::Alias::new(&dist::zipf_weights(cat.ranked.len(), 1.07, 6.0));
    let personal_recv = dist::Alias::new(&dist::zipf_weights(cat.personal.len(), 1.07, 1.0));
    let personal_sent = dist::Alias::new(&dist::zipf_weights(cat.personal.len(), 1.2, 1.0));
    let attach_kind = dist::Alias::new(&[45.0, 35.0, 8.0, 12.0]);

    model.cols.resize(count);
    let d = &model.dict;
    let ctx = rows::Ctx {
        cat: &cat,
        ranked,
        personal_recv,
        personal_sent,
        attach_kind,
        days: rows::DayMap::new(cfg.today),
        addr_domain: d.addr_domains(),
        addr_host: d.addr_hosts(),
        count: count.max(1),
        recent_from: cfg.today.saturating_sub(730),
        seed: cfg.seed,
    };
    let chunks = rows::chunks(&mut model.cols);

    #[cfg(feature = "parallel")]
    let per_chunk: Vec<_> = if parallel {
        use rayon::prelude::*;
        chunks
            .into_par_iter()
            .enumerate()
            .map(|(k, ch)| rows::fill_chunk(&ctx, k, ch))
            .collect()
    } else {
        chunks
            .into_iter()
            .enumerate()
            .map(|(k, ch)| rows::fill_chunk(&ctx, k, ch))
            .collect()
    };
    #[cfg(not(feature = "parallel"))]
    let per_chunk: Vec<_> = {
        let _ = parallel;
        chunks
            .into_iter()
            .enumerate()
            .map(|(k, ch)| rows::fill_chunk(&ctx, k, ch))
            .collect()
    };

    let n: usize = per_chunk.iter().map(Vec::len).sum();
    let mut table = AttachTable::with_capacity(n);
    for (row, s) in per_chunk.into_iter().flatten() {
        table.insert(row, s);
    }
    model.attach = table;
    model
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_equals_sequential() {
        let cfg = DemoConfig {
            count: 200_000,
            seed: 7,
            ..DemoConfig::default()
        };
        let a = generate_exec(&cfg, true);
        let b = generate_exec(&cfg, false);
        assert_eq!(a, b);
    }

    #[test]
    fn empty_and_tiny() {
        let m = generate(&DemoConfig {
            count: 0,
            ..DemoConfig::default()
        });
        assert_eq!(m.len(), 0);
        let m = generate(&DemoConfig {
            count: 1,
            today: 0,
            ..DemoConfig::default()
        });
        assert_eq!(m.len(), 1);
    }
}
