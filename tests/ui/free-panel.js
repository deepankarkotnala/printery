//! {"paper": "a4", "layout": "index", "photos": ["portrait.png"]}
// The free layout's panel: sizes in cm and inches, position, rotation, buttons.
await ready();
await shot('1-index');
check('starts in the index layout', S.doc.layout === 'index' && S.cells.length === 1, [S.doc.layout, S.cells.length]);
const before = S.cells[0];
await click('[data-action="layout"][data-value="free"]');
check('free layout is on', isFree(), S.doc.layout);
check('one print, selected', S.doc.placements.length === 1 && S.item === 0, [S.doc.placements.length, S.item]);
check('kept its size from the index sheet', near(P().w, before.size_mm[0], 0.1) && near(P().h, before.size_mm[1], 0.1), [P(), before.size_mm]);
await shot('2-free-start');

await type('w', '10');
check('width 10 cm', near(P().w, 100), P());
check('height follows', near(P().h, 100 / shapeOf(P()), 0.05), P());
check('field shows it', near(field('h'), P().h / 10, 0.006), field('h'));
await type('x', '2'); await type('y', '3.5');
check('from left 2 cm', near(P().x, 20), P()); check('from top 3.5 cm', near(P().y, 35), P());
await shot('3-10cm');

await click('.seg[data-bind="ui.unit"] button[data-value="in"]');
check('fields in inches', near(field('w'), 3.94, 0.001) && near(field('x'), 0.79, 0.001), [field('w'), field('x')]);
await type('w', '4');
check('width 4 in', near(P().w, 101.6), P());
await click('input[data-bind="ui.keep"]');
check('keep proportions off', S.keep === false, S.keep);
await type('h', '6');
check('height 6 in on its own', near(P().h, 152.4) && near(P().w, 101.6), P());
check('says it is cropped when it is', isCropped(P()) === !!$('#itemNote [data-action="item-uncrop"]'), $('#itemNote').textContent);
await shot('4-inches');
await click('input[data-bind="ui.keep"]');
check('keep proportions on', S.keep === true, S.keep);
await click('.seg[data-bind="ui.unit"] button[data-value="cm"]');

// Standard size and the whole photo
await choose('#standardSize', '6');
check('5 x 7 in', near(Math.min(P().w, P().h), 127) && near(Math.max(P().w, P().h), 177.8), P());
check('menu shows it', $('#standardSize').value === '6', $('#standardSize').value);
if ($('#itemNote [data-action="item-uncrop"]')) {
  await click('#itemNote [data-action="item-uncrop"]');
  check('shows all of the photo', !isCropped(P()), P());
}

// Rotation
const mid = () => [P().x + P().w / 2, P().y + P().h / 2];
await type('w', '8'); await type('x', '6'); await type('y', '8');
const c0 = mid(), s0 = [P().w, P().h];
await type('turn', '30');
check('30 degrees', P().tilt === 30 && P().rotation === 0, P());
check('turns around its centre', near(mid()[0], c0[0]) && near(mid()[1], c0[1]), [c0, mid()]);
await shot('5-tilt');
await type('turn', '0');
check('back to 0', P().tilt === 0 && P().rotation === 0 && near(P().w, s0[0]), P());
await click('.turns [data-delta="90"]');
check('90 right swaps sides', P().rotation === 90 && near(P().w, s0[1]) && near(P().h, s0[0]), P());
check('width field shows the side across', near(field('w') * 10, P().w, 0.06), field('w'));
await click('.turns [data-delta="-90"]');
check('and back', P().rotation === 0 && near(P().w, s0[0]), P());

// Reduce, enlarge, align
const w1 = P().w, m1 = mid();
await click('[data-action="item-scale"][data-value="1.05"]');
check('enlarge 5%', near(P().w, w1 * 1.05) && near(mid()[0], m1[0]), P());
await click('[data-action="item-scale"][data-value="0.95"]');
check('reduce 5%', near(P().w, w1 * 1.05 * 0.95), P());
const m = S.doc.margin_mm, [pw, ph] = S.pageMM;
const at = { left: () => near(P().x, m), centre: () => near(P().x + P().w / 2, pw / 2), right: () => near(P().x + P().w, pw - m), top: () => near(P().y, m), middle: () => near(P().y + P().h / 2, ph / 2), bottom: () => near(P().y + P().h, ph - m) };
for (const k of Object.keys(at)) { await click(`[data-action="item-align"][data-value="${k}"]`); check(`align ${k}`, at[k](), P()); }
await shot('6-aligned');
return finish();
