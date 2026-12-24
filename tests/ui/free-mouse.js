//! {"paper": "a4", "layout": "index", "photos": ["portrait.png"]}
// The free layout with the mouse: move, snap, resize, rotate, crop, select.
await ready();
await click('[data-action="layout"][data-value="free"]');
const cell = () => $('#cells .cell.sel');
const handle = h => $(`#cells .cell.sel [data-handle="${h}"]`);
await type('w', '6'); await type('x', '5'); await type('y', '5');
check('start 60 x 90 at 50, 50', near(P().w, 60) && near(P().h, 90) && near(P().x, 50) && near(P().y, 50), P());

let d = await dragBy(cell(), 31, 22, { metaKey: true });
check('moves with the pointer', near(P().x, 81, 0.6) && near(P().y, 72, 0.6), P());
check('no guides without snapping', d.guides === 0, d);
check('panel follows', near(field('x') * 10, P().x, 0.06) && near(field('y') * 10, P().y, 0.06), [field('x'), field('y')]);
d = await dragBy(cell(), 4.5 - P().x, 0);
check('snaps to the margin', near(P().x, S.doc.margin_mm), P());
check('shows a guide while dragging', d.guides > 0, d);
check('guides go away afterwards', !$('#guides').children.length && !S.guides.length, S.guides);
await dragBy(cell(), 74 - P().x, 0);
check('snaps to the centre of the page', near(P().x + P().w / 2, S.pageMM[0] / 2), P());
await dragBy(cell(), 1.2 - P().x, 0);
check('snaps to the nearest of edge and margin', near(P().x, 0) || near(P().x, S.doc.margin_mm), P());
await dragBy(cell(), -500, 0);
check('stays reachable on the left', near(P().x + P().w, STAYS_VISIBLE, 0.02), P());
await dragBy(cell(), 40 - P().x, 30 - P().y, { metaKey: true });

// A tiny move is a click, not a drag
const still = { ...P() };
await dragBy(cell(), 0.6, 0.4);
check('a click does not move it', P().x === still.x && P().y === still.y, P());

// Corners keep the opposite one in place
let was = { ...P() };
await dragBy(handle('se'), 20, 30, { metaKey: true });
check('corner: 80 x 120', near(P().w, 80, 0.6) && near(P().h, 120, 0.9), P());
check('top left stays', near(P().x, was.x) && near(P().y, was.y), [was, P()]);
was = { ...P() };
await dragBy(handle('nw'), -10, -15, { metaKey: true });
check('other corner: 90 x 135', near(P().w, 90, 0.6) && near(P().h, 135, 0.9), P());
check('bottom right stays', near(P().x + P().w, was.x + was.w) && near(P().y + P().h, was.y + was.h), [was, P()]);
check('proportions kept', near(P().w / P().h, 2 / 3, 0.001), P().w / P().h);
check('no side handles while keeping proportions', !handle('e') && !!handle('se'), 'side handle there');
await shot('1-resized');

// Resizing snaps to the margin, to the hundredth
await dragBy(handle('se'), S.pageMM[0] - S.doc.margin_mm - (P().x + P().w) + 1, 5);
check('resize snaps to the right margin', near(P().x + P().w, S.pageMM[0] - S.doc.margin_mm, 0.02), P());
check('proportions kept there too', near(P().w / P().h, 2 / 3, 0.001), P().w / P().h);

// One side only
await click('input[data-bind="ui.keep"]');
await type('w', '9'); await type('h', '9'); await type('x', '4'); await type('y', '4');
was = { ...P() };
await dragBy(handle('e'), 25, 9, { metaKey: true });
check('side handle changes the width only', near(P().w, 115, 0.6) && P().h === was.h && near(P().x, was.x), P());
was = { ...P() };
await dragBy(handle('n'), 3, 20, { metaKey: true });
check('top handle changes the height only', near(P().h, 70, 0.6) && P().w === was.w && near(P().y + P().h, was.y + was.h), P());
check('offers to show all of the photo', !!$('#itemNote [data-action="item-uncrop"]'), $('#itemNote').textContent);
await shot('2-side');

