'use strict';
// Printery UI. All layout and rendering happens in Rust (core/); this file only edits
// the document, shows the preview Rust returns, and calls print commands.
// free.js has everything specific to the free layout, edit.js the photo editor.

const invoke = (cmd, args = {}) => window.__TAURI__.core.invoke(cmd, args);
const $ = (s, el = document) => el.querySelector(s);
const $$ = (s, el = document) => [...el.querySelectorAll(s)];
const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));
const debounce = (fn, ms) => { let t; return (...a) => { clearTimeout(t); t = setTimeout(() => fn(...a), ms); }; };
/** Whether two settings are alike, whatever the order of their parts. */
const same = (a, b) => a === b || (!!a && !!b && typeof a === 'object' && typeof b === 'object'
  && Object.keys(a).length === Object.keys(b).length && Object.keys(a).every(k => same(a[k], b[k])));
const plural = (n, w) => `${n} ${w}${n === 1 ? '' : 's'}`;
const fileName = path => path.split(/[\\/]/).pop();

const LAYOUTS = [
  { id: 'borderless', name: 'Borderless', grid: [1, 1], bleed: true },
  { id: 'bordered', name: 'With border', grid: [1, 1] },
  { id: '2up', name: '2 per sheet', grid: [1, 2] },
  { id: '4up', name: '4 per sheet', grid: [2, 2] },
  { id: '8up', name: '8 per sheet', grid: [2, 4] },
  { id: 'index', name: 'Index · 20', grid: [4, 5] },
];
const FONTS = [{ v: 'sans', l: 'Sans' }, { v: 'serif', l: 'Serif' }, { v: 'rounded', l: 'Rounded' }, { v: 'script', l: 'Script' }];
const LOW_PPI = 150;

const FMT = {
  plain: v => String(v),
  pct: v => `${Math.round(v * 100)}%`,
  signed: v => (v > 0 ? '+' : '') + Math.round(v),
  mm: v => `${(+v).toFixed(1)}`,
  pt: v => `${Math.round(v)} pt`,
  ring: v => `${Math.round(v * 100)}%`,
  vpos: v => (v > 0 ? '+' : '') + Math.round(v * 100),
};

const ICON = {
  rotl: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3 7a5 5 0 1 1 1.5 4.2"/><path d="M3 3v4h4"/></svg>',
  rotr: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M13 7a5 5 0 1 0-1.5 4.2"/><path d="M13 3v4H9"/></svg>',
  refresh: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M13.5 8A5.5 5.5 0 1 1 11.8 4"/><path d="M12 1.5V4.5H9"/></svg>',
  trash: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2.5 4h11M6 4V2.5h4V4M4 4l.7 9.5h6.6L12 4"/></svg>',
};

// ------------------------------------------------------------------ state

/** Every setting of the photo editor at zero: the same fields as Adjust in core/src/model.rs. */
const noAdjust = () => ({
  exposure: 0, contrast: 0, highlights: 0, shadows: 0, whites: 0, blacks: 0,
  temperature: 0, tint: 0, vibrance: 0, saturation: 0, grayscale: false, sepia: false,
  curves: { rgb: [], red: [], green: [], blue: [] },
  mixer: Array.from({ length: 8 }, () => ({ hue: 0, saturation: 0, luminance: 0 })),
  grading: { ...Object.fromEntries(['shadows', 'midtones', 'highlights'].map(k => [k, { hue: 0, saturation: 0, luminance: 0 }])), balance: 0 },
  fade: 0, clarity: 0, texture: 0, dehaze: 0, vignette: 0, grain: 0, blur: 0, sharpness: 0, transparency: 0,
  spots: [],
});

const newPhoto = path => ({
  path, copies: 1, rotation: 0, fit: 'fill', zoom: 1, cx: 0.5, cy: 0.5, adjust: noAdjust(),
});

const defaultDoc = () => ({
  mode: 'photos', paper: '4x6', landscape: false, layout: 'borderless', auto_rotate: true, photos: [],
  placements: [],    // the free layout's prints: { photo, page, x, y, w, h, tilt, rotation, zoom, cx, cy }, in mm
  margin_mm: 3, disc_page_mm: null,
  disc: {
    outer_mm: 116, inner_mm: 43, background: '#ffffff', photo: null,
    texts: [
      { text: 'My Album', style: 'arc_top', font: 'sans', bold: true, size_pt: 16, color: '#1d1d1f', position: 0.62 },
      { text: String(new Date().getFullYear()), style: 'arc_bottom', font: 'sans', bold: false, size_pt: 11, color: '#6e6e73', position: 0.6 },
    ],
  },
});

const S = {
  doc: defaultDoc(),
  meta: {},          // path -> { name, width, height, thumb }, or { name, error } if it can't be opened
  sel: -1,           // selected index in doc.photos
  item: -1,          // selected index in doc.placements (free layout)
  unit: 'cm',        // of the free layout's panel and rulers
  keep: true,        // resizing keeps proportions
  page: 0, pages: 1,
  pageMM: [101.6, 152.4],
  cells: [],
  guides: [],        // snap lines to show: { axis, at }
  editing: false,    // the photo editor is open
  panels: {},        // its folded and unfolded panels
  looks: {},         // path -> { key, thumb }: pictures of edited photos
  colors: 'screen',  // who converts colours for the printer: see Colors in core/src/cups.rs
  lighter: 0,        // print brightness, -100 to 100
  proof: false,      // show pages and photos the way they'll look on paper
  papers: [],
  printers: [], printer: null, details: null,
  userOpts: {},      // printer -> { optionKey: value, '@media:<paperId>': value }
  copies: 1,
  plan: null,
  busy: false,
  on: null,          // whether the printer answers; null if there's no telling
  jobs: [],          // prints on their way: { id, state, problem }
  advOpen: false,
};

function mergeDoc(saved) {
  const d = defaultDoc();
  const photo = p => {
    if (!p) return p;
    const { brightness, ...adjust } = p.adjust ?? {}; // older versions had brightness instead of exposure
    return Object.assign(newPhoto(p.path), p, { adjust: Object.assign(noAdjust(), brightness ? { exposure: +(brightness * 0.022).toFixed(2) } : {}, adjust) });
  };
  const photos = (saved.photos || []).map(photo);
  return Object.assign(d, saved, {
    photos,
    placements: (saved.placements || []).filter(p => photos[p.photo]),
    disc: Object.assign(d.disc, saved.disc || {}, { photo: photo(saved.disc?.photo) || null }),
  });
}

/** Drops all photos but those that pass, along with their prints on free sheets. */
function keepPhotos(pass) {
  let n = 0;
  const now = S.doc.photos.map((p, i) => (pass(p, i) ? n++ : -1));
  S.doc.photos = S.doc.photos.filter((_, i) => now[i] >= 0);
  S.doc.placements = S.doc.placements.filter(p => now[p.photo] >= 0).map(p => ({ ...p, photo: now[p.photo] }));
}

/** Whether a photo's file could be read. One that couldn't keeps its place and its edits. */
const opened = photo => !!S.meta[photo?.path]?.width;
const whyNot = photo => S.meta[photo.path]?.error ?? `${fileName(photo.path)} can’t be opened.`;
const everyPhoto = () => [...S.doc.photos, S.doc.disc.photo].filter(Boolean);
const lostPhotos = () => everyPhoto().filter(p => !opened(p));

const selPhoto = () => (S.doc.mode === 'disc' ? S.doc.disc.photo : S.doc.photos[S.sel]) || null;
/** What zooming and cropping act on: one print in the free layout, otherwise the photo. */
const selFrame = () => (isFree() ? selItem() : selPhoto());
/** Where the selected photo is on the sheet, if it's on the one that shows. */
const selCell = () => S.cells.find(c => (S.doc.mode === 'disc' ? c.target.kind === 'disc' : isFree() ? c.item === S.item : c.target.kind === 'photo' && c.target.index === S.sel));
/** The paper's colour profile while the print preview is on. */
const proofFile = () => (S.proof && S.plan?.colors === 'screen' ? S.plan.profile : null);
const targetPhoto = t => (t.kind === 'disc' ? S.doc.disc.photo : S.doc.photos[t.index]) || null;
const currentPaper = () => S.papers.find(p => p.id === S.doc.paper);
const opt = key => S.details?.options.find(o => o.key === key);
/** What a printer setting is called that's part of the plan: `role` is 'media_type' or 'quality'. */
const planned = role => {
  const o = opt(S.details?.roles[role]), value = o && (S.plan?.options[o.key] ?? effectiveOptions()[o.key] ?? o.default);
  return o?.choices.find(c => c.key === value)?.label ?? '';
};
const printerInfo = () => S.printers.find(p => p.name === S.printer);
const slotCount = () => S.doc.photos.reduce((n, p) => n + (p.copies || 0), 0);
const canPrint = () => !S.busy && (S.doc.mode === 'disc' || slotCount() > 0);

// ------------------------------------------------------------------ startup

