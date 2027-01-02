//! Stop announcements spoken by Piper. The plugin (`lua/announce.lua`) writes the stop names of
//! the duty (`data/announce_want.json`); a worker here makes the clips and lists them
//! (`data/announce.json`); the plugin plays them on the bus.

use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

use crate::announce_words::{built_in, chime, clean, decode_wav, read_wav, render, silence, translation, trim_quiet, write_wav, Other, Part, Rule, Settings, Tongues, Values, LANGUAGES};
use crate::online::tr;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::Answer;

/// The last standalone Piper build for Windows (no Python), and its checksum.
const PIPER_ZIP: &str = "https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_windows_amd64.zip";
const PIPER_SHA256: &str = "f3c58906402b24f3a96d92145f58acba6d86c9b5db896d207f78dc80811efcea";
/// The voices, one a language (English: Alba, CC BY 4.0; German: Thorsten; French: Siwis, CC BY
/// 4.0; Arabic: Kareem — their model cards say more).
const VOICES: [(&str, &str, &str, &str); 4] = [
    ("en", "English", "en_GB-alba-medium", "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/en/en_GB/alba/medium/"),
    ("de", "German", "de_DE-thorsten-medium", "https://huggingface.co/rhasspy/piper-voices/resolve/main/de/de_DE/thorsten/medium/"),
    ("fr", "French", "fr_FR-siwis-medium", "https://huggingface.co/rhasspy/piper-voices/resolve/main/fr/fr_FR/siwis/medium/"),
    ("ar", "Arabic", "ar_JO-kareem-medium", "https://huggingface.co/rhasspy/piper-voices/resolve/main/ar/ar_JO/kareem/medium/"),
];
/// Every clip's sample rate.
const RATE: u32 = 22_050;

fn voice(lang: &str) -> (&'static str, &'static str) {
    let v = VOICES.iter().find(|v| v.0 == lang).unwrap_or(&VOICES[0]);
    (v.2, v.3)
}

#[derive(Default)]
struct State {
    busy: bool,
    error: String,
    /// The plugin's folder of the latest drive.
    plugin: Option<PathBuf>,
    /// The latest drive's map.
    map: String,
}

static STATE: Mutex<State> = Mutex::new(State { busy: false, error: String::new(), plugin: None, map: String::new() });
static WORKER: Once = Once::new();

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn home() -> PathBuf {
    hub_core::data_dir().join("announce")
}

fn piper() -> PathBuf {
    home().join("piper").join(if cfg!(windows) { "piper.exe" } else { "piper" })
}

fn model(lang: &str) -> PathBuf {
    home().join(format!("{}.onnx", voice(lang).0))
}

fn has_voice(lang: &str) -> bool {
    model(lang).is_file() && home().join(format!("{}.onnx.json", voice(lang).0)).is_file()
}

/// Piper and at least one voice.
fn installed() -> bool {
    piper().is_file() && LANGUAGES.iter().any(|l| has_voice(l))
}

/// Switched on: unless the player switched it off.
fn on() -> bool {
    !home().join("off").exists()
}

/// The announcements' log of a drive, Omsi-Hub's lines and the plugin's together.
const LOG: &str = "announce.log";

/// A line into the drive's log (`<plugin>/data/announce.log`).
fn note(plugin_dir: &Path, text: &str) {
    let path = plugin_dir.join("data").join(LOG);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{} Omsi-Hub: {text}", chrono::Local::now().format("%H:%M:%S"));
    }
}

