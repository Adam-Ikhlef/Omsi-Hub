// The announcements' settings page (`announce.rs`): Piper and its voice, the rules (when, only if,
// play), and how each stop's name is said.

import { html, useEffect, useState } from '../../vendor/preact-htm.js';
import { call } from '../api.js';
import { S } from '../store.js';
import { Input, Select } from '../ui.js';
import { Button, Switch, tr } from './bits.js';
import { NodeEditor, fromParts } from './announce-nodes.js';

const WHEN = [
  ['trip_start', 'The trip starts'],
  ['depart', 'The bus leaves a stop'],
  ['before', 'A distance before a stop'],
  ['arrive', 'The bus reaches a stop'],
  ['doors_open', 'The doors open at a stop'],
  ['doors_close', 'The doors close at a stop'],
  ['hotkey', 'You press a key'],
];
const WHERE = [
  ['any', 'Any stop'],
  ['first', 'First stop only'],
  ['last', 'Last stop only'],
  ['not_last', 'Every stop but the last'],
];
const PLAY = [
  ['chime', 'Chime'],
  ['say', 'Sentence'],
  ['pause', 'Pause'],
  ['file', 'Sound file'],
];
const row = 'display:flex;gap:8px;align-items:center;flex-wrap:wrap;margin:6px 0';
const grow = 'flex:1;min-width:200px';

/** A map's main language, and the others announced after it. */
function Languages({ o, maps, run }) {
  const save = (main, others) => run('addon_announce_map', { map: o.map, main, others }, true);
  return html`<div>
    <div style=${row}>
      <span>Map</span>
      <${Select} raw value=${o.map} placeholder="Choose a map" options=${maps} onChange=${(map) => run('addon_announce_options', { map }, true)} />
      <span>Main language</span>
      <${Select} raw value=${o.main} options=${o.voices.map((v) => [v.lang, v.label])} onChange=${(main) => save(main, o.others.filter((x) => x.lang !== main))} />
    </div>
    ${o.voices
      .filter((v) => v.lang !== o.main)
      .map((v) => {
        const other = o.others.find((x) => x.lang === v.lang);
        return html`<div style=${row}>
          <div style="min-width:220px"><${Switch} checked=${!!other} label=${`Also announce in ${v.label}`}
            onChange=${(on) => save(o.main, on ? [...o.others, { lang: v.lang, translated: v.lang === 'ar' }] : o.others.filter((x) => x.lang !== v.lang))} /></div>
          ${other && html`<${Select} raw value=${other.translated} options=${[[false, 'Original stop names'], [true, 'My translations']]}
            onChange=${(translated) => save(o.main, o.others.map((x) => (x.lang === v.lang ? { ...x, translated } : x)))} />`}
        </div>`;
      })}
    <p class="muted small" style="margin:0">The others follow the main one in the order you switched them on.</p>
  </div>`;
}