async function init() {
  bindStatic();
  const prefs = await invoke('load_prefs').catch(() => null);
  if (prefs?.doc) {
    S.doc = mergeDoc(prefs.doc);
    S.userOpts = prefs.userOpts || {};
    S.copies = prefs.copies || 1;
    S.printer = prefs.printer || null;
    S.advOpen = !!prefs.advOpen;
    S.unit = UNITS[prefs.unit] ? prefs.unit : 'cm';
    S.keep = prefs.keep ?? true;
    S.panels = prefs.panels || {};
    S.colors = prefs.colors || 'screen';
    S.lighter = prefs.lighter || 0;
    // Older versions only knew the paper type of each size, not the last one.
    for (const mine of Object.values(S.userOpts)) {
      mine['@media'] ??= mine[`@media:${S.doc.paper}`] ?? Object.entries(mine).find(([k]) => k.startsWith('@media:'))?.[1];
    }
  }
  S.papers = await invoke('papers').catch(() => []);
  syncPageSize();

  await readPhotos(everyPhoto());
  const lost = new Set(lostPhotos().map(p => p.path)).size;
  if (lost) toast(`${plural(lost, 'photo')} can’t be opened. ${lost === 1 ? 'It keeps its' : 'They keep their'} place and edits.`, 'warn', 8000);
  S.sel = S.doc.photos.length ? 0 : -1;
  renderAll();
  refresh();
  await loadPrinters();
  forget(); // undo starts here, not at the empty document
  for (const p of S.doc.photos) await updateLook(p);
}

/** Reads the photos' files, or tries again. True if that worked for any of them. */
async function readPhotos(photos) {
  const paths = [...new Set(photos.map(p => p.path))];
  if (!paths.length) return false;
  const metas = await invoke('load_photos', { paths }).catch(() => []);
  metas.forEach(m => { S.meta[m.path] = m; });
  return metas.some(m => !m.error);
}

/** Looks for the photos that couldn't be opened: their disk may be back. */
async function retryLost() {
  if (!lostPhotos().length || !await readPhotos(lostPhotos())) return;
  S.doc.photos.forEach(updateLook);
  renderAll();
  if (!S.editing) schedulePreview();
}

/**
 * Asks where a photo is now. If its folder was moved or renamed, or its disk has another name,
 * that also tells where the other missing ones are.
 */
async function findPhoto() {
  const photo = selPhoto(), old = photo?.path;
  const path = old && await invoke('find_photo', { name: fileName(old) }).catch(e => { toast(String(e), 'error'); });
  if (!path) return;
  if (path !== old && everyPhoto().some(p => p.path === path)) { toast('That photo is already in the library.', 'warn'); return; }
  const from = old.split('/'), to = path.split('/');
  while (from.length && from.at(-1) === to.at(-1)) { from.pop(); to.pop(); }
  const [was, is] = [`${from.join('/')}/`, `${to.join('/')}/`];
  const moved = new Map([[old, path]]);
  for (const p of lostPhotos()) if (p.path !== old && p.path.startsWith(was)) moved.set(p.path, is + p.path.slice(was.length));

  const metas = await invoke('load_photos', { paths: [...moved.values()] }).catch(() => []);
  const found = new Set(metas.filter(m => !m.error).map(m => m.path));
  if (!found.has(path)) { toast(metas[0]?.error ?? `${fileName(path)} can’t be opened.`, 'error', 7000); return; }
  remember();
  metas.forEach(m => { if (found.has(m.path)) S.meta[m.path] = m; });
  everyPhoto().forEach(p => { if (found.has(moved.get(p.path))) p.path = moved.get(p.path); });
  if (found.size > 1) toast(`Found ${plural(found.size, 'photo')}`, 'ok');
  S.doc.photos.forEach(updateLook);
  renderAll();
  refresh();
}

async function loadPrinters(refreshDriver = false) {
  try {
    S.printers = await invoke('list_printers');
  } catch (e) {
    S.printers = [];
    toast(String(e), 'error');
  }
  if (!S.printers.some(p => p.name === S.printer)) {
    const pick = S.printers.find(p => /epson/i.test(p.name) && p.is_default) || S.printers.find(p => /epson/i.test(p.name))
      || S.printers.find(p => p.is_default) || S.printers[0];
    S.printer = pick?.name || null;
  }
  await loadDetails(refreshDriver);
}

async function loadDetails(refreshDriver = false) {
  S.details = null;
  S.plan = null;
  S.on = null;
  checkPrinter();
  followOpenJobs();
  renderInspector();
  if (S.printer) {
    try {
      S.details = await invoke('printer_details', { name: S.printer, refresh: refreshDriver });
      S.papers = S.details.papers;
    } catch (e) {
      toast(`Couldn't read printer settings: ${e}`, 'error');
    }
  }
  const paper = S.doc.paper;
  applyPrinterToDoc();
  if (S.doc.paper !== paper) { await pageChanged(); return; } // this printer doesn't take that size
  if (isFree()) await arrange();
  renderAll();
  refresh();
}

/** Keep the document consistent with what the printer can do. */
function applyPrinterToDoc() {
  let paper = currentPaper();
  if (S.papers.length && !paper?.supported) {
    paper = S.papers.find(p => p.supported) || paper;
    if (paper) S.doc.paper = paper.id;
  }
  if (paper && S.doc.layout === 'borderless' && !paper.borderless) S.doc.layout = 'bordered';
  S.doc.margin_mm = paper?.margin_mm ?? 3;
}

// ------------------------------------------------------------------ options

function suggestPhotoMedia(o) {
  if (!o) return null;
  const by = re => o.choices.find(c => re.test(c.label))?.key;
  return by(/premium.*glossy/i) || by(/glossy/i) || by(/photo/i) || null;
}

/** The user's driver choices, plus the paper type: see paperTypeFor. */
function effectiveOptions() {
  const d = S.details;
  if (!d) return {};
  const mine = S.userOpts[S.printer] || {};
  const out = {};
  for (const [k, v] of Object.entries(mine)) if (!k.startsWith('@')) out[k] = v;
  const mt = d.roles.media_type;
  if (mt) {
    delete out[mt];
    const pick = paperTypeFor(mine, opt(mt));
    if (pick) out[mt] = pick;
  }
  return out;
}

/**
 * The paper type for the current size: what was chosen for that size, or else the one that was
 * in use before (`@media`). Only photo sizes don't take over plain paper: most come as photo paper.
 */
function paperTypeFor(mine, types) {
  const own = mine[`@media:${S.doc.paper}`], last = types.choices.find(c => c.key === mine['@media']);
  if (own) return own;
  if (last && (!currentPaper()?.photo || /gloss|matte|photo|lust/i.test(last.label))) return last.key;
  return currentPaper()?.photo ? suggestPhotoMedia(types) : null;
}

function setUserOpt(key, value) {
  const mine = (S.userOpts[S.printer] ||= {});
  mine[key] = value;
  if (key === '@media') mine[`@media:${S.doc.paper}`] = value;
}

const updatePlanSoon = debounce(updatePlan, 120);
async function updatePlan() {
  if (!S.printer || !S.details) { S.plan = null; syncPrinterValues(); return; }
  try {
    const before = proofFile();
    S.plan = await invoke('plan_options', { doc: S.doc, printer: S.printer, options: effectiveOptions(), colors: S.colors });
    if (proofFile() !== before) schedulePreview();
  } catch {
    S.plan = null;
  }
  syncPrinterValues();
}

// ------------------------------------------------------------------ preview

const pv = { busy: false, dirty: false };

function schedulePreview() {
  if (S.editing) { editChanged(); return; }
  pv.dirty = true;
  if (!pv.busy) pumpPreview();
}

async function pumpPreview() {
  if (!pv.dirty) return;
  pv.dirty = false;
  if (S.doc.mode === 'photos' && !S.doc.photos.length) { renderStage(); return; }
  pv.busy = true;
  const slow = setTimeout(() => $('#page').classList.add('loading'), 150);
  const st = $('#stage').getBoundingClientRect();
  const sharp = Math.min(2400, Math.round(Math.max(st.width, st.height) * (window.devicePixelRatio || 1)));
  const maxPx = drag ? Math.min(sharp, PREVIEW_WHILE_DRAGGING) : sharp;
  try {
    applyPreview(await invoke('render_preview', { doc: S.doc, page: S.page, max_px: maxPx, proof: proofFile() }));
  } catch (e) {
    toast(String(e), 'error');
  }
  clearTimeout(slow);
  $('#page').classList.remove('loading');
  pv.busy = false;
  if (pv.dirty) pumpPreview();
}

function applyPreview(out) {
  S.pages = out.pages;
  S.page = out.page;
  S.pageMM = [out.w_mm, out.h_mm];
  S.cells = out.cells;
  $('#pageImg').src = out.image;
  const size = $('#printedSize');
  if (size) size.textContent = printedSize();
  sizePage();
  renderCells();
  renderStage();
  renderChrome();
}

function sizePage() {
  const st = $('#stage').getBoundingClientRect();
  const [w, h] = S.pageMM;
  const s = Math.min((st.width - 96) / w, (st.height - 136) / h);
  const page = $('#page');
  page.style.width = `${Math.max(40, w * s)}px`;
  page.style.height = `${Math.max(40, h * s)}px`;
}

