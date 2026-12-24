'use strict';
// The free layout: every print has its own size, place and angle on the sheet.
// Everything here is in millimetres from the page's top left corner; only the panel and
// the rulers convert to cm or inches. app.js holds the state `S` and draws the rest.

const UNITS = {
  cm: { mm: 10, step: 0.1, digits: 2 },
  in: { mm: 25.4, step: 0.1, digits: 2 },
  mm: { mm: 1, step: 1, digits: 1 },
};
const STANDARD_SIZES = [
  { l: 'ID photo · 2.5 × 3.5 cm', w: 25, h: 35 },
  { l: 'Passport · 3.5 × 4.5 cm', w: 35, h: 45 },
  { l: 'Visa · 2 × 2 in', w: 50.8, h: 50.8 },
  { l: 'Wallet · 2.5 × 3.5 in', w: 63.5, h: 88.9 },
  { l: '3.5 × 5 in · 9 × 13 cm', w: 88.9, h: 127 },
  { l: '4 × 6 in · 10 × 15 cm', w: 101.6, h: 152.4 },
  { l: '5 × 7 in · 13 × 18 cm', w: 127, h: 177.8 },
  { l: '6 × 8 in · 15 × 20 cm', w: 152.4, h: 203.2 },
  { l: '8 × 10 in · 20 × 25 cm', w: 203.2, h: 254 },
];
const SIZE_LIMITS = [5, 600];
const GAP = 3;           // between prints, the same as in core/src/layout.rs
const STAYS_VISIBLE = 10; // how much of a print can't be dragged off the page
const SNAP_PX = 6;
const PREVIEW_WHILE_DRAGGING = 1100;

const MAC = /Mac/i.test(navigator.platform);
const KEY = MAC ? { alt: '⌥', mod: '⌘' } : { alt: 'Alt', mod: 'Ctrl' };

const icon = body => `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round">${body}</svg>`;
const ALIGN = [
  ['left', 'Align left', '<path d="M2.5 2v12"/><rect x="5" y="4.5" width="8" height="7" rx="1"/>'],
  ['centre', 'Centre across the page', '<path d="M8 2v2.5M8 11.5V14"/><rect x="3" y="4.5" width="10" height="7" rx="1"/>'],
  ['right', 'Align right', '<path d="M13.5 2v12"/><rect x="3" y="4.5" width="8" height="7" rx="1"/>'],
  ['top', 'Align to the top', '<path d="M2 2.5h12"/><rect x="4.5" y="5" width="7" height="8" rx="1"/>'],
  ['middle', 'Centre down the page', '<path d="M2 8h2.5M11.5 8H14"/><rect x="4.5" y="3" width="7" height="10" rx="1"/>'],
  ['bottom', 'Align to the bottom', '<path d="M2 13.5h12"/><rect x="4.5" y="3" width="7" height="8" rx="1"/>'],
];

/** The pointer drag in progress on the page, if any. */
let drag = null;

// ------------------------------------------------------------------ geometry

const rad = degrees => degrees * Math.PI / 180;

/** The upright box around a print, which is larger than the print if it's tilted. */
function bounds(p) {
  const c = Math.abs(Math.cos(rad(p.tilt))), s = Math.abs(Math.sin(rad(p.tilt)));
  const w = p.w * c + p.h * s, h = p.w * s + p.h * c;
  return { x: p.x + (p.w - w) / 2, y: p.y + (p.h - h) / 2, w, h };
}

/** How far the photo is turned from upright, 0 to 360 degrees. */
const angleOf = p => (((p.rotation + p.tilt) % 360) + 360) % 360;

/**
 * `p` turned to `angle` degrees around its centre. Quarter turns swap width and height, so
 * the width always is the side that runs across the page; only the rest is a tilt.
 */
function turned(p, angle) {
  const quarter = Math.round(angle / 90) * 90;
  const rotation = ((quarter % 360) + 360) % 360;
  const steps = ((rotation - p.rotation) / 90 + 4) % 4;
  let { cx, cy } = p;
  for (let i = 0; i < steps; i++) [cx, cy] = [1 - cy, cx];
  const [w, h] = steps % 2 ? [p.h, p.w] : [p.w, p.h];
  return { rotation, tilt: +(angle - quarter).toFixed(1), cx, cy, w, h, x: p.x + (p.w - w) / 2, y: p.y + (p.h - h) / 2 };
}

