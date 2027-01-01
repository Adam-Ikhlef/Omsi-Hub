//! Stop announcements spoken by Piper. The plugin (`lua/announce.lua`) writes the stop names of
//! the duty (`data/announce_want.json`); a worker here makes the clips and lists them
//! (`data/announce.json`); the plugin plays them on the bus.

use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

use crate::announce_words::{built_in, chime, decode_wav, read_wav, render, silence, spoken, write_wav, Part, Rule, Settings, Values};
use crate::online::tr;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::Answer;

/// The last standalone Piper build for Windows (no Python), and its checksum.
const PIPER_ZIP: &str = "https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_windows_amd64.zip";
const PIPER_SHA256: &str = "f3c58906402b24f3a96d92145f58acba6d86c9b5db896d207f78dc80811efcea";
/// The voice: Alba, British English (dataset licensed CC BY 4.0, University of Edinburgh).
const VOICE: &str = "en_GB-alba-medium";
const VOICE_URL: &str = "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/en/en_GB/alba/medium/";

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

fn model() -> PathBuf {
    home().join(format!("{VOICE}.onnx"))
}

fn installed() -> bool {
    piper().is_file() && model().is_file() && home().join(format!("{VOICE}.onnx.json")).is_file()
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
            let sample = Values { stop: "Central Station".into(), next: "Town Hall".into(), line: "12".into(), to: "Airport".into(), minutes: Some(8), diversion: vec!["Market Square".into()] };
            let segments = segments(&rule, &sample, &BTreeMap::new()).ok_or("This rule has nothing to say.")?;
            play(&segments)?;
            return Ok(json!({ "ok": true }));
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
            let (map, stop, fix) = (text("map"), text("stop"), text("fix"));
            let _files = FILES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut m = map_stops(&map);
            if fix.trim().is_empty() {
                m.fixes.remove(&stop);
            } else {
                m.fixes.insert(stop, fix.trim().to_string());
            }
            keep_map(&m)?;
            return Ok(options(&map));
        }
        "addon_announce_preview" => {
            let text = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            preview(&text("stop"), &text("fix"))?;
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
                std::thread::spawn(|| {
                    let done = install();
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
    let map = maps.iter().find(|m| *m == map).or_else(|| maps.iter().find(|m| **m == state().map)).or_else(|| maps.first()).cloned().unwrap_or_default();
    let m = map_stops(&map);
    let stops: Vec<Value> = m.stops.iter().map(|n| json!({ "name": n, "auto": spoken(n, &BTreeMap::new()), "fix": m.fixes.get(n).cloned().unwrap_or_default() })).collect();
    json!({ "settings": settings(), "rules": rules(), "sounds": sounds(), "folder": home().join("sounds"), "maps": maps, "map": map, "stops": stops })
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

fn preview(stop: &str, fix: &str) -> Result<(), String> {
    let fixes = BTreeMap::from([(stop.to_string(), fix.to_string())]);
    play(&[Segment::Say(format!("Next stop: {}.", spoken(stop, &fixes)))])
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

fn install() -> Result<(), String> {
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
    for name in [format!("{VOICE}.onnx.json"), format!("{VOICE}.onnx")] {
        put(&home.join(&name), &download(&format!("{VOICE_URL}{name}"))?)?;
    }
    Ok(())
}

/// What a clip is made of.
#[derive(Debug, Clone, PartialEq)]
enum Segment {
    Chime,
    Pause(f64),
    Say(String),
    /// A sound of the player's folder, and its size (a changed file makes a new clip).
    File(String, u64),
}

/// A rule's parts filled in. None: nothing to play (a sentence asks for what there is none of).
fn segments(rule: &Rule, values: &Values, fixes: &BTreeMap<String, String>) -> Option<Vec<Segment>> {
    let mut out = Vec::new();
    for Part { kind, text, seconds, .. } in &rule.parts {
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
            "say" if !text.trim().is_empty() => out.push(Segment::Say(render(text, values, fixes)?)),
            _ => {}
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The clip's file, the same for the same sounds and voice.
fn clip(segments: &[Segment]) -> String {
    let sum = Sha256::digest(format!("{VOICE}|{segments:?}").as_bytes());
    format!("{}.wav", sum.iter().take(8).map(|b| format!("{b:02x}")).collect::<String>())
}

/// The segments joined into one WAV: one sound, so nothing talks over itself.
fn make(segments: &[Segment], to: &Path) -> Result<(), String> {
    // (Piper's rate; taken from the speech when there is some)
    let mut rate = 22_050;
    let mut spoken = Vec::new();
    for s in segments {
        if let Segment::Say(text) = s {
            let file = to.with_extension("say.wav");
            speak(text, &file)?;
            let wav = std::fs::read(&file).map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(&file);
            let (r, samples) = read_wav(&wav).ok_or("Piper made a file that cannot be read")?;
            rate = r;
            spoken.push(samples.to_vec());
        }
    }
    let mut spoken = spoken.into_iter();
    let mut all = Vec::new();
    for s in segments {
        match s {
            Segment::Chime => all.extend(chime(rate)),
            Segment::Pause(seconds) => all.extend(silence(rate, *seconds)),
            Segment::Say(_) => all.extend(spoken.next().unwrap_or_default()),
            Segment::File(name, _) => {
                let wav = std::fs::read(home().join("sounds").join(name)).map_err(|e| format!("{name}: {e}"))?;
                all.extend(decode_wav(&wav, rate).ok_or_else(|| format!("{name}: not a 16-bit PCM WAV file"))?);
            }
        }
    }
    put(to, &write_wav(rate, &all))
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

fn speak(text: &str, to: &Path) -> Result<(), String> {
    let part = to.with_extension("part");
    let _ = std::fs::remove_file(&part);
    // (into a file, not a pipe: it can be read however Piper ends)
    let said = home().join("piper.log");
    let errors = std::fs::File::create(&said).map_err(|e| format!("{}: {e}", said.display()))?;
    let mut cmd = Command::new(piper());
    cmd.arg("--model").arg(model()).arg("--output_file").arg(&part).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(errors);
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
            if !map.is_empty() && m != before {
                let _ = keep_map(&m);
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
        .map(|r| json!({ "id": r.id, "trigger": r.trigger, "distance": r.distance, "line": r.line.trim(), "stop": r.stop.trim(), "at": r.at, "diversion": r.diversion, "key": r.key.trim(), "time": r.parts.iter().any(|p| p.text.contains("{timeleftterminus}")) }))
        .collect();
    let lines: Vec<&String> = diverted.keys().collect();
    let _ = publish(&data.join("announce_rules.json"), &json!({ "rules": told, "diverted": lines }).to_string());

    let names = wanted(plugin_dir, &data);
    let folder = data.join("announce");
    let ready = installed() && on();
    let fixes = map_stops(&state().map.clone()).fixes;
    let mut files = BTreeMap::new();
    let mut made = 0;
    for w in names.iter().filter(|_| ready) {
        let Some(rule) = rules.iter().find(|r| r.on && r.id == w.rule) else { continue };
        let closed = diverted.get(&w.line.trim().to_lowercase()).cloned().unwrap_or_default();
        let values = Values { stop: w.stop.clone(), next: w.next.clone(), line: w.line.clone(), to: w.to.clone(), minutes: w.minutes, diversion: closed };
        let Some(parts) = segments(rule, &values, &fixes) else {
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
    fn a_rule_becomes_one_clip() {
        let rule = &built_in(&Settings::default())[1];
        let values = Values { stop: "Depot".into(), ..Default::default() };
        let parts = segments(rule, &values, &BTreeMap::new()).unwrap();
        assert_eq!(parts, [Segment::Chime, Segment::Say("Next stop: Depot.".into())]);
        assert_ne!(clip(&parts), clip(&parts[1..]));
        assert_eq!(segments(rule, &Values::default(), &BTreeMap::new()), None);
    }
}