/** Reuses cell elements so an in-progress drag keeps its pointer capture. */
function renderCells() {
  const box = $('#cells'), free = isFree(), cells = free ? freeCells() : S.cells;
  while (box.children.length > cells.length) box.lastChild.remove();
  while (box.children.length < cells.length) box.appendChild(document.createElement('div'));
  cells.forEach((c, i) => {
    const el = box.children[i];
    const selected = free && c.item === S.item;
    el.dataset.i = i;
    el.dataset.item = c.item;
    el.style.cssText = `left:${c.x * 100}%;top:${c.y * 100}%;width:${c.w * 100}%;height:${c.h * 100}%${c.tilt ? `;transform:rotate(${c.tilt}deg)` : ''}`;
    el.className = `cell${free ? ' item' : targetPhoto(c.target)?.fit === 'fill' ? ' fill' : ''}`;
    const low = c.ppi > 0 && c.ppi < LOW_PPI, photo = free ? S.doc.photos[S.doc.placements[c.item].photo] : targetPhoto(c.target);
    const lost = photo && !opened(photo);
    el.title = lost ? whyNot(photo) : low ? `Low resolution: about ${Math.round(c.ppi)} pixels per inch at this size` : free ? '' : 'Drag to reposition · scroll to zoom';
    el.innerHTML = (lost ? '<span class="lowres">Photo missing</span>' : low ? `<span class="lowres">Low res · ${Math.round(c.ppi)} ppi</span>` : '')
      + (selected ? itemHandles(S.doc.placements[c.item]) : '');
  });
  markCells();
  renderAids();
}

function markCells() {
  if (isFree()) { $$('#cells .cell').forEach(el => el.classList.toggle('sel', +el.dataset.item === S.item)); return; }
  $$('#cells .cell').forEach(el => {
    const t = S.cells[+el.dataset.i]?.target;
    el.classList.toggle('sel', !!t && (S.doc.mode === 'disc' ? t.kind === 'disc' : t.kind === 'photo' && t.index === S.sel));
  });
}

// ------------------------------------------------------------------ render

function renderAll() {
  renderChrome();
  renderLibrary();
  renderStage();
  renderInspector();
}

function renderChrome() {
  $$('#modeSwitch button').forEach(b => b.classList.toggle('on', b.dataset.mode === (S.editing ? 'edit' : S.doc.mode)));
  const proof = $('#proofBtn');
  proof.classList.toggle('on', !!proofFile());
  $('#stage').classList.toggle('proofing', !!proofFile());
  proof.title = S.plan?.colors === 'screen' ? 'Shows what your paper and ink can do, with the colour profile the print is made with' : 'Only for prints that match the screen: see Printer → Colours';

  const [state, text] = printerStatus(), pill = $('#printerPill');
  pill.querySelector('.dot').className = `dot ${state}`;
  pill.querySelector('.name').textContent = pill.title = text;
  const stop = $('#cancelBtn');
  stop.hidden = !S.jobs.length;
  stop.disabled = S.jobs.every(j => j.stopping);
  stop.textContent = S.jobs.length > 1 ? `Cancel ${S.jobs.length} prints` : 'Cancel print';

  const paper = currentPaper();
  if (S.doc.mode === 'photos') {
    const n = slotCount();
    $('#summary').textContent = n ? `${plural(n, 'print')} · ${plural(S.pages, 'sheet')}` : 'Nothing to print yet';
    $('#summaryRight').textContent = paper ? paper.name.split(' (')[0] : '';
  } else {
    $('#summary').textContent = 'CD/DVD label';
    $('#summaryRight').textContent = `${S.doc.disc.outer_mm} / ${S.doc.disc.inner_mm} mm`;
  }
  $('#jobCopies').textContent = S.copies;
  const printBtn = $('#printBtn');
  printBtn.disabled = !canPrint() || !S.printer;
  printBtn.innerHTML = S.busy ? '<span class="spinner"></span>Preparing…' : S.copies > 1 ? `Print ${S.copies} copies…` : 'Print…';
  $('#dialogBtn').disabled = !canPrint();
  $('#pdfBtn').disabled = !canPrint();
  $('#undoBtn').disabled = !past.length && !unsaved();
  $('#redoBtn').disabled = !future.length;
}

/** What the dot and the text at the top say about the printer: [kind, words]. */
function printerStatus() {
  const info = printerInfo(), name = info?.description, job = S.jobs.find(j => j.problem) ?? S.jobs[0];
  if (!info) return ['none', 'No printer'];
  // While it's off, macOS goes on trying to connect to it.
  if (job && S.on === false && /^Connecting|^$/.test(job.problem ?? '')) return ['problem', 'Printer is off or not connected'];
  if (job?.problem) return [/^Connecting/.test(job.problem) ? 'printing' : 'problem', job.problem];
  if (job) return ['printing', `${job.state === 'waiting' ? 'Waiting for' : 'Printing on'} ${name}…`];
  if (info.state === 'disabled') return ['disabled', `${name} · paused`];
  if (info.state === 'printing') return ['printing', `${name} · busy`];
  return S.on ? ['on', name] : S.on === false ? ['off', `${name} · not answering`] : ['', name];
}

function renderLibrary() {
  const photos = S.doc.photos;
  $('#photoCount').textContent = photos.length ? ` · ${photos.length}` : '';
  $('#libEmpty').hidden = photos.length > 0;
  $('#addBtn').hidden = !photos.length;
  const box = $('#thumbs');
  box.hidden = !photos.length;
  const disc = S.doc.mode === 'disc';
  const discPath = S.doc.disc.photo?.path;
  const mark = '<span class="edited" title="Edited"><svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"><path d="M2 5h6M12 5h2M2 11h2M8 11h6"/><circle cx="10" cy="5" r="1.8"/><circle cx="6" cy="11" r="1.8"/></svg></span>';
  box.innerHTML = photos.map((p, i) => {
    const m = S.meta[p.path] || {};
    const lost = !opened(p);
    const cls = ['thumb', lost ? 'bad' : '',
      !disc && i === S.sel ? 'sel' : '',
      !disc && !p.copies ? 'skip' : '',
      disc && p.path === discPath ? 'sel on-disc' : ''].join(' ');
    const badge = lost ? 'Missing' : disc ? '' : !p.copies ? 'Skip' : p.copies > 1 ? `×${p.copies}` : '';
    return `<div class="${cls}" data-i="${i}" title="${lost ? esc(whyNot(p)) : `${esc(m.name)}${disc ? ' — click to put on the disc' : ''}`}">`
      + (lost ? esc(fileName(p.path)) : `<img src="${S.looks[p.path]?.thumb ?? m.thumb}" alt="">`)
      + (S.looks[p.path] ? mark : '')
      + (badge ? `<span class="badge">${badge}</span>` : '')
      + `<button type="button" class="x" data-action="remove" data-i="${i}" title="Remove">✕</button></div>`;
  }).join('');
}

function renderStage() {
  const empty = S.doc.mode === 'photos' && !S.doc.photos.length;
  $('#emptyState').hidden = !empty;
  $('#page').hidden = empty || S.editing;
  ['#editor', '#editBar', '#editFooter'].forEach(id => { $(id).hidden = !S.editing; });
  $('#printBar').hidden = S.editing;
  $('#proofBtn').hidden = empty || S.doc.mode === 'disc';
  $('#stage').classList.toggle('editing', S.editing);
  $('#page').classList.toggle('disc', S.doc.mode === 'disc');
  $('#undo').hidden = empty && !past.length;
  const info = $('#stageInfo');
  info.hidden = empty || S.editing;
  if (S.editing) {
    placeEdit();
  } else if (S.doc.mode === 'photos') {
    const layout = isFree() ? 'Free layout' : LAYOUTS.find(l => l.id === S.doc.layout)?.name ?? '';
    info.textContent = `${currentPaper()?.name ?? S.doc.paper} · ${layout}`;
  } else {
    info.textContent = 'CD/DVD · printable ring shown in colour';
  }
  const showPager = !empty && !S.editing && S.pages > 1;
  $('#pager').hidden = !showPager;
  $('#pageLabel').textContent = `Sheet ${S.page + 1} of ${S.pages}`;
  $('#prevPage').disabled = S.page <= 0;
  $('#nextPage').disabled = S.page >= S.pages - 1;
}

// ---- inspector building blocks

const options = (items, value) => items.map(i =>
  `<option value="${esc(i.value)}" ${i.value === value ? 'selected' : ''} ${i.disabled ? 'disabled' : ''}>${esc(i.label)}</option>`).join('');

const slider = (label, bind, min, max, step, value, fmt = 'plain', disabled = false, def = null) =>
  `<label class="slider"><span>${label}</span><input type="range" min="${min}" max="${max}" step="${step}" value="${value}"`
  + ` data-bind="${bind}" data-type="number" data-fmt="${fmt}" ${def !== null ? `data-default="${def}"` : ''} ${disabled ? 'disabled' : ''}>`
  + `<output>${FMT[fmt](value)}</output></label>`;

const switchRow = (label, bind, checked) =>
  `<label class="row"><span>${label}</span><span class="switch"><input type="checkbox" role="switch" data-bind="${bind}" data-type="bool" ${checked ? 'checked' : ''}><i></i></span></label>`;

const selectRow = (label, bind, items, value) =>
  `<div class="row"><span>${label}</span><select data-bind="${bind}" data-type="string">${options(items, value)}</select></div>`;

