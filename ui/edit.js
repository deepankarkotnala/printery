'use strict';
// The photo editor. Rust does everything to the picture (editor.rs, develop.rs and heal.rs in
// core/src); this file has the controls, the zoomable view and the tools used on the photo.
// app.js holds the state `S`; what only the editor needs is in `ed`.

/** What the editor shows and which tool is in hand. Positions are fractions of the upright photo. */
const ed = {
  zoom: 0,              // screen points per photo pixel; 0 fits the photo into the window
  cx: 0.5, cy: 0.5,     // what's in the middle when zoomed in
  tool: null,           // 'spots' or 'dropper'
  show: 'photo',        // or 'before', 'limits', 'structure': see Show in editor.rs
  size: 25,             // of the spot brush, 1 to 100
  spot: -1,             // selected index in the photo's spots
  curve: 'rgb', mix: 'hue',
  seen: null,           // the part of the photo that the picture on screen shows
  histogram: null,
  sharp: true,          // false while the full-size photo is still loading
};

const COLOURS = [['Red', 25], ['Orange', 55], ['Yellow', 100], ['Green', 142], ['Aqua', 195], ['Blue', 255], ['Purple', 300], ['Magenta', 345]]; // as in develop.rs
const CURVES = [['rgb', 'All'], ['red', 'Red'], ['green', 'Green'], ['blue', 'Blue']];
const TONES = [['shadows', 'Shadows'], ['midtones', 'Midtones'], ['highlights', 'Highlights']];

/** One-click looks. They replace each other, but leave exposure, white balance and spots alone. */
const LOOKS = [
  ['Original', {}],
  ['Vivid', { contrast: 14, vibrance: 38, saturation: 6, clarity: 14, blacks: -8 }],
  ['Soft', { contrast: -18, highlights: -22, shadows: 22, clarity: -18, vibrance: -8 }],
  ['Faded', { fade: 48, contrast: -8, saturation: -14, highlights: -12, grading: { shadows: { hue: 235, saturation: 14, luminance: 0 } } }],
  ['Film', { fade: 24, contrast: 12, saturation: -6, grain: 22, vignette: -12, grading: { shadows: { hue: 195, saturation: 18, luminance: 0 }, highlights: { hue: 75, saturation: 16, luminance: 0 } } }],
  ['B&W', { grayscale: true, contrast: 14, clarity: 10 }],
  ['Noir', { grayscale: true, contrast: 48, blacks: -28, clarity: 24, vignette: -28, grain: 16 }],
  ['Old print', { sepia: true, fade: 30, contrast: -4, vignette: -18, grain: 14 }],
];
const PARTS_OF_A_LOOK = ['contrast', 'highlights', 'shadows', 'whites', 'blacks', 'vibrance', 'saturation', 'grayscale', 'sepia', 'curves', 'grading', 'fade', 'clarity', 'texture', 'vignette', 'grain'];

const EDIT_ICON = {
  spot: icon('<circle cx="8" cy="8" r="5.5" stroke-dasharray="2.6 1.8"/><path d="M8 5.8v4.4M5.8 8h4.4"/>'),
  dropper: icon('<path d="M9.5 4.5l2 2M10.4 3.6a1.8 1.8 0 0 1 2.5 0 1.8 1.8 0 0 1 0 2.5L11.5 7.5 8.5 4.5zM9.3 5.4L4 10.7 3 13l2.3-1 5.3-5.3"/>'),
};

const isEdited = a => !same({ ...a, transparency: 0 }, noAdjust());
const adjustOf = () => selPhoto()?.adjust;

// ------------------------------------------------------------------ opening

function openEditor() {
  if (!selPhoto()) { toast(S.doc.mode === 'disc' ? 'Put a photo on the disc first.' : 'Add a photo first.', 'info'); return; }
  if (!opened(selPhoto())) { toast(whyNot(selPhoto()), 'warn', 6000); return; }
  S.editing = true;
  openPhoto();
}

/** Shows the selected photo: at once from the small version, then from the full-size file. */
function openPhoto() {
  Object.assign(ed, { zoom: 0, cx: 0.5, cy: 0.5, spot: -1, show: 'photo', seen: null, histogram: null, sharp: false });
  if (ed.tool === 'dropper') ed.tool = null;
  const { path } = selPhoto();
  $('#editImg').hidden = true;
  renderAll();
  showEdit();
  invoke('edit_open', { path })
    .then(() => { if (S.editing && selPhoto()?.path === path) showEdit(); })
    .catch(e => toast(String(e), 'error'));
}

function closeEditor() {
  if (!S.editing) return;
  S.editing = false;
  ed.tool = null;
  invoke('edit_close').catch(() => {});
  renderAll();
  renderCells();
  refresh();
}

// ---------------------------------------------------------------- the view

const PAD = 22, BAR = 66; // room around the photo, and below it for the buttons

/** Where the whole photo lies in the window, in screen points. */
function photoBox() {
  const st = $('#stage').getBoundingClientRect(), m = S.meta[selPhoto().path];
  const fit = Math.min((st.width - 2 * PAD) / m.width, (st.height - PAD - BAR) / m.height, 1);
  const k = ed.zoom || fit, w = m.width * k, h = m.height * k;
  if (!ed.zoom) return { x: (st.width - w) / 2, y: PAD + (st.height - PAD - BAR - h) / 2, w, h, k, fit, st };
  // Zoomed in, the photo can't be pushed out of the window.
  const place = (room, len, at) => (len <= room ? (room - len) / 2 : clamp(room / 2 - at * len, room - len, 0));
  const x = place(st.width, w, ed.cx), y = place(st.height, h, ed.cy);
  [ed.cx, ed.cy] = [(st.width / 2 - x) / w, (st.height / 2 - y) / h];
  return { x, y, w, h, k, fit, st };
}