/** A size within the limits, with the given shape (width / height) if there is one. */
function limited(w, h, ratio) {
  const [lo, hi] = SIZE_LIMITS;
  if (!ratio) return [clamp(w, lo, hi), clamp(h, lo, hi)];
  const width = clamp(w, lo * Math.max(1, ratio), hi * Math.min(1, ratio));
  return [width, width / ratio];
}

/** `p` at another size. (sx, sy) is the corner or side that moves; the opposite one stays, 0 grows both ways. */
function resized(p, w, h, sx, sy) {
  const c = Math.cos(rad(p.tilt)), s = Math.sin(rad(p.tilt));
  const along = sx * (w - p.w) / 2, across = sy * (h - p.h) / 2;
  const cx = p.x + p.w / 2 + along * c - across * s, cy = p.y + p.h / 2 + along * s + across * c;
  return { w, h, x: cx - w / 2, y: cy - h / 2 };
}

/** The shift that brings one of `points` ([position, lines it may settle on]) onto its nearest line. */
function snap(points, reach) {
  let best = null;
  for (const [at, lines] of points) {
    for (const line of lines) {
      const by = line - at;
      if (Math.abs(by) <= reach && (!best || Math.abs(by) < Math.abs(best.by))) best = { by, line };
    }
  }
  return best;
}

/** Positions worth lining up with: the paper's edges, margins and centre, and the other prints. */
function snapLines(axis, others, size, margin) {
  const len = axis === 'x' ? 'w' : 'h';
  const edges = [0, margin, size - margin, size], centres = [size / 2];
  for (const b of others.map(bounds)) {
    edges.push(b[axis], b[axis] + b[len], b[axis] - GAP, b[axis] + b[len] + GAP);
    centres.push(b[axis] + b[len] / 2);
  }
  return { edges, centres };
}

/** Where `from` goes when dragged by (dx, dy). `lines.x` and `lines.y` come from snapLines. */
function moved(from, dx, dy, page, lines, reach) {
  const p = { ...from, x: from.x + dx, y: from.y + dy }, guides = [];
  ['x', 'y'].forEach((axis, i) => {
    const b = bounds(p), start = b[axis], len = i ? b.h : b.w;
    const hit = reach && snap([[start, lines[axis].edges], [start + len, lines[axis].edges], [start + len / 2, lines[axis].centres]], reach);
    let to = hit ? start + hit.by : Math.round(start * 2) / 2;
    if (hit) guides.push({ axis, at: hit.line });
    to = clamp(to, STAYS_VISIBLE - len, page[i] - STAYS_VISIBLE);
    p[axis] += to - start;
  });
  return { x: p.x, y: p.y, guides };
}

/** The size of `from` when its handle ('n', 'se', …) is dragged by (dx, dy). */
function stretched(from, handle, dx, dy, keep, lines, reach) {
  const has = side => handle.includes(side);
  const sx = has('e') ? 1 : has('w') ? -1 : 0, sy = has('s') ? 1 : has('n') ? -1 : 0;
  const c = Math.cos(rad(from.tilt)), s = Math.sin(rad(from.tilt));
  const ratio = from.w / from.h, guides = [];
  // The way the pointer went along the print's own sides.
  let w = from.w + sx * (dx * c + dy * s), h = from.h + sy * (dy * c - dx * s);
  if (keep) { if (w / from.w > h / from.h) h = w / ratio; else w = h * ratio; }
  const level = reach && !from.tilt;
  const right = sx > 0 ? from.x + w : from.x + from.w - w, bottom = sy > 0 ? from.y + h : from.y + from.h - h;
  const hitX = level && sx && snap([[right, lines.x.edges]], reach), hitY = level && sy && snap([[bottom, lines.y.edges]], reach);
  if (hitX) { w += sx * hitX.by; guides.push({ axis: 'x', at: hitX.line }); }
  else if (sx) w = Math.round(w);
  if (hitY && !(keep && hitX)) { h += sy * hitY.by; guides.push({ axis: 'y', at: hitY.line }); }
  else if (sy) h = Math.round(h);
  if (keep) { if (hitY && !hitX) w = h * ratio; else h = w / ratio; }
  [w, h] = limited(w, h, keep ? ratio : 0);
  return { ...resized(from, w, h, sx, sy), guides };
}