const seg = (bind, items, value, extra = '') =>
  `<div class="seg ${extra}" data-bind="${bind}">${items.map(i => `<button type="button" data-value="${i.v}" class="${i.v === value ? 'on' : ''}">${i.l}</button>`).join('')}</div>`;

const stepper = (action, value) =>
  `<span class="stepper"><button type="button" data-action="${action}" data-delta="-1">−</button><b>${value}</b><button type="button" data-action="${action}" data-delta="1">+</button></span>`;

const rotateButtons = () =>
  `<span style="display:flex;gap:2px"><button type="button" class="icon-btn" data-action="rotate" data-delta="-90" title="Rotate left">${ICON.rotl}</button>`
  + `<button type="button" class="icon-btn" data-action="rotate" data-delta="90" title="Rotate right">${ICON.rotr}</button></span>`;

/** What's changed most often, right next to the sheet. The editor has everything else. */
function adjustBlock(p) {
  const a = p.adjust, grey = a.grayscale || a.sepia;
  return `<h4>Look</h4>
    <button type="button" class="btn full edit-btn" data-action="edit">${icon('<path d="M2 4.5h7M13 4.5h1M2 11.5h1M7 11.5h7"/><circle cx="11" cy="4.5" r="1.8"/><circle cx="5" cy="11.5" r="1.8"/>')} Edit photo…</button>
    ${tune('Exposure', 'exposure', { min: -4, max: 4, step: 0.05 })}
    ${tune('Contrast', 'contrast')}
    ${tune('Saturation', 'saturation', { off: grey })}
    ${S.doc.mode === 'disc' ? '' : tune('Transparency', 'transparency', { min: 0 })}`;
}

function layoutSection() {
  const paper = currentPaper();
  const tiles = LAYOUTS.map(l => {
    const [c, r] = l.grid;
    const off = l.id === 'borderless' && paper && !paper.borderless;
    return `<button type="button" class="layout-tile ${S.doc.layout === l.id ? 'on' : ''}" data-action="layout" data-value="${l.id}"`
      + ` ${off ? 'disabled title="Not available borderless on this printer"' : ''}>`
      + `<span class="mini ${l.bleed ? 'bleed' : ''}" style="grid-template-columns:repeat(${c},1fr);grid-template-rows:repeat(${r},1fr)">${'<i></i>'.repeat(c * r)}</span>${l.name}</button>`;
  }).join('');
  const free = `<button type="button" class="layout-tile wide ${S.doc.layout === 'free' ? 'on' : ''}" data-action="layout" data-value="free">`
    + '<span class="mini scattered"><i></i><i></i><i></i></span><span><b>Free layout</b>Any size, anywhere on the paper</span></button>';
  const papers = S.papers.map(p => ({ value: p.id, label: p.supported ? p.name : `${p.name} — not supported`, disabled: !p.supported }));
  return `<section class="card"><header><h3>Layout</h3></header>
    <div class="layouts">${tiles}${free}</div>
    <div style="height:8px"></div>
    ${selectRow('Paper size', 'doc.paper', papers, S.doc.paper)}
    <div class="row"><span>Orientation</span>${seg('ui.landscape', [{ v: 'no', l: 'Portrait' }, { v: 'yes', l: 'Landscape' }], S.doc.landscape ? 'yes' : 'no')}</div>
    ${isFree() ? '' : switchRow('Rotate photos to fit', 'doc.auto_rotate', S.doc.auto_rotate)}
  </section>`;
}

/** The size the selected photo has on paper in a grid layout. */
function printedSize() {
  const c = S.cells.find(c => c.target.kind === 'photo' && c.target.index === S.sel);
  return c?.size_mm?.[0] ? sizeText(...c.size_mm) : '';
}

/** What a photo's panel shows instead of its settings while its file is missing. */
function lostSection(title, p, removeAction) {
  return `<section class="card"><header><h3>${title}</h3><span class="sub">${esc(fileName(p.path))}</span></header>
    <p class="hint warn">${esc(whyNot(p))}</p>
    <p class="hint">Its place and its edits are kept. If its disk is connected again, the photo comes back by itself.</p>
    <div class="btn-row">
      <button type="button" class="btn small" data-action="find-photo">Find photo…</button>
      <button type="button" class="btn small danger" data-action="${removeAction}">Remove</button>
    </div>
  </section>`;
}

function photoSection() {
  const p = selPhoto();
  if (!p) return '<section class="card"><header><h3>Photo</h3></header><p class="hint">Select a photo to set copies, crop, rotate or adjust it.</p></section>';
  if (!opened(p)) return lostSection('Photo', p, 'remove-selected');
  const m = S.meta[p.path] || {};
  const frame = selFrame();
  const placing = isFree()
    ? (frame ? `${slider('Zoom', 'frame.zoom', 1, 5, 0.01, frame.zoom, 'pct', false, 1)}
      <p class="hint">Hold ${KEY.alt} and drag the photo to move it inside its frame, or ${KEY.alt} and scroll to zoom.</p>` : '')
    : `<div class="row"><span>Fit</span>${seg('sel.fit', [{ v: 'fill', l: 'Fill' }, { v: 'fit', l: 'Whole photo' }], p.fit)}</div>
      <div class="row"><span>Rotate</span>${rotateButtons()}</div>
      <div class="row"><span>Printed size</span><span class="value"><span id="printedSize">${printedSize()}</span><button type="button" class="link" data-action="layout" data-value="free" title="Switch to the free layout to set an exact size">Change…</button></span></div>
      ${slider('Zoom', 'frame.zoom', 1, 5, 0.01, p.zoom, 'pct', p.fit !== 'fill', 1)}
      ${p.fit === 'fill' ? '<p class="hint">Drag the photo on the page to reposition it; scroll to zoom.</p>' : ''}`;
  return `<section class="card"><header><h3>Photo</h3><span class="sub" title="${esc(m.name)}">${esc(m.name)}${m.width ? ` · ${m.width}×${m.height}` : ''}</span></header>
    <div class="row"><span>Copies</span>${stepper('photo-copies', p.copies)}</div>
    ${placing}
    ${adjustBlock(p)}
    <div class="btn-row">
      <button type="button" class="btn small" data-action="reset-photo" title="Undo crop and edits">Reset</button>
      <button type="button" class="btn small danger" data-action="remove-selected" title="${isFree() ? 'Take this print off the sheet' : 'Remove this photo'}">Remove</button>
    </div>
  </section>`;
}

function discSection() {
  const d = S.doc.disc;
  const noDisc = S.details && !S.details.disc;
  return `<section class="card"><header><h3>Disc</h3><span class="sub">printable diameter (mm)</span></header>
    ${noDisc ? '<p class="hint warn">This printer queue has no CD/DVD option. Add the printer with the Epson driver (not AirPrint) to print discs.</p>' : ''}
    ${slider('Outer', 'doc.disc.outer_mm', 114, 120, 0.5, d.outer_mm, 'mm', false, 116)}
    ${slider('Inner', 'doc.disc.inner_mm', 18, 46, 0.5, d.inner_mm, 'mm', false, 43)}
    <div class="row"><span>Background</span><input type="color" value="${esc(d.background)}" data-bind="doc.disc.background" data-type="string"></div>
    <p class="hint">Most printable discs are 116 / 43 mm; hub-printable discs go down to 18 mm. Double-click a slider to reset it.</p>
  </section>`;
}

function discPhotoSection() {
  const p = S.doc.disc.photo;
  if (!p) return '<section class="card"><header><h3>Disc photo</h3></header><p class="hint">Click a photo in the library to use it as the disc background — or leave it plain and just add text.</p></section>';
  if (!opened(p)) return lostSection('Disc photo', p, 'remove-disc-photo');
  const m = S.meta[p.path] || {};
  return `<section class="card"><header><h3>Disc photo</h3><span class="sub">${esc(m.name)}</span></header>
    <div class="row"><span>Rotate</span>${rotateButtons()}</div>
    ${slider('Zoom', 'frame.zoom', 1, 5, 0.01, p.zoom, 'pct', false, 1)}
    ${adjustBlock(p)}
    <div class="btn-row">
      <button type="button" class="btn small" data-action="reset-photo">Reset</button>
      <button type="button" class="btn small danger" data-action="remove-disc-photo">Remove from disc</button>
    </div>
  </section>`;
}

function textSection() {
  const items = S.doc.disc.texts.map((t, i) => `
    <div class="text-item">
      <input type="text" value="${esc(t.text)}" placeholder="Type a title…" data-bind="text.${i}.text" data-type="string" spellcheck="false">
      <div class="tools">${seg(`text.${i}.style`, [{ v: 'arc_top', l: 'Top arc' }, { v: 'arc_bottom', l: 'Bottom arc' }, { v: 'straight', l: 'Straight' }], t.style, 'full')}</div>
      <div class="tools">
        <select data-bind="text.${i}.font" data-type="string">${options(FONTS.map(f => ({ value: f.v, label: f.l })), t.font)}</select>
        <button type="button" class="bold-btn ${t.bold ? 'on' : ''}" data-action="text-bold" data-i="${i}" title="Bold">B</button>
        <input type="color" value="${esc(t.color)}" data-bind="text.${i}.color" data-type="string" title="Colour">
        <button type="button" class="icon-btn" data-action="text-remove" data-i="${i}" title="Remove this text">${ICON.trash}</button>
      </div>
      ${slider('Size', `text.${i}.size_pt`, 6, 48, 0.5, t.size_pt, 'pt')}
      ${t.style === 'straight'
        ? slider('Position', `text.${i}.position`, -1, 1, 0.01, t.position, 'vpos')
        : slider('Position', `text.${i}.position`, 0, 1, 0.01, t.position, 'ring')}
    </div>`).join('');
  return `<section class="card"><header><h3>Text</h3><button type="button" class="btn small" data-action="text-add">Add Text</button></header>
    ${items || '<p class="hint">Add a title that follows the curve of the disc.</p>'}</section>`;
}