/** The visible part of the photo as [left, top, width, height]. */
function visiblePart({ x, y, w, h, st }) {
  const from = [Math.max(0, -x / w), Math.max(0, -y / h)];
  return [...from, Math.min(1, (st.width - x) / w) - from[0], Math.min(1, (st.height - y) / h) - from[1]];
}

/** The part of the upright photo that ends up on paper. The vignette is centred on it. */
function printedPart() {
  const whole = [0, 0, 1, 1], c = selCell();
  if (!c) return whole;
  const { cx, cy, crop_w: w, crop_h: h } = c;
  const [x, y, pw, ph] = { 90: [cy, 1 - cx, h, w], 180: [1 - cx, 1 - cy, w, h], 270: [1 - cy, cx, h, w] }[c.turn] ?? [cx, cy, w, h];
  return pw > 0.995 && ph > 0.995 ? whole : [x - pw / 2, y - ph / 2, pw, ph];
}

/** How wide the whole photo would be on paper, in mm, at the size it's printed. */
function printedWidth() {
  const c = selCell(), [, , w] = printedPart();
  const across = c?.size_mm && (c.turn % 180 ? c.size_mm[1] : c.size_mm[0]);
  return across > 1 ? across / w : 150;
}

const pe = { busy: false, want: null };
const DRAFT = 1300; // pixels: quick enough to follow a slider

/** Something changed: a quick picture now, a sharp one when it stops. */
function editChanged() {
  syncChanged();
  showEdit('draft');
  sharpenSoon();
}
const sharpenSoon = debounce(() => showEdit(), 200);

function showEdit(quality = 'sharp') {
  if (!S.editing) return;
  pe.want = pe.want === 'sharp' ? 'sharp' : quality;
  if (!pe.busy) pumpEdit();
}

async function pumpEdit() {
  const photo = selPhoto();
  if (!pe.want || !S.editing || !S.meta[photo?.path]) return;
  const box = photoBox(), part = visiblePart(box);
  if (part[2] <= 0 || part[3] <= 0) return;
  const wide = part[2] * box.w, high = part[3] * box.h, dpr = window.devicePixelRatio || 1;
  const k = Math.min(dpr, (pe.want === 'draft' ? DRAFT : 3200) / Math.max(wide, high));
  const view = { part, size: [Math.max(1, Math.round(wide * k)), Math.max(1, Math.round(high * k))], crop: printedPart(), mm: printedWidth(), show: ed.show };
  pe.want = null;
  pe.busy = true;
  try {
    const r = await invoke('edit_show', { photo, view, proof: proofFile() });
    // Decoded before it's swapped in, so nothing flickers.
    const img = new Image();
    img.src = r.image;
    await img.decode();
    if (S.editing && selPhoto()?.path === photo.path) {
      img.id = 'editImg';
      $('#editImg').replaceWith(img);
      Object.assign(ed, { seen: part, histogram: r.histogram, sharp: r.sharp });
      placeEdit();
      drawHistogram();
      drawCurve();
    }
  } catch (e) {
    if (S.editing) toast(String(e?.message ?? e), 'error');
  }
  pe.busy = false;
  if (pe.want) pumpEdit();
}

/** Puts the picture, the crop shade and the spot marks where they belong at this zoom. */
function placeEdit() {
  if (!S.editing || !S.meta[selPhoto()?.path]) return;
  const box = photoBox(), img = $('#editImg');
  const put = (el, [x, y, w, h]) => Object.assign(el.style, { left: `${box.x + x * box.w}px`, top: `${box.y + y * box.h}px`, width: `${w * box.w}px`, height: `${h * box.h}px` });
  if (ed.seen) { put(img, ed.seen); img.hidden = false; }
  const crop = printedPart(), shade = $('#shade');
  shade.hidden = crop[2] === 1 && crop[3] === 1;
  put(shade, [0, 0, 1, 1]);
  ['left', 'top', 'width', 'height'].forEach((side, i) => { shade.firstElementChild.style[side] = `${crop[i] * 100}%`; });
  $('#editMarks').innerHTML = ed.tool === 'spots' ? spotMarks(box) : '';
  $('#editor').dataset.tool = ed.tool ?? '';
  $('#editor').classList.toggle('zoomed', box.w > box.st.width || box.h > box.st.height);
  $('#zoomInfo').textContent = ed.sharp ? `${Math.round(box.k * (window.devicePixelRatio || 1) * 100)}%` : 'Loading…';
  $$('#editBar [data-zoom]').forEach(b => b.classList.toggle('on', (b.dataset.zoom === 'fit') === !ed.zoom));
  $$('#editBar [data-show]').forEach(b => b.classList.toggle('on', b.dataset.show === ed.show));
}

/** `zoom` as in `ed`; what's under (x, y) in the window stays there. */
function zoomTo(zoom, x, y) {
  const a = photoBox();
  x ??= a.st.width / 2;
  y ??= a.st.height / 2;
  const at = [(x - a.x) / a.w, (y - a.y) / a.h];
  ed.zoom = zoom && zoom > a.fit * 1.01 ? Math.min(zoom, 4) : 0;
  if (ed.zoom) {
    const m = S.meta[selPhoto().path];
    ed.cx = at[0] + (a.st.width / 2 - x) / (m.width * ed.zoom);
    ed.cy = at[1] + (a.st.height / 2 - y) / (m.height * ed.zoom);
  }
  placeEdit();
  editChanged();
}

