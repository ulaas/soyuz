//! The Sensors page: which sensors its filter shows, and whether there are more to show.

use soyuz_sysmon::{Frame, SensorRaw};

/// The sensors of `frame` whose name, group or id has every word of `filter`, in order.
pub fn shown<'a>(frame: &'a Frame, filter: &str) -> Vec<&'a SensorRaw> {
    let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
    frame.sensors.iter().filter(|s| has(&words, &[&s.label, &s.group, &s.id])).collect()
}

/// Whether a battery called `name` passes `filter`.
pub fn battery_shown(name: &str, filter: &str) -> bool {
    let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
    has(&words, &[name])
}

fn has(words: &[String], texts: &[&str]) -> bool {
    if words.is_empty() {
        return true;
    }
    let text = texts.join("\n").to_lowercase();
    words.iter().all(|w| text.contains(w.as_str()))
}

/// This system has detail sensors, so "show all sensors" changes something.
pub fn has_details(frame: &Frame) -> bool {
    frame.hidden_sensors > 0 || frame.sensors.iter().any(|s| s.detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_filter_wants_every_word_in_name_group_or_id() {
        let s = |group: &str, label: &str| SensorRaw { group: group.into(), label: label.into(), ..Default::default() };
        let f = Frame {
            sensors: vec![s("CPU", "CPU Die Max"), s("Fans", "Fan 1"), s("CPU", "P-cluster")],
            ..Default::default()
        };
        let labels = |q: &str| shown(&f, q).iter().map(|s| s.label.clone()).collect::<Vec<_>>();
        assert_eq!(labels("").len(), 3);
        assert_eq!(labels(" cpu  MAX"), ["CPU Die Max"]);
        assert_eq!(labels("cpu"), ["CPU Die Max", "P-cluster"]);
        assert!(labels("cpu fan").is_empty());
        assert!(battery_shown("Battery", "batt") && !battery_shown("Battery", "cpu"));
        assert!(!has_details(&f));
        assert!(has_details(&Frame { hidden_sensors: 3, ..Default::default() }));
    }
}
