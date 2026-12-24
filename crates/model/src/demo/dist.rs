//! Distributions for the demo generator: Walker/Vose alias table (O(1)
//! discrete sampling), Zipf–Mandelbrot weights, Irwin–Hall normal and log-normal.

use super::rng::Rng;

/// Walker alias table over `n` outcomes.
#[derive(Clone, Debug)]
pub(crate) struct Alias {
    prob: Vec<f64>,
    alias: Vec<u32>,
}

impl Alias {
    /// Builds the table from non-negative weights (Vose's method). All-zero or
    /// empty weights yield a uniform table (at least one outcome).
    pub(crate) fn new(weights: &[f64]) -> Self {
        let n = weights.len().max(1);
        let total: f64 = weights
            .iter()
            .copied()
            .filter(|w| w.is_finite() && *w > 0.0)
            .sum();
        let mut scaled: Vec<f64> = if total > 0.0 {
            weights
                .iter()
                .map(|&w| {
                    if w.is_finite() && w > 0.0 {
                        w * n as f64 / total
                    } else {
                        0.0
                    }
                })
                .collect()
        } else {
            vec![1.0; n]
        };
        scaled.resize(n, 0.0);
        let mut prob = vec![1.0; n];
        let mut alias: Vec<u32> = (0..n as u32).collect();
        let (mut small, mut large): (Vec<usize>, Vec<usize>) =
            (0..n).partition(|&i| scaled[i] < 1.0);
        while let (Some(s), Some(&l)) = (small.pop(), large.last()) {
            prob[s] = scaled[s];
            alias[s] = l as u32;
            scaled[l] = (scaled[l] + scaled[s]) - 1.0;
            if scaled[l] < 1.0 {
                large.pop();
                small.push(l);
            }
        }
        Self { prob, alias }
    }

    /// Draws one outcome index.
    #[inline]
    pub(crate) fn sample(&self, rng: &mut Rng) -> usize {
        let i = rng.below(self.prob.len() as u64) as usize;
        if rng.f64() < self.prob[i] {
            i
        } else {
            self.alias[i] as usize
        }
    }
}

/// Zipf–Mandelbrot weights `1 / (r + q)^s` for ranks `r = 1..=n`.
pub(crate) fn zipf_weights(n: usize, s: f64, q: f64) -> Vec<f64> {
    (1..=n).map(|r| 1.0 / (r as f64 + q).powf(s)).collect()
}

/// Approximately standard normal: sum of 12 uniforms minus 6 (Irwin–Hall).
#[inline]
pub(crate) fn normal(rng: &mut Rng) -> f64 {
    let mut s = 0.0;
    for _ in 0..12 {
        s += rng.f64();
    }
    s - 6.0
}

/// Log-normal draw with the given median and log-space standard deviation.
#[inline]
pub(crate) fn lognormal(rng: &mut Rng, median: f64, sigma: f64) -> f64 {
    median * (sigma * normal(rng)).exp()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alias_matches_weights() {
        let w = [1.0, 2.0, 3.0, 0.0, 4.0];
        let a = Alias::new(&w);
        let mut rng = Rng::new(9);
        let mut hist = [0u32; 5];
        let n = 200_000;
        for _ in 0..n {
            hist[a.sample(&mut rng)] += 1;
        }
        assert_eq!(hist[3], 0);
        for (i, &wi) in w.iter().enumerate() {
            let expect = wi / 10.0;
            let got = f64::from(hist[i]) / f64::from(n);
            assert!((got - expect).abs() < 0.01, "{i}: {got} vs {expect}");
        }
        let u = Alias::new(&[]);
        assert_eq!(u.sample(&mut rng), 0);
    }

    #[test]
    fn lognormal_median() {
        let mut rng = Rng::new(3);
        let mut v: Vec<f64> = (0..20_001)
            .map(|_| lognormal(&mut rng, 1000.0, 1.0))
            .collect();
        v.sort_by(f64::total_cmp);
        let med = v[10_000];
        assert!((900.0..1100.0).contains(&med), "{med}");
    }

    #[test]
    fn zipf_decreasing() {
        let w = zipf_weights(100, 1.07, 2.0);
        assert!(w.windows(2).all(|p| p[0] > p[1]));
    }
}