// Move the photo inside its frame
was = { ...P() };
await dragBy(cell(), 0, 15, { altKey: true });
check('crop moves the photo, not the frame', P().cy < was.cy - 0.02 && P().x === was.x && P().y === was.y && P().w === was.w, [was, P()]);
cell().dispatchEvent(new WheelEvent('wheel', { bubbles: true, cancelable: true, deltaY: -120, altKey: true })); await settle();
check('scroll zooms inside the frame', P().zoom > 1.2 && P().w === was.w, P().zoom);
check('zoom slider follows', near(+$('input[data-bind="frame.zoom"]').value, P().zoom, 0.011), $('input[data-bind="frame.zoom"]').value);
const z = P().zoom;
cell().dispatchEvent(new WheelEvent('wheel', { bubbles: true, cancelable: true, deltaY: -120 })); await settle();
check('plain scroll does nothing', P().zoom === z, P().zoom);
await shot('3-cropped');

// Rotate with the handle
await type('x', '5'); await type('y', '10');
const r = handle('turn').getBoundingClientRect(), hx = r.left + r.width / 2, hy = r.top + r.height / 2;
const page = $('#cells').getBoundingClientRect(), k = perMm();
const cx = page.left + (P().x + P().w / 2) * k, cy = page.top + (P().y + P().h / 2) * k;
const goal = (Math.atan2(hy + 8 * k - cy, hx + 22 * k - cx) - Math.atan2(hy - cy, hx - cx)) * 180 / Math.PI;
await dragBy(handle('turn'), 22, 8);
check('rotate handle follows the pointer', near(P().rotation + P().tilt, goal, 0.6) && P().tilt > 5, [goal, P()]);
await shot('4-turned');

// A tilted print resizes along its own sides and keeps the opposite corner
const corner = (p, sx, sy) => { const a = p.tilt * Math.PI / 180, u = sx * p.w / 2, v = sy * p.h / 2; return [p.x + p.w / 2 + u * Math.cos(a) - v * Math.sin(a), p.y + p.h / 2 + u * Math.sin(a) + v * Math.cos(a)]; };
was = { ...P() };
await dragBy(handle('se'), 6, 9);
const a0 = corner(was, -1, -1), a1 = corner(P(), -1, -1);
check('tilted: opposite corner stays', near(a0[0], a1[0], 0.05) && near(a0[1], a1[1], 0.05) && P().w !== was.w, [a0, a1]);

// Selecting
const send = (el, kind) => el.dispatchEvent(new PointerEvent(kind, { bubbles: true, clientX: 700, clientY: 140, pointerId: 1, button: 0 }));
send($('#cells'), 'pointerdown'); send($('#cells'), 'pointerup'); await settle();
check('clicking beside it lets go', S.item === -1 && !$('#cells .cell.sel'), S.item);
check('panel says what to do', /Click a photo/.test($('#inspector').textContent), 'no hint');
await shot('5-none');
send($('#cells .cell'), 'pointerdown'); send($('#cells .cell'), 'pointerup'); await settle();
check('clicking it selects it', S.item === 0 && !!cell(), S.item);

// Arrow keys, Escape
await type('turn', '0'); await type('x', '5'); document.activeElement.blur();
await key('ArrowRight'); check('arrow: 1 mm', near(P().x, 51), P().x);
const y1 = P().y; await key('ArrowDown', { shiftKey: true }); check('shift arrow: 10 mm', near(P().y, y1 + 10), P().y);
const y0 = P().y; await key('ArrowUp', { shiftKey: true }); check('shift arrow up', near(P().y, y0 - 10), P().y);
await key('Escape'); check('escape lets go', S.item === -1, S.item);
return finish();
