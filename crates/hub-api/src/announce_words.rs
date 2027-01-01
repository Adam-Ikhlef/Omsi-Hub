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
    /// The sentence in the other languages (`text` is the English one).
    pub texts: BTreeMap<String, String>,
    /// Played only when the line has a diversion.
    pub only_diversion: bool,
}

/// One condition of a step: "diversion", "first", "last", "line" or "stop" (with `value`);
/// `not` turns it round (a node's "no" way).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Cond {
    pub kind: String,
    pub value: String,
    pub not: bool,
}

/// A node of the editor: a condition, or something played.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Node {
    pub id: String,
    /// "condition", "chime", "say", "pause" or "file".
    pub kind: String,
    pub x: f64,
    pub y: f64,
    pub part: Part,
    pub cond: Cond,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Link {
    pub from: String,
    /// The way out: "next", or a condition's "yes" and "no".
    pub out: String,
    pub to: String,
}

/// A rule drawn as nodes, from its trigger ("start").
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub links: Vec<Link>,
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
    /// Drawn in the node editor: it is played then, not `parts`.
    pub graph: Option<Graph>,
}

/// A step and what must hold for it to be played.
pub type Step = (Part, Vec<Cond>);

impl Rule {
    /// The steps in the order they play. A graph is walked from its trigger, each way out of a
    /// condition with that condition (or its opposite): where the ways meet again the steps after
    /// appear once for each, and only one of them holds.
    pub fn steps(&self) -> Vec<Step> {
        let Some(graph) = &self.graph else {
            let diversion = Cond { kind: "diversion".into(), ..Default::default() };
            return self.parts.iter().map(|p| (p.clone(), if p.only_diversion { vec![diversion.clone()] } else { Vec::new() })).collect();
        };
        fn walk(g: &Graph, from: &str, out: &str, conds: &mut Vec<Cond>, path: &mut Vec<String>, steps: &mut Vec<Step>, budget: &mut usize) {
            let Some(to) = g.links.iter().find(|l| l.from == from && l.out == out).map(|l| l.to.as_str()) else { return };
            // (a loop ends where it closes, and a huge drawing is cut off)
            if *budget == 0 || path.iter().any(|p| p == to) {
                return;
            }
            *budget -= 1;
            let Some(node) = g.nodes.iter().find(|n| n.id == to) else { return };
            path.push(node.id.clone());
            if node.kind == "condition" {
                for (out, not) in [("yes", false), ("no", true)] {
                    conds.push(Cond { not, ..node.cond.clone() });
                    walk(g, &node.id, out, conds, path, steps, budget);
                    conds.pop();
                }
            } else {
                steps.push((Part { kind: node.kind.clone(), ..node.part.clone() }, conds.clone()));
                walk(g, &node.id, "next", conds, path, steps, budget);
            }
            path.pop();
        }
        let mut steps = Vec::new();
        walk(graph, "start", "next", &mut Vec::new(), &mut Vec::new(), &mut steps, &mut 300);
        steps
    }
}

/// The five built-in announcements, with the player's earlier wording where there is one.
pub fn built_in(s: &Settings) -> Vec<Rule> {
    let rule = |id: &str, name: &str, trigger: &str, at: &str, mine: &str, text: &str| {
        let mut parts = Vec::new();
        if s.chime {
            parts.push(Part { kind: "chime".into(), ..Default::default() });
        }
        let text = if mine.trim().is_empty() { text } else { mine };
        parts.push(Part { kind: "say".into(), text: text.into(), ..Default::default() });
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
    /// The line has a diversion today, and where the stop stands in the trip.
    pub diverted: bool,
    pub first: bool,
    pub last: bool,
}

impl Values {
    pub fn holds(&self, c: &Cond) -> bool {
        let has = |of: &str| !c.value.trim().is_empty() && of.to_lowercase().contains(&c.value.trim().to_lowercase());
        let yes = match c.kind.as_str() {
            "diversion" => self.diverted,
            "first" => self.first,
            "last" => self.last,
            "line" => self.line.trim().eq_ignore_ascii_case(c.value.trim()),
            "stop" => has(&self.stop),
            _ => return false,
        };
        yes != c.not
    }
}

/// The languages there are voices for.
pub const LANGUAGES: [&str; 4] = ["en", "de", "fr", "ar"];

/// An extra language of a map, and whether its stop names are the translated ones (else the
/// original names, said by the main language's voice).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Other {
    pub lang: String,
    pub translated: bool,
}