// ------------------------------------------------------------------ state

const isFree = () => S.doc.mode === 'photos' && S.doc.layout === 'free';
const selItem = () => (isFree() && S.doc.placements[S.item]) || null;
const inUnit = mm => +(mm / UNITS[S.unit].mm).toFixed(UNITS[S.unit].digits);
const sizeText = (w, h) => `${inUnit(w)} × ${inUnit(h)} ${S.unit}`;

function aspectOf(photo) {
  const m = S.meta[photo?.path];
  return m?.height ? m.width / m.height : 1.5;
}

/** Width / height of the whole photo, the way round this print shows it. */
const shapeOf = p => (p.rotation % 180 ? 1 / aspectOf(S.doc.photos[p.photo]) : aspectOf(S.doc.photos[p.photo]));
const isCropped = p => opened(S.doc.photos[p.photo]) && (Math.abs(p.w / p.h / shapeOf(p) - 1) > 0.01 || p.zoom > 1.005);

/**
 * Brings the prints in line with the photos, their copies and the paper; Rust finds free spots.
 * `moves` says which prints may go elsewhere: 'lost' ones, those 'outside' the paper, or 'all'.
 * If there are none yet, they're made from the grid layout that's on.
 */
async function arrange(moves = 'lost') {
  const doc = { ...S.doc, mode: 'photos', layout: S.doc.placements.length ? 'free' : S.doc.layout };
  S.doc.placements = await invoke('arrange', { doc, aspects: S.doc.photos.map(aspectOf), moves });
  if (isFree()) countSheets();
}

function countSheets() {
  S.pages = Math.max(1, ...S.doc.placements.map(p => p.page + 1));
  S.page = Math.min(S.page, S.pages - 1);
  if (!S.doc.placements[S.item]) S.item = -1;
}

/** To the free layout: as it was left or, the first time, starting from what's on the sheet now. */
async function enterFree() {
  if (isFree()) return;
  await arrange();
  S.doc.layout = 'free';
  countSheets();
  const here = S.doc.placements.map((p, i) => ({ ...p, i })).filter(p => p.page === S.page);
  S.item = (here.find(p => p.photo === S.sel) || here[0])?.i ?? -1;
  if (selItem()) S.sel = selItem().photo;
}

function selectItem(i) {
  S.item = i;
  if (selItem()) S.sel = selItem().photo;
  renderLibrary();
  renderInspector();
  renderCells();
}

/** Selects the newest print, on whichever sheet it went to. */
function selectLast() {
  S.item = S.doc.placements.length - 1;
  if (selItem()) { S.sel = selItem().photo; S.page = selItem().page; }
}

/** The selected print has a new size, place or angle. */
function itemChanged() {
  renderCells();
  syncItem();
  refresh();
}

/** Takes the selected print off the sheet; its photo stays in the library. */
async function removeItem() {
  const p = selItem();
  if (!p) return;
  S.doc.placements.splice(S.item, 1);
  addCopies(S.doc.photos[p.photo], -1);
  S.item = -1;
  await arrange();
  renderAll();
  refresh();
}

function nudge(dx, dy) {
  const p = selItem();
  p.x += dx;
  p.y += dy;
  itemChanged();
}

// ------------------------------------------------------------------ panel

const matchingSize = p => STANDARD_SIZES.findIndex(s => [[s.w, s.h], [s.h, s.w]].some(([w, h]) => Math.abs(p.w - w) < 0.3 && Math.abs(p.h - h) < 0.3));

