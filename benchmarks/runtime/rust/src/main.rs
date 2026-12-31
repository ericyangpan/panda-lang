use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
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

fn encode_batch<T: Serialize>(values: &[T], iterations: usize) {
    let mut total = 0usize;
    for _ in 1..iterations {
        total += serde_json::to_string(values).unwrap().len();
    }
    if iterations > 1 {
        println!("{total}");
    }
    println!("{}", serde_json::to_string(values).unwrap());
}

fn main() {
    let mut s = String::new();
    io::stdin().read_to_string(&mut s).unwrap();
    let mut args = std::env::args().skip(1);
    let mode = args.next();
    let iterations = args.next().map_or(1, |s| s.parse::<usize>().unwrap());
    if mode.as_deref() == Some("decode") {
        let mut sum = 0i64;
        for _ in 0..iterations {
            let events: Vec<Event> = serde_json::from_str(&s).unwrap();
            for event in &events {
                sum += event.city.len() as i64 + event.count;
                if event.live {
                    sum += 1;
                }
            }
        }
        println!("{sum}");
    } else if mode.as_deref() == Some("encode") {
        let cities = [
            "Zürich",
            "北京",
            "A \"quoted\" city",
            "São Paulo",
            "Bogotá",
            "Lima\nNorte",
        ];
        let n = s.parse::<usize>().unwrap();
        let mut events = Vec::with_capacity(n);
        for i in 0..n {
            events.push(Event {
                city: cities[i % cities.len()].to_owned(),
                count: i as i64 - 1,
                live: i % 3 == 0,
            });
        }
        encode_batch(&events, iterations);
    } else if mode.as_deref() == Some("encode-events") {
        let events: Vec<Event> = serde_json::from_str(&s).unwrap();
        encode_batch(&events, iterations);
    } else if mode.as_deref() == Some("integers") {
        let values: Vec<i64> = serde_json::from_str(&s).unwrap();
        encode_batch(&values, iterations);
    } else if s.is_empty() {
        println!("0");
    } else if s.starts_with('{') {
        let groups: BTreeMap<String, Vec<Event>> = serde_json::from_str(&s).unwrap();
        println!("{}", serde_json::to_string(&groups).unwrap());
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
