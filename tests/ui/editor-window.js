//! [{"as": "light", "window": [1040, 660], "light": true, "layout": "4up", "photos": ["1-wall.jpg", "2-garden.jpg"]}, {"as": "dark", "layout": "4up", "photos": ["1-wall.jpg", "2-garden.jpg"]}]
// The photo editor in both looks and in a small window, with a photo that's cropped on the sheet.
await openEdit();
check('nothing wider than the window', document.documentElement.scrollWidth <= innerWidth && $('#inspector').scrollWidth <= $('#inspector').clientWidth, [document.documentElement.scrollWidth, $('#inspector').scrollWidth, $('#inspector').clientWidth]);
await shot('1');
$('.panel[data-panel="light"]').open = false;
$('.panel[data-panel="mixer"]').open = $('.panel[data-panel="grading"]').open = true;
await wait(200);
$('.panel[data-panel="mixer"]').scrollIntoView({ block: 'start' });
await wait(150);
await shot('2');
await press('[data-edit="done"]');
await click('.seg[data-bind="sel.fit"] button[data-value="fill"]');
await click('[data-action="layout"][data-value="2up"]');
await wait(300);
await press('[data-action="edit"]');
await until(() => ed.sharp);
await edited();
check('shows what gets cut off', !$('#shade').hidden && printedPart()[3] < 0.8, printedPart());
await shot('3');
return finish();