function optRow(label, key, bindKey, locked) {
  const o = opt(key);
  if (!o) return '';
  return `<div class="row"><span>${esc(label)}</span><select data-opt="${esc(key)}" data-bind="opt.${esc(bindKey)}" data-type="string"`
    + ` ${locked ? 'disabled title="Chosen automatically for CD/DVD printing"' : ''}>${options(o.choices.map(c => ({ value: c.key, label: c.label })))}</select></div>`;
}

function printerSection() {
  const refreshBtn = `<button type="button" class="icon-btn" data-action="refresh-printers" title="Look for printers again">${ICON.refresh}</button>`;
  if (!S.printers.length) {
    return `<section class="card"><header><h3>Printer</h3>${refreshBtn}</header>
      <p class="hint">No printers found. Add your Epson in <b>System Settings → Printers &amp; Scanners</b>. For CD/DVD printing pick the “EPSON … Series” driver rather than AirPrint.</p></section>`;
  }
  const d = S.details;
  let html = `<section class="card"><header><h3>Printer</h3>${refreshBtn}</header>
    <select class="full" data-action-change="printer">${options(S.printers.map(p => ({ value: p.name, label: p.description + (p.state === 'disabled' ? ' (paused)' : '') })), S.printer)}</select>
    <div style="height:6px"></div>`;
  if (!d) return `${html}<p class="hint">Reading driver settings…</p></section>`;
  if (d.source === 'lpoptions') html += '<p class="hint">Driver labels unavailable — showing raw option codes.</p>';
  if (d.source === 'none') html += '<p class="hint warn">Couldn’t read this printer’s settings; it will print with its defaults.</p>';
  const r = d.roles;
  const disc = S.doc.mode === 'disc';
  if (r.media_type) html += optRow('Paper type', r.media_type, '@media', disc);
  if (r.quality) html += optRow('Quality', r.quality, r.quality, false);
  if (r.source && !disc && (opt(r.source)?.choices.length ?? 0) > 1) html += optRow('Paper source', r.source, r.source, false);
  html += `<div class="row" id="colorsRow"><span>Colours</span>${seg('ui.colors', [{ v: 'screen', l: 'Match screen' }, { v: 'printer', l: /epson/i.test(d.nickname) ? 'Epson look' : 'Printer’s own' }], S.colors)}</div>
    <div id="colorNote"></div>
    <label class="slider tune long" title="Only changes the print, not what you see here. For screens that are brighter than paper."><span>Print brightness</span><input type="range" min="-100" max="100" step="1" value="${S.lighter}" data-bind="ui.lighter" data-type="number" data-default="0"><input type="number" class="val" min="-100" max="100" value="${S.lighter}" data-bind="ui.lighter" data-type="number"></label>
    <div class="btn-row"><button type="button" class="link" data-action="match-paper">Match screen to paper…</button></div>
    <div id="planWarnings"></div>`;

  const managed = new Set([...(d.managed || []), r.media_type, r.quality, r.source].filter(Boolean));
  const groups = {};
  d.options.filter(o => !managed.has(o.key) && o.choices.length > 1).forEach(o => (groups[o.group] ||= []).push(o));
  html += `<details class="advanced" ${S.advOpen ? 'open' : ''}><summary>All driver settings</summary>
    ${Object.entries(groups).map(([g, os]) => `<div class="adv-group"><h5>${esc(g)}</h5>${os.map(o => optRow(o.label, o.key, o.key, false)).join('')}</div>`).join('')}
    <div class="sends" id="sends" title="Exactly what is sent to the printer"></div>
    <div class="btn-row"><button type="button" class="link" data-action="diagnostics">Printer diagnostics…</button></div>
  </details></section>`;
  return html;
}

function renderInspector() {
  const body = $('#inspector');
  const top = body.scrollTop;
  body.innerHTML = S.editing ? editSections() : (S.doc.mode === 'photos'
    ? layoutSection() + (isFree() ? sizeSection() : '') + photoSection()
    : discSection() + discPhotoSection() + textSection()) + printerSection();
  body.scrollTop = top;
  syncItem();
  syncPrinterValues();
  syncEdit();
}

/** The qualities the driver has for a paper type; all of them if it doesn't say. */
function qualityItems(media) {
  const available = S.details?.qualities?.[media];
  return (opt(S.details?.roles.quality)?.choices || [])
    .filter(c => !available || available.includes(c.key))
    .map(c => ({ value: c.key, label: c.label }));
}

function syncPrinterValues() {
  const planned = S.plan?.options || {};
  const eff = effectiveOptions();
  const roles = S.details?.roles || {};
  const value = k => planned[k] ?? eff[k] ?? opt(k)?.default;
  $$('select[data-opt]').forEach(sel => {
    const k = sel.dataset.opt;
    if (k === roles.quality) sel.innerHTML = options(qualityItems(value(roles.media_type)));
    const v = value(k);
    if (v != null) sel.value = v;
  });
  const w = $('#planWarnings');
  if (w) w.innerHTML = (S.plan?.warnings || []).map(x => `<p class="hint warn">${esc(x)}</p>`).join('');
  const note = $('#colorNote');
  if (note) {
    // Without a profile for the paper there's only one way to print.
    const choice = !!S.plan?.profile;
    $('#colorsRow').hidden = !choice;
    note.innerHTML = !S.plan ? '' : !choice
      ? '<p class="hint">There’s no colour profile for this paper type, so the printer converts the colours its own way.</p>'
      : S.colors === 'screen'
        ? '<p class="hint">Printery converts the colours with the maker’s profile for this paper. Turn on <b>Print preview</b> to see the result.</p>'
        : '<p class="hint">The printer adjusts the colours to its maker’s taste. The preview can’t show that.</p>';
  }
  const s = $('#sends');
  if (s) s.textContent = Object.entries(planned).map(([k, v]) => `${k}=${v}`).join('  ') || '(printer defaults)';
}

// ------------------------------------------------------------------ editing

const savePrefs = debounce(() => {
  const { doc, printer, userOpts, copies, advOpen, unit, keep, panels, colors, lighter } = S;
  invoke('save_prefs', { prefs: { v: 1, doc, printer, userOpts, copies, advOpen, unit, keep, panels, colors, lighter } }).catch(() => {});
}, 600);

/** Something in the document changed. */
function refresh() {
  schedulePreview();
  updatePlanSoon();
  savePrefs();
  rememberSoon();
  renderChrome();
  updateLookSoon();
}

// Undo keeps whole documents as text. Changes in quick succession, like a moving slider, count
// as one step; a click, a menu choice or a drag always starts a new one.
let past = [], future = [], saved = null;
const unsaved = () => saved !== null && JSON.stringify(S.doc) !== saved;

function remember() {
  if (drag || !unsaved()) return;
  past = [...past.slice(-99), saved];
  future = [];
  saved = JSON.stringify(S.doc);
  renderChrome();
}
const rememberSoon = debounce(remember, 400);

/** Starts a new history from the document as it is. */
function forget() {
  [past, future, saved] = [[], [], JSON.stringify(S.doc)];
  renderChrome();
}

function stepHistory(from, to) {
  if (S.busy || drag) return;
  remember();
  if (!from.length) return;
  to.push(saved);
  S.doc = mergeDoc(JSON.parse(from.pop()));
  saved = JSON.stringify(S.doc);
  S.sel = Math.min(Math.max(S.sel, 0), S.doc.photos.length - 1);
  if (!selItem()) S.item = -1;
  if (S.editing && !opened(selPhoto())) { closeEditor(); return; }
  ed.spot = -1;
  S.doc.photos.forEach(updateLook);
  syncPageSize();
  renderAll();
  refresh();
}
const undo = () => stepHistory(past, future);
const redo = () => stepHistory(future, past);

function resolve(path) {
  const [root, ...rest] = path.split('.');
  let obj = { doc: S.doc, sel: selPhoto(), frame: selFrame(), text: S.doc.disc.texts }[root];
  for (let i = 0; i < rest.length - 1 && obj; i++) obj = obj[rest[i]];
  return [obj, rest[rest.length - 1]];
}

/** The paper or its orientation changed. */
async function pageChanged() {
  const full = isFree() ? fullPrints() : [];
  applyPrinterToDoc();
  syncPageSize();
  await refitPage(full);
  if (!isFree()) S.page = 0;
  renderAll();
  refresh();
}