function sizeSection() {
  const p = selItem();
  const head = `<header><h3>Size &amp; position</h3>${seg('ui.unit', Object.keys(UNITS).map(u => ({ v: u, l: u })), S.unit)}</header>`;
  const many = S.doc.placements.length > 1;
  const tidy = `<button type="button" class="btn small" data-action="item-tidy" title="Lay out all prints side by side, at the size they have">Tidy up</button>`;
  if (!p) {
    return `<section class="card">${head}<p class="hint">Click a photo on the page to set its exact size, place and angle. You can also just drag it.</p>
      ${many ? `<div class="btn-row">${tidy}</div>` : ''}</section>`;
  }
  const field = (label, key, step, suffix) =>
    `<label class="num"><span>${label}</span><input type="number" data-measure="${key}" step="${step}"><em>${suffix}</em></label>`;
  const length = (label, key) => field(label, key, UNITS[S.unit].step, S.unit);
  const sizes = STANDARD_SIZES.map((s, i) => ({ value: String(i), label: s.l })).filter((_, i) => fitsPage(STANDARD_SIZES[i]));
  const neighbours = S.doc.placements.filter(q => q.page === p.page).length > 1;
  const sheets = [...Array(S.pages).keys()].map(i => ({ value: String(i), label: `Sheet ${i + 1}` }));
  return `<section class="card">${head}
    <div class="nums">
      ${length('Width', 'w')}${length('Height', 'h')}
      ${length('From left', 'x')}${length('From top', 'y')}
      ${field('Rotation', 'turn', 1, '°')}
      <span class="turns"><button type="button" class="icon-btn" data-action="rotate" data-delta="-90" title="Rotate 90° left">${ICON.rotl}</button><button type="button" class="icon-btn" data-action="rotate" data-delta="90" title="Rotate 90° right">${ICON.rotr}</button></span>
    </div>
    ${switchRow('Keep proportions', 'ui.keep', S.keep)}
    <div class="row"><span>Standard size</span><select data-action-change="item-size" id="standardSize">${options([{ value: '', label: 'Choose…' }, ...sizes, { value: 'page', label: 'Fill the page' }], '')}</select></div>
    <div id="itemNote"></div>
    <div class="btn-row spread">
      <button type="button" class="btn small" data-action="item-scale" data-value="0.95">Reduce</button>
      <button type="button" class="btn small" data-action="item-scale" data-value="1.05">Enlarge</button>
    </div>
    <div class="aligns">${ALIGN.map(([v, title, body]) => `<button type="button" class="icon-btn" data-action="item-align" data-value="${v}" title="${title}">${icon(body)}</button>`).join('')}</div>
    ${neighbours ? `<div class="btn-row spread">
      <button type="button" class="btn small" data-action="item-order" data-delta="1">Bring forward</button>
      <button type="button" class="btn small" data-action="item-order" data-delta="-1">Send backward</button>
    </div>` : ''}
    ${many ? `<div class="btn-row spread"><button type="button" class="btn small" data-action="item-same" title="Give every print this size">Same size for all</button>${tidy}</div>
    <div class="row gap"><span>Printed on</span><select data-action-change="item-sheet">${options([...sheets, { value: 'new', label: 'A new sheet' }], String(p.page))}</select></div>` : ''}
  </section>`;
}

const fitsPage = s => {
  const [a, b] = [...S.pageMM].sort((x, y) => x - y), [c, d] = [s.w, s.h].sort((x, y) => x - y);
  return c <= a + 0.5 && d <= b + 0.5;
};

/** Things worth knowing about a print: that it's cropped, or what happens at the paper's edge. */
function itemNote(p) {
  const b = bounds(p), m = S.doc.margin_mm - 0.05, [w, h] = S.pageMM;
  const notes = [];
  if (isCropped(p)) notes.push('<p class="hint">Only part of the photo fits this shape. <button type="button" class="link" data-action="item-uncrop">Show all of it</button></p>');
  const room = Math.min(b.x, b.y, w - b.x - b.w, h - b.y - b.h); // to the nearest edge
  if (room < -0.5) notes.push('<p class="hint warn">Part of it is off the paper and won’t be printed.</p>');
  if (room < m && currentPaper()?.borderless === false) {
    notes.push(`<p class="hint warn">This printer leaves the outer ${Math.round(S.doc.margin_mm)} mm of this paper white, so the print will be cut off there.</p>`);
  } else if (room < m && room >= -0.5) {
    notes.push('<p class="hint">Reaches the paper’s edge, so it prints borderless.</p>');
  }
  return notes.join('');
}