pub fn call(cmd: &str, args: &Value) -> Answer {
    match cmd {
        "addon_announce_state" => {}
        "addon_announce_options" => return Ok(options(args.get("map").and_then(Value::as_str).unwrap_or(""))),
        "addon_announce_save" => {
            let new: Settings = serde_json::from_value(args.get("settings").cloned().unwrap_or_default()).map_err(|e| e.to_string())?;
            // (the rules are made from the old wording before it is replaced)
            let _ = rules();
            let new = Settings { volume: new.volume.clamp(0.1, 1.0), ..new };
            std::fs::create_dir_all(home()).map_err(|e| e.to_string())?;
            put(&home().join("settings.json"), &serde_json::to_vec_pretty(&new).map_err(|e| e.to_string())?)?;
            return Ok(options(args.get("map").and_then(Value::as_str).unwrap_or("")));
        }
        "addon_announce_rules" => {
            let new: Vec<Rule> = serde_json::from_value(args.get("rules").cloned().unwrap_or_default()).map_err(|e| e.to_string())?;
            keep_rules(&new)?;
            return Ok(options(args.get("map").and_then(Value::as_str).unwrap_or("")));
        }
        "addon_announce_restore" => {
            // (the built-in ones as they came, the player's own kept)
            let mut new = built_in(&settings());
            new.extend(rules().into_iter().filter(|r| !new.iter().any(|b| b.id == r.id)).collect::<Vec<_>>());
            keep_rules(&new)?;
            return Ok(options(args.get("map").and_then(Value::as_str).unwrap_or("")));
        }
        "addon_announce_try" => {
            let rule: Rule = serde_json::from_value(args.get("rule").cloned().unwrap_or_default()).map_err(|e| e.to_string())?;
            let sample = Values {
                stop: "Central Station".into(),
                next: "Town Hall".into(),
                line: "12".into(),
                to: "Airport".into(),
                minutes: Some(8),
                diversion: vec!["Market Square".into()],
                diverted: true,
                first: false,
                last: false,
            };
            // (every language with a sentence, whatever the map is set to; the sample names are
            // English, so the English voice says them)
            let others = LANGUAGES.iter().filter(|l| **l != "en").map(|l| Other { lang: (*l).to_string(), translated: false }).collect();
            let tongues = Tongues { main: "en".into(), others, names: BTreeMap::new() };
            let segments = segments(&rule, &sample, &tongues).ok_or("This rule has nothing to say.")?;
            let missing = missing_voices(&rule, &sample);
            play(&segments)?;
            let mut spoken: Vec<&str> = VOICES.iter().filter(|v| segments.iter().any(|s| matches!(s, Segment::Say(l, _) if l == v.0))).map(|v| v.1).collect();
            if spoken.is_empty() {
                spoken.push("sounds only, no sentence");
            }
            let mut said = format!("Played: {}.", spoken.join(", "));
            if !missing.is_empty() {
                said = format!("{said} Left out, voice not downloaded: {}.", missing.join(", "));
            }
            return Ok(json!({ "said": said }));
        }
        "addon_announce_folder" => {
            sounds();
            if cfg!(windows) {
                Command::new("explorer").arg(home().join("sounds")).spawn().map_err(|e| e.to_string())?;
            }
            return Ok(json!({ "ok": true }));
        }
        "addon_announce_fix" => {
            let text = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            let (map, lang, stop, said) = (text("map"), text("lang"), text("stop"), text("text"));
            let _files = FILES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut m = map_stops(&map);
            let names = m.names.entry(lang).or_default();
            if said.trim().is_empty() {
                names.remove(&stop);
            } else {
                names.insert(stop, said.trim().to_string());
            }
            keep_map(&m)?;
            return Ok(options(&map));
        }
        "addon_announce_map" => {
            let map = args.get("map").and_then(Value::as_str).unwrap_or("").to_string();
            let _files = FILES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut m = map_stops(&map);
            m.main = args.get("main").and_then(Value::as_str).unwrap_or("en").to_string();
            m.others = serde_json::from_value(args.get("others").cloned().unwrap_or_default()).map_err(|e| e.to_string())?;
            keep_map(&m)?;
            return Ok(options(&map));
        }
        "addon_announce_preview" => {
            let text = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            preview(&text("lang"), &text("stop"), &text("text"))?;
            return Ok(json!({ "ok": true }));
        }
        "addon_announce_set" => {
            let off = home().join("off");
            if args.get("on").and_then(Value::as_bool).unwrap_or(true) {
                let _ = std::fs::remove_file(off);
            } else {
                std::fs::create_dir_all(home()).and_then(|()| std::fs::write(off, "")).map_err(|e| e.to_string())?;
            }
        }
        "addon_announce_install" => {
            let mut s = state();
            if !s.busy {
                s.busy = true;
                s.error.clear();
                let lang = args.get("voice").and_then(Value::as_str).unwrap_or("en").to_string();
                std::thread::spawn(move || {
                    let done = install(&lang);
                    let mut s = state();
                    s.busy = false;
                    s.error = done.err().unwrap_or_default();
                });
            }
        }
        _ => return Err(format!("unknown command: {cmd}")),
    }
    let s = state();
    Ok(json!({ "supported": cfg!(windows), "installed": installed(), "on": on(), "busy": s.busy, "error": s.error, "log": s.plugin.as_ref().map(|p| p.join("data").join(LOG)) }))
}