/** Another paper size. If that brings another paper type along, it says so. */
function changePaper(id) {
  const type = planned('media_type'), key = S.details?.roles.media_type;
  const inUse = key && (S.plan?.options[key] ?? effectiveOptions()[key]);
  if (inUse) (S.userOpts[S.printer] ||= {})['@media'] = inUse;
  S.doc.paper = id;
  S.plan = null; // it was for the old size
  const now = planned('media_type');
  if (type && now !== type) toast(`Paper type is now ${now}${S.userOpts[S.printer]?.[`@media:${id}`] ? ', as last time on this size' : ''}.`, 'info', 6000);
  pageChanged();
}

/** Takes over the page size at once instead of waiting for the next preview. */
function syncPageSize() {
  const p = currentPaper();
  if (p && S.doc.mode === 'photos') S.pageMM = S.doc.landscape ? [p.h_mm, p.w_mm] : [p.w_mm, p.h_mm];
}

function setBind(path, value) {
  if (path.startsWith('opt.')) {
    setUserOpt(path.slice(4), value);
    refresh();
    return;
  }
  if (path === 'ui.unit' || path === 'ui.keep') {
    S[path.slice(3)] = value;
    if (path === 'ui.unit') renderInspector();
    renderCells();
    savePrefs();
    return;
  }
  if (path === 'ui.landscape') {
    S.doc.landscape = value === 'yes';
    pageChanged();
    return;
  }
  if (path === 'ui.colors' || path === 'ui.lighter') {
    S[path.slice(3)] = value;
    updatePlanSoon();
    savePrefs();
    return;
  }
  if (path === 'edit.curve' || path === 'edit.mix') {
    ed[path.slice(5)] = value;
    renderInspector();
    return;
  }
  if (path === 'edit.structure') {
    ed.show = value ? 'structure' : 'photo';
    showEdit();
    return;
  }
  if (path === 'ui.tone') {
    Object.assign(selPhoto().adjust, { grayscale: value === 'bw', sepia: value === 'sepia' });
    renderInspector();
    refresh();
    return;
  }
  const [obj, key] = resolve(path);
  if (!obj) return;
  if (path === 'doc.paper') { changePaper(value); return; }
  obj[key] = value;
  if (/^text\.\d+\.style$/.test(path)) {
    obj.position = value === 'straight' ? -0.62 : 0.6;
    renderInspector();
  } else if (path === 'sel.fit') {
    renderInspector();
    renderCells();
  } else if (path === 'frame.zoom') {
    syncItem();
  }
  refresh();
}

function readInput(el) {
  if (el.dataset.type === 'bool') return el.checked;
  if (el.dataset.type === 'number') return clamp(parseFloat(el.value), +(el.min || -Infinity), +(el.max || Infinity));
  return el.value;
}

function addCopies(photo, delta) {
  photo.copies = clamp((photo.copies || 0) + delta, 0, 99);
}

function selectPhoto(i) {
  if (S.editing && !opened(S.doc.photos[i])) { toast(whyNot(S.doc.photos[i]), 'warn', 6000); return; }
  S.sel = i;
  if (S.editing) {
    if (isFree()) S.item = S.doc.placements.findIndex(p => p.photo === i);
    openPhoto();
    return;
  }
  if (isFree()) {
    const prints = S.doc.placements;
    const here = prints.findIndex(p => p.photo === i && p.page === S.page);
    const item = here >= 0 ? here : prints.findIndex(p => p.photo === i);
    if (prints[item] && prints[item].page !== S.page) { S.page = prints[item].page; schedulePreview(); }
    selectItem(item);
    return;
  }
  renderLibrary();
  renderInspector();
  markCells();
  // Jump to the sheet that shows this photo.
  const per = { borderless: 1, bordered: 1, '2up': 2, '4up': 4, '8up': 8, index: 20 }[S.doc.layout];
  const before = S.doc.photos.slice(0, i).reduce((n, p) => n + (p.copies || 0), 0);
  const page = S.doc.photos[i]?.copies ? Math.floor(before / per) : S.page;
  if (page !== S.page) { S.page = page; schedulePreview(); }
}

function showPage(i) {
  if (i < 0 || i >= S.pages || i === S.page) return;
  S.page = i;
  if (isFree()) selectItem(-1);
  schedulePreview();
}

function setDiscPhoto(path) {
  if (!opened({ path })) { toast(whyNot({ path }), 'warn', 6000); return; }
  // On the disc, a photo starts with the edits it has in the library.
  if (S.doc.disc.photo?.path !== path) S.doc.disc.photo = { ...newPhoto(path), adjust: structuredClone(S.doc.photos.find(p => p.path === path)?.adjust ?? noAdjust()) };
  if (S.editing) openPhoto();
  renderLibrary();
  renderInspector();
  refresh();
}

async function removePhoto(i) {
  const gone = S.doc.photos[i];
  keepPhotos((_, k) => k !== i);
  if (gone && S.doc.disc.photo?.path === gone.path) S.doc.disc.photo = null;
  if (S.sel >= S.doc.photos.length) S.sel = S.doc.photos.length - 1;
  S.item = -1;
  S.page = Math.min(S.page, Math.max(0, S.pages - 1));
  if (S.editing) { if (opened(selPhoto())) openPhoto(); else closeEditor(); }
  if (isFree()) await arrange();
  renderAll();
  refresh();
}

async function addPaths(paths) {
  if (!paths?.length) return;
  const slow = setTimeout(() => toast(`Opening ${plural(paths.length, 'item')}…`), 400);
  let metas = [];
  try {
    metas = await invoke('load_photos', { paths });
  } catch (e) {
    toast(String(e), 'error');
  }
  clearTimeout(slow);
  const known = new Set(S.doc.photos.map(p => p.path));
  const failed = [];
  let first = -1;
  for (const m of metas) {
    if (m.error) { failed.push(m); continue; }
    S.meta[m.path] = m;
    if (known.has(m.path)) continue;
    known.add(m.path);
    const p = newPhoto(m.path);
    if (S.doc.mode === 'disc') p.copies = 0; // added for the disc: in the library, not on photo sheets
    S.doc.photos.push(p);
    if (first < 0) first = S.doc.photos.length - 1;
  }
  if (failed.length === 1) toast(failed[0].error, 'error', 7000);
  else if (failed.length) toast(`Couldn’t open ${failed.slice(0, 3).map(m => m.name).join(', ')}${failed.length > 3 ? ` and ${failed.length - 3} more` : ''}`, 'error', 7000);
  if (first >= 0) {
    if (S.doc.mode === 'disc' && !S.doc.disc.photo) S.doc.disc.photo = newPhoto(S.doc.photos[first].path);
    S.sel = S.sel < 0 ? first : S.sel;
    if (isFree()) { await arrange(); selectLast(); }
  }
  renderAll();
  refresh();
}

async function addViaDialog() {
  const paths = await invoke('pick_photos').catch(e => { toast(String(e), 'error'); return []; });
  await addPaths(paths);
}

// ------------------------------------------------------------------ printing

function printerLabel() {
  return printerInfo()?.description || S.printer;
}

async function busy(label, fn) {
  if (S.busy) return;
  S.busy = true;
  renderChrome();
  try {
    await fn();
  } catch (e) {
    toast(String(e), 'error', 8000);
  } finally {
    S.busy = false;
    renderChrome();
  }
}

/** Shows what's about to be printed. Nothing goes to the printer until that's confirmed. */
async function askPrint() {
  if (!canPrint()) return;
  if (!S.printer) { toast('No printer found. Add your Epson in System Settings → Printers & Scanners.', 'error'); return; }
  checkPrinter();
  await updatePlan();
  const disc = S.doc.mode === 'disc', sheets = S.pages * S.copies;
  const used = disc ? [S.doc.disc.photo].filter(Boolean) : S.doc.photos.filter(p => p.copies > 0);
  const lost = used.filter(p => !opened(p));
  const sizes = S.doc.photos.map(p => [S.meta[p.path]?.width ?? 0, S.meta[p.path]?.height ?? 0]);
  const low = disc ? [] : (await invoke('resolutions', { doc: S.doc, sizes }).catch(() => [])).filter(([, ppi]) => ppi < LOW_PPI);
  if ($('dialog[open]')) return; // asked twice

  const colours = S.plan?.colors === 'screen' ? 'Match screen' : /epson/i.test(S.details?.nickname) ? 'Epson look' : 'Printer’s own';
  const rows = [
    ['Printer', printerLabel()],
    ['Paper', disc ? 'CD/DVD in the disc tray' : `${currentPaper()?.name}, ${S.plan?.borderless ? 'to the edge' : 'with a white border'}`],
    ['Paper type', planned('media_type')],
    ['Quality', planned('quality')],
    ['Colours', `${colours}${S.lighter ? `, brightness ${FMT.signed(S.lighter)}` : ''}`],
    ['Prints', disc ? '' : `${slotCount()} on ${plural(S.pages, 'sheet')}${S.copies > 1 ? `, ${S.copies} times` : ''}`],
  ];
  const notes = [
    ...(lost.length ? [`${lost.map(p => fileName(p.path)).join(', ')} can’t be found. Select ${lost.length === 1 ? 'it' : 'them'} to find ${lost.length === 1 ? 'it' : 'them'} again, or remove ${lost.length === 1 ? 'it' : 'them'}.`] : []),
    ...(low.length ? [`${low.length === 1 ? 'One print has' : `${low.length} prints have`} a low resolution (${Math.round(Math.min(...low.map(l => l[1])))} pixels per inch) and may look blurred.`] : []),
    ...(S.plan?.warnings ?? []),
  ];
  $('#askTitle').textContent = `Print ${plural(sheets, disc ? 'disc' : 'sheet')}?`;
  $('#askList').innerHTML = rows.filter(r => r[1]).map(([name, value]) => `<dt>${name}</dt><dd>${esc(value)}</dd>`).join('');
  $('#askNotes').innerHTML = notes.map(n => `<p class="hint warn">${esc(n)}</p>`).join('') + '<p class="hint warn" id="askOff" hidden></p>';
  $('#askPrint').disabled = lost.length > 0;
  $('#printDialog').showModal();
  syncAsk();
}