const FULL = () => 1 / (window.devicePixelRatio || 1); // one photo pixel per screen pixel

/** Where an event happened: in the window, and as fractions of the photo. */
function editPoint(e) {
  const b = photoBox(), x = e.clientX - b.st.left, y = e.clientY - b.st.top;
  return { x, y, at: [(x - b.x) / b.w, (y - b.y) / b.h], box: b };
}

// ------------------------------------------------------------------- spots

/** Radius of the brush as a fraction of the photo's longer side. */
const brushRadius = () => 0.0015 + (ed.size / 100) ** 1.7 * 0.09;
const longSide = box => Math.max(box.w, box.h);

function spotMarks(box) {
  const at = ([x, y]) => [box.x + x * box.w, box.y + y * box.h];
  return adjustOf().spots.map((s, i) => {
    const r = Math.max(4, s.radius * longSide(box)), on = i === ed.spot;
    const line = points => points.map(p => at(p).map(v => v.toFixed(1)).join(',')).join(' ');
    // A stroke's outline: a thick line with a slightly thinner one cut out of it.
    const shape = (points, cls) => (points.length > 1
      ? `<mask id="${cls}${i}" maskUnits="userSpaceOnUse"><polyline points="${line(points)}" stroke="#fff" stroke-width="${2 * r + 1.5}"/><polyline points="${line(points)}" stroke="#000" stroke-width="${2 * r - 1.5}"/></mask><polyline class="${cls} stroke" points="${line(points)}" stroke-width="${2 * r + 2}" mask="url(#${cls}${i})"/>`
      : `<circle class="${cls}" cx="${at(points[0])[0]}" cy="${at(points[0])[1]}" r="${r}"/>`);
    const source = s.points.map(p => [p[0] + s.from[0], p[1] + s.from[1]]);
    const [a, b] = [at(s.points[0]), at(source[0])], len = Math.hypot(b[0] - a[0], b[1] - a[1]) || 1;
    const link = len > 2 * r ? `<line x1="${a[0] + (b[0] - a[0]) * r / len}" y1="${a[1] + (b[1] - a[1]) * r / len}" x2="${b[0] - (b[0] - a[0]) * r / len}" y2="${b[1] - (b[1] - a[1]) * r / len}"/>` : '';
    return `<g class="${on ? 'on' : ''}">${shape(s.points, 'spot')}${on ? shape(source, 'source') + link : ''}</g>`;
  }).join('');
}

/** What's under the pointer: the source of the selected spot, a spot, or nothing. */
function spotAt(p) {
  const { at, box } = p, spots = adjustOf().spots;
  const far = (points, from = [0, 0]) => Math.min(...points.map((q, i) => {
    const a = points[Math.max(0, i - 1)], w = q[0] - a[0], h = q[1] - a[1];
    const dx = (at[0] - from[0] - a[0]) * box.w, dy = (at[1] - from[1] - a[1]) * box.h, len = (w * box.w) ** 2 + (h * box.h) ** 2;
    const t = len ? clamp((dx * w * box.w + dy * h * box.h) / len, 0, 1) : 0;
    return Math.hypot(dx - t * w * box.w, dy - t * h * box.h);
  }));
  const reach = s => Math.max(7, s.radius * longSide(box));
  const own = spots[ed.spot];
  if (own && far(own.points, own.from) <= reach(own)) return { spot: ed.spot, part: 'source' };
  for (let i = spots.length - 1; i >= 0; i--) if (far(spots[i].points) <= reach(spots[i])) return { spot: i, part: 'spot' };
  return null;
}

/** Finds a cover for a new or moved spot, then shows the result. */
async function coverSpot(i) {
  const { path, adjust } = selPhoto(), spot = adjust.spots[i];
  spot.from = await invoke('edit_cover', { path, spot, others: adjust.spots.filter(s => s !== spot) });
  spotsChanged();
}

function spotsChanged() {
  syncSpots();
  placeEdit();
  refresh();
}

function removeSpot(i) {
  if (!adjustOf().spots[i]) return;
  remember();
  adjustOf().spots.splice(i, 1);
  ed.spot = -1;
  spotsChanged();
}

function setTool(tool) {
  ed.tool = ed.tool === tool ? null : tool;
  if (ed.tool !== 'spots' && ed.show === 'structure') { ed.show = 'photo'; showEdit(); }
  ed.spot = -1;
  $('#brush').hidden = true;
  renderInspector();
  placeEdit();
}

function placeBrush(p) {
  const r = brushRadius() * longSide(p.box), brush = $('#brush');
  brush.hidden = ed.tool !== 'spots' || editDrag?.kind === 'pan' || Boolean(spotAt(p) && !editDrag);
  Object.assign(brush.style, { left: `${p.x - r}px`, top: `${p.y - r}px`, width: `${2 * r}px`, height: `${2 * r}px` });
}

// ------------------------------------------------------- pointer on the photo

/** The drag in progress on the photo. */
let editDrag = null, spaceHeld = false;