/** One rule's "when", "only if" and "play". */
function Rule({ rule, sounds, voices, translations, map, builtIn, change, remove, fail, openNodes }) {
  const set = (more) => change({ ...rule, ...more });
  const [said, setSaid] = useState('');
  const tryIt = (r) => {
    setSaid('Making…');
    return call('addon_announce_try', { rule: r, map }).then((a) => setSaid(a.said)).catch((e) => setSaid(e.message || String(e)));
  };
  const part = (i, more) => set({ parts: rule.parts.map((p, k) => (k === i ? { ...p, ...more } : p)) });
  const move = (i, by) => {
    const parts = [...rule.parts];
    if (i + by < 0 || i + by >= parts.length) return;
    [parts[i], parts[i + by]] = [parts[i + by], parts[i]];
    set({ parts });
  };
  const add = (kind) => set({ parts: [...rule.parts, { kind, text: '', seconds: kind === 'pause' ? 1 : 0, texts: {} }] });
  return html`<div style="margin:4px 0 12px 16px">
    <div style=${row}><span style="width:90px">Name</span><${Input} raw value=${rule.name} style=${grow} onInput=${(name) => set({ name })} /></div>
    <div style=${row}>
      <span style="width:90px">When</span>
      <${Select} raw value=${rule.trigger} options=${WHEN} onChange=${(trigger) => set({ trigger })} />
      ${rule.trigger === 'before' && html`<${Input} raw value=${String(rule.distance)} style="width:90px" onInput=${(v) => set({ distance: Math.min(5000, Number(v.replace(/\D/g, '')) || 0) })} /><span>metres</span>`}
      ${rule.trigger === 'hotkey' && html`<${Input} raw value=${rule.key} placeholder="F10 or Ctrl+KeyH" style="width:170px" onInput=${(key) => set({ key })} />`}
    </div>
    <div style=${row}>
      <span style="width:90px">Only if</span>
      <${Select} raw value=${rule.at} options=${WHERE} onChange=${(at) => set({ at })} />
      <${Input} raw value=${rule.line} placeholder="any line" style="width:110px" onInput=${(line) => set({ line })} />
      <${Input} raw value=${rule.stop} placeholder="any stop name" style="width:180px" onInput=${(stop) => set({ stop })} />
      <${Input} raw value=${rule.map} placeholder="any map" style="width:140px" onInput=${(map) => set({ map })} />
    </div>
    <${Switch} checked=${rule.diversion} label="Only when the line has a diversion (company mode)" onChange=${(diversion) => set({ diversion })} />
    ${rule.graph
      ? html`<div style=${row}>
          <span class="muted small">This announcement is drawn as nodes.</span>
          <${Button} icon="edit" label="Open node editor" onClick=${openNodes} />
          <${Button} icon="volume_up" label="Try it" onClick=${() => tryIt(rule)} />
          <${Button} icon="delete" label="Back to the simple list" onClick=${() => set({ graph: null })} />
          ${!builtIn && html`<${Button} icon="delete" label="Delete rule" onClick=${remove} />`}
        </div>`
      : html`<div>
    <div style=${row}><${Button} icon="edit" label="Edit as nodes" onClick=${() => { set({ graph: fromParts(rule.parts) }); openNodes(); }} /></div>
    <p style="margin:8px 0 2px">Play, in this order</p>
    ${rule.parts.map(
      (p, i) => html`<div style=${row}>
        <${Select} raw value=${p.kind} options=${PLAY} onChange=${(kind) => part(i, { kind })} />
        ${p.kind === 'say' &&
        html`<div style="flex:1;min-width:260px">
          ${voices.map(
            (v) => html`<div style=${row}>
              <span style="width:60px" class="muted small">${v.label}</span>
              <${Input} raw value=${v.lang === 'en' ? p.text : p.texts?.[v.lang] || ''} placeholder=${translations[rule.id]?.[v.lang] || 'Type the sentence'} style=${grow}
                onInput=${(text) => part(i, v.lang === 'en' ? { text } : { texts: { ...p.texts, [v.lang]: text } })} />
            </div>`,
          )}
        </div>`}
        ${p.kind === 'file' && html`<${Select} raw value=${p.text} placeholder="Choose a sound" options=${sounds.map((n) => [n, n])} onChange=${(text) => part(i, { text })} />`}
        ${p.kind === 'pause' && html`<${Input} raw value=${String(p.seconds)} style="width:70px" onInput=${(v) => part(i, { seconds: Math.min(10, Number(v.replace(/[^0-9.]/g, '')) || 0) })} /><span>seconds</span>`}
        <${Button} icon="expand_less" label="Up" onClick=${() => move(i, -1)} />
        <${Button} icon="expand_more" label="Down" onClick=${() => move(i, 1)} />
        <${Button} icon="delete" label="Remove" onClick=${() => set({ parts: rule.parts.filter((_, k) => k !== i) })} />
        <${Switch} checked=${!!p.only_diversion} label="Only with a diversion" onChange=${(only_diversion) => part(i, { only_diversion })} />
      </div>`,
    )}
    <div style=${row}>
      ${PLAY.map(([kind, label]) => html`<${Button} icon="add" label=${label} onClick=${() => add(kind)} />`)}
      <${Button} icon="volume_up" label="Try it" onClick=${() => tryIt(rule)} />
      ${!builtIn && html`<${Button} icon="delete" label="Delete rule" onClick=${remove} />`}
    </div>
    </div>`}
    ${said && html`<p class="small" style="margin:4px 0">${said}</p>`}
  </div>`;
}

const BUILT_IN = ['line', 'next', 'next_last', 'here', 'here_last'];