/** The printer may only turn out to be off while the question is open. */
function syncAsk() {
  const note = $('#askOff');
  if (!note) return;
  note.hidden = S.on !== false;
  note.textContent = `${printerLabel()} doesn’t answer. Switch it on first, or the print waits until you do.`;
}

function doPrint() {
  if (!canPrint() || !S.printer) return;
  busy('print', async () => {
    const r = await invoke('print_doc', { doc: S.doc, request: { printer: S.printer, options: effectiveOptions(), copies: S.copies, colors: S.colors, lighter: S.lighter } });
    toast(`Sent to ${printerLabel()}`, 'ok');
    (r.warnings || []).forEach(w => toast(w, 'warn', 7000));
    follow({ id: r.job_id, state: 'waiting', problem: null });
  });
}

function doDialog() {
  if (!canPrint()) return;
  busy('dialog', async () => {
    if (await invoke('print_dialog', { doc: S.doc, printer: S.printer, options: effectiveOptions(), lighter: S.lighter })) followOpenJobs();
  });
}

function doPdf() {
  if (!canPrint()) return;
  busy('pdf', async () => {
    const path = await invoke('export_pdf', { doc: S.doc });
    if (path) toast(`Saved ${fileName(path)}`, 'ok');
  });
}

/** Keeps an eye on a print until the printer has all of it, or it failed or was cancelled. */
function follow(job) {
  if (S.jobs.some(j => j.id === job.id)) return;
  const printer = S.printer;
  let pause = 2000;
  S.jobs.push(job);
  renderChrome();
  const look = async () => {
    const now = await invoke('job_state', { printer, job_id: job.id }).catch(() => null);
    if (!now || ['waiting', 'printing'].includes(now.state)) {
      Object.assign(job, now);
      renderChrome();
      pause = Math.min(pause * 1.2, 10e3);
      setTimeout(look, pause);
      return;
    }
    S.jobs = S.jobs.filter(j => j !== job);
    renderChrome();
    checkPrinter();
    if (now.state === 'done') toast('Print job finished', 'ok');
    else if (now.state === 'cancelled') toast('Print cancelled', 'info');
    else if (now.state === 'failed') toast(`The print failed${now.problem ? `: ${now.problem}` : '. macOS didn’t say why.'}`, 'error', 12e3);
  };
  setTimeout(look, pause);
}

/** Picks up prints that were still waiting when Printery was closed. */
async function followOpenJobs() {
  if (S.printer) (await invoke('open_jobs', { printer: S.printer }).catch(() => null) ?? []).forEach(follow);
}

async function cancelPrints() {
  const jobs = S.jobs.filter(j => !j.stopping);
  jobs.forEach(j => { j.stopping = true; });
  renderChrome();
  for (const j of jobs) await invoke('cancel_job', { job_id: j.id }).catch(e => { j.stopping = false; toast(String(e), 'error'); });
  renderChrome();
}

let checking = false;
/** Finds out whether the printer is on. That can take some seconds; everything else goes on meanwhile. */
async function checkPrinter() {
  if (checking || !S.printer || document.hidden) return;
  checking = true;
  const printer = S.printer;
  const [on, all] = await Promise.all([invoke('printer_on', { printer }).catch(() => null), invoke('list_printers').catch(() => [])]);
  checking = false;
  // It may have been paused or resumed in System Settings.
  S.printers.forEach(p => { p.state = all?.find(q => q.name === p.name)?.state ?? p.state; });
  if (printer !== S.printer) { checkPrinter(); return; }
  S.on = on;
  renderChrome();
  syncAsk();
}

async function showDiagnostics() {
  const dlg = $('#diagDialog');
  $('#diagText').textContent = 'Collecting…';
  dlg.showModal();
  $('#diagText').textContent = await invoke('diagnostics', { printer: S.printer }).catch(e => String(e));
}

// ------------------------------------------------------------------ toasts

function toast(msg, kind = 'info', ms = 3800) {
  const el = document.createElement('div');
  el.className = `toast ${kind}`;
  el.textContent = msg;
  $('#toasts').appendChild(el);
  setTimeout(() => el.remove(), ms);
  while ($('#toasts').children.length > 4) $('#toasts').firstChild.remove();
}

// ------------------------------------------------------------------ events

