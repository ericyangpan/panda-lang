//! Versioned, deterministic generation and bounded reduction. Keep the
//! concrete arguments independent of the generator for long-lived replays.
use super::{Case, FailedAssertion, Result};
use serde::Serialize;
use wasmi::Val;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Domain {
    Int,
    Bool,
}

impl Domain {
    fn parse(self, raw: &str) -> Option<i64> {
        match self {
            Self::Int => raw.parse::<i64>().ok().filter(|n| n.to_string() == raw),
            Self::Bool => raw.parse::<bool>().ok().map(i64::from),
        }
    }

    fn display(self, value: i64) -> String {
        match self {
            Self::Int => value.to_string(),
            Self::Bool => (value != 0).to_string(),
        }
    }
}

pub(super) fn replay(domains: &[Domain], raw: &str) -> Option<Vec<i64>> {
    let values: Vec<_> = raw.split(',').collect();
    if domains.is_empty() || domains.len() != values.len() {
        return None;
    }
    domains
        .iter()
        .zip(values)
        .map(|(&d, v)| d.parse(v))
        .collect()
}

pub(super) fn wasm_args(domains: &[Domain], values: &[i64]) -> Vec<Val> {
    domains
        .iter()
        .zip(values)
        .map(|(&d, &v)| match d {
            Domain::Int => Val::I64(v),
            Domain::Bool => Val::I32(i32::from(v != 0)),
        })
        .collect()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Evidence {
    #[serde(skip_serializing_if = "Option::is_none")]
    seed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    generator_version: Option<u8>,
    replayed: bool,
    #[serde(flatten)]
    failure: Option<Counterexample>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Counterexample {
    original_input: Vec<String>,
    counterexample: Vec<String>,
    replay: String,
}

impl Evidence {
    pub(super) fn replay(&self) -> Option<&str> {
        self.failure.as_ref().map(|c| c.replay.as_str())
    }
}

pub(super) struct Run {
    pub case: Case,
    pub count: usize,
    pub evidence: Option<Evidence>,
}

const CASES: usize = 128;
const REDUCTIONS: usize = 256;
const EDGES: [i64; 9] = [0, 1, -1, i64::MIN, i64::MAX, 2, -2, 1 << 53, -(1 << 53)];

fn generate(domains: &[Domain], seed: u64) -> impl Iterator<Item = Vec<i64>> + '_ {
    let exhaustive =
        domains.len() <= CASES.ilog2() as usize && domains.iter().all(|d| *d == Domain::Bool);
    let count = if exhaustive {
        1 << domains.len()
    } else {
        CASES
    };
    let mut state = seed;
    (0..count).map(move |index| {
        domains
            .iter()
            .enumerate()
            .map(|(position, ty)| {
                if exhaustive {
                    return ((index >> position) & 1) as i64;
                }
                if index < 2 * EDGES.len() {
                    return match ty {
                        Domain::Int if index < EDGES.len() => EDGES[index],
                        Domain::Int => EDGES[(index + position) % EDGES.len()],
                        Domain::Bool => ((index + position) & 1) as i64,
                    };
                }
                // SplitMix64. Use only wrapping integer operations across hosts.
                state = state.wrapping_add(0x9E3779B97F4A7C15);
                let mut x = state;
                x = (x ^ (x >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
                x = (x ^ (x >> 27)).wrapping_mul(0x94D049BB133111EB);
                x ^= x >> 31;
                match ty {
                    Domain::Int => x as i64,
                    Domain::Bool => (x & 1) as i64,
                }
            })
            .collect()
    })
}

fn shrink(
    original: &[i64],
    case: &mut Case,
    run: &mut impl FnMut(&[i64]) -> Result<Case>,
) -> Result<Vec<i64>> {
    let mut best = original.to_vec();
    let site = |case: &Case| {
        case.result
            .as_ref()
            .err()
            .and_then(|e| e.downcast_ref::<FailedAssertion>())
            .map(|a| a.0)
    };
    let expected = site(case);
    // With no trap source location there is no sound way to identify the same trap.
    if expected.is_none() && case.result.is_err() {
        return Ok(best);
    }
    let mut remaining = REDUCTIONS;
    for i in 0..best.len() {
        let sign = best[i].signum();
        let mut lo = 0;
        let mut hi = best[i].unsigned_abs();
        while lo < hi && remaining > 0 {
            remaining -= 1;
            let mid = if lo == 0 { 0 } else { lo + (hi - lo) / 2 };
            let prior = best[i];
            best[i] = sign * mid as i64;
            let candidate = run(&best)?;
            let preserves = match expected {
                Some(at) => site(&candidate) == Some(at),
                None => candidate.result.is_ok() && candidate.assertions == 0,
            };
            if preserves {
                hi = mid;
                *case = candidate;
            } else {
                lo = mid + 1;
                best[i] = prior;
            }
        }
    }
    Ok(best)
}

pub(super) fn execute(
    name: &str,
    domains: &[Domain],
    seed: u64,
    input: Option<&[i64]>,
    mut run: impl FnMut(&[i64]) -> Result<Case>,
) -> Result<Run> {
    if domains.is_empty() {
        return Ok(Run {
            case: run(&[])?,
            count: 1,
            evidence: None,
        });
    }
    let mut evidence = Evidence {
        seed: input.is_none().then(|| seed.to_string()),
        generator_version: input.is_none().then_some(1),
        replayed: input.is_some(),
        failure: None,
    };
    let display = |values: &[i64]| -> Vec<String> {
        domains
            .iter()
            .zip(values)
            .map(|(&d, &v)| d.display(v))
            .collect()
    };
    let mut count = 0;
    let mut assertions = 0;
    for values in input
        .into_iter()
        .map(<[i64]>::to_vec)
        .chain(generate(domains, seed).take(if input.is_some() { 0 } else { CASES }))
    {
        count += 1;
        let mut case = run(&values)?;
        if case.result.is_err() || case.assertions == 0 {
            let best = if input.is_none() {
                shrink(&values, &mut case, &mut run)?
            } else {
                values.clone()
            };
            let counterexample = display(&best);
            evidence.failure = Some(Counterexample {
                original_input: display(&values),
                replay: format!("{name}={}", counterexample.join(",")),
                counterexample,
            });
            return Ok(Run {
                case,
                count,
                evidence: Some(evidence),
            });
        }
        assertions += case.assertions;
    }
    Ok(Run {
        case: Case {
            assertions,
            result: Ok(()),
        },
        count,
        evidence: Some(evidence),
    })
}

#[test]
fn generator_is_reproducible_seeded_and_preserves_edges() {
    let types = [Domain::Int, Domain::Bool, Domain::Int];
    let cases = |seed| generate(&types, seed).collect::<Vec<_>>();
    let a = cases(42);
    assert_eq!(a, cases(42));
    assert_ne!(a, cases(43));
    assert_eq!(a.len(), CASES);
    assert_eq!(a[3][0], i64::MIN);
    assert_eq!(a[4][0], i64::MAX);
    assert!(a.iter().all(|v| (0..=1).contains(&v[1])));
}
