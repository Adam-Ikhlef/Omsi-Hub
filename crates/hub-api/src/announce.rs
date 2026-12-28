//! Stop announcements spoken by Piper. The plugin (`lua/announce.lua`) writes the stop names of
//! the duty (`data/announce_want.json`); a worker here makes the clips and lists them
//! (`data/announce.json`); the plugin plays them on the bus.

use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, Once};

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
}

static STATE: Mutex<State> = Mutex::new(State { busy: false, error: String::new(), plugin: None });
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

/// The clip's file of a stop, the same for the same words in the same voice.
fn clip(name: &str) -> String {
    let sum = Sha256::digest(format!("{VOICE}|{}", sentence(name)).as_bytes());
    format!("{}.wav", sum.iter().take(8).map(|b| format!("{b:02x}")).collect::<String>())
}

/// What is said for a stop. (One line: Piper speaks a line at a time.)
fn sentence(name: &str) -> String {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("Next stop: {name}.")
}

fn speak(text: &str, to: &Path) -> Result<(), String> {
    let part = to.with_extension("part");
    let mut cmd = Command::new(piper());
    cmd.arg("--model").arg(model()).arg("--output_file").arg(&part).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|e| format!("Piper: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(format!("{text}\n").as_bytes()).map_err(|e| format!("Piper: {e}"))?;
    }
    let done = child.wait_with_output().map_err(|e| format!("Piper: {e}"))?;
    if !done.status.success() || !part.is_file() {
        let said = String::from_utf8_lossy(&done.stderr);
        let mut last: Vec<&str> = said.lines().rev().take(3).collect();
        last.reverse();
        return Err(format!("Piper: {} {}", done.status, last.join(" | ")));
    }
    std::fs::rename(&part, to).map_err(|e| e.to_string())
}

/// A drive starts with the plugin in `plugin_dir`: its stop names are answered from now on.
pub fn drive(plugin_dir: &Path) {
    // (an earlier duty's names are not this drive's)
    let _ = std::fs::remove_file(plugin_dir.join("data").join("announce_want.json"));
    let _ = std::fs::remove_file(plugin_dir.join("data").join("announce.json"));
    state().plugin = Some(plugin_dir.to_path_buf());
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
            std::thread::sleep(std::time::Duration::from_secs(1));
        });
    });
}

/// One look at what the plugin wants: the missing clips made one by one (a few at a time, so the
/// first stops can be heard early), and the list written when it changed.
fn serve(plugin_dir: &Path) {
    let data = plugin_dir.join("data");
    let names: Vec<String> = std::fs::read_to_string(data.join("announce_want.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| Some(v.get("names")?.as_array()?.iter().filter_map(|n| n.as_str().map(str::to_string)).collect()))
        .unwrap_or_default();
    let folder = data.join("announce");
    let ready = installed() && on();
    let mut files = BTreeMap::new();
    let mut made = 0;
    for name in names.iter().filter(|_| ready) {
        let file = clip(name);
        let path = folder.join(&file);
        if !path.is_file() {
            if made == 3 || std::fs::create_dir_all(&folder).is_err() {
                continue;
            }
            made += 1;
            if let Err(e) = speak(&sentence(name), &path) {
                note(plugin_dir, &format!("clip for \"{name}\" failed: {e}"));
                state().error = e;
                continue;
            }
            note(plugin_dir, &format!("clip made for \"{name}\": {file}"));
        }
        files.insert(name.clone(), format!("data/announce/{file}"));
    }
    let list = json!({ "on": ready, "files": files }).to_string();
    let path = data.join("announce.json");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(list.as_str()) && data.is_dir() {
        match put(&path, list.as_bytes()) {
            Ok(()) => note(plugin_dir, &format!("list written: on = {ready}, {} of {} stops have a clip", files.len(), names.len())),
            Err(e) => note(plugin_dir, &format!("list not written: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_has_one_clip_and_one_line() {
        assert_eq!(sentence("Main\n Station "), "Next stop: Main Station.");
        assert_eq!(clip("Main Station"), clip(" Main  Station"));
        assert_ne!(clip("Main Station"), clip("Depot"));
    }
}
