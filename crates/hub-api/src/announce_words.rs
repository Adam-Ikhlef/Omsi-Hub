//! The announcement rules (when, only if, play), how a stop's name is spoken, and the sound.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The volume, and the wording and chime of before the rules (read once to make them).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub volume: f64,
    pub chime: bool,
    pub line: String,
    pub next: String,
    pub next_last: String,
    pub here: String,
    pub here_last: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { volume: 1.0, chime: true, line: String::new(), next: String::new(), next_last: String::new(), here: String::new(), here_last: String::new() }
    }
}

/// One thing played: a chime, a sentence or a pause.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Part {
    pub kind: String,
    pub text: String,
    pub seconds: f64,
    /// The sentence's language (only English so far).
    pub language: String,
}

/// When (`trigger`: trip_start, depart, before, arrive), only if, and what is played.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Rule {
    pub id: String,
    pub name: String,
    pub on: bool,
    pub trigger: String,
    /// Metres before the stop ("before").
    pub distance: u32,
    pub line: String,
    pub stop: String,
    /// "any", "first", "last" or "not_last": which stop of the trip.
    pub at: String,
    pub diversion: bool,
    /// Only on maps whose folder holds this (empty: any).
    pub map: String,
    /// The keys of a "hotkey" rule, as openOMSI writes them ("F10", "Ctrl+KeyH").
    pub key: String,
    pub parts: Vec<Part>,
}

/// The five built-in announcements, with the player's earlier wording where there is one.
pub fn built_in(s: &Settings) -> Vec<Rule> {
    let rule = |id: &str, name: &str, trigger: &str, at: &str, mine: &str, text: &str| {
        let mut parts = Vec::new();
        if s.chime {
            parts.push(Part { kind: "chime".into(), ..Default::default() });
        }
        let text = if mine.trim().is_empty() { text } else { mine };
        parts.push(Part { kind: "say".into(), text: text.into(), language: "en".into(), ..Default::default() });
        Rule { id: id.into(), name: name.into(), on: true, trigger: trigger.into(), distance: 150, at: at.into(), parts, ..Default::default() }
    };
    vec![
        rule("line", "Start of a trip", "trip_start", "any", &s.line, "This is line {line}, to {to}."),
        rule("next", "Next stop", "depart", "not_last", &s.next, "Next stop: {stop}."),
        rule("next_last", "Next stop is the last", "depart", "last", &s.next_last, "Next stop: {stop}, where this bus terminates."),
        rule("here", "Arriving at a stop", "arrive", "not_last", &s.here, "This is {stop}."),
        rule("here_last", "Arriving at the last stop", "arrive", "last", &s.here_last, "{stop}. This bus terminates here. All change, please."),
    ]
}

/// What fills a sentence's places.
#[derive(Debug, Default, Clone)]
pub struct Values {
    pub stop: String,
    pub next: String,
    pub line: String,
    pub to: String,
    pub minutes: Option<i64>,
    /// The stops a diversion closes today.
    pub diversion: Vec<String>,
}

