//! {"layout": "4up", "photos": ["1-wall.jpg", "2-garden.jpg", "3-dusk.jpg", "4-hills.jpg"]}
// Every control of the photo editor changes the picture the way it should.
await openEdit();
check('photo, page and footer', S.editing && $('#page').hidden && !$('#editFooter').hidden && $('#printBar').hidden, 'wrong parts showing');
check('nothing counts as edited', !$('.thumb .edited') && !$('.panel.changed'), $$('.panel.changed').map(p => p.dataset.panel));
const middle = () => look(0.5, 0.5, 0.2);
const light = c => 0.21 * c[0] + 0.72 * c[1] + 0.07 * c[2], spread = c => Math.max(...c) - Math.min(...c);
const input = (name, kind) => $(`input[type="${kind}"][data-bind="sel.adjust.${name}"]`);
const panel = name => $(`.panel[data-panel="${name}"]`);
const base = await middle();

// ---- sliders
await set('exposure', 1);
check('exposure brightens', light(await middle()) > light(base) + 25, [base, await middle()]);
check('panel shows it changed', panel('light').classList.contains('changed'), 'no mark');
check('number follows the slider', input('exposure', 'number').value === '1', 'no');
await set('exposure', -1.25, 'number');
check('typing works, slider follows', +input('exposure', 'range').value === -1.25 && light(await middle()) < light(base) - 25, adjustOf().exposure);
await set('exposure', 99, 'number');
check('typing too much is limited', adjustOf().exposure === 4 && input('exposure', 'number').value === '4', adjustOf().exposure);
input('exposure', 'range').dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
await edited();
check('double-click resets a slider', adjustOf().exposure === 0, adjustOf().exposure);
await set('saturation', -100);
check('no saturation: grey', spread(await look(0.5, 0.5, 0.02)) < 3, await look(0.5, 0.5, 0.02));
await press('.panel[data-panel="colour"] [data-edit="reset-panel"]');
check('panel reset', adjustOf().saturation === 0 && !panel('colour').classList.contains('changed'), adjustOf().saturation);
check('panel stays open on reset', panel('colour').open, 'closed');
await set('temperature', 60);
const warm = await middle();
check('warmer', warm[0] - warm[2] > base[0] - base[2] + 15, [base, warm]);
await press('[data-edit="reset"]');
check('reset everything', !isEdited(adjustOf()), adjustOf());

// ---- looks
for (const el of $$('.chip')) {
  await press($$('.chip')[+el.dataset.value]);
  check(`look ${el.textContent}`, (el.textContent === 'Original') === !isEdited(adjustOf()), adjustOf());
  if (['Faded', 'Noir'].includes(el.textContent)) await shot(`1-${el.textContent}`);
}
await press($$('.chip')[3]);
await set('exposure', 0.5);
await press($$('.chip')[1]);
check('looks replace each other but keep exposure', adjustOf().fade === 0 && adjustOf().contrast === 14 && adjustOf().exposure === 0.5, adjustOf());
await press('[data-edit="reset"]');
await press('[data-edit="auto"]');
check('auto sets light', isEdited(adjustOf()) && adjustOf().temperature === 0, adjustOf());
await shot('2-auto');
await press('[data-edit="reset"]');

// ---- tone curve
$('#curve').scrollIntoView({ block: 'center' });
await wait(100);
const spot = (x, y) => { const r = $('#curve').getBoundingClientRect(), k = r.width / 270; return [r.left + (x * 256 + 7) * k, r.top + ((1 - y) * 256 + 7) * k]; };
const pull = async (from, to) => { const a = spot(...from), b = spot(...to); await drag($('#curve'), a[0], a[1], b[0] - a[0], b[1] - a[1]); };
await pull([0.25, 0.25], [0.25, 0.15]);
await pull([0.75, 0.75], [0.75, 0.87]);
const c = adjustOf().curves.rgb;
check('two points pulled into an S', c.length === 4 && near(c[1][0], 0.25, 0.01) && near(c[1][1], 0.15, 0.01) && near(c[2][1], 0.87, 0.01), c);
await shot('3-curve');
await pull([0.25, 0.15], [0.3, 0.2]);
check('point moves', near(adjustOf().curves.rgb[1][0], 0.3, 0.01), adjustOf().curves.rgb);
await pull([0.3, 0.2], [0.3, -0.4]);
check('pulled out: gone', adjustOf().curves.rgb.length === 3, adjustOf().curves.rgb);
$$('#curve circle')[1].dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
await edited();
check('double-click removes the last one: straight again', adjustOf().curves.rgb.length === 0, adjustOf().curves.rgb);
await press('.seg[data-bind="edit.curve"] button[data-value="red"]');
await pull([0.5, 0.5], [0.5, 0.65]);
const red = await middle();
check('red curve adds red', red[0] - base[0] > 10 && Math.abs(red[2] - base[2]) < 14, [base, red]);
await press('.panel[data-panel="curve"] [data-edit="reset-panel"]');
check('curve reset', adjustOf().curves.red.length === 0, adjustOf().curves);

// ---- mixer, grading and effects
['mixer', 'grading', 'effects'].forEach(name => { panel(name).open = true; });
await wait(200);
await press('.seg[data-bind="edit.mix"] button[data-value="saturation"]');
await set('mixer.1.saturation', -100);
await set('mixer.0.saturation', -100);
check('mixer takes the colour out of the wall', adjustOf().mixer[1].saturation === -100 && spread(await look(0.5, 0.1, 0.05)) < spread(base), adjustOf().mixer);
panel('mixer').scrollIntoView({ block: 'start' });
await wait(100);
await shot('4-mixer');
await press('.panel[data-panel="mixer"] [data-edit="reset-panel"]');
const wheel = () => $('.wheel[data-tone="shadows"]');
wheel().scrollIntoView({ block: 'center' });
await wait(100);
const r = wheel().getBoundingClientRect();
await drag(wheel(), r.left + r.width / 2, r.top + r.height / 2, -20, 5);
const g = adjustOf().grading.shadows;
check('wheel sets hue and strength', g.hue > 170 && g.hue < 215 && g.saturation > 40 && g.saturation < 70, g);
await set('fade', 40);
await set('vignette', -50);
await set('grain', 40);
panel('grading').scrollIntoView({ block: 'start' });
await wait(100);
await shot('5-grading');
wheel().dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
await edited();
check('double-click clears the wheel', adjustOf().grading.shadows.saturation === 0, adjustOf().grading);
return finish();