/** Updates the panel in place, so a field keeps the cursor while you type in it. */
function syncItem(all = false) {
  const p = selItem();
  if (!p) return;
  const b = bounds(p);
  const values = { w: inUnit(p.w), h: inUnit(p.h), x: inUnit(b.x), y: inUnit(b.y), turn: +angleOf(p).toFixed(1) };
  $$('input[data-measure]').forEach(el => { if (all || el !== document.activeElement) el.value = values[el.dataset.measure]; });
  const size = $('#standardSize'), i = matchingSize(p);
  if (size) size.value = i < 0 ? '' : String(i);
  const note = $('#itemNote');
  if (note) note.innerHTML = itemNote(p);
  const zoom = $('input[data-bind="frame.zoom"]');
  if (zoom) { zoom.value = p.zoom; zoom.nextElementSibling.textContent = FMT.pct(p.zoom); }
}

/** A number typed into the panel. Sizes grow from the top left corner. */
function setMeasure(key, value) {
  const p = selItem();
  if (!p || !Number.isFinite(value)) return;
  const mm = value * UNITS[S.unit].mm, b = bounds(p);
  if (key === 'turn') Object.assign(p, turned(p, value));
  else if (key === 'x' || key === 'y') p[key] += mm - b[key];
  else {
    if (mm < SIZE_LIMITS[0] || mm > SIZE_LIMITS[1]) return;
    const ratio = p.w / p.h;
    const [w, h] = key === 'w' ? [mm, S.keep ? mm / ratio : p.h] : [S.keep ? mm * ratio : p.w, mm];
    Object.assign(p, resized(p, w, h, 1, 1));
  }
  itemChanged();
}

/** Makes `p` cover the page, or all that's inside the margins if it should have a border or needs one. */
function fillPage(p, border = false) {
  const [w, h] = S.pageMM, m = border || currentPaper()?.borderless === false ? S.doc.margin_mm : 0;
  const turn = p.rotation % 180 ? -90 : 90; // back again if it already is on its side
  if (shapeOf(p) !== 1 && (shapeOf(p) > 1) !== (w > h)) Object.assign(p, turned(p, p.rotation + turn));
  Object.assign(p, { tilt: 0, x: m, y: m, w: w - 2 * m, h: h - 2 * m });
}

/** The prints that fill the page, as [print, has a border]. */
function fullPrints() {
  const [w, h] = S.pageMM, m = S.doc.margin_mm;
  const gap = p => Math.max(...[p.x, p.y, w - p.x - p.w, h - p.y - p.h].map(Math.abs));
  return S.doc.placements.filter(p => !p.tilt && gap(p) < m + 0.1).map(p => [p, gap(p) > m / 2]);
}

/**
 * The page has another size. Prints keep theirs and stay on the paper; only one that filled
 * the page and is too big for the new one is made to fill that.
 */
async function refitPage(full) {
  if (!S.doc.placements.length) return;
  const [w, h] = S.pageMM;
  full.filter(([p]) => p.w > w + 0.1 || p.h > h + 0.1).forEach(([p, border]) => fillPage(p, border));
  await arrange('outside');
}

function setStandardSize(value) {
  const p = selItem();
  if (!p || value === '') return;
  if (value === 'page') fillPage(p);
  else {
    const s = STANDARD_SIZES[+value];
    Object.assign(p, resized(p, ...((p.w > p.h) === (s.w > s.h) ? [s.w, s.h] : [s.h, s.w]), 1, 1));
  }
  itemChanged();
}

async function moveToSheet(value) {
  const p = selItem();
  if (!p) return;
  p.page = value === 'new' ? S.pages : +value;
  await arrange();
  S.page = S.doc.placements[S.item].page;
  renderAll();
  refresh();
}

async function itemAction(action, { value, delta }) {
  if (action === 'item-tidy') {
    await arrange('all');
    if (selItem()) S.page = selItem().page;
    renderAll();
    refresh();
    return;
  }
  const p = selItem();
  if (!p) return;
  const b = bounds(p), [w, h] = S.pageMM, m = S.doc.margin_mm;
  if (action === 'item-scale') {
    Object.assign(p, resized(p, ...limited(p.w * value, p.h * value, p.w / p.h), 0, 0));
  } else if (action === 'item-align') {
    const to = { left: ['x', m], centre: ['x', (w - b.w) / 2], right: ['x', w - m - b.w], top: ['y', m], middle: ['y', (h - b.h) / 2], bottom: ['y', h - m - b.h] };
    const [axis, at] = to[value];
    p[axis] += at - b[axis];
  } else if (action === 'item-uncrop') {
    const a = shapeOf(p);
    const [fw, fh] = a > p.w / p.h ? [p.w, p.w / a] : [p.h * a, p.h];
    Object.assign(p, resized(p, fw, fh, 1, 1), { zoom: 1, cx: 0.5, cy: 0.5 });
  } else if (action === 'item-same') {
    for (const q of S.doc.placements) {
      const [qw, qh] = (q.w > q.h) === (p.w > p.h) ? [p.w, p.h] : [p.h, p.w];
      Object.assign(q, resized(q, qw, qh, 1, 1));
    }
  } else if (action === 'item-order') {
    // Past the next print on this sheet; later ones are drawn on top.
    const list = S.doc.placements;
    let i = S.item + delta;
    while (list[i] && list[i].page !== p.page) i += delta;
    if (!list[i]) return;
    [list[S.item], list[i]] = [list[i], list[S.item]];
    S.item = i;
  }
  itemChanged();
}

