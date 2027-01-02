// An announcement drawn as nodes, like a shader editor: the trigger on the left, wires to what is
// played, conditions with a "yes" and a "no" way (`announce_words.rs` walks it).

import { html, useState } from '../../vendor/preact-htm.js';
import { Input, Select } from '../ui.js';
import { Button, Switch } from './bits.js';

const W = 270;
const KINDS = { chime: 'Chime', say: 'Sentence', pause: 'Pause', file: 'Sound file', condition: 'Condition' };
const CONDITIONS = [
  ['diversion', 'There is a diversion'],
  ['first', 'It is the first stop'],
  ['last', 'It is the last stop'],
  ['line', 'The line is'],
  ['stop', 'The stop’s name contains'],
];

const newId = () => `n${Date.now().toString(36)}${Math.floor(Math.random() * 1e4)}`;
const blank = () => ({ kind: '', text: '', seconds: 1, texts: {}, only_diversion: false });

/** The list's steps as a chain of nodes; a step for diversions only gets its condition node. */
export function fromParts(parts) {
  const nodes = [];
  const links = [];
  let ends = [['start', 'next']];
  let x = 340;
  const put = (node) => {
    nodes.push({ ...node, x, y: node.kind === 'condition' ? 40 : 60, part: node.part || blank(), cond: node.cond || { kind: 'diversion', value: '', not: false } });
    ends.forEach(([from, out]) => links.push({ from, out, to: node.id }));
    x += W + 60;
  };
  for (const p of parts) {
    const id = newId();
    if (p.only_diversion) {
      const q = newId();
      put({ id: q, kind: 'condition' });
      ends = [[q, 'yes']];
      put({ id, kind: p.kind, part: { ...blank(), ...p } });
      ends = [[id, 'next'], [q, 'no']];
    } else {
      put({ id, kind: p.kind, part: { ...blank(), ...p } });
      ends = [[id, 'next']];
    }
  }
  return { nodes, links };
}

// where the sockets are, in the canvas
const into = (n) => [n.x, n.y + 16];
const outOf = (n, out) => [n.x + W, n.y + (out === 'no' ? 48 : 16)];
const wire = ([a, b], [c, d]) => {
  const bend = Math.max(40, Math.abs(c - a) / 2);
  return `M ${a} ${b} C ${a + bend} ${b}, ${c - bend} ${d}, ${c} ${d}`;
};