/// A map's languages and how its stops are said in each.
#[derive(Debug, Clone, Default)]
pub struct Tongues {
    pub main: String,
    pub others: Vec<Other>,
    /// By language, then the stop's name on the map.
    pub names: BTreeMap<String, BTreeMap<String, String>>,
}

/// A stretch of speech in one voice.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    pub lang: String,
    pub text: String,
}

/// The built-in sentences in the other languages.
pub fn translation(rule: &str, lang: &str) -> Option<&'static str> {
    let i = ["line", "next", "next_last", "here", "here_last"].iter().position(|r| *r == rule)?;
    let all = match lang {
        "de" => [
            "Dies ist Linie {line} nach {to}.",
            "Nächste Haltestelle: {stop}.",
            "Nächste Haltestelle: {stop}. Dort endet diese Fahrt.",
            "Haltestelle {stop}.",
            "{stop}. Endstation. Bitte alle aussteigen.",
        ],
        "fr" => [
            "Ligne {line}, direction {to}.",
            "Prochain arrêt : {stop}.",
            "Prochain arrêt : {stop}, terminus de ce bus.",
            "Arrêt {stop}.",
            "{stop}. Terminus. Tous les voyageurs sont invités à descendre.",
        ],
        "ar" => [
            "هذا الخط {line} المتجه إلى {to}.",
            "المحطة التالية: {stop}.",
            "المحطة التالية: {stop}، وهي المحطة الأخيرة.",
            "هذه محطة {stop}.",
            "{stop}. هذه هي المحطة الأخيرة. الرجاء من جميع الركاب النزول.",
        ],
        _ => return None,
    };
    Some(all[i])
}

fn and(lang: &str) -> &'static str {
    match lang {
        "de" => " und ",
        "fr" => " et ",
        "ar" => " و ",
        _ => " and ",
    }
}

fn time_words(lang: &str, minutes: i64) -> String {
    let m = minutes.max(0);
    match (lang, m) {
        ("de", 0) => "weniger als eine Minute".into(),
        ("de", 1) => "1 Minute".into(),
        ("de", _) => format!("{m} Minuten"),
        ("fr", 0) => "moins d'une minute".into(),
        ("fr", 1) => "1 minute".into(),
        ("ar", 0) => "أقل من دقيقة".into(),
        ("ar", 1) => "دقيقة واحدة".into(),
        ("ar", 2) => "دقيقتان".into(),
        ("ar", 3..=10) => format!("{m} دقائق"),
        ("ar", _) => format!("{m} دقيقة"),
        (_, 0) => "less than a minute".into(),
        (_, 1) => "1 minute".into(),
        _ => format!("{m} minutes"),
    }
}

impl Tongues {
    /// A stop's name in a sentence of `lang`: what the player typed for that language, or the
    /// original name in the main language's voice.
    fn stop(&self, lang: &str, name: &str) -> Piece {
        let main = if self.main.is_empty() { "en" } else { &self.main };
        let translated = lang == main || self.others.iter().any(|o| o.lang == lang && o.translated);
        let typed = |l: &str| self.names.get(l).and_then(|n| n.get(name)).map(|t| t.trim()).filter(|t| !t.is_empty());
        if translated {
            if let Some(text) = typed(lang) {
                return Piece { lang: lang.into(), text: text.into() };
            }
        }
        // (no translation: the original, as the main language says it)
        Piece { lang: main.into(), text: typed(main).map_or_else(|| clean(name), str::to_string) }
    }
}