function startEditDrag(e) {
  if (e.button || e.target.closest('button')) return;
  document.activeElement?.blur?.();
  const p = editPoint(e), inside = p.at.every(v => v >= 0 && v <= 1);
  if (ed.tool === 'dropper' && !spaceHeld) { if (inside) pickNeutral(p.at); return; }
  if (ed.tool === 'spots' && !spaceHeld) {
    remember();
    const hit = spotAt(p), a = adjustOf();
    if (hit) {
      ed.spot = hit.spot;
      const s = a.spots[hit.spot];
      editDrag = { kind: hit.part, start: p.at, spot: s, points: s.points.map(q => [...q]), from: [...s.from] };
    } else if (inside) {
      ed.spot = -1;
      editDrag = { kind: 'paint', points: [p.at] };
    }
    placeEdit();
  } else {
    editDrag = { kind: 'pan', x: e.clientX, y: e.clientY, cx: ed.cx, cy: ed.cy };
  }
  $('#editor').setPointerCapture(e.pointerId);
}

function moveEditDrag(e) {
  const p = editPoint(e), d = editDrag;
  if (ed.tool === 'spots') placeBrush(p);
  if (!d) return;
  if (d.kind === 'pan') {
    if (!ed.zoom) return;
    ed.cx = d.cx - (e.clientX - d.x) / p.box.w;
    ed.cy = d.cy - (e.clientY - d.y) / p.box.h;
    placeEdit();
    editChanged();
  } else if (d.kind === 'paint') {
    const last = d.points.at(-1), step = brushRadius() * longSide(p.box) * 0.6;
    if (Math.hypot((p.at[0] - last[0]) * p.box.w, (p.at[1] - last[1]) * p.box.h) < Math.max(step, 2)) return;
    d.points.push(p.at.map(v => clamp(v, 0, 1)));
    paintTrail(p.box);
  } else {
    const by = [p.at[0] - d.start[0], p.at[1] - d.start[1]];
    d.moved ||= Math.hypot(by[0] * p.box.w, by[1] * p.box.h) > 3;
    if (!d.moved) return;
    if (d.kind === 'source') d.spot.from = [d.from[0] + by[0], d.from[1] + by[1]];
    else d.spot.points = d.points.map(q => [q[0] + by[0], q[1] + by[1]]);
    placeEdit();
    editChanged();
  }
}

/** The stroke being painted, before it's covered. */
function paintTrail(box) {
  const r = brushRadius() * longSide(box);
  const line = editDrag.points.map(q => `${box.x + q[0] * box.w},${box.y + q[1] * box.h}`).join(' ');
  $('#editMarks .trail')?.remove();
  $('#editMarks').insertAdjacentHTML('beforeend', `<polyline class="trail" points="${line}" stroke-width="${2 * r}"/>`);
}

function endEditDrag() {
  const d = editDrag;
  editDrag = null;
  if (!d) return;
  if (d.kind === 'paint') {
    adjustOf().spots.push({ points: d.points, radius: brushRadius(), from: [0, 0] });
    ed.spot = adjustOf().spots.length - 1;
    coverSpot(ed.spot).catch(e => toast(String(e), 'error'));
  } else if (d.moved) spotsChanged();
}

async function pickNeutral([x, y]) {
  const p = selPhoto();
  const [temperature, tint] = await invoke('edit_neutral', { path: p.path, x, y });
  remember();
  Object.assign(p.adjust, { temperature: Math.round(temperature), tint: Math.round(tint) });
  setTool('dropper');
  refresh();
}

function wheelEdit(e) {
  if (!S.editing) return;
  e.preventDefault();
  const p = editPoint(e);
  if (e.ctrlKey || e.metaKey) zoomTo(p.box.k * Math.exp(-e.deltaY * (e.ctrlKey ? 0.012 : 0.004)), p.x, p.y);
  else if (ed.zoom) {
    ed.cx += e.deltaX / p.box.w;
    ed.cy += e.deltaY / p.box.h;
    placeEdit();
    editChanged();
  }
}

/** Keys that mean something else in the editor. True if it was one. */
function editKey(e, typing) {
  if (e.metaKey || e.ctrlKey || typing) return false;
  const k = e.key;
  if (k === ' ') { spaceHeld = true; $('#editor').classList.add('pan'); }
  else if (k === '\\') { if (ed.show !== 'before') { ed.show = 'before'; showEdit(); } }
  else if (k === 'Escape') { if (ed.tool) setTool(ed.tool); else closeEditor(); }
  else if (k === 'Delete' || k === 'Backspace') removeSpot(ed.spot);
  else if (k === '[' || k === ']') { ed.size = clamp(ed.size + (k === ']' ? 4 : -4), 1, 100); syncSpots(); }
  else if (k.toLowerCase() === 'z') zoomTo(ed.zoom ? 0 : FULL());
  else if (S.doc.mode === 'photos' && (k === 'ArrowLeft' || k === 'ArrowRight')) {
    const step = k === 'ArrowRight' ? 1 : -1;
    let i = S.sel + step;
    while (S.doc.photos[i] && !opened(S.doc.photos[i])) i += step;
    if (S.doc.photos[i]) selectPhoto(i);
  } else return false;
  e.preventDefault();
  return true;
}

function editKeyUp(e) {
  if (e.key === ' ') { spaceHeld = false; $('#editor').classList.remove('pan'); }
  if (e.key === '\\' && ed.show === 'before') { ed.show = 'photo'; showEdit(); }
}

// ------------------------------------------------------------------- panels

const oklch = (l, c, h) => `oklch(${l} ${c} ${h})`;