export function NodeEditor({ rule, voices, sounds, translations, when, where, change, changed, save, preview, error, close }) {
  const [pan, setPan] = useState([0, 0]);
  const [drag, setDrag] = useState(null);
  const [said, setSaid] = useState('');
  const tryIt = () => {
    setSaid('Making…');
    preview(rule).then((a) => setSaid(a.said)).catch((e) => setSaid(e.message || String(e)));
  };
  const graph = rule.graph;
  const start = { id: 'start', x: 20, y: 60 };
  const find = (id) => (id === 'start' ? start : graph.nodes.find((n) => n.id === id));
  const put = (more) => change({ ...rule, graph: { ...graph, ...more } });
  const node = (id, more) => put({ nodes: graph.nodes.map((n) => (n.id === id ? { ...n, ...more } : n)) });
  const remove = (id) => put({ nodes: graph.nodes.filter((n) => n.id !== id), links: graph.links.filter((l) => l.from !== id && l.to !== id) });
  const add = (kind) => put({ nodes: [...graph.nodes, { id: newId(), kind, x: 360 - pan[0] + (graph.nodes.length % 5) * 24, y: 260 - pan[1] + (graph.nodes.length % 5) * 24, part: blank(), cond: { kind: 'diversion', value: '', not: false } }] });
  // a pointer in canvas places
  const at = (e) => {
    const box = e.currentTarget.getBoundingClientRect();
    return [e.clientX - box.left - pan[0], e.clientY - box.top - pan[1]];
  };
  const down = (e) => {
    const t = e.target;
    if (t.closest('input,select,button,label,[data-body]')) return;
    const out = t.closest('[data-out]');
    const head = t.closest('[data-head]');
    if (out) setDrag({ wire: out.dataset.node, out: out.dataset.out, to: at(e) });
    else if (head) {
      const n = find(head.dataset.head);
      const [x, y] = at(e);
      setDrag({ move: n.id, dx: x - n.x, dy: y - n.y });
    } else setDrag({ pan: [e.clientX - pan[0], e.clientY - pan[1]] });
    e.currentTarget.setPointerCapture(e.pointerId);
    e.preventDefault();
  };
  const move = (e) => {
    if (!drag) return;
    if (drag.pan) setPan([e.clientX - drag.pan[0], e.clientY - drag.pan[1]]);
    else if (drag.move) {
      const [x, y] = at(e);
      node(drag.move, { x: x - drag.dx, y: y - drag.dy });
    } else setDrag({ ...drag, to: at(e) });
  };
  const up = (e) => {
    if (drag?.wire) {
      // (the pointer is captured: what lies under it is asked for)
      const under = document.elementFromPoint(e.clientX, e.clientY)?.closest('[data-in]');
      const to = under?.dataset.in;
      if (to && to !== drag.wire) put({ links: [...graph.links.filter((l) => !(l.from === drag.wire && l.out === drag.out)), { from: drag.wire, out: drag.out, to }] });
    }
    setDrag(null);
  };
  const socket = (style, data, title) => html`<span ...${data} title=${title} style=${`position:absolute;width:16px;height:16px;border-radius:50%;background:#6ea8fe;border:2px solid #0b0f1a;cursor:crosshair;${style}`}></span>`;
  const shell = (n, title, color, body, extra) => html`<div key=${n.id} data-in=${n.id === 'start' ? undefined : n.id}
    style=${`position:absolute;left:${n.x}px;top:${n.y}px;width:${W}px;background:#1b2133;color:#e8ecf6;border:1px solid #3a4565;border-radius:10px;box-shadow:0 6px 18px #0008`}>
    <div data-head=${n.id} style=${`height:32px;line-height:32px;padding:0 14px;background:${color};border-radius:9px 9px 0 0;cursor:move;user-select:none;display:flex;justify-content:space-between`}>
      <b>${title}</b>
      ${n.id !== 'start' && html`<button style="background:none;border:0;color:inherit;cursor:pointer;font-size:16px" title="Delete node" onClick=${() => remove(n.id)}>✕</button>`}
    </div>
    <div data-body style="padding:10px 12px;display:flex;flex-direction:column;gap:6px">${body}</div>
    ${extra}
  </div>`;
  const right = (n, out, title) => socket(`right:-9px;top:${out === 'no' ? 40 : 8}px;${out === 'no' ? 'background:#f08a8a;' : out === 'yes' ? 'background:#7ddc9a;' : ''}`, { 'data-out': out, 'data-node': n.id }, title);
  const left = (n) => socket('left:-9px;top:8px', { 'data-in': n.id }, 'In');
  const body = (n) => {
    const p = n.part;
    const set = (more) => node(n.id, { part: { ...p, ...more } });
    if (n.kind === 'condition') {
      const c = n.cond;
      return html`<${Select} raw value=${c.kind} options=${CONDITIONS} onChange=${(kind) => node(n.id, { cond: { ...c, kind } })} />
        ${(c.kind === 'line' || c.kind === 'stop') && html`<${Input} raw value=${c.value} placeholder=${c.kind === 'line' ? 'Line' : 'Part of the name'} onInput=${(value) => node(n.id, { cond: { ...c, value } })} />`}
        <span class="small" style="opacity:.75">Green wire: yes. Red wire: no.</span>`;
    }
    if (n.kind === 'say')
      return voices.map(
        (v) => html`<span class="small" style="opacity:.75">${v.label}</span>
          <${Input} raw value=${v.lang === 'en' ? p.text : p.texts?.[v.lang] || ''} placeholder=${translations[rule.id]?.[v.lang] || 'Type the sentence'}
            onInput=${(text) => set(v.lang === 'en' ? { text } : { texts: { ...p.texts, [v.lang]: text } })} />`,
      );
    if (n.kind === 'pause') return html`<${Input} raw value=${String(p.seconds)} onInput=${(v) => set({ seconds: Math.min(10, Number(v.replace(/[^0-9.]/g, '')) || 0) })} /><span class="small">seconds</span>`;
    if (n.kind === 'file') return html`<${Select} raw value=${p.text} placeholder="Choose a sound" options=${sounds.map((s) => [s, s])} onChange=${(text) => set({ text })} />`;
    return html`<span class="small" style="opacity:.75">Two notes.</span>`;
  };
  const trigger = (more) => change({ ...rule, ...more });
  const triggerBody = html`<${Select} raw value=${rule.trigger} options=${when} onChange=${(v) => trigger({ trigger: v })} />
    ${rule.trigger === 'before' && html`<${Input} raw value=${String(rule.distance)} onInput=${(v) => trigger({ distance: Math.min(5000, Number(v.replace(/\D/g, '')) || 0) })} /><span class="small">metres</span>`}
    ${rule.trigger === 'hotkey' && html`<${Input} raw value=${rule.key} placeholder="F10 or Ctrl+KeyH" onInput=${(key) => trigger({ key })} />`}
    <${Select} raw value=${rule.at} options=${where} onChange=${(v) => trigger({ at: v })} />
    <${Input} raw value=${rule.line} placeholder="any line" onInput=${(line) => trigger({ line })} />
    <${Input} raw value=${rule.stop} placeholder="any stop name" onInput=${(stop) => trigger({ stop })} />
    <${Input} raw value=${rule.map} placeholder="any map" onInput=${(map) => trigger({ map })} />
    <${Switch} checked=${rule.diversion} label="Only with a diversion" onChange=${(diversion) => trigger({ diversion })} />`;
  return html`<div style="position:fixed;inset:0;z-index:1000;background:#0b0f1a;color:#e8ecf6;display:flex;flex-direction:column">
    <div style="display:flex;gap:8px;flex-wrap:wrap;align-items:center;padding:10px 14px;border-bottom:1px solid #2a3350">
      <b style="margin-right:8px">${rule.name}</b>
      ${Object.entries(KINDS).map(([kind, label]) => html`<${Button} icon="add" label=${label} onClick=${() => add(kind)} />`)}
      <span style="flex:1"></span>
      <${Button} icon="volume_up" label="Try it" onClick=${tryIt} />
      <${Button} icon="check" label=${changed ? 'Save' : 'Saved'} disabled=${!changed} onClick=${save} />
      <${Button} icon="close" label="Close" onClick=${close} />
    </div>
    <div class="small" style="padding:4px 14px;opacity:.75">Drag from a dot on the right to a node to connect. Click a wire to cut it. Drag a title to move, or the background to pan.${error ? ` — ${error}` : ''}${said ? ` — ${said}` : ''}</div>
    <div style=${`flex:1;position:relative;overflow:hidden;touch-action:none;background-image:radial-gradient(#27304a 1px,transparent 1px);background-size:24px 24px;background-position:${pan[0]}px ${pan[1]}px`}
      onPointerDown=${down} onPointerMove=${move} onPointerUp=${up} onPointerCancel=${up}>
      <div style=${`position:absolute;left:${pan[0]}px;top:${pan[1]}px`}>
        <svg style="position:absolute;left:0;top:0;width:1px;height:1px;overflow:visible">
          ${graph.links.map((l) => {
            const a = find(l.from);
            const b = find(l.to);
            if (!a || !b) return null;
            return html`<path d=${wire(outOf(a, l.out), into(b))} fill="none" stroke=${l.out === 'yes' ? '#7ddc9a' : l.out === 'no' ? '#f08a8a' : '#6ea8fe'} stroke-width="3" style="cursor:pointer"
              onPointerDown=${(e) => { e.stopPropagation(); put({ links: graph.links.filter((x) => x !== l) }); }} />`;
          })}
          ${drag?.wire && html`<path d=${wire(outOf(find(drag.wire), drag.out), drag.to)} fill="none" stroke="#fff" stroke-width="2" stroke-dasharray="6 4" style="pointer-events:none" />`}
        </svg>
        ${shell(start, 'When', '#2f6f4f', triggerBody, right(start, 'next', 'Then'))}
        ${graph.nodes.map((n) =>
          shell(n, KINDS[n.kind], n.kind === 'condition' ? '#8a5a1f' : '#2b4a82', body(n),
            n.kind === 'condition' ? html`${left(n)}${right(n, 'yes', 'Yes')}${right(n, 'no', 'No')}` : html`${left(n)}${right(n, 'next', 'Then')}`),
        )}
      </div>
    </div>
  </div>`;
}