function Options({ busy }) {
  const [o, setO] = useState(null);
  const [rules, setRules] = useState([]);
  const [typed, setTyped] = useState({});
  const [lang, setLang] = useState('en');
  const [installedMaps, setInstalledMaps] = useState([]);
  const [open, setOpen] = useState(null);
  const [drawing, setDrawing] = useState(null);
  const [changed, setChanged] = useState(false);
  const [error, setError] = useState('');
  const fail = (e) => setError(e.message || String(e));
  // (`keepRules`: the rules being edited are not replaced by what is saved)
  const take = (v, keepRules) => {
    setO(v);
    if (!keepRules) {
      setRules(v.rules);
      setChanged(false);
    }
    setTyped({});
    setError('');
  };
  const run = (cmd, args, keepRules) => call(cmd, args).then((v) => take(v, keepRules)).catch(fail);
  // (again when a download ends, without losing rules being edited)
  useEffect(() => {
    if (!busy) run('addon_announce_options', { map: o?.map || '' }, !!o);
  }, [busy]);
  // (every installed map, as company and shift mode list them)
  useEffect(() => {
    call('hub_maps').then((all) => {
      setInstalledMaps(all);
      const chosen = S.choice?.map;
      if (chosen && all.some((m) => m.file === chosen)) run('addon_announce_options', { map: chosen }, true);
    }).catch(fail);
  }, []);
  if (!o) return html`<p class="small bad">${error}</p>`;
  const edit = (next) => {
    setRules(next);
    setChanged(true);
  };
  // (the languages with names of their own: the main one, and those set to translations)
  const named = [o.main, ...o.others.filter((x) => x.translated).map((x) => x.lang)];
  const shown = named.includes(lang) ? lang : o.main;
  const labelOf = (l) => o.voices.find((v) => v.lang === l)?.label || l;
  const addRule = () => {
    const id = `r${Date.now()}`;
    edit([...rules, { id, name: 'My announcement', on: true, trigger: 'depart', distance: 150, line: '', stop: '', at: 'any', diversion: false, map: '', key: '', parts: [{ kind: 'say', text: '', seconds: 0, texts: {} }] }]);
    setOpen(id);
  };
  return html`<div style="margin-top:12px">
    <div style=${row}>
      <span>Volume</span>
      <${Select} raw value=${o.settings.volume} options=${[0.25, 0.5, 0.75, 1].map((v) => [v, `${v * 100} %`])} onChange=${(volume) => run('addon_announce_save', { settings: { ...o.settings, volume }, map: o.map }, true)} />
    </div>
    <p style="margin:12px 0 2px"><b>Voices</b></p>
    ${o.voices.map(
      (v) => html`<div style=${row}>
        <span style="width:90px">${v.label}</span>
        ${v.installed
          ? html`<span class="muted small">Downloaded</span>`
          : html`<${Button} icon="download" label=${busy ? 'Downloading…' : 'Download (about 60 MB)'} disabled=${busy} onClick=${() => call('addon_announce_install', { voice: v.lang }).catch(fail)} />`}
      </div>`,
    )}
    <p style="margin:12px 0 2px"><b>Announcements</b></p>
    <p class="muted small" style="margin:0 0 6px">Words in braces are filled in: {stop}, {next}, {line}, {to}, {timeleftterminus}, {diversion} (the closed stops). A rule that asks for {diversion} stays silent when there is none.</p>
    ${rules.map(
      (rule) => html`<div key=${rule.id}>
        <div style=${row}>
          <div style=${grow}><${Switch} checked=${rule.on} label=${rule.name || 'Unnamed'} onChange=${(on) => edit(rules.map((r) => (r.id === rule.id ? { ...r, on } : r)))} /></div>
          <${Button} icon=${open === rule.id ? 'expand_less' : 'expand_more'} label="Edit" onClick=${() => setOpen(open === rule.id ? null : rule.id)} />
        </div>
        ${open === rule.id &&
        html`<${Rule} rule=${rule} sounds=${o.sounds} voices=${o.voices} translations=${o.translations} map=${o.map} builtIn=${BUILT_IN.includes(rule.id)} fail=${fail}
          change=${(next) => edit(rules.map((r) => (r.id === rule.id ? next : r)))}
          remove=${() => edit(rules.filter((r) => r.id !== rule.id))} openNodes=${() => setDrawing(rule.id)} />`}
      </div>`,
    )}
    ${rules.some((r) => r.id === drawing && r.graph) &&
    html`<${NodeEditor} rule=${rules.find((r) => r.id === drawing)} voices=${o.voices} sounds=${o.sounds} translations=${o.translations} when=${WHEN} where=${WHERE}
      change=${(next) => edit(rules.map((r) => (r.id === drawing ? next : r)))} changed=${changed}
      save=${() => run('addon_announce_rules', { rules, map: o.map })}
      preview=${(rule) => call('addon_announce_try', { rule, map: o.map })} error=${error} close=${() => setDrawing(null)} />`}
    <div style=${row}>
      <${Button} icon="add" label="Add announcement" onClick=${addRule} />
      <${Button} icon="check" label=${changed ? 'Save announcements' : 'Saved'} disabled=${!changed} onClick=${() => run('addon_announce_rules', { rules, map: o.map })} />
      <${Button} icon="refresh" label="Restore built-in ones" onClick=${() => run('addon_announce_restore', { map: o.map })} />
    </div>
    <p style="margin:12px 0 2px"><b>Your sounds</b></p>
    <p class="muted small" style="margin:0;word-break:break-all">Put 16-bit WAV files into ${o.folder}, then refresh.</p>
    <div style=${row}>
      <${Button} icon="folder_open" label="Open folder" onClick=${() => call('addon_announce_folder').catch(fail)} />
      <${Button} icon="refresh" label="Refresh sounds" onClick=${() => run('addon_announce_options', { map: o.map }, true)} />
    </div>
    <p style="margin:12px 0 2px"><b>Languages and stop names</b></p>
    ${installedMaps.length === 0
      ? html`<p class="muted small" style="margin:0">No maps found.</p>`
      : html`<${Languages} o=${o} maps=${installedMaps.map((m) => [m.file, m.friendly || m.name])} run=${run} />
          ${o.stops.length === 0 && html`<p class="muted small" style="margin:4px 0">Drive a duty on this map to list its stops here.</p>`}
          <div style=${row}>
            <span>Stop names in</span>
            <${Select} raw value=${shown} options=${named.map((l) => [l, labelOf(l)])} onChange=${(l) => { setLang(l); setTyped({}); }} />
          </div>
          <p class="muted small" style="margin:4px 0">${shown === o.main ? 'Type a name as it should sound, then preview and save it.' : 'Type the translation. A stop left empty keeps its original name, said by the main language’s voice.'}</p>
          <div style="max-height:320px;overflow-y:auto">
            ${o.stops.map((stop) => {
              const saved = o.names[shown]?.[stop.name] || '';
              const value = typed[stop.name] ?? saved;
              return html`<div key=${shown + stop.name} style=${row}>
                <span style="width:190px">${stop.name}</span>
                <${Input} raw value=${value} placeholder=${stop.auto} style="flex:1;min-width:180px" onInput=${(v) => setTyped({ ...typed, [stop.name]: v })} />
                <${Button} icon="volume_up" label="Preview" onClick=${() => call('addon_announce_preview', { lang: shown, stop: stop.name, text: value }).catch(fail)} />
                <${Button} icon="check" label="Save" disabled=${value === saved} onClick=${() => run('addon_announce_fix', { map: o.map, lang: shown, stop: stop.name, text: value }, true)} />
              </div>`;
            })}
          </div>`}
    ${error && html`<p class="small bad" style="margin:4px 0 0">${error}</p>`}
  </div>`;
}

