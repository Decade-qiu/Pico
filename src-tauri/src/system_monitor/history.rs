// Keep scalar trends only. A new subscriber gets the entire window and subsequent
// frames get every new point, even when a slow source straddles a publish tick.
use super::{samples::network, Source};
use serde_json::{json, Value};
use std::collections::VecDeque;

#[derive(Default)]
struct Series {
    points: VecDeque<(i64, Value)>,
    pending: usize,
}
impl Series {
    fn push(&mut self, ts: i64, point: Value) {
        if self.points.back().is_some_and(|(last, _)| *last >= ts) {
            self.points.clear();
        }
        while self.points.len() >= 300
            || self
                .points
                .front()
                .is_some_and(|(first, _)| ts - first >= 300_000)
        {
            self.points.pop_front();
        }
        self.points.push_back((ts, point));
        self.pending = (self.pending + 1).min(self.points.len());
    }
    fn take(&mut self, full: bool) -> Value {
        let skip = if full {
            0
        } else {
            self.points.len() - self.pending
        };
        self.pending = 0;
        Value::Array(
            self.points
                .iter()
                .skip(skip)
                .map(|(_, v)| v.clone())
                .collect(),
        )
    }
}

#[derive(Default)]
pub(super) struct History {
    cpu: Series,
    memory: Series,
    network: Series,
}
impl History {
    pub fn record(&mut self, source: Source, sample: &Value) {
        let Some(ts) = sample["sampledAtMs"].as_i64() else {
            return;
        };
        let v = &sample["value"];
        match source {
            Source::Cpu => self.cpu.push(ts, json!([ts, v["busyPct"], null])),
            Source::Memory => {
                let pct = v["usedBytes"]
                    .as_f64()
                    .zip(v["totalBytes"].as_f64())
                    .filter(|(_, total)| *total > 0.)
                    .map(|(used, total)| 100. * used / total);
                self.memory.push(ts, json!([ts, pct, null]));
            }
            Source::Interfaces => {
                let mut rates = json!({});
                if let Some((down, up)) = network(v, None) {
                    rates[""] = json!([down, up]);
                }
                for row in v.as_array().into_iter().flatten() {
                    if let (Some(key), Some(down), Some(up)) = (
                        row["key"].as_str(),
                        row["down"].as_f64(),
                        row["up"].as_f64(),
                    ) {
                        rates[key] = json!([down, up]);
                    }
                }
                self.network.push(ts, Value::Array(vec![ts.into(), rates]));
            }
            _ => {}
        }
    }
    pub fn take(&mut self, full: bool) -> Value {
        let mut value = json!({"full":full});
        value["cpu"] = self.cpu.take(full);
        value["memory"] = self.memory.take(full);
        value["network"] = self.network.take(full);
        value
    }
}
