use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::{self, Read},
};

#[derive(Clone, Copy)]
struct Reading {
    site: i64,
    units: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
    city: String,
    count: i64,
    live: bool,
}

fn advance(steps: i64) -> i64 {
    let mut state = 7;
    for _ in 0..steps {
        state = state * 48271 % 2147483647;
    }
    state
}

fn summarize(size: i64) -> i64 {
    let mut rows = Vec::new();
    for index in 0..size {
        rows.push(Reading {
            site: index % 257,
            units: index * 37 % 1009,
        });
    }
    let snapshot = rows.clone();
    rows[0] = Reading { site: 0, units: 91 };
    let mut totals = HashMap::new();
    for row in snapshot {
        let before = *totals.get(&row.site).unwrap_or(&0);
        totals.insert(row.site, before + row.units);
    }
    let mut result = rows[0].units;
    for key in totals.keys() {
        result += totals[key] * (key + 1);
    }
    result
}

fn weighted(values: impl Iterator<Item = i64>) -> i64 {
    values
        .enumerate()
        .map(|(index, value)| value * (index as i64 + 1))
        .sum()
}

fn main() {
    let mut s = String::new();
    io::stdin().read_to_string(&mut s).unwrap();
    if s.is_empty() {
        println!("0");
    } else if s.starts_with("[{") {
        let events: Vec<Event> = serde_json::from_str(&s).unwrap();
        println!("{}", serde_json::to_string(&events).unwrap());
    } else if s.starts_with('[') {
        let mut numbers: Vec<i64> = serde_json::from_str(&s).unwrap();
        numbers.sort();
        println!("{}", weighted(numbers.into_iter()));
    } else if s.starts_with("words") {
        println!(
            "{}",
            weighted(s.split_whitespace().map(|word| word.len() as i64))
        );
    } else {
        let n: i64 = s.parse().unwrap();
        println!("{}", if n < 0 { advance(-n) } else { summarize(n) });
    }
}