// ------------------------------------------------------------------ on the page

/** The boxes to draw over this sheet, straight from the document so they follow the pointer at once. */
function freeCells() {
  const [w, h] = S.pageMM;
  return S.doc.placements
    .map((p, item) => ({ item, x: p.x / w, y: p.y / h, w: p.w / w, h: p.h / h, tilt: p.tilt, page: p.page, ppi: S.cells.find(c => c.item === item)?.ppi ?? 0 }))
    .filter(c => c.page === S.page);
}

function itemHandles(p) {
  const handles = ['nw', 'ne', 'se', 'sw', ...(S.keep ? [] : ['n', 'e', 's', 'w'])];
  return handles.map(h => `<i class="handle ${h}" data-handle="${h}"></i>`).join('')
    + `<i class="handle turn" data-handle="turn" title="Rotate"></i><b class="dims">${sizeText(p.w, p.h)}${p.tilt ? ` · ${+angleOf(p).toFixed(1)}°` : ''}</b>`;
}

function startItemDrag(e) {
  document.activeElement?.blur?.();
  const el = e.target.closest('.cell');
  if (!el) { if (S.item >= 0) selectItem(-1); return; }
  const i = +el.dataset.item;
  const kind = e.target.dataset.handle || (e.altKey ? 'crop' : 'move');
  if (i !== S.item) selectItem(i);
  const p = S.doc.placements[i], page = $('#cells').getBoundingClientRect();
  const others = S.doc.placements.filter(q => q !== p && q.page === p.page);
  const shown = S.cells.find(c => c.item === i);
  drag = {
    kind, p, from: { ...p }, x: e.clientX, y: e.clientY, page, mm: S.pageMM[0] / page.width,
    crop: shown ? [shown.crop_w, shown.crop_h] : [1, 1],
    lines: { x: snapLines('x', others, S.pageMM[0], S.doc.margin_mm), y: snapLines('y', others, S.pageMM[1], S.doc.margin_mm) },
  };
  el.setPointerCapture(e.pointerId);
}

function moveItemDrag(e) {
  const { kind, p, from, mm, lines, page } = drag;
  if (!drag.moved && Math.hypot(e.clientX - drag.x, e.clientY - drag.y) < 3) return; // still a click
  drag.moved = true;
  const dx = (e.clientX - drag.x) * mm, dy = (e.clientY - drag.y) * mm;
  const loose = MAC ? e.metaKey : e.ctrlKey;
  const reach = loose ? 0 : SNAP_PX * mm;
  let guides = [];
  if (kind === 'move') {
    ({ guides, x: p.x, y: p.y } = moved(from, dx, dy, S.pageMM, lines, reach));
  } else if (kind === 'crop') {
    const c = Math.cos(rad(from.tilt)), s = Math.sin(rad(from.tilt));
    p.cx = clamp(from.cx - ((dx * c + dy * s) / from.w) * drag.crop[0], 0, 1);
    p.cy = clamp(from.cy - ((dy * c - dx * s) / from.h) * drag.crop[1], 0, 1);
  } else if (kind === 'turn') {
    const cx = page.left + (from.x + from.w / 2) / mm, cy = page.top + (from.y + from.h / 2) / mm;
    const at = (x, y) => Math.atan2(y - cy, x - cx) * 180 / Math.PI;
    const angle = angleOf(from) + at(e.clientX, e.clientY) - at(drag.x, drag.y), neat = Math.round(angle / 45) * 45;
    Object.assign(p, turned(from, !loose && Math.abs(angle - neat) < 3 ? neat : Math.round(angle * 2) / 2));
  } else {
    const size = stretched(from, kind, dx, dy, S.keep, lines, reach);
    guides = size.guides;
    Object.assign(p, { x: size.x, y: size.y, w: size.w, h: size.h });
  }
  S.guides = guides;
  renderCells();
  syncItem();
  schedulePreview();
}

