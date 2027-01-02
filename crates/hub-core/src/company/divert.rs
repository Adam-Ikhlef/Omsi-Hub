//! A diversion in the game: the trips of the lines it is on are written again into the company's
//! Chrono folder (`ailist`) for the duty. A closed stop is passed (`[profile_otherstopping]` 2:
//! the route stays as it is), or another stop takes its place where the map has road links from
//! the stop before and to the stop after.

use std::collections::BTreeSet;
use std::path::Path;

use hub_omsi::timetable::{Timetable, Trip};

use super::ontime::Diversion;
use super::Company;

/// What a trip becomes: stops (by their place in it) with another id, and stops passed.
#[derive(Debug, Default, PartialEq)]
pub struct Change {
    pub replace: Vec<(usize, i64)>,
    pub pass: BTreeSet<usize>,
}

/// The change of `trip` on line `line` under the diversions `list`.
pub fn change(tt: &Timetable, trip: &Trip, line: &str, list: &[&Diversion]) -> Change {
    let linked = |a: i64, b: i64| tt.stn_links.iter().any(|l| l.from_id == a && l.to_id == b);
    let mut ids: Vec<i64> = trip.stops.iter().map(|s| s.id).collect();
    let mut out = Change::default();
    for i in 0..ids.len() {
        let closed = trip.stops[i].id;
        let Some(d) = list.iter().find(|d| d.on_line(line) && d.closed_ids.contains(&closed)) else { continue };
        let stop = d.replacement(line, closed);
        // (`[station]` stops are tied to the track: only passed; a stop already called at is not
        // called at twice)
        let fits = stop.is_some_and(|new| {
            trip.stops[i].track_index.is_none() && !ids.contains(&new) && !d.closed_ids.contains(&new) && (i == 0 || linked(ids[i - 1], new)) && (i + 1 == ids.len() || linked(new, ids[i + 1]))
        });
        match stop {
            Some(new) if fits => {
                ids[i] = new;
                out.replace.push((i, new));
            }
            _ => {
                out.pass.insert(i);
            }
        }
    }
    out
}

/// The trip file's text with the change made: everything else stays as the map's author wrote it.
pub fn edit(text: &str, change: &Change) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut stop = 0usize;
    let mut swap: Option<i64> = None;
    let mut in_profile = false;
    let passes = |out: &mut Vec<String>| {
        for i in &change.pass {
            out.extend(["[profile_otherstopping]".to_string(), i.to_string(), "2".to_string(), String::new()]);
        }
    };
    for line in text.lines() {
        let key = line.trim().to_ascii_lowercase();
        if key == "[profile]" {
            // (at a profile's end: a later entry of a stop wins)
            if in_profile {
                passes(&mut out);
            }
            in_profile = true;
        }
        if let Some(id) = swap.take() {
            out.push(id.to_string());
            continue;
        }
        if key == "[station_typ2]" || key == "[station]" {
            swap = change.replace.iter().find(|r| r.0 == stop).map(|r| r.1);
            stop += 1;
        }
        out.push(line.to_string());
    }
    if in_profile {
        out.push(String::new());
        passes(&mut out);
    }
    out.join("\r\n") + "\r\n"
}

/// Write the day's diverted trips into the Chrono folder `folder`: how many.
pub fn write(c: &Company, tt: &Timetable, date: &str, folder: &Path) -> Result<usize, String> {
    let list: Vec<&Diversion> = c.ontime.diversions.iter().filter(|d| d.on(date) && !d.closed_ids.is_empty()).collect();
    if list.is_empty() {
        return Ok(0);
    }
    let mut done = BTreeSet::new();
    let dir = folder.join("TTData");
    for line in &tt.lines {
        for name in line.tours.iter().flat_map(|t| t.trips.iter().map(|t| &t.trip)) {
            let Some(trip) = tt.trips.iter().find(|t| t.name.eq_ignore_ascii_case(name)) else { continue };
            if done.contains(&trip.name) {
                continue;
            }
            let change = change(tt, trip, &line.name, &list);
            if change.replace.is_empty() && change.pass.is_empty() {
                continue;
            }
            // (byte for byte but for what changes: the files are in the map's own code page)
            let bytes = std::fs::read(&trip.path).map_err(|e| format!("{}: {e}", trip.path.display()))?;
            let text: String = bytes.iter().map(|b| char::from(*b)).collect();
            let new: Vec<u8> = edit(&text, &change).chars().map(|c| c as u8).collect();
            let file = trip.path.file_name().ok_or("a trip without a file name")?;
            std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join(file), new)).map_err(|e| format!("{}: {e}", dir.display()))?;
            done.insert(trip.name.clone());
        }
    }
    Ok(done.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_stop_is_passed_or_replaced_in_the_file() {
        let text = "[trip]\r\n\r\n[station_typ2]\r\n1\r\n\r\n[station_typ2]\r\n2\r\n\r\n[profile]\r\nA\r\n9\r\n\r\n[profile]\r\nB\r\n8\r\n";
        let new = edit(text, &Change { replace: vec![(0, 7)], pass: BTreeSet::from([1]) });
        assert!(new.contains("[station_typ2]\r\n7\r\n") && new.contains("[station_typ2]\r\n2\r\n"));
        assert_eq!(new.matches("[profile_otherstopping]\r\n1\r\n2\r\n").count(), 2);
        assert!(new.find("otherstopping").unwrap() < new.rfind("[profile]").unwrap());
    }
}
