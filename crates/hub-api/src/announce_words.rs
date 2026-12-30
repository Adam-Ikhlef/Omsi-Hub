//! What an announcement says: the player's wording, how a stop's name is spoken, and the chime.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The sentences, with `{stop}`, `{line}` and `{to}` in their places.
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
        Settings {
            volume: 1.0,
            chime: true,
            line: "This is line {line}, to {to}.".into(),
            next: "Next stop: {stop}.".into(),
            next_last: "Next stop: {stop}, where this bus terminates.".into(),
            here: "This is {stop}.".into(),
            here_last: "{stop}. This bus terminates here. All change, please.".into(),
        }
    }
}

impl Settings {
    /// The wording of a kind of sentence (the plugin's names), the built-in one when emptied.
    fn template(&self, kind: &str) -> Option<String> {
        let built = Settings::default();
        let (mine, theirs) = match kind {
            "line" => (&self.line, built.line),
            "next" => (&self.next, built.next),
            "next_last" => (&self.next_last, built.next_last),
            "here" => (&self.here, built.here),
            "here_last" => (&self.here_last, built.here_last),
            _ => return None,
        };
        Some(if mine.trim().is_empty() { theirs } else { mine.clone() })
    }

    /// The sentence to speak: `stop` and `to` as the map's fixes or the clean-up say them.
    pub fn sentence(&self, kind: &str, stop: &str, line: &str, fixes: &BTreeMap<String, String>) -> Option<String> {
        let said = spoken(stop, fixes);
        // (in one pass: a name with braces in it is left alone)
        let mut out = String::new();
        let template = self.template(kind)?;
        let mut rest = template.as_str();
        while let Some(i) = rest.find('{') {
            out.push_str(&rest[..i]);
            rest = &rest[i..];
            let found = [("{stop}", said.as_str()), ("{to}", said.as_str()), ("{line}", line)].into_iter().find(|(k, _)| rest.starts_with(k));
            match found {
                Some((k, v)) => {
                    out.push_str(v);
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

/// A two-note chime put before the speech of a PCM WAV (16 bit, one channel); any other file is
/// left as it is.
pub fn with_chime(wav: &[u8]) -> Vec<u8> {
    let u16_at = |i: usize| wav.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_at = |i: usize| wav.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if wav.get(..4) != Some(b"RIFF") || wav.get(12..16) != Some(b"fmt ") || u16_at(22) != Some(1) || u16_at(34) != Some(16) {
        return wav.to_vec();
    }
    let (Some(rate), Some(fmt)) = (u32_at(24), u32_at(16)) else { return wav.to_vec() };
    let data = 20 + fmt as usize;
    if wav.get(data..data + 4) != Some(b"data") || wav.len() < data + 8 {
        return wav.to_vec();
    }
    let mut chime = Vec::new();
    for (tone, seconds) in [(880.0_f32, 0.28_f32), (660.0, 0.45), (0.0, 0.2)] {
        let n = (rate as f32 * seconds) as usize;
        for i in 0..n {
            let t = i as f32 / rate as f32;
            // (a soft start, then dying away)
            let level = (t / 0.01).min(1.0) * (-t * 6.0).exp() * 9000.0;
            chime.extend_from_slice(&(((std::f32::consts::TAU * tone * t).sin() * level) as i16).to_le_bytes());
        }
    }
    let speech = &wav[data + 8..];
    let size = (chime.len() + speech.len()) as u32;
    let mut out = wav[..data].to_vec();
    out.extend_from_slice(b"data");
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&chime);
    out.extend_from_slice(speech);
    let riff = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&riff.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cleaned_and_fixed() {
        assert_eq!(clean("Hbf"), "Hauptbahnhof");
        assert_eq!(clean("Egerstr. [12]"), "Egerstraße");
        assert_eq!(clean("Spandau_Bf/Markt"), "Spandau Bahnhof, Markt");
        let fixes = BTreeMap::from([("Hbf".to_string(), "Central Station".to_string())]);
        let s = Settings { next: "Now {stop}".into(), here: String::new(), ..Settings::default() };
        assert_eq!(s.sentence("next", "Hbf", "7", &fixes).unwrap(), "Now Central Station");
        assert_eq!(s.sentence("here", "Markt", "7", &fixes).unwrap(), "This is Markt.");
        assert_eq!(s.sentence("line", "A {line}", "7", &fixes).unwrap(), "This is line 7, to A {line}.");
    }

    #[test]
    fn the_chime_goes_before_the_speech() {
        let mut wav = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        for v in [16u32, 0x0001_0001, 1000, 2000, 0x0010_0002] {
            wav.extend_from_slice(&v.to_le_bytes());
        }
        wav.extend_from_slice(b"data\x02\0\0\0\x34\x12");
        let out = with_chime(&wav);
        assert_eq!(out.len(), wav.len() + 930 * 2);
        assert!(out.ends_with(&[0x34, 0x12]));
        assert_eq!(with_chime(b"nonsense"), b"nonsense");
    }
}