/** A slider with a number you can also type. `track` colours it. */
function tune(label, key, { min = -100, max = 100, step = 1, track = '', off = false } = {}) {
  const value = key.split('.').reduce((o, k) => o[k], adjustOf());
  const common = `min="${min}" max="${max}" step="${step}" value="${value}" data-bind="sel.adjust.${key}" data-type="number" ${off ? 'disabled' : ''}`;
  return `<label class="slider tune"><span>${label}</span><input type="range" ${common} data-default="0" ${track ? `class="tinted" style="--track:${track}"` : ''}><input type="number" class="val" ${common}></label>`;
}

/** `keys` are the settings the panel's reset button clears. */
function panel(id, title, keys, body, extra = '') {
  return `<details class="card panel" data-panel="${id}" data-keys="${keys.join(' ')}" ${S.panels[id] ?? ['light', 'colour', 'curve'].includes(id) ? 'open' : ''}>
    <summary><h3>${title}</h3><span class="tools">${extra}<button type="button" class="link" data-edit="reset-panel">Reset</button></span></summary>
    <div class="panel-body">${body}</div></details>`;
}

function editSections() {
  const p = selPhoto(), a = p.adjust, grey = a.grayscale || a.sepia;
  const [warm, cool] = [oklch(0.8, 0.14, 80), oklch(0.65, 0.13, 250)];
  const mixer = COLOURS.map(([name, hue], i) => {
    const [before, after] = [COLOURS[(i + 7) % 8][1], COLOURS[(i + 1) % 8][1]];
    const track = { hue: [before, hue, after].map(h => oklch(0.7, 0.15, h)), saturation: [oklch(0.7, 0, hue), oklch(0.7, 0.18, hue)], luminance: [oklch(0.35, 0.09, hue), oklch(0.9, 0.09, hue)] }[ed.mix];
    return tune(name, `mixer.${i}.${ed.mix}`, { track: `linear-gradient(90deg, ${track.join(', ')})` });
  }).join('');
  const wheel = ([key, name]) => {
    const { hue, saturation } = a.grading[key], r = saturation / 2, t = hue * Math.PI / 180;
    return `<div class="tone"><span>${name}</span><div class="wheel" data-tone="${key}" title="Drag to tint. Double-click to clear."><i style="left:${50 + r * Math.cos(t)}%;top:${50 - r * Math.sin(t)}%"></i></div>
      <input type="range" min="-100" max="100" value="${a.grading[key].luminance}" data-bind="sel.adjust.grading.${key}.luminance" data-type="number" data-default="0" title="Brightness"></div>`;
  };
  const looks = LOOKS.map(([name], i) => `<button type="button" class="chip ${hasLook(a, i) ? 'on' : ''}" data-edit="look" data-value="${i}">${esc(name)}</button>`).join('');
  return `<section class="card histogram"><canvas id="histogram" title="Dark tones on the left, bright ones on the right"></canvas>
      <button type="button" class="limit left" data-edit="limits" title="Solid black, without any detail. Click to mark it in the photo."></button>
      <button type="button" class="limit right" data-edit="limits" title="Bare white, without any detail. Click to mark it in the photo."></button></section>
    <section class="card"><header><h3>Look</h3><button type="button" class="btn small" data-edit="auto" title="Sets light and contrast to suit this photo">Auto</button></header>
      <div class="chips">${looks}</div>
      ${seg('ui.tone', [{ v: 'colour', l: 'Colour' }, { v: 'bw', l: 'B&amp;W' }, { v: 'sepia', l: 'Sepia' }], a.sepia ? 'sepia' : a.grayscale ? 'bw' : 'colour', 'full')}</section>
    ${panel('light', 'Light', ['exposure', 'contrast', 'highlights', 'shadows', 'whites', 'blacks'],
      tune('Exposure', 'exposure', { min: -4, max: 4, step: 0.05 }) + tune('Contrast', 'contrast') + tune('Highlights', 'highlights') + tune('Shadows', 'shadows') + tune('Whites', 'whites') + tune('Blacks', 'blacks'))}
    ${panel('colour', 'Colour', ['temperature', 'tint', 'vibrance', 'saturation'],
      tune('Temperature', 'temperature', { track: `linear-gradient(90deg, ${cool}, ${oklch(0.85, 0.01, 80)}, ${warm})` })
      + tune('Tint', 'tint', { track: `linear-gradient(90deg, ${oklch(0.75, 0.14, 145)}, ${oklch(0.85, 0.01, 0)}, ${oklch(0.72, 0.15, 340)})` })
      + tune('Vibrance', 'vibrance', { off: grey }) + tune('Saturation', 'saturation', { off: grey }),
      `<button type="button" class="icon-btn ${ed.tool === 'dropper' ? 'on' : ''}" data-edit="dropper" title="White balance: click something in the photo that should be neutral grey">${EDIT_ICON.dropper}</button>`)}
    ${panel('curve', 'Tone curve', ['curves'],
      `${seg('edit.curve', CURVES.map(([v, l]) => ({ v, l })), ed.curve, 'full')}
      <svg id="curve" class="curve" viewBox="-7 -7 270 270"></svg>
      <p class="hint" id="curveNote">Click the line to add a point, then drag it. Double-click a point to remove it.</p>`)}
    ${panel('mixer', 'Colour mixer', ['mixer'],
      seg('edit.mix', [{ v: 'hue', l: 'Hue' }, { v: 'saturation', l: 'Saturation' }, { v: 'luminance', l: 'Brightness' }], ed.mix, 'full') + mixer)}
    ${panel('grading', 'Colour grading', ['grading'], `<div class="tones">${TONES.map(wheel).join('')}</div>${tune('Balance', 'grading.balance')}`)}
    ${panel('effects', 'Effects', ['fade', 'clarity', 'texture', 'dehaze', 'vignette', 'grain', 'blur'],
      tune('Fade', 'fade', { min: 0 }) + tune('Clarity', 'clarity') + tune('Texture', 'texture') + tune('Dehaze', 'dehaze') + tune('Vignette', 'vignette') + tune('Grain', 'grain', { min: 0 }) + tune('Blur', 'blur', { min: 0 }))}
    ${panel('detail', 'Sharpness', ['sharpness'], `${tune('Sharpness', 'sharpness', { min: 0 })}<p class="hint">Made for the size this photo is printed at. Zoom to 100% to judge it.</p>`)}
    ${panel('spots', 'Remove spots', ['spots'], `<div id="spotTools"></div>`,
      `<button type="button" class="icon-btn ${ed.tool === 'spots' ? 'on' : ''}" data-edit="spots" title="Remove spots, dust and blemishes">${EDIT_ICON.spot}</button>`)}`;
}