function endItemDrag() {
  const { moved: changed } = drag;
  drag = null;
  S.guides = [];
  if (changed) itemChanged();
}

/** Scroll with the crop key held, or pinch: zoom the photo inside its frame. */
function zoomItem(e) {
  const p = S.doc.placements[+e.target.closest('.cell')?.dataset.item];
  if (!p || !(e.altKey || e.ctrlKey)) return;
  e.preventDefault();
  p.zoom = clamp(p.zoom * Math.exp(-e.deltaY * (e.ctrlKey ? 0.01 : 0.0025)), 1, 5);
  itemChanged();
}

/** What helps placing things: the printable area, snap lines and rulers. */
function renderAids() {
  const on = isFree() && !$('#page').hidden, [w, h] = S.pageMM;
  $('#stage').classList.toggle('ruled', on);
  const area = $('#printable');
  area.hidden = !on;
  area.style.inset = `${S.doc.margin_mm / h * 100}% ${S.doc.margin_mm / w * 100}%`;
  $('#guides').innerHTML = (on ? S.guides : []).map(g => (g.axis === 'x' ? `<i class="v" style="left:${g.at / w * 100}%"></i>` : `<i class="h" style="top:${g.at / h * 100}%"></i>`)).join('');
  if (on) ['x', 'y'].forEach(drawRuler);
}

/** Draws one ruler: zero at the page's corner, the selected print shaded. */
function drawRuler(axis) {
  const canvas = $(axis === 'x' ? '#rulerX' : '#rulerY'), box = canvas.getBoundingClientRect(), page = $('#page').getBoundingClientRect();
  const dpr = window.devicePixelRatio || 1, g = canvas.getContext('2d'), across = axis === 'x';
  const [length, depth] = across ? [box.width, box.height] : [box.height, box.width];
  canvas.width = Math.round(box.width * dpr);
  canvas.height = Math.round(box.height * dpr);
  g.scale(dpr, dpr);
  // Both are drawn as if horizontal. The left one is turned a quarter, so its y = 0 is next to the page.
  if (!across) { g.translate(depth, 0); g.rotate(Math.PI / 2); }
  const zero = across ? page.left - box.left : page.top - box.top;
  const perMm = page.width / S.pageMM[0];
  const css = getComputedStyle(document.documentElement), colour = name => css.getPropertyValue(name).trim();

  const p = selItem(), b = p && bounds(p);
  if (b) {
    g.fillStyle = colour('--accent-soft');
    g.fillRect(zero + (across ? b.x : b.y) * perMm, 0, (across ? b.w : b.h) * perMm, depth);
  }
  const inches = S.unit === 'in';
  const major = (inches ? 25.4 : 10) * perMm, parts = inches ? 8 : 10;
  const every = [1, 2, 5, 10].find(n => n * major >= 22) || 10; // labels need room
  const fine = major / parts >= 3.5 ? parts : 2;
  g.strokeStyle = colour('--faint');
  g.fillStyle = colour('--muted');
  g.font = '9px -apple-system, "Segoe UI", sans-serif';
  g.lineWidth = 1;
  g.beginPath();
  for (let i = Math.floor(-zero / major); i * major + zero < length; i++) {
    for (let k = 0; k < fine; k++) {
      const x = Math.round(zero + (i + k / fine) * major) + 0.5;
      const tall = k === 0 ? 8 : k * 2 === fine ? 5 : 3;
      if (across) { g.moveTo(x, depth); g.lineTo(x, depth - tall); } else { g.moveTo(x, 0); g.lineTo(x, tall); }
    }
    if (i % every === 0) g.fillText(String(Math.abs(i) * (S.unit === 'mm' ? 10 : 1)), zero + i * major + 3, across ? 10 : depth - 3);
  }
  g.stroke();
}
