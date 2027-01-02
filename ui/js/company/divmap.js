// The stops of a diversion picked on the map (`fleetmap::diversion_map`), with the lines they
// affect: the company's and the others'.

import { html, useState } from '../../vendor/preact-htm.js';
import { useEffect, useMemo } from '../../vendor/preact-htm.js';
import { cmd } from './kit.js';

const path = (p) => {
  let d = '';
  // (north up: the map's y goes the other way on a screen)
  for (let i = 0; i + 1 < (p?.length || 0); i += 2) d += `${i ? 'L' : 'M'}${p[i]} ${-p[i + 1]}`;
  return d;
};

/** The lines calling at any of the stops named, each with the ways it does. */
export function affected(map, ids) {
  const ways = new Map();
  for (const stop of map.stops) {
    if (!ids.includes(stop.id)) continue;
    for (const [line, to] of stop.calls) {
      if (!ways.has(line)) ways.set(line, new Set());
      ways.get(line).add(to);
    }
  }
  return map.lines.filter((l) => ways.has(l.name)).map((l) => ({ ...l, towards: [...ways.get(l.name)] }));
}

export function DiversionMap({ value, done, cancel }) {
  const [map, setMap] = useState(null);
  const [error, setError] = useState('');
  const [picked, setPicked] = useState(value.closed_ids);
  const [swaps, setSwaps] = useState(value.replacements);
  // the replacement being picked: { closed, line }
  const [choosing, setChoosing] = useState(null);
  const [view, setView] = useState(null);
  const [drag, setDrag] = useState(null);
  const [over, setOver] = useState('');
  useEffect(() => {
    let alive = true;
    const ask = () =>
      cmd('co_more_divmap')
        .then((m) => {
          if (!alive) return;
          // (the day's timetable is still being read)
          if (m.reading) return setTimeout(ask, 1000);
          const xs = m.stops.map((s) => s.x);
          const ys = m.stops.map((s) => -s.y);
          const [x0, x1, y0, y1] = xs.length ? [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)] : [0, 1000, 0, 1000];
          const pad = Math.max(x1 - x0, y1 - y0) * 0.08 + 50;
          setView([x0 - pad, y0 - pad, x1 - x0 + 2 * pad, y1 - y0 + 2 * pad]);
          setMap(m);
        })
        .catch((e) => alive && setError(e.message || String(e)));
    ask();
    return () => {
      alive = false;
    };
  }, []);
  const roads = useMemo(() => (map ? map.roads.map((r) => path(r.p)).join('') : ''), [map]);
  const lines = map ? affected(map, picked) : [];
  const hit = new Set(lines.map((l) => l.name));
  const stopOf = (id) => map.stops.find((s) => s.id === id);
  const drop = (closed, line) => swaps.filter((r) => !(r.closed === closed && r.line === line));
  const choose = (closed, line, stop, name) => {
    setSwaps([...drop(closed, line), { closed, line, stop, name }]);
    setChoosing(null);
  };
  const click = (id) => {
    if (choosing) {
      if (!picked.includes(id)) choose(choosing.closed, choosing.line, id, stopOf(id).name);
      return;
    }
    if (picked.includes(id)) {
      setPicked(picked.filter((n) => n !== id));
      setSwaps(swaps.filter((r) => r.closed !== id));
    } else setPicked([...picked, id]);
  };
  const result = () => {
    const names = [...new Set(picked.map((id) => stopOf(id)?.name).filter(Boolean))];
    return { closed: names, closed_ids: picked, replacements: swaps, lines: lines.map((l) => l.name) };
  };
  // map units in one screen pixel
  const unit = (svg) => Math.max(view[2] / svg.clientWidth, view[3] / svg.clientHeight);
  const zoom = (factor, e) => {
    const box = e.currentTarget.getBoundingClientRect();
    const u = unit(e.currentTarget);
    // (what is under the pointer stays there)
    const x = view[0] + view[2] / 2 + (e.clientX - box.left - box.width / 2) * u;
    const y = view[1] + view[3] / 2 + (e.clientY - box.top - box.height / 2) * u;
    setView([x + (view[0] - x) * factor, y + (view[1] - y) * factor, view[2] * factor, view[3] * factor]);
  };
  const button = 'padding:7px 14px;border-radius:8px;border:1px solid #3a4565;background:#1b2133;color:#e8ecf6;cursor:pointer';
  return html`<div style="position:fixed;inset:0;z-index:1000;background:#0b0f1a;color:#e8ecf6;display:flex;flex-direction:column">
    <div style="display:flex;gap:10px;align-items:center;padding:10px 14px;border-bottom:1px solid #2a3350">
      <b>${choosing ? `Click the replacement for ${stopOf(choosing.closed)?.name}` : 'Pick the stops to close'}</b>
      <span style="opacity:.75">Click a stop. Drag to move, scroll to zoom.</span>
      <span style="flex:1">${over}</span>
      <button type="button" style=${button} onClick=${() => done(result(), lines)}>Use these stops</button>
      <button type="button" style=${button} onClick=${cancel}>Cancel</button>
    </div>
    ${!map
      ? html`<div style="padding:20px">${error || 'Reading the map…'}</div>`
      : html`<div style="flex:1;display:flex;min-height:0">
          <svg viewBox=${view.join(' ')} style="flex:1;min-width:0;height:100%;touch-action:none;cursor:grab"
            onWheel=${(e) => { e.preventDefault(); zoom(e.deltaY > 0 ? 1.2 : 1 / 1.2, e); }}
            onPointerDown=${(e) => setDrag({ x: e.clientX, y: e.clientY, view, moved: false })}
            onPointerMove=${(e) => {
              if (!drag) return;
              const [dx, dy] = [e.clientX - drag.x, e.clientY - drag.y];
              if (!drag.moved && Math.hypot(dx, dy) < 5) return;
              const u = unit(e.currentTarget);
              if (!drag.moved) setDrag({ ...drag, moved: true });
              setView([drag.view[0] - dx * u, drag.view[1] - dy * u, view[2], view[3]]);
            }}
            onPointerUp=${(e) => {
              const stop = e.target.closest('[data-stop]')?.dataset.stop;
              if (drag && !drag.moved && stop) click(Number(stop));
              setDrag(null);
            }}
            onPointerLeave=${() => setDrag(null)}>
            <path d=${roads} fill="none" stroke="#2c3654" stroke-width="2" vector-effect="non-scaling-stroke" />
            ${map.routes.map((r) => html`<path d=${path(r.p)} fill="none" stroke=${hit.has(r.line) ? '#ffae42' : '#4a6fb5'} stroke-width=${hit.has(r.line) ? 3.5 : 2} vector-effect="non-scaling-stroke" />`)}
            ${map.stops.map((s) => {
              const on = picked.includes(s.id);
              const instead = swaps.some((r) => r.stop === s.id);
              return html`<circle data-stop=${s.id} cx=${s.x} cy=${-s.y} r=${view[2] / (on ? 130 : 190)} fill=${on ? '#ff5c5c' : instead ? '#7ddc9a' : '#e8ecf6'} stroke="#0b0f1a" stroke-width="1.5" vector-effect="non-scaling-stroke" style="cursor:pointer"
                onPointerEnter=${() => setOver(s.name)}><title>${s.name}</title></circle>`;
            })}
          </svg>
          <div style="width:320px;overflow-y:auto;padding:12px;border-left:1px solid #2a3350">
            <b>Closed stops (${picked.length})</b>
            ${picked.map((id) => {
              const all = swaps.find((r) => r.closed === id && r.line === '');
              return html`<div style="margin:8px 0;border-top:1px solid #2a3350;padding-top:6px">
                <div style="display:flex;gap:6px"><span style="flex:1">${stopOf(id)?.name}</span><button type="button" style="background:none;border:0;color:inherit;cursor:pointer" title="Open it again" onClick=${() => click(id)}>✕</button></div>
                <div style="font-size:12px;margin-top:4px">All lines: ${all ? all.name : 'no replacement'}</div>
                <button type="button" style=${button} onClick=${() => setChoosing({ closed: id, line: '' })}>Pick replacement</button>
                ${all && html`<button type="button" style=${button} onClick=${() => setSwaps(drop(id, ''))}>None</button>`}
                ${affected(map, [id]).map((l) => {
                  const own = swaps.find((r) => r.closed === id && r.line === l.name);
                  return html`<div style="display:flex;gap:6px;align-items:center;font-size:12px;margin-top:4px">
                    <span style="flex:1">Line ${l.number}: ${own ? own.name || 'no replacement' : 'as all lines'}</span>
                    <button type="button" style=${button} onClick=${() => setChoosing({ closed: id, line: l.name })}>Pick</button>
                    <button type="button" style=${button} title="No replacement for this line" onClick=${() => setSwaps([...drop(id, l.name), { closed: id, line: l.name, stop: 0, name: '' }])}>None</button>
                    ${own && html`<button type="button" style=${button} title="Same as all lines" onClick=${() => setSwaps(drop(id, l.name))}>↺</button>`}
                  </div>`;
                })}
              </div>`;
            })}
            <div style="margin-top:14px"><b>Affected lines (${lines.length})</b></div>
            ${lines.map((l) => html`<div style="margin:6px 0"><b>${l.number}</b> <span style=${`font-size:12px;opacity:.8;color:${l.ours ? '#7ddc9a' : '#b8c0d8'}`}>${l.ours ? 'yours' : 'not yours'}</span><div style="font-size:12px;opacity:.75">to ${l.towards.join(', ')}</div></div>`)}
          </div>
        </div>`}
  </div>`;
}
