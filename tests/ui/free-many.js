//! {"paper": "a4", "layout": "index", "photos": ["portrait.png"]}
// Several photos in the free layout: copies and sheets, order, tidying up, removing, undo.
await ready();
const dir = S.doc.photos[0].path.replace(/[^/]+$/, '');
await click('[data-action="layout"][data-value="free"]');
const boxes = page => S.doc.placements.filter(p => p.page === page).map(bounds);
const apart = page => { const b = boxes(page); return b.every((p, i) => b.every((q, j) => i >= j || p.x + p.w <= q.x + 0.01 || q.x + q.w <= p.x + 0.01 || p.y + p.h <= q.y + 0.01 || q.y + q.h <= p.y + 0.01)); };
const inside = page => boxes(page).every(b => b.x > -0.01 && b.y > -0.01 && b.x + b.w < S.pageMM[0] + 0.01 && b.y + b.h < S.pageMM[1] + 0.01);

await type('w', '8');
await click('[data-action="photo-copies"][data-delta="1"]');
check('second copy: two prints', S.doc.placements.length === 2 && S.doc.photos[0].copies === 2, S.doc.placements);
check('same size as the first', near(P(1).w, 80) && near(P(1).h, 120), P(1));
check('next to it, not on top', apart(0) && inside(0), S.doc.placements);
check('the new one is selected', S.item === 1, S.item);

await addPaths([dir + 'landscape.png', dir + 'tall.png']); await settle();
check('added photos get prints', S.doc.photos.length === 3 && [0, 1, 2].every(i => S.doc.placements.some(p => p.photo === i)), S.doc.placements);
check('nothing overlaps on any sheet', [...Array(S.pages).keys()].every(i => apart(i) && inside(i)), S.doc.placements);
check('newest is selected and in view', S.item === S.doc.placements.length - 1 && P().page === S.page, [S.item, S.page]);
await shot('1-three');
for (let i = 0; i < 4; i++) await click('[data-action="photo-copies"][data-delta="1"]');
check('spills onto more sheets', S.pages >= 2, S.pages);
check('still nothing overlaps', [...Array(S.pages).keys()].every(i => apart(i) && inside(i)), S.doc.placements);
check('sheet counter', $('#pageLabel').textContent === `Sheet ${S.page + 1} of ${S.pages}` && !$('#pager').hidden, $('#pageLabel').textContent);
await shot('2-sheets');

// Going through the sheets
const pages = S.pages;
await click('#prevPage'); await click('#nextPage');
check('sheet buttons', S.page === Math.min(pages - 1, S.page), S.page);
S.page = 0; schedulePreview(); await settle();
// Selecting in the library shows that photo's print
await click($$('#thumbs .thumb')[2]);
check('library picks its print', S.sel === 2 && P()?.photo === 2 && P().page === S.page, [S.sel, S.item, S.page]);

// To another sheet and to a new one
await click($$('#thumbs .thumb')[0]);
const moving = P().photo, total = S.doc.placements.length;
await choose('[data-action-change="item-sheet"]', 'new');
check('moved to a new sheet', P().photo === moving && P().page === S.page && S.pages >= pages, [P(), S.pages]);
await choose('[data-action-change="item-sheet"]', '0');
check('and back to the first', P().page === 0 && S.page === 0 && S.doc.placements.length === total, [P(), S.page]);

// In front and behind
const here = () => S.doc.placements.filter(p => p.page === S.page).indexOf(P());
const n = S.doc.placements.filter(p => p.page === S.page).length;
const who = P();
for (let i = 0; i < n + 1; i++) await click('[data-action="item-order"][data-delta="1"]');
check('bring to the front', here() === n - 1 && P() === who, [here(), n]);
await click('[data-action="item-order"][data-delta="-1"]');
check('one step back', here() === n - 2 && P() === who, here());

// Same size, tidy up
await type('w', '5');
await click('[data-action="item-same"]');
check('same size for all', S.doc.placements.every(p => near(Math.min(p.w, p.h), 50) && near(Math.max(p.w, p.h), 75)), S.doc.placements);
await click('[data-action="item-tidy"]');
check('tidy: side by side', [...Array(S.pages).keys()].every(i => apart(i) && inside(i)), S.doc.placements);
check('tidy: uses the space', S.pages === 1, S.pages);
check('tidy keeps the sizes', S.doc.placements.every(p => near(Math.min(p.w, p.h), 50)), S.doc.placements);
await shot('3-tidy');

// Delete takes away one print, not the photo
const count = S.doc.placements.length;
S.item = S.doc.placements.findIndex(p => p.photo === 0); selectItem(S.item);
const copies = S.doc.photos[0].copies;
document.activeElement.blur();
await key('Backspace');
check('delete removes one print', S.doc.placements.length === count - 1 && S.doc.photos[0].copies === copies - 1 && S.doc.photos.length === 3, [S.doc.placements.length, S.doc.photos[0].copies]);
await key('Backspace');
check('delete without a selection does nothing', S.doc.placements.length === count - 1, S.doc.placements.length);
await wait(450);

// Undo and redo
const text = () => JSON.stringify(S.doc);
const now = text();
await key('z', { metaKey: true });
check('undo brings it back', S.doc.placements.length === count && S.doc.photos[0].copies === copies, S.doc.placements.length);
await key('z', { metaKey: true, shiftKey: true });
check('redo takes it away again', text() === now, S.doc.placements.length);
await wait(450);
let steps = 0;
while (!$('#undoBtn').disabled && steps < 80) { await click('#undoBtn'); steps++; }
check('undo all the way: the index sheet', S.doc.layout === 'index' && S.doc.photos.length === 1, [S.doc.layout, S.doc.photos.length, steps]);
while (!$('#redoBtn').disabled) await click('#redoBtn');
check('redo all the way', text() === now, S.doc.placements.length);

// Removing a photo removes its prints; the others keep theirs
const others = S.doc.placements.filter(p => p.photo === 1).map(p => [p.x, p.y, p.w]);
await removePhoto(0); await settle();
check('photo gone with its prints', S.doc.photos.length === 2 && S.doc.placements.every(p => p.photo < 2), S.doc.placements);
check('the others stay put', JSON.stringify(S.doc.placements.filter(p => p.photo === 0).map(p => [p.x, p.y, p.w])) === JSON.stringify(others), S.doc.placements);
await removePhoto(0); await removePhoto(0); await settle();
check('empty again', !S.doc.photos.length && !S.doc.placements.length && !$('#emptyState').hidden, S.doc);
await shot('4-empty');
await addPaths([dir + 'landscape.png']); await settle();
check('first photo on an empty free sheet', S.doc.placements.length === 1 && S.item === 0 && inside(0), S.doc.placements);
await shot('5-first');
return finish();
