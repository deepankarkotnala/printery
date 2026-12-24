//! {"mock": true}
// The interface in a browser, where ui/dev-mock.js stands in for the app.
await ready();
check('opens in the free layout', isFree() && S.doc.placements.length === slotCount(), [S.doc.layout, S.doc.placements.length, slotCount()]);
await shot('1-start');
selectItem(0);
await type('w', '8');
check('width', near(P().w, 80), P());
await type('turn', '15');
check('turn', P().tilt === 15, P());
await click('[data-action="item-tidy"]');
await click('.seg[data-bind="ui.landscape"] button[data-value="yes"]');
await wait(250);
check('landscape', S.pageMM[0] > S.pageMM[1], S.pageMM);
await paperTo('a4');
await click('[data-action="item-tidy"]');
const inside = p => { const b = bounds(p); return b.x > -0.1 && b.y > -0.1 && b.x + b.w < S.pageMM[0] + 0.1 && b.y + b.h < S.pageMM[1] + 0.1; };
check('all on the paper', S.doc.placements.every(p => p.tilt || inside(p)), S.doc.placements);
for (const l of ['4up', 'index', 'borderless', 'free']) {
  await click(`[data-action="layout"][data-value="${l}"]`);
  check(l, S.doc.layout === l && $('#cells .cell'), S.doc.layout);
}
await click('#modeSwitch button[data-mode="disc"]');
check('disc', S.doc.mode === 'disc' && !!$('#cells .cell'), S.doc.mode);
await click('#modeSwitch button[data-mode="photos"]');

await paperTo('4x6');
await until(() => S.plan?.colors === 'screen', 3000);
check('has a plan with a profile', S.plan.colors === 'screen' && !!S.plan.profile, S.plan);
await openEdit();
check('editor', S.editing && ed.sharp && !$('#editImg').hidden, ed);
await set('exposure', 1);
await press('[data-edit="auto"]');
check('auto', adjustOf().vibrance === 12, adjustOf());
await press('#editBar [data-zoom="full"]');
check('zoom', ed.zoom > 0, ed.zoom);
await shot('2-editor');
await press('[data-edit="done"]');
check('back', !S.editing, S.editing);
await print();
check('make-believe print', S.jobs.length === 1, S.jobs);
await click('#cancelBtn');
await until(() => !S.jobs.length, 6000);
check('cancelled', toasts().includes('Print cancelled'), toasts());
return finish();