fn list(names: &[String]) -> String {
    match names.split_last() {
        None => String::new(),
        Some((one, [])) => one.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

fn time_words(minutes: i64) -> String {
    match minutes {
        ..=0 => "less than a minute".into(),
        1 => "1 minute".into(),
        n => format!("{n} minutes"),
    }
}

/// The sentence with its places filled, on one line. None: it asks for something there is none
/// of (no diversion, no time), so it is not to be said.
pub fn render(text: &str, v: &Values, fixes: &BTreeMap<String, String>) -> Option<String> {
    let name = |n: &str| spoken(n, fixes);
    let closed: Vec<String> = v.diversion.iter().map(|n| name(n)).collect();
    let places = [
        ("{stop}", name(&v.stop)),
        ("{next}", name(&v.next)),
        ("{to}", name(&v.to)),
        ("{line}", v.line.clone()),
        ("{timeleftterminus}", v.minutes.map(time_words).unwrap_or_default()),
        ("{diversion}", list(&closed)),
    ];
    let mut out = String::new();
    let mut rest = text;
    // (in one pass: a name with braces in it is left alone)
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        match places.iter().find(|(k, _)| rest.starts_with(k)) {
            Some((k, value)) => {
                if value.is_empty() {
                    return None;
                }
                out.push_str(value);
                rest = &rest[k.len()..];
            }
            None => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    Some(out.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// How a stop's name is said: the player's own way for it, else the name cleaned up.
pub fn spoken(name: &str, fixes: &BTreeMap<String, String>) -> String {
    match fixes.get(name).map(|f| f.trim()).filter(|f| !f.is_empty()) {
        Some(fix) => fix.to_string(),
        None => clean(name),
    }
}

/// Map makers' codes (in square brackets) dropped, underscores and slashes made pauses, and the
/// common German abbreviations written out.
pub fn clean(name: &str) -> String {
    let mut bare = String::new();
    let mut depth = 0usize;
    for c in name.chars() {
        match c {
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            _ if depth > 0 => {}
            '_' => bare.push(' '),
            '/' => bare.push_str(", "),
            _ => bare.push(c),
        }
    }
    let words: Vec<String> = bare
        .split_whitespace()
        .map(|w| {
            let (core, tail) = w.strip_suffix(',').map_or((w, ""), |c| (c, ","));
            let full = match core {
                "Hbf" | "Hbf." => Some("Hauptbahnhof".to_string()),
                "Bf" | "Bf." | "Bhf" | "Bhf." => Some("Bahnhof".to_string()),
                "Str." => Some("Straße".to_string()),
                "Pl." => Some("Platz".to_string()),
                _ => core.strip_suffix("str.").map(|s| format!("{s}straße")).or_else(|| core.strip_suffix("pl.").map(|s| format!("{s}platz"))),
            };
            format!("{}{tail}", full.as_deref().unwrap_or(core))
        })
        .collect();
    let out = words.join(" ");
    if out.is_empty() {
        name.trim().to_string()
    } else {
        out
    }
}

/// The samples (16 bit, one channel) and their rate of a PCM WAV.
pub fn read_wav(wav: &[u8]) -> Option<(u32, &[u8])> {
    let u16_at = |i: usize| wav.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_at = |i: usize| wav.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if wav.get(..4) != Some(b"RIFF") || wav.get(12..16) != Some(b"fmt ") || u16_at(22) != Some(1) || u16_at(34) != Some(16) {
        return None;
    }
    let data = 20 + u32_at(16)? as usize;
    if wav.get(data..data + 4) != Some(b"data") {
        return None;
    }
    Some((u32_at(24)?, wav.get(data + 8..)?))
}

pub fn write_wav(rate: u32, samples: &[u8]) -> Vec<u8> {
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(36 + samples.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    for v in [16u32, 0x0001_0001, rate, rate * 2, 0x0010_0002] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(samples.len() as u32).to_le_bytes());
    out.extend_from_slice(samples);
    out
}

/// A player's sound (16 bit PCM, one or two channels, any rate) as one channel at `rate`.
pub fn decode_wav(wav: &[u8], rate: u32) -> Option<Vec<u8>> {
    let u16_at = |i: usize| wav.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_at = |i: usize| wav.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if wav.get(..4) != Some(b"RIFF") || wav.get(8..12) != Some(b"WAVE") {
        return None;
    }
    let (mut at, mut form) = (12, None);
    loop {
        let (id, size) = (wav.get(at..at + 4)?, u32_at(at + 4)? as usize);
        if id == b"fmt " {
            form = Some((u16_at(at + 8)?, usize::from(u16_at(at + 10)?), u32_at(at + 12)?, u16_at(at + 22)?));
        } else if id == b"data" {
            let (kind, channels, from, bits) = form?;
            if !(kind == 1 || kind == 0xFFFE) || bits != 16 || !(1..=2).contains(&channels) || from == 0 {
                return None;
            }
            let data = &wav[at + 8..wav.len().min(at + 8 + size)];
            let mono: Vec<f64> = data.chunks_exact(2 * channels).map(|f| f.chunks_exact(2).map(|s| f64::from(i16::from_le_bytes([s[0], s[1]]))).sum::<f64>() / channels as f64).collect();
            // (a minute is plenty, and keeps the clip small)
            let n = ((mono.len() as u64 * u64::from(rate) / u64::from(from)) as usize).min(rate as usize * 60);
            return Some(
                (0..n)
                    .flat_map(|i| {
                        let x = i as f64 * f64::from(from) / f64::from(rate);
                        let k = x as usize;
                        let a = mono[k.min(mono.len() - 1)];
                        let b = mono[(k + 1).min(mono.len() - 1)];
                        ((a + (b - a) * x.fract()) as i16).to_le_bytes()
                    })
                    .collect(),
            );
        }
        at += 8 + size + (size & 1);
    }
}

pub fn silence(rate: u32, seconds: f64) -> Vec<u8> {
    vec![0; (f64::from(rate) * seconds.clamp(0.0, 10.0)) as usize * 2]
}

/// A two-note chime.
pub fn chime(rate: u32) -> Vec<u8> {
    let mut out = Vec::new();
    for (tone, seconds) in [(880.0_f32, 0.28_f32), (660.0, 0.45), (0.0, 0.2)] {
        for i in 0..(rate as f32 * seconds) as usize {
            let t = i as f32 / rate as f32;
            // (a soft start, then dying away)
            let level = (t / 0.01).min(1.0) * (-t * 6.0).exp() * 9000.0;
            out.extend_from_slice(&(((std::f32::consts::TAU * tone * t).sin() * level) as i16).to_le_bytes());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cleaned_and_sentences_filled() {
        assert_eq!(clean("Hbf"), "Hauptbahnhof");
        assert_eq!(clean("Egerstr. [12]"), "Egerstraße");
        assert_eq!(clean("Spandau_Bf/Markt"), "Spandau Bahnhof, Markt");
        let fixes = BTreeMap::from([("Hbf".to_string(), "Central Station".to_string())]);
        let v = Values { stop: "Hbf".into(), minutes: Some(12), diversion: vec!["A".into(), "B".into(), "C".into()], ..Default::default() };
        assert_eq!(render("{stop} in {timeleftterminus}", &v, &fixes).unwrap(), "Central Station in 12 minutes");
        assert_eq!(render("Closed: {diversion}.", &v, &fixes).unwrap(), "Closed: A, B and C.");
        assert_eq!(render("Closed: {diversion}.", &Values::default(), &fixes), None);
    }

    #[test]
    fn a_wav_is_read_back() {
        let wav = write_wav(1000, &[0x34, 0x12]);
        assert_eq!(read_wav(&wav), Some((1000, &[0x34u8, 0x12][..])));
        assert_eq!(chime(1000).len(), 930 * 2);
        assert_eq!(decode_wav(&wav, 2000), Some(vec![0x34, 0x12, 0x34, 0x12]));
        assert_eq!(decode_wav(b"nonsense", 2000), None);
        assert_eq!(built_in(&Settings::default()).len(), 5);
    }
}
