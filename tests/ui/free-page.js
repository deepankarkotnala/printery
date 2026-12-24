//! [{"as": "borderless", "layout": "borderless", "fit": "fill", "photos": ["portrait.png"]}, {"as": "border", "layout": "bordered", "fit": "fill", "photos": ["portrait.png"]}]
// A print that fills the page, while the paper changes; notes; several quick changes.
await ready();
await click('[data-action="layout"][data-value="free"]');
const box = () => [P().x, P().y, P().w, P().h].map(v => +v.toFixed(1));
const alike = (a, b) => a.every((v, i) => near(v, b[i], 0.11));
const side = async v => { await click(`.seg[data-bind="ui.landscape"] button[data-value="${v}"]`); await wait(250); };
const border = !near(P().x, 0, 0.01), m = border ? 3 : 0, full = (w, h) => [m, m, w - 2 * m, h - 2 * m];
out.push(border ? '(with a border)' : '(to the edge)');
check('fills A4', alike(box(), full(210, 297)), box());
await paperTo('4x6');
check('too big for 4 x 6: fills that', alike(box(), full(101.6, 152.4)) && P().rotation === 0, P());
await shot('1-4x6');
await paperTo('a4');
check('back on A4 it keeps its size', alike(box(), full(101.6, 152.4)), box());
await choose('#standardSize', 'page');
await side('yes');
check('landscape: fills it, photo turned', near(P().w, 297, border ? 7 : 0.1) && P().rotation === 90, P());
await shot('2-landscape');
await side('no');
check('portrait again: upright again', near(P().h, 297, border ? 7 : 0.1) && P().rotation === 0, P());
check('note about the edge', !border || !/off the paper/.test($('#itemNote').textContent), $('#itemNote').textContent);
await type('w', '25');
check('says when part is off the paper', /off the paper/.test($('#itemNote').textContent), $('#itemNote').textContent);
await paperTo('a5');
check('A5: says the edge stays white', /white/.test($('#itemNote').textContent), $('#itemNote').textContent);
await shot('3-a5');
await key('z', { metaKey: true }); await wait(250);
check('undo brings the paper back', S.doc.paper === 'a4' && near(P().w, 250) && near(S.pageMM[0], 210), [S.doc.paper, P().w, S.pageMM]);
// Changing layouts while the paper changes in between
await click('[data-action="layout"][data-value="2up"]');
await paperTo('4x6');
await click('[data-action="layout"][data-value="free"]');
const b = bounds(P());
check('free layout after a paper change elsewhere: still reachable', b.x < S.pageMM[0] - 5 && b.y < S.pageMM[1] - 5 && b.x + b.w > 5 && b.y + b.h > 5, P());
return finish();