/** The spot tool's part of the panel. */
function syncSpots() {
  const box = $('#spotTools');
  if (!box) return;
  const n = adjustOf().spots.length;
  box.innerHTML = ed.tool !== 'spots'
    ? `<button type="button" class="btn full" data-edit="spots">${EDIT_ICON.spot} Remove spots</button>${n ? `<p class="hint">${plural(n, 'spot')} removed.</p>` : ''}`
    : `<label class="slider tune"><span>Size</span><input type="range" min="1" max="100" value="${ed.size}" data-size><output>${ed.size}</output></label>
      ${switchRow('Show structure', 'edit.structure', ed.show === 'structure')}
      <p class="hint">Click a spot, or paint over a scratch. Printery covers it from a matching place nearby: drag the dashed outline to choose another. Delete puts a spot back.</p>
      <div class="btn-row"><button type="button" class="btn small" data-edit="spots">Done</button>${n ? `<button type="button" class="btn small" data-edit="clear-spots">Bring back all ${n > 1 ? n : ''}</button>` : ''}</div>`;
}

/** After the panels were drawn, and whenever something in them changed from outside. */
function syncEdit() {
  if (!S.editing || !selPhoto()) return;
  syncChanged();
  syncSpots();
  drawHistogram();
  drawCurve();
}

function drawHistogram() {
  const canvas = $('#histogram'), h = ed.histogram;
  if (!canvas || !h) return;
  const dpr = window.devicePixelRatio || 1, { width, height } = canvas.getBoundingClientRect();
  canvas.width = width * dpr;
  canvas.height = height * dpr;
  const g = canvas.getContext('2d');
  g.scale(dpr, dpr);
  g.globalCompositeOperation = matchMedia('(prefers-color-scheme: dark)').matches ? 'screen' : 'multiply';
  // The ends often stand out so much that the rest would be flat.
  const all = [h.red, h.green, h.blue], top = Math.max(...all.flatMap(c => c.slice(4, 252)), 1) * 1.05;
  const colours = g.globalCompositeOperation === 'screen' ? ['#d13b3b', '#2f9e4a', '#3f66e0'] : ['#ff9d96', '#97e3a4', '#9db8ff'];
  all.forEach((c, k) => {
    g.beginPath();
    g.moveTo(0, height);
    c.forEach((_, i) => {
      const v = (c[Math.max(0, i - 1)] + 2 * c[i] + c[Math.min(255, i + 1)]) / 4;
      g.lineTo(i / 255 * width, height - Math.min(1, v / top) * (height - 6));
    });
    g.lineTo(width, height);
    g.fillStyle = colours[k];
    g.fill();
  });
  $('.limit.left').classList.toggle('hit', h.black > 0.001);
  $('.limit.right').classList.toggle('hit', h.white > 0.001);
  $$('.limit').forEach(b => b.classList.toggle('on', ed.show === 'limits'));
}

// -------------------------------------------------------------- tone curve

/** The same curve through points as Spline in develop.rs. */
function spline(points) {
  const n = points.length, steep = points.slice(1).map((p, i) => (p[1] - points[i][1]) / (p[0] - points[i][0]));
  const slopes = points.map((p, i) => {
    const [a, b] = [steep[i - 1], steep[i]];
    if (a === undefined || b === undefined) return a ?? b ?? 0;
    if (a * b <= 0) return 0;
    const before = p[0] - points[i - 1][0], after = points[i + 1][0] - p[0];
    const [u, v] = [2 * after + before, after + 2 * before];
    return (u + v) / (u / a + v / b);
  });
  return x => {
    if (x <= points[0][0]) return points[0][1];
    if (x >= points[n - 1][0]) return points[n - 1][1];
    const i = points.findLastIndex(p => p[0] <= x), [a, b] = [points[i], points[i + 1]];
    const h = b[0] - a[0], t = (x - a[0]) / h, t2 = t * t, t3 = t2 * t;
    return a[1] * (2 * t3 - 3 * t2 + 1) + slopes[i] * h * (t3 - 2 * t2 + t) + b[1] * (3 * t2 - 2 * t3) + slopes[i + 1] * h * (t3 - t2);
  };
}

const STRAIGHT = [[0, 0], [1, 1]];
const curvePoints = () => { const c = adjustOf().curves[ed.curve]; return c.length ? c : STRAIGHT; };
let curveDrag = null;

