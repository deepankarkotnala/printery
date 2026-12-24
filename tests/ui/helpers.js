// What the scenarios have in common. The runner puts this in front of each of them.
const wait = ms => new Promise(r => setTimeout(r, ms));
const until = async (test, ms = 15000) => { for (const end = Date.now() + ms; !test() && Date.now() < end;) await wait(25); return !!test(); };

// ---- results
const out = window.testLog = [];
let bad = 0;
const near = (a, b, by = 0.02) => Math.abs(a - b) <= by;
const check = (name, ok, got) => {
  if (!ok) bad++;
  out.push(`${ok ? 'ok  ' : 'FAIL'} ${name}${ok ? '' : ` — got ${typeof got === 'string' ? got : JSON.stringify(got)}`}`);
};
const finish = () => {
  check('no script errors', !errors.length, errors);
  check('no error messages', !$$('.toast.error').length, toasts());
  out.push(bad ? `${bad} FAILED` : 'ALL PASSED');
  return out.join('\n');
};
const toasts = () => $$('.toast').map(t => t.textContent);

// ---- the interface
/** Until the preview has caught up. */
const settle = async () => { await wait(60); await until(() => !pv.busy && !pv.dirty, 2000); await wait(140); };
const ready = async () => { await until(() => S.plan && (S.cells.length || !S.doc.photos.length)); await settle(); };
const element = what => { const el = typeof what === 'string' ? $(what) : what; if (!el) throw new Error(`not there: ${what}`); return el; };
const click = async what => { element(what).dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true })); await settle(); };
const type = async (key, v) => {
  const el = element(`input[data-measure="${key}"]`);
  el.focus();
  el.value = v;
  el.dispatchEvent(new Event('input', { bubbles: true }));
  el.dispatchEvent(new Event('change', { bubbles: true }));
  await settle();
};
const choose = async (what, v) => { const el = element(what); el.value = v; el.dispatchEvent(new Event('change', { bubbles: true })); await settle(); };
const slide = async (bind, v) => { const el = element(`input[data-bind="${bind}"]`); el.value = v; el.dispatchEvent(new Event('input', { bubbles: true })); await settle(); };
const key = async (k, o = {}) => { document.body.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true, ...o })); await settle(); };
const paperTo = async v => { await choose('select[data-bind="doc.paper"]', v); await wait(250); };

/** Answers some of the interface's questions differently: { command: args => answer }. */
const answer = own => {
  const real = window.__TAURI__.core.invoke;
  window.__TAURI__.core.invoke = async (cmd, args) => (own[cmd] ? own[cmd](args) : real(cmd, args));
};

/** Prints the way a user does: with the button, and by saying yes. */
const print = async () => {
  await click('#printBtn');
  await until(() => $('#printDialog').open, 3000);
  await click('#askPrint');
  await until(() => !S.busy, 20000);
};

// ---- the free layout
const field = k => +$(`input[data-measure="${k}"]`).value;
const P = i => S.doc.placements[i ?? S.item];
const placed = () => JSON.stringify(S.doc.placements.map(p => ['photo', 'page', 'x', 'y', 'w', 'h', 'tilt', 'rotation', 'zoom', 'cx', 'cy'].map(k => +(+p[k]).toFixed(2))));
const perMm = () => $('#cells').getBoundingClientRect().width / S.pageMM[0];
/** Presses on `el`, moves by (dx, dy) mm in steps and lets go. */
const dragBy = async (el, dx, dy, o = {}) => {
  const r = el.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2, k = perMm();
  const send = (kind, tx, ty, target = el) => target.dispatchEvent(new PointerEvent(kind, { bubbles: true, clientX: tx, clientY: ty, pointerId: 1, button: 0, ...o }));
  send('pointerdown', x, y);
  const cell = $('#cells .cell.sel') || $('#cells');
  for (let i = 1; i <= 5; i++) { send('pointermove', x + dx * k * i / 5, y + dy * k * i / 5, cell); await wait(12); }
  const during = { guides: S.guides.length };
  send('pointerup', x + dx * k, y + dy * k, cell);
  await settle();
  return during;
};

// ---- the photo editor
/** Until the picture has caught up, first the quick one and then the sharp one. */
const edited = async () => { await wait(50); for (let i = 0; i < 2; i++) { await until(() => !pe.busy && !pe.want, 5000); await wait(230); } };
const openEdit = async () => { await ready(); await press('#modeSwitch button[data-mode="edit"]'); await until(() => ed.sharp); await edited(); };
const press = async what => { await click(what); await edited(); };
const tap = async (k, o) => { await key(k, o); await edited(); };
const set = async (name, v, kind = 'range') => {
  const el = element(`input[type="${kind}"][data-bind="sel.adjust.${name}"]`);
  el.value = v;
  el.dispatchEvent(new Event('input', { bubbles: true }));
  if (kind === 'number') el.dispatchEvent(new Event('change', { bubbles: true }));
  await edited();
};
/** The pointer on an element, from (x, y) by (dx, dy) in points. */
const drag = async (el, x, y, dx = 0, dy = 0, steps = 6) => {
  const send = (kind, px, py) => el.dispatchEvent(new PointerEvent(kind, { bubbles: true, cancelable: true, clientX: px, clientY: py, pointerId: 1, button: 0 }));
  send('pointermove', x, y);
  send('pointerdown', x, y);
  for (let i = 1; i <= steps && (dx || dy); i++) { send('pointermove', x + dx * i / steps, y + dy * i / steps); await wait(10); }
  send('pointerup', x + dx, y + dy);
  await edited();
};
/** Mean colour of the picture on screen around a point, given as fractions of the photo. */
const look = async (u, v, r = 0.01) => {
  const img = $('#editImg'), c = document.createElement('canvas');
  [c.width, c.height] = [img.naturalWidth, img.naturalHeight];
  const g = c.getContext('2d');
  g.drawImage(img, 0, 0);
  const [x, y, w, h] = ed.seen, k = Math.max(1, Math.round(r * c.width / w));
  const d = g.getImageData(Math.round((u - x) / w * c.width - k), Math.round((v - y) / h * c.height - k), 2 * k, 2 * k).data;
  return [0, 1, 2].map(j => { let sum = 0; for (let i = j; i < d.length; i += 4) sum += d[i]; return sum / (d.length / 4); });
};
const screenPoint = (u, v) => { const b = photoBox(); return [b.st.left + b.x + u * b.w, b.st.top + b.y + v * b.h]; };