function bindStatic() {
  $$('#modeSwitch button').forEach(b => b.addEventListener('click', () => {
    if (b.dataset.mode === 'edit') { if (!S.editing) openEditor(); return; }
    closeEditor();
    if (S.doc.mode === b.dataset.mode) return;
    S.doc.mode = b.dataset.mode;
    S.page = 0;
    S.cells = [];
    renderCells();
    renderAll();
    refresh();
  }));
  ['#addBtn', '#addBtn2', '#addBtn3'].forEach(s => $(s).addEventListener('click', addViaDialog));
  $('#printBtn').addEventListener('click', askPrint);
  $('#askPrint').addEventListener('click', () => { $('#printDialog').close(); doPrint(); });
  $('#cancelBtn').addEventListener('click', cancelPrints);
  $('#dialogBtn').addEventListener('click', doDialog);
  $('#pdfBtn').addEventListener('click', doPdf);
  $('#prevPage').addEventListener('click', () => showPage(S.page - 1));
  $('#nextPage').addEventListener('click', () => showPage(S.page + 1));
  $('#undoBtn').addEventListener('click', undo);
  $('#redoBtn').addEventListener('click', redo);
  $('#printerPill').addEventListener('click', () => $('#inspector .card:last-child')?.scrollIntoView({ behavior: 'smooth' }));

  bindEditor();
  $('#proofBtn').addEventListener('click', () => {
    if (S.plan?.colors !== 'screen') {
      toast(S.plan?.profile ? 'The printer’s own colours can’t be previewed. Under Printer, set Colours to “Match screen”.' : 'There’s no colour profile for this paper type. Choose a photo paper under Printer → Paper type.', 'info', 6000);
      return;
    }
    S.proof = !S.proof;
    renderChrome();
    schedulePreview();
  });

  // Library
  $('#thumbs').addEventListener('dblclick', e => { if (e.target.closest('.thumb') && !e.target.closest('.x') && !S.editing) openEditor(); });
  $('#thumbs').addEventListener('click', e => {
    const x = e.target.closest('[data-action="remove"]');
    if (x) { e.stopPropagation(); removePhoto(+x.dataset.i); return; }
    const t = e.target.closest('.thumb');
    if (!t) return;
    const i = +t.dataset.i;
    if (S.doc.mode === 'disc') setDiscPhoto(S.doc.photos[i].path);
    else selectPhoto(i);
  });

  // Inspector: inputs
  const inspector = $('#inspector');
  inspector.addEventListener('input', e => {
    const el = e.target;
    if (el.dataset.measure) { setMeasure(el.dataset.measure, parseFloat(el.value)); return; }
    if (!el.dataset.bind || el.tagName === 'SELECT') return;
    if (el.type === 'range' && el.nextElementSibling?.tagName === 'OUTPUT') el.nextElementSibling.textContent = FMT[el.dataset.fmt || 'plain'](parseFloat(el.value));
    if (el.type === 'checkbox') return; // handled on change
    if (el.type === 'number' && !Number.isFinite(parseFloat(el.value))) return; // still typing
    setBind(el.dataset.bind, readInput(el));
  });
  inspector.addEventListener('change', e => {
    const el = e.target;
    if (el.dataset.actionChange === 'printer') {
      S.printer = el.value;
      loadDetails();
      savePrefs();
      return;
    }
    if (el.dataset.measure) { syncItem(true); return; }
    if (el.classList.contains('val')) { el.value = readInput(el) || 0; syncTune(el); return; }
    remember();
    if (el.dataset.actionChange === 'item-size') { setStandardSize(el.value); return; }
    if (el.dataset.actionChange === 'item-sheet') { moveToSheet(el.value); return; }
    if (el.dataset.bind && (el.tagName === 'SELECT' || el.type === 'checkbox')) setBind(el.dataset.bind, readInput(el));
  });
  inspector.addEventListener('dblclick', e => {
    const el = e.target;
    if (el.type === 'range' && el.dataset.default != null) {
      el.value = el.dataset.default;
      el.dispatchEvent(new Event('input', { bubbles: true }));
    }
  });
  inspector.addEventListener('toggle', e => {
    if (e.target.matches('details.advanced')) { S.advOpen = e.target.open; savePrefs(); }
  }, true);

  // Inspector + print bar: buttons
  const onClick = async e => {
    const segBtn = e.target.closest('.seg button');
    if (segBtn || e.target.closest('[data-action]')) remember();
    if (segBtn) {
      const segEl = segBtn.parentElement;
      $$('button', segEl).forEach(b => b.classList.toggle('on', b === segBtn));
      setBind(segEl.dataset.bind, segBtn.dataset.value);
      return;
    }
    const a = e.target.closest('[data-action]');
    if (!a) return;
    const delta = +a.dataset.delta || 0;
    const p = selPhoto();
    if (a.dataset.action.startsWith('item-')) { await itemAction(a.dataset.action, { value: a.dataset.value, delta }); return; }
    switch (a.dataset.action) {
      case 'layout':
        if (a.dataset.value === 'free') await enterFree();
        else if (a.dataset.value !== S.doc.layout) { S.doc.layout = a.dataset.value; S.page = 0; }
        renderAll();
        renderCells();
        refresh();
        break;
      case 'photo-copies':
        if (!p) break;
        addCopies(p, delta);
        if (isFree()) {
          const before = S.doc.placements.length;
          await arrange();
          if (S.doc.placements.length > before) selectLast();
        }
        renderAll();
        refresh();
        break;
      case 'job-copies':
        S.copies = clamp(S.copies + delta, 1, 99);
        refresh();
        break;
      case 'rotate':
        if (selItem()) { Object.assign(selItem(), turned(selItem(), angleOf(selItem()) + delta)); itemChanged(); }
        else if (p) { p.rotation = (((p.rotation + delta) % 360) + 360) % 360; p.cx = p.cy = 0.5; refresh(); }
        break;
      case 'reset-photo':
        if (!p) break;
        if (isFree()) Object.assign(selItem() || {}, { zoom: 1, cx: 0.5, cy: 0.5 }); // size and place stay
        else Object.assign(p, { rotation: 0, fit: 'fill', zoom: 1, cx: 0.5, cy: 0.5 });
        p.adjust = noAdjust();
        renderInspector();
        refresh();
        break;
      case 'edit':
        openEditor();
        break;
      case 'find-photo':
        findPhoto();
        break;
      case 'match-paper':
        $('#matchDialog').showModal();
        break;
      case 'remove-selected':
        if (isFree()) await removeItem();
        else if (S.sel >= 0) await removePhoto(S.sel);
        break;
      case 'remove-disc-photo':
        S.doc.disc.photo = null;
        renderLibrary();
        renderInspector();
        refresh();
        break;
      case 'text-add':
        S.doc.disc.texts.push({ text: '', style: S.doc.disc.texts.some(t => t.style === 'arc_top') ? 'arc_bottom' : 'arc_top', font: 'sans', bold: false, size_pt: 12, color: '#1d1d1f', position: 0.6 });
        renderInspector();
        $$('.text-item input[type="text"]').pop()?.focus();
        refresh();
        break;
      case 'text-remove':
        S.doc.disc.texts.splice(+a.dataset.i, 1);
        renderInspector();
        refresh();
        break;
      case 'text-bold': {
        const t = S.doc.disc.texts[+a.dataset.i];
        t.bold = !t.bold;
        a.classList.toggle('on', t.bold);
        refresh();
        break;
      }
      case 'refresh-printers':
        loadPrinters(true);
        break;
      case 'diagnostics':
        showDiagnostics();
        break;
    }
  };
  inspector.addEventListener('click', onClick);
  $('#printBar').addEventListener('click', onClick);

  // Page: select, drag to pan, scroll to zoom. In the free layout, drags move and resize: see free.js.
  const cells = $('#cells');
  cells.addEventListener('pointerdown', e => {
    if (e.button) return;
    remember();
    if (isFree()) { startItemDrag(e); return; }
    const el = e.target.closest('.cell');
    if (!el) return;
    const c = S.cells[+el.dataset.i];
    if (c.target.kind === 'photo' && S.sel !== c.target.index) {
      S.sel = c.target.index;
      renderLibrary();
      renderInspector();
      markCells();
    }
    const p = targetPhoto(c.target);
    if (!p || p.fit !== 'fill') return;
    drag = { el, p, x: e.clientX, y: e.clientY, cx: c.cx, cy: c.cy, cw: c.crop_w, ch: c.crop_h };
    el.setPointerCapture(e.pointerId);
  });
  cells.addEventListener('pointermove', e => {
    if (!drag) return;
    if (drag.kind) { moveItemDrag(e); return; }
    const r = drag.el.getBoundingClientRect();
    drag.p.cx = clamp(drag.cx - ((e.clientX - drag.x) / r.width) * drag.cw, 0, 1);
    drag.p.cy = clamp(drag.cy - ((e.clientY - drag.y) / r.height) * drag.ch, 0, 1);
    schedulePreview();
  });
  const endDrag = () => {
    if (drag?.kind) endItemDrag();
    else if (drag) { drag = null; refresh(); }
  };
  cells.addEventListener('dblclick', e => { if (e.target.closest('.cell')) openEditor(); });
  cells.addEventListener('pointerup', endDrag);
  cells.addEventListener('pointercancel', endDrag);
  // Clicking beside the prints or the page lets go of the selection.
  $('#stage').addEventListener('pointerdown', e => { if (isFree() && S.item >= 0 && e.target.id === 'stage') selectItem(-1); });
  cells.addEventListener('wheel', e => {
    if (isFree()) { zoomItem(e); return; }
    const el = e.target.closest('.cell');
    const c = el && S.cells[+el.dataset.i];
    const p = c && targetPhoto(c.target);
    if (!p || p.fit !== 'fill') return;
    e.preventDefault();
    p.zoom = clamp(p.zoom * Math.exp(-e.deltaY * (e.ctrlKey ? 0.01 : 0.0025)), 1, 5);
    const zs = $('input[data-bind="frame.zoom"]');
    if (zs && p === selPhoto()) { zs.value = p.zoom; zs.nextElementSibling.textContent = FMT.pct(p.zoom); }
    refresh();
  }, { passive: false });

  // Dialog
  $$('dialog [data-close]').forEach(b => b.addEventListener('click', () => b.closest('dialog').close()));
  $('#diagCopy').addEventListener('click', async () => {
    try { await navigator.clipboard.writeText($('#diagText').textContent); toast('Copied', 'ok'); } catch { toast('Select the text and press ⌘C', 'warn'); }
  });

  // Keyboard
  document.addEventListener('keydown', e => {
    if ($('dialog[open]')) return;
    const typing = /^(INPUT|SELECT|TEXTAREA)$/.test(e.target.tagName);
    // A slider only needs the arrow keys for itself.
    if (S.editing && editKey(e, typing && (e.target.type !== 'range' || e.key.startsWith('Arrow')))) return;
    const mod = e.metaKey || e.ctrlKey;
    const k = e.key.toLowerCase();
    if (mod && k === 'o') { e.preventDefault(); addViaDialog(); }
    else if (mod && k === 'p') { e.preventDefault(); e.shiftKey ? doDialog() : askPrint(); }
    else if (e.target.type === 'text') return; // has its own undo
    else if (mod && k === 'z') { e.preventDefault(); document.activeElement?.blur?.(); e.shiftKey ? redo() : undo(); }
    else if (typing) return;
    else if (e.key === 'Delete' || e.key === 'Backspace') {
      if (S.doc.mode !== 'photos') return;
      e.preventDefault();
      if (isFree()) removeItem();
      else if (S.sel >= 0) removePhoto(S.sel);
    } else if (selItem() && e.key.startsWith('Arrow')) {
      e.preventDefault();
      const mm = e.shiftKey ? 10 : 1;
      nudge({ ArrowLeft: -mm, ArrowRight: mm }[e.key] || 0, { ArrowUp: -mm, ArrowDown: mm }[e.key] || 0);
    } else if (k === 'e' && !mod && selPhoto() && !S.editing) openEditor();
    else if (selItem() && e.key === 'Escape') selectItem(-1);
    else if (e.key === 'ArrowRight') showPage(S.page + 1);
    else if (e.key === 'ArrowLeft') showPage(S.page - 1);
  });

  // Window resize: refit now, re-render sharper after.
  const sharpen = debounce(schedulePreview, 250);
  window.addEventListener('resize', () => { if (S.editing) placeEdit(); else { sizePage(); renderAids(); } sharpen(); });
  // The rulers follow the page once it has settled at its new size, and the colour scheme.
  $('#page').addEventListener('transitionend', renderAids);
  window.matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => { renderAids(); syncEdit(); });

  // Back from another app: a disk may be connected again, or the printer switched on.
  window.addEventListener('focus', () => { retryLost(); checkPrinter(); });
  setInterval(checkPrinter, 60e3);

  // Files dragged in from Finder.
  const webview = window.__TAURI__.webview?.getCurrentWebview?.();
  webview?.onDragDropEvent(ev => {
    const p = ev.payload;
    if (p.type === 'enter' || p.type === 'over') $('#dropOverlay').hidden = false;
    else if (p.type === 'leave') $('#dropOverlay').hidden = true;
    else if (p.type === 'drop') { $('#dropOverlay').hidden = true; addPaths(p.paths); }
  });
  document.addEventListener('dragover', e => e.preventDefault());
  document.addEventListener('drop', e => e.preventDefault());
}

// Once free.js and edit.js are there too.
document.addEventListener('DOMContentLoaded', () => init().catch(e => toast(`Startup failed: ${e}`, 'error', 10000)));