function drawCurve() {
  const svg = $('#curve');
  if (!svg) return;
  const points = curvePoints(), at = spline(points), css = { rgb: 'var(--text)', red: '#e5484d', green: '#30a46c', blue: '#4a7dff' }[ed.curve];
  const h = ed.histogram, bins = h && (ed.curve === 'rgb' ? h.green : h[ed.curve]), top = bins && Math.max(...bins.slice(4, 252), 1);
  const back = bins ? `<path class="bins" d="M0 256 ${bins.map((v, i) => `L${i} ${(256 - Math.min(1, v / top) * 200).toFixed(1)}`).join(' ')} L256 256Z"/>` : '';
  const grid = [64, 128, 192].map(v => `<path class="grid" d="M${v} 0V256M0 ${v}H256"/>`).join('');
  const line = Array.from({ length: 129 }, (_, i) => `${i ? 'L' : 'M'}${i * 2} ${(256 - clamp(at(i / 128), 0, 1) * 256).toFixed(2)}`).join(' ');
  svg.innerHTML = `<rect class="field" width="256" height="256"/>${back}${grid}<path class="grid" d="M0 256L256 0"/><path class="line" d="${line}" stroke="${css}"/>`
    + points.map((p, i) => `<circle cx="${p[0] * 256}" cy="${256 - p[1] * 256}" r="${curveDrag?.i === i ? 7 : 5.5}" fill="${css}" data-i="${i}"/>`).join('');
}

function curveAt(e) {
  const r = $('#curve').getBoundingClientRect(), k = 270 / r.width;
  return [((e.clientX - r.left) * k - 7) / 256, 1 - ((e.clientY - r.top) * k - 7) / 256];
}

function startCurveDrag(e) {
  remember();
  const at = curveAt(e), points = curvePoints().map(p => [...p]);
  let i = points.findIndex(p => Math.hypot(p[0] - at[0], p[1] - at[1]) < 0.055);
  if (i < 0) {
    if (at[0] <= points[0][0] || at[0] >= points.at(-1)[0]) return;
    i = points.findIndex(p => p[0] > at[0]);
    points.splice(i, 0, [at[0], clamp(at[1], 0, 1)]);
  }
  curveDrag = { i, points };
  setCurve(points);
  $('#curve').setPointerCapture(e.pointerId);
}

function moveCurveDrag(e) {
  if (!curveDrag) return;
  const { i, points } = curveDrag, at = curveAt(e), inner = i > 0 && i < points.length - 1;
  // Pulling a point far out of the field removes it.
  curveDrag.gone = inner && (at[0] < -0.12 || at[0] > 1.12 || at[1] < -0.12 || at[1] > 1.12);
  points[i] = [clamp(at[0], i ? points[i - 1][0] + 0.01 : 0, i < points.length - 1 ? points[i + 1][0] - 0.01 : 1), clamp(at[1], 0, 1)];
  setCurve(curveDrag.gone ? points.filter((_, k) => k !== i) : points);
  $('#curveNote').textContent = `In ${Math.round(points[i][0] * 255)}, out ${Math.round(points[i][1] * 255)}`;
}

function endCurveDrag() { curveDrag = null; drawCurve(); }

function setCurve(points) {
  adjustOf().curves[ed.curve] = same(points, STRAIGHT) ? [] : points.map(p => p.map(v => +v.toFixed(4)));
  drawCurve();
  refresh();
}

/** Offers a reset only where there's something to reset. */
function syncChanged() {
  const a = adjustOf(), none = noAdjust();
  $$('.panel[data-keys]').forEach(el => el.classList.toggle('changed', el.dataset.keys.split(' ').some(k => !same(a[k], none[k]))));
  $$('.chip').forEach(el => el.classList.toggle('on', hasLook(a, +el.dataset.value)));
}

// ------------------------------------------------------------ colour wheels

let wheelDrag = null;

function moveWheel(e) {
  const r = wheelDrag.getBoundingClientRect();
  const x = (e.clientX - r.left - r.width / 2) / (r.width / 2), y = (r.top + r.height / 2 - e.clientY) / (r.height / 2);
  const tone = adjustOf().grading[wheelDrag.dataset.tone], much = Math.min(1, Math.hypot(x, y));
  Object.assign(tone, { hue: Math.round((Math.atan2(y, x) * 180 / Math.PI + 360) % 360), saturation: Math.round(much * 100) });
  const t = tone.hue * Math.PI / 180;
  Object.assign(wheelDrag.firstElementChild.style, { left: `${50 + much * 50 * Math.cos(t)}%`, top: `${50 - much * 50 * Math.sin(t)}%` });
  refresh();
}

// ------------------------------------------------------------------ actions

function lookSettings(i) {
  const a = noAdjust(), { grading, ...rest } = LOOKS[i][1];
  Object.assign(a, rest);
  Object.assign(a.grading, structuredClone(grading ?? {}));
  return Object.fromEntries(PARTS_OF_A_LOOK.map(k => [k, a[k]]));
}
const hasLook = (a, i) => Object.entries(lookSettings(i)).every(([k, v]) => same(a[k], v));