/// A map's stops heard in duties, and how the player wants some of them said.
#[derive(serde::Serialize, serde::Deserialize, Default, Clone, PartialEq)]
#[serde(default)]
struct MapStops {
    map: String,
    stops: std::collections::BTreeSet<String>,
    fixes: BTreeMap<String, String>,
    /// By language, how its stops are said.
    names: BTreeMap<String, BTreeMap<String, String>>,
    main: String,
    others: Vec<Other>,
}

impl MapStops {
    fn tongues(&self) -> Tongues {
        let main = if LANGUAGES.contains(&self.main.as_str()) { self.main.clone() } else { "en".into() };
        let others = self.others.iter().filter(|o| o.lang != main && LANGUAGES.contains(&o.lang.as_str())).cloned().collect();
        Tongues { main, others, names: self.names.clone() }
    }
}

/// One writer at a time for the maps' files (the page and the worker).
static FILES: Mutex<()> = Mutex::new(());

fn map_file(map: &str) -> PathBuf {
    let sum = Sha256::digest(map.replace('\\', "/").to_lowercase().as_bytes());
    home().join("maps").join(format!("{}.json", sum.iter().take(8).map(|b| format!("{b:02x}")).collect::<String>()))
}

fn map_stops(map: &str) -> MapStops {
    let mut m: MapStops = std::fs::read(map_file(map)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    m.map = map.to_string();
    // (the pronunciations of before the languages were the English voice's)
    if !m.fixes.is_empty() {
        let fixes = std::mem::take(&mut m.fixes);
        m.names.entry("en".into()).or_default().extend(fixes);
    }
    m
}

fn keep_map(m: &MapStops) -> Result<(), String> {
    let path = map_file(&m.map);
    std::fs::create_dir_all(home().join("maps")).map_err(|e| e.to_string())?;
    put(&path, &serde_json::to_vec_pretty(m).map_err(|e| e.to_string())?)
}

fn rules() -> Vec<Rule> {
    std::fs::read(home().join("rules.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_else(|| built_in(&settings()))
}

fn keep_rules(rules: &[Rule]) -> Result<(), String> {
    std::fs::create_dir_all(home()).map_err(|e| e.to_string())?;
    put(&home().join("rules.json"), &serde_json::to_vec_pretty(rules).map_err(|e| e.to_string())?)
}

fn settings() -> Settings {
    std::fs::read(home().join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// The page's picture: the settings, the maps heard so far and the chosen one's stops.
fn options(map: &str) -> Value {
    let mut maps: Vec<String> =
        std::fs::read_dir(home().join("maps")).into_iter().flatten().flatten().filter_map(|e| serde_json::from_slice::<MapStops>(&std::fs::read(e.path()).ok()?).ok()).map(|m| m.map).collect();
    maps.sort();
    // (any installed map can be asked for, driven or not)
    let map = if map.is_empty() { maps.iter().find(|m| **m == state().map).or_else(|| maps.first()).cloned().unwrap_or_default() } else { map.to_string() };
    let m = map_stops(&map);
    let stops: Vec<Value> = m.stops.iter().map(|n| json!({ "name": n, "auto": clean(n) })).collect();
    let t = m.tongues();
    let voices: Vec<Value> = VOICES.iter().map(|v| json!({ "lang": v.0, "label": v.1, "installed": has_voice(v.0) })).collect();
    let built: BTreeMap<&str, BTreeMap<&str, &str>> =
        ["line", "next", "next_last", "here", "here_last"].into_iter().map(|id| (id, LANGUAGES.into_iter().filter_map(|l| Some((l, translation(id, l)?))).collect())).collect();
    json!({ "settings": settings(), "rules": rules(), "sounds": sounds(), "folder": home().join("sounds"), "maps": maps, "map": map, "stops": stops, "names": m.names, "main": t.main, "others": t.others, "voices": voices, "translations": built })
}

/// The player's own sounds: the WAV files of the sounds folder (made here).
fn sounds() -> Vec<String> {
    let dir = home().join("sounds");
    let _ = std::fs::create_dir_all(&dir);
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("wav")))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    out.sort();
    out
}

/// Segments made and played on this computer.
fn play(segments: &[Segment]) -> Result<(), String> {
    if !installed() {
        return Err(tr("Download the voice first."));
    }
    let wav = home().join("preview.wav");
    make(segments, &wav)?;
    let mut cmd = Command::new("powershell");
    // (the path by the environment: no quoting to get wrong)
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", "(New-Object Media.SoundPlayer $env:HUB_WAV).PlaySync()"]).env("HUB_WAV", &wav);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.spawn().map(|_| ()).map_err(|e| e.to_string())
}

fn preview(lang: &str, stop: &str, text: &str) -> Result<(), String> {
    let said = if text.trim().is_empty() { clean(stop) } else { text.trim().to_string() };
    play(&[Segment::Say(lang.to_string(), said)])
}

fn download(url: &str) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let answer = ureq::get(url).call().map_err(|e| e.to_string())?;
    answer.into_reader().take(200 << 20).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes)
}

/// Written whole or not at all.
fn put(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let part = path.with_extension("part");
    std::fs::write(&part, bytes).and_then(|()| std::fs::rename(&part, path)).map_err(|e| format!("{}: {e}", path.display()))
}

fn install(lang: &str) -> Result<(), String> {
    let home = home();
    std::fs::create_dir_all(&home).map_err(|e| e.to_string())?;
    if !piper().is_file() {
        let zip = download(PIPER_ZIP)?;
        let sum: String = Sha256::digest(&zip).iter().map(|b| format!("{b:02x}")).collect();
        if sum != PIPER_SHA256 {
            return Err(tr("The download is damaged. Try again."));
        }
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip)).map_err(|e| e.to_string())?;
        archive.extract(&home).map_err(|e| e.to_string())?;
    }
    // (the model last: with it everything is there)
    let (file, url) = voice(lang);
    for name in [format!("{file}.onnx.json"), format!("{file}.onnx")] {
        put(&home.join(&name), &download(&format!("{url}{name}"))?)?;
    }
    Ok(())
}

