//! Stop announcements spoken by Piper. The plugin (`lua/announce.lua`) writes the stop names of
//! the duty (`data/announce_want.json`); a worker here makes the clips and lists them
//! (`data/announce.json`); the plugin plays them on the bus.

use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

use crate::announce_words::{spoken, with_chime, Settings};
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
            let new = Settings { volume: new.volume.clamp(0.1, 1.0), ..new };
            std::fs::create_dir_all(home()).map_err(|e| e.to_string())?;
            put(&home().join("settings.json"), &serde_json::to_vec_pretty(&new).map_err(|e| e.to_string())?)?;
            return Ok(options(args.get("map").and_then(Value::as_str).unwrap_or("")));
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
    json!({ "settings": settings(), "defaults": Settings::default(), "maps": maps, "map": map, "stops": stops })
}

/// One sentence made and played on this computer.
fn preview(stop: &str, fix: &str) -> Result<(), String> {
    if !installed() {
        return Err(tr("Download the voice first."));
    }
    let s = settings();
    let fixes = BTreeMap::from([(stop.to_string(), fix.to_string())]);
    let text = s.sentence("next", stop, "1", &fixes).unwrap_or_default();
    let wav = home().join("preview.wav");
    speak(&text, &wav, s.chime)?;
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

/// A sentence on one line (Piper speaks a line at a time).
fn sentence(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The clip's file, the same for the same words, voice and chime.
fn clip(text: &str, chime: bool) -> String {
    let sum = Sha256::digest(format!("{VOICE}|{chime}|{text}").as_bytes());
    format!("{}.wav", sum.iter().take(8).map(|b| format!("{b:02x}")).collect::<String>())
}

/// How long Piper may take for one clip before it is stopped (a slow PC, a first start).
const PIPER_TIME: Duration = Duration::from_secs(90);

fn speak(text: &str, to: &Path, chime: bool) -> Result<(), String> {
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
        if chime {
            let wav = std::fs::read(&part).map_err(|e| e.to_string())?;
            std::fs::write(&part, with_chime(&wav)).map_err(|e| e.to_string())?;
        }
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

/// A sentence the plugin asks for: its key in the list, and what it is made of.
#[derive(Debug, PartialEq)]
struct Wanted {
    id: String,
    kind: String,
    stop: String,
    line: String,
}

/// The sentences the plugin asks for, a new request written into the log (and one that cannot be
/// read).
fn wanted(plugin_dir: &Path, data: &Path) -> Vec<Wanted> {
    static SEEN: Mutex<String> = Mutex::new(String::new());
    let Ok(bytes) = std::fs::read(data.join("announce_want.json")) else { return Vec::new() };
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let asked: Result<Vec<Wanted>, String> = serde_json::from_str::<Value>(&text).map_err(|e| e.to_string()).and_then(|v| {
        let ids = v.get("names").and_then(Value::as_array).ok_or("no list of sentences")?;
        let part = |id: &str, k: &str| v.get("parts").and_then(|p| p.get(id)).and_then(|p| p.get(k)).and_then(Value::as_str).unwrap_or("").to_string();
        Ok(ids.iter().filter_map(Value::as_str).map(|id| Wanted { id: id.to_string(), kind: part(id, "kind"), stop: part(id, "stop"), line: part(id, "line") }).collect())
    });
    let mut seen = SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let key = format!("{}|{text}", plugin_dir.display());
    if *seen != key {
        *seen = key;
        match &asked {
            Ok(n) => note(plugin_dir, &format!("request read: {} sentences", n.len())),
            Err(e) => note(plugin_dir, &format!("request not understood: {e}")),
        }
        // (the stops heard are the page's list for the map)
        let map = state().map.clone();
        if let Ok(n) = &asked {
            let _files = FILES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let before = map_stops(&map);
            let mut m = before.clone();
            m.stops.extend(n.iter().filter(|w| !w.stop.is_empty()).map(|w| w.stop.clone()));
            if !map.is_empty() && m != before {
                let _ = keep_map(&m);
            }
        }
    }
    asked.unwrap_or_default()
}

/// One look at what the plugin wants: the missing clips made one by one (a few at a time, so the
/// first stops can be heard early), and the list written when it changed.
fn serve(plugin_dir: &Path) {
    let data = plugin_dir.join("data");
    let names = wanted(plugin_dir, &data);
    let folder = data.join("announce");
    let ready = installed() && on();
    let settings = settings();
    let fixes = map_stops(&state().map.clone()).fixes;
    let mut files = BTreeMap::new();
    let mut made = 0;
    for w in names.iter().filter(|_| ready) {
        // (a plugin of before the kinds: the sentence is its own key)
        let text = settings.sentence(&w.kind, &w.stop, &w.line, &fixes).unwrap_or_else(|| sentence(&w.id));
        let file = clip(&text, settings.chime);
        let path = folder.join(&file);
        if !path.is_file() {
            if made == 3 || std::fs::create_dir_all(&folder).is_err() {
                continue;
            }
            made += 1;
            note(plugin_dir, &format!("making the clip for \"{text}\""));
            if let Err(e) = speak(&text, &path, settings.chime) {
                note(plugin_dir, &format!("clip for \"{text}\" failed: {e}"));
                state().error = e;
                continue;
            }
            note(plugin_dir, &format!("clip made for \"{text}\": {file}"));
        }
        files.insert(w.id.clone(), format!("data/announce/{file}"));
    }
    let list = json!({ "on": ready, "volume": settings.volume, "files": files }).to_string();
    let path = data.join("announce.json");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(list.as_str()) && data.is_dir() {
        match put(&path, list.as_bytes()) {
            Ok(()) => note(plugin_dir, &format!("list written: on = {ready}, {} of {} sentences have a clip", files.len(), names.len())),
            Err(e) => note(plugin_dir, &format!("list not written: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_read_and_logged() {
        let dir = std::env::temp_dir().join(format!("hub-announce-want-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::write(dir.join("data/announce_want.json"), r#"{"names":["This is B."],"parts":{"This is B.":{"kind":"here","stop":"B","line":"7"}}}"#).unwrap();
        assert_eq!(wanted(&dir, &dir.join("data")), [Wanted { id: "This is B.".into(), kind: "here".into(), stop: "B".into(), line: "7".into() }]);
        assert!(std::fs::read_to_string(dir.join("data").join(LOG)).unwrap().contains("request read: 1 sentences"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_sentence_has_one_clip() {
        assert_eq!(sentence("Next stop:\n Main Station. "), "Next stop: Main Station.");
        assert_ne!(clip("Depot", true), clip("Depot", false));
        assert_ne!(clip("Depot", true), clip("Main Station", true));
    }
}