async function editAction(action, el) {
  const p = selPhoto();
  if (!p) return;
  if (action === 'spots' || action === 'dropper') { setTool(action); return; }
  if (action === 'limits') { ed.show = ed.show === 'limits' ? 'photo' : 'limits'; showEdit(); return; }
  remember();
  if (action === 'look') Object.assign(p.adjust, lookSettings(+el.dataset.value));
  else if (action === 'auto') Object.assign(p.adjust, await invoke('edit_auto', { photo: p }));
  else if (action === 'reset-panel') {
    const none = noAdjust();
    el.closest('.panel').dataset.keys.split(' ').forEach(k => { p.adjust[k] = none[k]; });
    ed.spot = -1;
  } else if (action === 'reset') Object.assign(p.adjust, noAdjust(), { transparency: p.adjust.transparency });
  else if (action === 'clear-spots') { p.adjust.spots = []; ed.spot = -1; }
  else if (action === 'all') {
    const { spots, transparency, ...shared } = p.adjust;
    S.doc.photos.forEach(q => { if (q !== p) Object.assign(q.adjust, structuredClone(shared)); });
    S.doc.photos.forEach(updateLook);
    toast('Copied to all photos, except for spots', 'ok');
  }
  renderInspector();
  placeEdit();
  refresh();
}

/** Keeps a slider and its number in step while either is used. */
function syncTune(el) {
  const other = el.type === 'range' ? el.nextElementSibling : el.previousElementSibling;
  if (other?.tagName === 'OUTPUT') other.textContent = el.value;
  else if (other && el.value !== '') other.value = el.value;
}

// ---------------------------------------------------------- library pictures

/** Refreshes the library's picture of an edited photo. */
async function updateLook(photo) {
  const { path, adjust } = photo, key = JSON.stringify(adjust);
  if (!opened(photo) || S.looks[path]?.key === key) return;
  if (!isEdited(adjust)) {
    if (S.looks[path]) { delete S.looks[path]; renderLibrary(); }
    return;
  }
  const thumb = await invoke('edited_thumb', { photo }).catch(() => null);
  if (thumb && JSON.stringify(photo.adjust) === key) { S.looks[path] = { key, thumb }; renderLibrary(); }
}
const updateLookSoon = debounce(() => { const p = S.doc.photos[S.sel]; if (p) updateLook(p); }, 450);

// ------------------------------------------------------------------- events

function bindEditor() {
  const editor = $('#editor'), inspector = $('#inspector');
  editor.addEventListener('pointerdown', startEditDrag);
  editor.addEventListener('pointermove', moveEditDrag);
  editor.addEventListener('pointerup', endEditDrag);
  editor.addEventListener('pointercancel', endEditDrag);
  editor.addEventListener('pointerleave', () => { $('#brush').hidden = true; });
  editor.addEventListener('wheel', wheelEdit, { passive: false });
  editor.addEventListener('dblclick', e => {
    if (ed.tool || e.target.closest('button')) return;
    const p = editPoint(e);
    zoomTo(ed.zoom ? 0 : FULL(), p.x, p.y);
  });
  $('#editBar').addEventListener('click', e => {
    const b = e.target.closest('button');
    if (b?.dataset.zoom) zoomTo(b.dataset.zoom === 'fit' ? 0 : FULL());
    else if (b?.dataset.show) { ed.show = ed.show === b.dataset.show ? 'photo' : b.dataset.show; placeEdit(); showEdit(); }
  });
  $('#editFooter').addEventListener('click', e => {
    const b = e.target.closest('[data-edit]');
    if (b?.dataset.edit === 'done') closeEditor();
    else if (b) editAction(b.dataset.edit, b);
  });

  inspector.addEventListener('pointerdown', e => {
    if (e.target.closest('#curve')) { e.preventDefault(); startCurveDrag(e); return; }
    const wheel = e.target.closest('.wheel');
    if (!wheel) return;
    remember();
    wheelDrag = wheel;
    wheel.setPointerCapture(e.pointerId);
    moveWheel(e);
  });
  inspector.addEventListener('pointermove', e => { if (curveDrag) moveCurveDrag(e); else if (wheelDrag) moveWheel(e); });
  const end = () => { if (curveDrag) endCurveDrag(); wheelDrag = null; };
  inspector.addEventListener('pointerup', end);
  inspector.addEventListener('pointercancel', end);
  inspector.addEventListener('dblclick', e => {
    const dot = e.target.closest('#curve circle'), wheel = e.target.closest('.wheel');
    if (dot) {
      const points = curvePoints(), i = +dot.dataset.i;
      if (i > 0 && i < points.length - 1) setCurve(points.filter((_, k) => k !== i));
    } else if (wheel) {
      Object.assign(adjustOf().grading[wheel.dataset.tone], { hue: 0, saturation: 0 });
      renderInspector();
      refresh();
    }
  });
  inspector.addEventListener('click', e => {
    const b = e.target.closest('[data-edit]');
    if (!b) return;
    e.preventDefault(); // buttons in a panel's title mustn't fold it
    editAction(b.dataset.edit, b);
  });
  inspector.addEventListener('input', e => {
    if ('size' in e.target.dataset) { ed.size = +e.target.value; syncTune(e.target); }
    else if (e.target.closest('.tune')) syncTune(e.target);
  });
  inspector.addEventListener('toggle', e => {
    if (e.target.matches('.panel')) { S.panels[e.target.dataset.panel] = e.target.open; savePrefs(); if (e.target.open) syncEdit(); }
  }, true);
  document.addEventListener('keyup', e => { if (S.editing) editKeyUp(e); });
  // A key let go in another app would count as held forever.
  window.addEventListener('blur', () => { if (S.editing) [' ', '\\'].forEach(key => editKeyUp({ key })); });
}