/// The sentence of `lang` with its places filled, as stretches per voice. None: it asks for
/// something there is none of (no diversion, no time), so it is not to be said.
pub fn render(lang: &str, text: &str, v: &Values, t: &Tongues) -> Option<Vec<Piece>> {
    fn push(out: &mut Vec<Piece>, lang: &str, text: &str) {
        match out.last_mut() {
            Some(last) if last.lang == lang => last.text.push_str(text),
            _ => out.push(Piece { lang: lang.into(), text: text.into() }),
        }
    }
    let mut out = Vec::new();
    let mut rest = text;
    // (in one pass: a name with braces in it is left alone)
    while let Some(i) = rest.find('{') {
        push(&mut out, lang, &rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find('}') else { break };
        let stop = |name: &str, out: &mut Vec<Piece>| {
            if name.is_empty() {
                return None;
            }
            let p = t.stop(lang, name);
            push(out, &p.lang, &p.text);
            Some(())
        };
        match &rest[..=end] {
            "{stop}" => stop(&v.stop, &mut out)?,
            "{next}" => stop(&v.next, &mut out)?,
            "{to}" => stop(&v.to, &mut out)?,
            "{line}" => push(&mut out, lang, &v.line),
            "{timeleftterminus}" => push(&mut out, lang, &time_words(lang, v.minutes?)),
            "{diversion}" => {
                if v.diversion.is_empty() {
                    return None;
                }
                for (k, name) in v.diversion.iter().enumerate() {
                    if k > 0 {
                        push(&mut out, lang, if k + 1 == v.diversion.len() { and(lang) } else { ", " });
                    }
                    stop(name, &mut out)?;
                }
            }
            other => push(&mut out, lang, other),
        }
        rest = &rest[end + 1..];
    }
    push(&mut out, lang, rest);
    for p in &mut out {
        p.text = p.text.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    // (a lone full stop between two voices is not spoken)
    out.retain(|p| p.text.chars().any(char::is_alphanumeric));
    Some(out)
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

/// Samples without the quiet before and after them (speech spliced into a sentence).
pub fn trim_quiet(samples: &[u8], rate: u32) -> &[u8] {
    let loud = |s: &[u8]| i16::from_le_bytes([s[0], s[1]]).unsigned_abs() > 300;
    let all = samples.len() / 2;
    let Some(first) = samples.chunks_exact(2).position(loud) else { return samples };
    let last = all - 1 - samples.chunks_exact(2).rev().position(loud).unwrap_or(0);
    // (a short breath left)
    let keep = rate as usize / 25;
    &samples[first.saturating_sub(keep) * 2..(last + keep + 1).min(all) * 2]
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
        let mut t = Tongues { main: "de".into(), others: vec![Other { lang: "ar".into(), translated: false }], ..Default::default() };
        let v = Values { stop: "Hbf".into(), minutes: Some(12), diversion: vec!["A".into(), "B".into()], ..Default::default() };
        let piece = |lang: &str, text: &str| Piece { lang: lang.into(), text: text.into() };
        assert_eq!(render("en", "{stop} in {timeleftterminus}", &v, &t).unwrap(), [piece("de", "Hauptbahnhof"), piece("en", "in 12 minutes")]);
        assert_eq!(render("ar", "محطة {stop}.", &v, &t).unwrap(), [piece("ar", "محطة"), piece("de", "Hauptbahnhof")]);
        assert_eq!(render("de", "Gesperrt: {diversion}.", &v, &t).unwrap(), [piece("de", "Gesperrt: A und B.")]);
        t.others[0].translated = true;
        t.names.entry("ar".into()).or_default().insert("Hbf".into(), "المحطة".into());
        assert_eq!(render("ar", "محطة {stop}.", &v, &t).unwrap(), [piece("ar", "محطة المحطة.")]);
        assert_eq!(render("en", "Closed: {diversion}.", &Values::default(), &t), None);
    }

    #[test]
    fn a_graph_plays_the_way_its_conditions_go() {
        let node = |id: &str, kind: &str, text: &str| Node {
            id: id.into(),
            kind: kind.into(),
            part: Part { text: text.into(), ..Default::default() },
            cond: Cond { kind: "diversion".into(), ..Default::default() },
            ..Default::default()
        };
        let link = |from: &str, out: &str, to: &str| Link { from: from.into(), out: out.into(), to: to.into() };
        // start -> a -> diverted? yes: b -> c, no: c -> (back to a: a loop, cut)
        let rule = Rule {
            graph: Some(Graph {
                nodes: vec![node("a", "say", "A"), node("q", "condition", ""), node("b", "say", "B"), node("c", "say", "C")],
                links: vec![link("start", "next", "a"), link("a", "next", "q"), link("q", "yes", "b"), link("q", "no", "c"), link("b", "next", "c"), link("c", "next", "a")],
            }),
            ..Default::default()
        };
        let played = |diverted| {
            let v = Values { diverted, ..Default::default() };
            rule.steps().into_iter().filter(|(_, c)| c.iter().all(|c| v.holds(c))).map(|(p, _)| p.text).collect::<String>()
        };
        assert_eq!((played(true), played(false)), ("ABC".into(), "AC".into()));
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