/// What a clip is made of.
#[derive(Debug, Clone, PartialEq)]
enum Segment {
    Chime,
    Pause(f64),
    /// A language and its words.
    Say(String, String),
    /// A sound of the player's folder, and its size (a changed file makes a new clip).
    File(String, u64),
}

/// A rule's parts filled in, each sentence in every language of the map that has it and a voice.
/// None: nothing to play (a sentence asks for what there is none of).
fn segments(rule: &Rule, values: &Values, tongues: &Tongues) -> Option<Vec<Segment>> {
    let mut out = Vec::new();
    let mut languages = vec![tongues.main.as_str()];
    languages.extend(tongues.others.iter().map(|o| o.lang.as_str()));
    for (Part { kind, text, seconds, texts, .. }, conds) in &rule.steps() {
        if !conds.iter().all(|c| values.holds(c)) {
            continue;
        }
        match kind.as_str() {
            "chime" => out.push(Segment::Chime),
            "pause" => out.push(Segment::Pause(*seconds)),
            "file" => {
                // (a name only: nothing outside the folder)
                let name = Path::new(text).file_name()?.to_string_lossy().into_owned();
                let size = std::fs::metadata(home().join("sounds").join(&name)).map_or(0, |m| m.len());
                if size > 0 {
                    out.push(Segment::File(name, size));
                }
            }
            "say" => {
                // (the player's words, else the built-in translation)
                let words = |lang: &str| {
                    let mine = if lang == "en" { Some(text.as_str()) } else { texts.get(lang).map(String::as_str) };
                    // (a translation stands for its own sentence only, not for one added to the rule)
                    let built = built_in(&Settings::default()).iter().find(|b| b.id == rule.id).is_some_and(|b| b.parts.iter().any(|p| p.kind == "say" && p.text == *text));
                    mine.filter(|t| !t.trim().is_empty()).or_else(|| translation(&rule.id, lang).filter(|_| built))
                };
                let mut said: Vec<(&str, &str)> = languages.iter().filter(|l| has_voice(l)).filter_map(|l| Some((*l, words(l)?))).collect();
                // (nothing in the map's languages: the English sentence)
                if said.is_empty() && !text.trim().is_empty() {
                    said.push(("en", text));
                }
                for (k, (lang, words)) in said.iter().enumerate() {
                    if k > 0 {
                        out.push(Segment::Pause(0.5));
                    }
                    out.extend(render(lang, words, values, tongues)?.into_iter().map(|p| Segment::Say(p.lang, p.text)));
                }
            }
            _ => {}
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The languages a rule has a sentence typed in (or built in) with no voice to say it.
fn missing_voices(rule: &Rule, values: &Values) -> Vec<&'static str> {
    let steps = rule.steps();
    let typed = |lang: &str| {
        steps.iter().filter(|(p, conds)| p.kind == "say" && conds.iter().all(|c| values.holds(c))).any(|(p, _)| {
            let mine = if lang == "en" { Some(&p.text) } else { p.texts.get(lang) };
            mine.is_some_and(|t| !t.trim().is_empty())
        })
    };
    VOICES.iter().filter(|v| !has_voice(v.0) && typed(v.0)).map(|v| v.1).collect()
}

/// The clip's file, the same for the same sounds and voices.
fn clip(segments: &[Segment]) -> String {
    let sum = Sha256::digest(format!("{segments:?}").as_bytes());
    format!("{}.wav", sum.iter().take(8).map(|b| format!("{b:02x}")).collect::<String>())
}

/// Words in a language's voice as samples, each stretch made once (a stop's name is in many
/// sentences).
fn speech(lang: &str, text: &str) -> Result<Vec<u8>, String> {
    let folder = home().join("speech");
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let sum = Sha256::digest(format!("{}|{text}", voice(lang).0).as_bytes());
    let file = folder.join(format!("{}.wav", sum.iter().take(8).map(|b| format!("{b:02x}")).collect::<String>()));
    if !file.is_file() {
        speak(lang, text, &file)?;
    }
    let wav = std::fs::read(&file).map_err(|e| e.to_string())?;
    let samples = decode_wav(&wav, RATE).ok_or("Piper made a file that cannot be read")?;
    // (a voice that cannot read the words can answer with nothing: said, and not kept)
    if !samples.chunks_exact(2).any(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs() > 300) {
        let _ = std::fs::remove_file(&file);
        let name = VOICES.iter().find(|v| v.0 == lang).map_or(lang, |v| v.1);
        return Err(format!("The {name} voice made no sound for: {text}"));
    }
    Ok(trim_quiet(&samples, RATE).to_vec())
}

/// The segments joined into one WAV: one sound, so nothing talks over itself.
fn make(segments: &[Segment], to: &Path) -> Result<(), String> {
    let mut all = Vec::new();
    for s in segments {
        match s {
            Segment::Chime => all.extend(chime(RATE)),
            Segment::Pause(seconds) => all.extend(silence(RATE, *seconds)),
            Segment::Say(lang, text) => all.extend(speech(lang, text)?),
            Segment::File(name, _) => {
                let wav = std::fs::read(home().join("sounds").join(name)).map_err(|e| format!("{name}: {e}"))?;
                all.extend(decode_wav(&wav, RATE).ok_or_else(|| format!("{name}: not a 16-bit PCM WAV file"))?);
            }
        }
    }
    put(to, &write_wav(RATE, &all))
}

/// A clip's length, read once.
fn length(path: &Path) -> f64 {
    static KNOWN: Mutex<BTreeMap<PathBuf, f64>> = Mutex::new(BTreeMap::new());
    let mut known = KNOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(s) = known.get(path) {
        return *s;
    }
    let seconds = std::fs::read(path).ok().and_then(|w| read_wav(&w).map(|(rate, samples)| samples.len() as f64 / 2.0 / f64::from(rate))).unwrap_or(3.0);
    known.insert(path.to_path_buf(), seconds);
    seconds
}

/// How long Piper may take for one clip before it is stopped (a slow PC, a first start).
const PIPER_TIME: Duration = Duration::from_secs(90);

/// A voice's settings without the sounds written with two letters or more ("aɪ"): newer voice
/// files list them, and this Piper refuses the whole voice for one of them. It speaks letter by
/// letter, so it never asks for them. None: nothing to take out.
fn without_pairs(text: &str) -> Option<String> {
    let mut v: Value = serde_json::from_str(text).ok()?;
    let map = v.get_mut("phoneme_id_map")?.as_object_mut()?;
    let before = map.len();
    map.retain(|sound, _| sound.chars().count() == 1);
    (map.len() < before).then(|| v.to_string())
}

/// The settings file Piper is given for a voice: its own, or a cleaned copy beside it.
fn config(lang: &str) -> Result<PathBuf, String> {
    let own = home().join(format!("{}.onnx.json", voice(lang).0));
    let text = std::fs::read_to_string(&own).map_err(|e| format!("{}: {e}", own.display()))?;
    let Some(clean) = without_pairs(&text) else { return Ok(own) };
    let copy = home().join(format!("{}.fixed.json", voice(lang).0));
    publish(&copy, &clean)?;
    Ok(copy)
}

fn speak(lang: &str, text: &str, to: &Path) -> Result<(), String> {
    let part = to.with_extension("part");
    let _ = std::fs::remove_file(&part);
    // (into a file, not a pipe: it can be read however Piper ends)
    let said = home().join("piper.log");
    let errors = std::fs::File::create(&said).map_err(|e| format!("{}: {e}", said.display()))?;
    let mut cmd = Command::new(piper());
    cmd.arg("--model").arg(model(lang)).arg("--config").arg(config(lang)?).arg("--output_file").arg(&part).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(errors);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|e| format!("Piper did not start: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(format!("{text}\n").as_bytes()).map_err(|e| format!("Piper: {e}"))?;
    }
    let start = Instant::now();
    let status = loop {
        match child.try_wait().map_err(|e| format!("Piper: {e}"))? {
            Some(status) => break Some(status),
            None if start.elapsed() > PIPER_TIME => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            None => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    if status.is_some_and(|s| s.success()) && part.is_file() {
        return std::fs::rename(&part, to).map_err(|e| e.to_string());
    }
    let said = String::from_utf8_lossy(&std::fs::read(said).unwrap_or_default()).into_owned();
    let mut last: Vec<&str> = said.lines().rev().take(3).collect();
    last.reverse();
    let how = status.map_or_else(|| format!("not finished after {} s, stopped", PIPER_TIME.as_secs()), |s| s.to_string());
    Err(format!("Piper: {how} {}", last.join(" | ")))
}

/// A drive starts with the plugin in `plugin_dir`: its stop names are answered from now on.
pub fn drive(plugin_dir: &Path, map: &str) {
    // (an earlier duty's names are not this drive's)
    let _ = std::fs::remove_file(plugin_dir.join("data").join("announce_want.json"));
    let _ = std::fs::remove_file(plugin_dir.join("data").join("announce.json"));
    {
        let mut s = state();
        s.plugin = Some(plugin_dir.to_path_buf());
        s.map = map.to_string();
    }
    // (a log per drive, the one before it kept)
    let data = plugin_dir.join("data");
    let _ = std::fs::create_dir_all(&data);
    let _ = std::fs::rename(data.join(LOG), data.join("announce-previous.log"));
    let script = plugin_dir.join("announce.lua").is_file() && std::fs::read_to_string(plugin_dir.join("main.lua")).is_ok_and(|t| t.contains("require(\"announce\")"));
    note(plugin_dir, &format!("drive starts. Piper and voice installed: {}, switched on: {}, plugin script in place: {script}", installed(), on()));
    WORKER.call_once(|| {
        std::thread::spawn(|| loop {
            let dir = state().plugin.clone();
            if let Some(dir) = dir {
                serve(&dir);
            }
            std::thread::sleep(Duration::from_secs(1));
        });
    });
}

/// An announcement the plugin asks for: its key in the list, its rule and what fills it.
#[derive(Debug, PartialEq, serde::Deserialize, Default, Clone)]
#[serde(default)]
struct Wanted {
    id: String,
    rule: String,
    stop: String,
    next: String,
    line: String,
    to: String,
    minutes: Option<i64>,
    first: bool,
    last: bool,
}

/// What the plugin asks for, in its order (those with a time first: they are waited for). A new
/// request is written into the log, and one that cannot be read.
fn wanted(plugin_dir: &Path, data: &Path) -> Vec<Wanted> {
    static SEEN: Mutex<String> = Mutex::new(String::new());
    let Ok(bytes) = std::fs::read(data.join("announce_want.json")) else { return Vec::new() };
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let asked: Result<Vec<Wanted>, String> = serde_json::from_str::<Value>(&text).map_err(|e| e.to_string()).and_then(|v| {
        let order = v.get("order").and_then(Value::as_array).ok_or("no list of announcements")?;
        let mut out: Vec<Wanted> = order
            .iter()
            .filter_map(Value::as_str)
            .filter_map(|id| {
                let w: Wanted = serde_json::from_value(v.get("items")?.get(id)?.clone()).ok()?;
                Some(Wanted { id: id.to_string(), ..w })
            })
            .collect();
        out.sort_by_key(|w| w.minutes.is_none());
        Ok(out)
    });
    let mut seen = SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let key = format!("{}|{text}", plugin_dir.display());
    if *seen != key {
        *seen = key;
        match &asked {
            Ok(n) => note(plugin_dir, &format!("request read: {} announcements", n.len())),
            Err(e) => note(plugin_dir, &format!("request not understood: {e}")),
        }
        // (the stops heard are the page's list for the map)
        let map = state().map.clone();
        if let Ok(n) = &asked {
            let _files = FILES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let before = map_stops(&map);
            let mut m = before.clone();
            m.stops.extend(n.iter().flat_map(|w| [&w.stop, &w.next, &w.to]).filter(|s| !s.is_empty()).cloned());
            if map.is_empty() {
                note(plugin_dir, "the drive names no map: its stops are not listed");
            } else if m != before {
                match keep_map(&m) {
                    Ok(()) => note(plugin_dir, &format!("{} stops listed for {map}", m.stops.len())),
                    Err(e) => note(plugin_dir, &format!("stops not listed: {e}")),
                }
            }
        }
    }
    asked.unwrap_or_default()
}

/// The company's lines with a diversion today (their names, small letters) and the stops closed.
fn diversions() -> BTreeMap<String, Vec<String>> {
    crate::company::with(|s| {
        let Some(c) = s.company.as_ref() else { return BTreeMap::new() };
        c.lines
            .iter()
            .filter_map(|l| {
                let list = hub_core::company::ontime::disruptions(c, &c.date, &l.name);
                (!list.is_empty()).then(|| (l.name.trim().to_lowercase(), hub_core::company::ontime::closed_of(&list)))
            })
            .collect()
    })
}

/// A file of the plugin's data written when it changed.
fn publish(path: &Path, text: &str) -> Result<bool, String> {
    if std::fs::read_to_string(path).ok().as_deref() == Some(text) {
        return Ok(false);
    }
    put(path, text.as_bytes()).map(|()| true)
}

/// One look at what the plugin wants: the rules and the diversions told, the missing clips made
/// (a few at a time, so the first can be heard early), and the list written when it changed.
fn serve(plugin_dir: &Path) {
    let data = plugin_dir.join("data");
    if !data.is_dir() {
        return;
    }
    let rules = rules();
    let diverted = diversions();
    // (only what the plugin decides by: the sentences stay here)
    let map = state().map.to_lowercase();
    let told: Vec<Value> = rules
        .iter()
        .filter(|r| r.on && map.contains(&r.map.trim().to_lowercase()))
        .map(|r| json!({ "id": r.id, "trigger": r.trigger, "distance": r.distance, "line": r.line.trim(), "stop": r.stop.trim(), "at": r.at, "diversion": r.diversion, "key": r.key.trim(), "time": r.steps().iter().any(|(p, _)| p.text.contains("{timeleftterminus}") || p.texts.values().any(|t| t.contains("{timeleftterminus}"))) }))
        .collect();
    let lines: Vec<&String> = diverted.keys().collect();
    let _ = publish(&data.join("announce_rules.json"), &json!({ "rules": told, "diverted": lines }).to_string());

    let names = wanted(plugin_dir, &data);
    let folder = data.join("announce");
    let ready = installed() && on();
    let tongues = map_stops(&state().map.clone()).tongues();
    let mut files = BTreeMap::new();
    let mut made = 0;
    for w in names.iter().filter(|_| ready) {
        let Some(rule) = rules.iter().find(|r| r.on && r.id == w.rule) else { continue };
        let closed = diverted.get(&w.line.trim().to_lowercase()).cloned().unwrap_or_default();
        let values = Values {
            stop: w.stop.clone(),
            next: w.next.clone(),
            line: w.line.clone(),
            to: w.to.clone(),
            minutes: w.minutes,
            diversion: closed,
            diverted: diverted.contains_key(&w.line.trim().to_lowercase()),
            first: w.first,
            last: w.last,
        };
        let Some(parts) = segments(rule, &values, &tongues) else {
            files.insert(w.id.clone(), json!({ "skip": true }));
            continue;
        };
        let file = clip(&parts);
        let path = folder.join(&file);
        if !path.is_file() {
            if made == 3 || std::fs::create_dir_all(&folder).is_err() {
                continue;
            }
            made += 1;
            note(plugin_dir, &format!("making the clip {parts:?}"));
            if let Err(e) = make(&parts, &path) {
                note(plugin_dir, &format!("clip failed: {e}"));
                state().error = e;
                continue;
            }
            note(plugin_dir, &format!("clip made: {file}"));
        }
        files.insert(w.id.clone(), json!({ "file": format!("data/announce/{file}"), "seconds": length(&path) }));
    }
    let count = files.len();
    let list = json!({ "on": ready, "volume": settings().volume, "files": files }).to_string();
    match publish(&data.join("announce.json"), &list) {
        Ok(true) => note(plugin_dir, &format!("list written: on = {ready}, {count} of {} announcements ready", names.len())),
        Ok(false) => {}
        Err(e) => note(plugin_dir, &format!("list not written: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_read_and_logged() {
        let dir = std::env::temp_dir().join(format!("hub-announce-want-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::write(dir.join("data/announce_want.json"), r#"{"order":["a","b"],"items":{"a":{"rule":"here","stop":"B","line":"7"},"b":{"rule":"t","minutes":4}}}"#).unwrap();
        let w = wanted(&dir, &dir.join("data"));
        assert_eq!((w[0].id.as_str(), w[0].minutes, w[1].rule.as_str()), ("b", Some(4), "here"));
        assert!(std::fs::read_to_string(dir.join("data").join(LOG)).unwrap().contains("request read: 2 announcements"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_letter_sounds_are_taken_out() {
        let fixed = without_pairs(r#"{"audio":{"sample_rate":22050},"phoneme_id_map":{"a":[1],"aɪ":[161],"ː":[2]}}"#).unwrap();
        let v: Value = serde_json::from_str(&fixed).unwrap();
        assert_eq!(v["phoneme_id_map"], json!({ "a": [1], "ː": [2] }));
        assert_eq!(v["audio"]["sample_rate"], 22050);
        assert_eq!(without_pairs(r#"{"phoneme_id_map":{"a":[1]}}"#), None);
    }

    #[test]
    fn a_rule_becomes_one_clip() {
        let rule = &built_in(&Settings::default())[1];
        let values = Values { stop: "Depot".into(), ..Default::default() };
        let tongues = MapStops::default().tongues();
        // (no voice downloaded here: the English sentence)
        let parts = segments(rule, &values, &tongues).unwrap();
        assert_eq!(parts, [Segment::Chime, Segment::Say("en".into(), "Next stop: Depot.".into())]);
        assert_ne!(clip(&parts), clip(&parts[1..]));
        assert_eq!(segments(rule, &Values::default(), &tongues), None);
    }
}
