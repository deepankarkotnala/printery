//! [{"as": "light", "window": [1040, 660], "light": true, "photos": ["portrait.png"]}, {"as": "dark", "photos": ["portrait.png"]}]
// Everything has room, also in a small window.
await ready();
await click('[data-action="layout"][data-value="free"]');
await type('w', '10'); await type('x', '0.3'); await type('y', '0.3');
await click('[data-action="photo-copies"][data-delta="1"]');
await shot('1');
$('#inspector').scrollTop = 330; await wait(150);
await shot('2');
check('handle is not covered', (() => { const r = $('#cells .cell.sel [data-handle="turn"]').getBoundingClientRect(); const el = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); return el?.dataset.handle === 'turn'; })(), 'covered');
check('nothing wider than the window', document.documentElement.scrollWidth <= innerWidth, document.documentElement.scrollWidth);
check('panel does not scroll sideways', $('#inspector').scrollWidth <= $('#inspector').clientWidth, [$('#inspector').scrollWidth, $('#inspector').clientWidth]);
return finish();
