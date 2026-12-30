// Stop announcements (`announce.rs`): Piper and its voice downloaded once, switched on or off,
// and their options - volume, chime, wording and how each stop's name is said.

import { html, useEffect, useState } from '../../vendor/preact-htm.js';
import { call } from '../api.js';
import { Input, Select } from '../ui.js';
import { Button, Switch, tr } from './bits.js';

const WORDING = [
  ['line', 'Start of a trip'],
  ['next', 'Leaving a stop'],
  ['next_last', 'Leaving for the last stop'],
  ['here', 'Reaching a stop'],
  ['here_last', 'Reaching the last stop'],
];

function Options() {
  const [o, setO] = useState(null);
  const [draft, setDraft] = useState(null);
  const [fixes, setFixes] = useState({});
  const [error, setError] = useState('');
  const take = (v) => {
    setO(v);
    setDraft(v.settings);
    setFixes(Object.fromEntries(v.stops.map((s) => [s.name, s.fix])));
    setError('');
  };
  const run = (cmd, args) => call(cmd, args).then(take).catch((e) => setError(e.message || String(e)));
  useEffect(() => {
    run('addon_announce_options', {});
  }, []);
  if (!draft) return html`<p class="small bad">${error}</p>`;
  const save = (more) => run('addon_announce_save', { settings: { ...draft, ...more }, map: o.map });
  const row = 'display:flex;gap:8px;align-items:center;flex-wrap:wrap;margin:6px 0';
  return html`<div style="margin-top:8px">
    <div style=${row}>
      <span>${tr('Volume')}</span>
      <${Select} raw value=${draft.volume} options=${[0.25, 0.5, 0.75, 1].map((v) => [v, `${v * 100} %`])} onChange=${(volume) => save({ volume })} />
    </div>
    <${Switch} checked=${draft.chime} label="Chime before each announcement" onChange=${(chime) => save({ chime })} />
    <p style="margin:10px 0 2px"><b>${tr('Wording')}</b></p>
    <p class="muted small" style="margin:0">${tr('{stop}, {line} and {to} are filled in. Leave a box empty for the built-in sentence.')}</p>
    ${WORDING.map(
      ([key, label]) => html`<div style=${row}>
        <span style="width:190px">${tr(label)}</span>
        <${Input} raw value=${draft[key]} placeholder=${o.defaults[key]} style="flex:1;min-width:220px" onInput=${(v) => setDraft({ ...draft, [key]: v })} />
      </div>`,
    )}
    <${Button} icon="check" label="Save wording" onClick=${() => save({})} />
    <p style="margin:12px 0 2px"><b>${tr('Pronunciation')}</b></p>
    ${o.maps.length === 0
      ? html`<p class="muted small" style="margin:0">${tr('Drive a duty first: its stops are listed here.')}</p>`
      : html`<${Select} raw value=${o.map} options=${o.maps.map((m) => [m, m.split(/[\\/]/).slice(-2, -1)[0] || m])} onChange=${(map) => run('addon_announce_options', { map })} />
          <p class="muted small" style="margin:4px 0">${tr('Type a name as it should sound, then preview and save it.')}</p>
          <div style="max-height:320px;overflow-y:auto">
            ${o.stops.map(
              (s) => html`<div key=${s.name} style=${row}>
                <span style="width:190px">${s.name}</span>
                <${Input} raw value=${fixes[s.name]} placeholder=${s.auto} style="flex:1;min-width:180px" onInput=${(v) => setFixes({ ...fixes, [s.name]: v })} />
                <${Button} icon="volume_up" label="Preview" onClick=${() => call('addon_announce_preview', { stop: s.name, fix: fixes[s.name] }).catch((e) => setError(e.message || String(e)))} />
                <${Button} icon="check" label="Save" disabled=${fixes[s.name] === s.fix} onClick=${() => run('addon_announce_fix', { map: o.map, stop: s.name, fix: fixes[s.name] })} />
              </div>`,
            )}
          </div>`}
    ${error && html`<p class="small bad" style="margin:4px 0 0">${error}</p>`}
  </div>`;
}

/** Stop announcements: Piper and its voice downloaded once, then switched on or off. */
export function Announcements() {
  const [s, setS] = useState(null);
  const [open, setOpen] = useState(false);
  const look = () => call('addon_announce_state').then(setS).catch(() => {});
  useEffect(() => {
    look();
    const t = setInterval(look, 2000);
    return () => clearInterval(t);
  }, []);
  if (!s?.supported) return null;
  return html`<div style="margin-top:12px">
    <b>${tr('Stop announcements')}</b>
    <p class="muted small" style="margin:4px 0">${tr('Says the next stop on your bus, in an English voice made on this computer by Piper. Switch it off for buses that announce by themselves.')}</p>
    ${s.installed
      ? html`<${Switch} checked=${s.on} label="Announce the next stop" onChange=${(on) => call('addon_announce_set', { on }).then(setS)} />`
      : html`<${Button} icon="download" label=${s.busy ? 'Downloading…' : 'Download the voice (about 90 MB)'} disabled=${s.busy} onClick=${() => call('addon_announce_install').then(setS)} />`}
    ${s.installed && html`<div style="margin-top:6px">
      <${Button} icon=${open ? 'expand_less' : 'expand_more'} label="Announcement options" onClick=${() => setOpen(!open)} />
      ${open && html`<${Options} />`}
    </div>`}
    ${s.error && html`<p class="small bad" style="margin:4px 0 0">${s.error}</p>`}
    ${s.log && html`<p class="muted small" style="margin:4px 0 0;user-select:text;word-break:break-all">Log: ${s.log}</p>`}
  </div>`;
}