/** Stop announcements: Piper and its voice downloaded once, then switched on or off. */
export function Announcements() {
  const [s, setS] = useState(null);
  const look = () => call('addon_announce_state').then(setS).catch(() => {});
  useEffect(() => {
    look();
    const t = setInterval(look, 2000);
    return () => clearInterval(t);
  }, []);
  if (!s?.supported) return html`<p class="muted small">Announcements need Windows.</p>`;
  return html`<div style="margin-top:12px">
    <b>${tr('Stop announcements')}</b>
    <p class="muted small" style="margin:4px 0">${tr('Announcements on your bus, in an English voice made on this computer by Piper. Switch them off for buses that announce by themselves.')}</p>
    ${s.installed
      ? html`<${Switch} checked=${s.on} label="Play announcements" onChange=${(on) => call('addon_announce_set', { on }).then(setS)} />`
      : html`<${Button} icon="download" label=${s.busy ? 'Downloading…' : 'Download the voice (about 90 MB)'} disabled=${s.busy} onClick=${() => call('addon_announce_install').then(setS)} />`}
    <${Options} busy=${s.busy} />
    ${s.error && html`<p class="small bad" style="margin:4px 0 0">${s.error}</p>`}
    ${s.log && html`<p class="muted small" style="margin:4px 0 0;user-select:text;word-break:break-all">Log: ${s.log}</p>`}
  </div>`;
}
