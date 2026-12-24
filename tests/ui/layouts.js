//! {"paper": "a4", "layout": "index", "photos": ["portrait.png"]}
// Landscape, paper sizes, edges, effects, the other layouts, discs, printing, saved settings.
await ready();
await click('[data-action="layout"][data-value="free"]');
await type('w', '9'); await type('x', '1'); await type('y', '14');
await click('.seg[data-bind="ui.landscape"] button[data-value="yes"]');
await wait(250);
check('landscape page', near(S.pageMM[0], 297) && near(S.pageMM[1], 210), S.pageMM);
check('page is drawn wide', $('#page').getBoundingClientRect().width > $('#page').getBoundingClientRect().height, 'tall');
const seen = p => { const b = bounds(p); return b.x < S.pageMM[0] && b.y < S.pageMM[1] && b.x + b.w > 0 && b.y + b.h > 0; };
check('print moved up just enough to stay on it', near(P().w, 90) && near(P().x, 10) && near(P().y, 72), P());
const rulerZero = () => { const c = $('#rulerX').getBoundingClientRect(), p = $('#page').getBoundingClientRect(); return p.left - c.left; };
check('ruler is as wide as the stage', $('#rulerX').width >= $('#stage').clientWidth && rulerZero() > 0, $('#rulerX').width);
await shot('1-landscape');

await click('.seg[data-bind="ui.landscape"] button[data-value="no"]');
await choose('select[data-bind="doc.paper"]', '4x6');
check('4 x 6 in page', near(S.pageMM[0], 101.6, 0.1) && near(S.pageMM[1], 152.4, 0.1), S.pageMM);
check('print still 9 cm wide and visible', near(P().w, 90) && seen(P()), P());
check('sizes that do not fit are not offered', ![...$('#standardSize').options].some(o => /8 × 10|5 × 7/.test(o.textContent)), [...$('#standardSize').options].map(o => o.textContent));
await choose('#standardSize', 'page');
check('fill the page', near(P().x, 0) && near(P().y, 0) && near(P().w, S.pageMM[0]) && near(P().h, S.pageMM[1]), P());
check('says it prints borderless', /borderless/.test($('#itemNote').textContent), $('#itemNote').textContent);
await wait(200);
check('plan is borderless', S.plan && Object.entries(S.plan.options).some(([k, v]) => /PageSize|media/i.test(k) && /NMgn|borderless/i.test(v)), S.plan?.options);
await shot('2-fill-4x6');
await choose('select[data-bind="doc.paper"]', 'a4');
await type('w', '9'); await type('x', '3'); await type('y', '3'); await wait(300);
check('plan has margins again', S.plan && !Object.entries(S.plan.options).some(([k, v]) => /PageSize|media/i.test(k) && /NMgn|borderless/i.test(v)), S.plan?.options);

// Colour and effects
await slide('sel.adjust.transparency', 40); await slide('sel.adjust.contrast', 30);
check('edits are kept', S.doc.photos[0].adjust.transparency === 40 && S.doc.photos[0].adjust.contrast === 30, S.doc.photos[0].adjust);
$('input[data-bind="sel.adjust.contrast"]').scrollIntoView({ block: 'center' }); await wait(100);
await shot('3-effects');
const size = [P().w, P().h, P().x];
await click('[data-action="reset-photo"]');
check('reset keeps size and place', JSON.stringify([P().w, P().h, P().x]) === JSON.stringify(size) && !S.doc.photos[0].adjust.contrast && !S.doc.photos[0].adjust.transparency, [P(), S.doc.photos[0].adjust]);
$('#inspector').scrollTop = 0;

// Other layouts and back: the free sheet is as it was left
const left = placed();
for (const l of ['borderless', 'bordered', '2up', '4up', '8up', 'index']) {
  await click(`[data-action="layout"][data-value="${l}"]`);
  check(`layout ${l}`, S.doc.layout === l && S.cells.length === 1 && !S.cells[0].tilt && $('#printable').hidden && !$('#stage').classList.contains('ruled'), [S.doc.layout, S.cells.length]);
  check(`${l}: printed size shown`, /\d × \d.* cm/.test($('#printedSize').textContent), $('#printedSize').textContent);
}
await click('.link[data-action="layout"][data-value="free"]');
check('back to the free layout as left', isFree() && placed() === left && S.item === 0, S.doc.placements);

// CD/DVD
await click('#modeSwitch button[data-mode="disc"]');
check('disc mode', S.doc.mode === 'disc' && $('#page').classList.contains('disc') && $('#printable').hidden, S.doc.mode);
check('the disc fills the picture, not the tray around it', S.pageMM.every(v => near(v, 120)), S.pageMM);
await shot('4-disc');
await click('#modeSwitch button[data-mode="photos"]');
check('back from the disc', isFree() && placed() === left && !!$('#cells .cell'), S.doc.placements);

// A tilted print and a landscape one, sent to the (pretend) printer
await click('[data-action="photo-copies"][data-delta="1"]');
await type('turn', '20'); await type('w', '6'); await type('x', '12'); await type('y', '15');
await shot('5-before-print');
await print();
check('print went out', $$('.toast.ok').some(t => /Sent to/.test(t.textContent)), $$('.toast').map(t => t.textContent));

// Units and proportions are remembered
await click('.seg[data-bind="ui.unit"] button[data-value="in"]');
await click('input[data-bind="ui.keep"]');
await wait(900);
const prefs = await invoke('load_prefs');
check('settings are saved', prefs.unit === 'in' && prefs.keep === false && prefs.doc.layout === 'free' && prefs.doc.placements.length === 2, [prefs.unit, prefs.keep, prefs.doc.layout]);
return finish();
