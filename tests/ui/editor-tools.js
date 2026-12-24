//! {"layout": "4up", "photos": ["1-wall.jpg", "2-garden.jpg", "3-dusk.jpg", "4-hills.jpg"]}
// The photo editor's zoom, its tools, undo, moving between photos, and leaving.
await openEdit();
const first = selPhoto().path, editor = $('#editor'), st = $('#stage').getBoundingClientRect();
const mid = [st.left + st.width / 2, st.top + st.height / 2], centre = () => look(0.5, 0.5, 0.1);
const wheel = async (x, y, o) => { editor.dispatchEvent(new WheelEvent('wheel', { bubbles: true, cancelable: true, clientX: x, clientY: y, ...o })); await edited(); };

// ---- zoom
check('starts fitted', ed.zoom === 0 && ed.seen.every((v, i) => near(v, [0, 0, 1, 1][i])), ed.seen);
await press('#editBar [data-zoom="full"]');
check('100%', near(photoBox().k * devicePixelRatio, 1, 0.001) && ed.seen[2] < 0.6, ed.seen);
check('picture is as sharp as the screen', Math.abs($('#editImg').naturalWidth - Math.round(ed.seen[2] * photoBox().w * devicePixelRatio)) <= 1, [$('#editImg').naturalWidth, ed.seen[2] * photoBox().w]);
await shot('1-full');
const [cx, cy] = [ed.cx, ed.cy];
await drag(editor, ...mid, 120, 80);
check('drag moves the view', ed.cx < cx && ed.cy < cy, [ed.cx, ed.cy]);
const moved = ed.cx;
await wheel(...mid, { deltaX: 100, deltaY: 60 });
check('scrolling moves it too', ed.cx > moved, ed.cx);
const [x, y] = [mid[0] + 100, mid[1] - 50], under = () => editPoint({ clientX: x, clientY: y }).at, before = under();
await wheel(x, y, { deltaY: -40, ctrlKey: true });
check('pinch zooms where the pointer is', near(before[0], under()[0], 0.002) && near(before[1], under()[1], 0.002) && photoBox().k * devicePixelRatio > 1.3, [before, under()]);
await tap('z');
check('Z: back to fit', ed.zoom === 0, ed.zoom);
editor.dispatchEvent(new MouseEvent('dblclick', { bubbles: true, clientX: mid[0], clientY: mid[1] }));
await edited();
check('double-click zooms in', ed.zoom > 0, ed.zoom);
await tap('z');

// ---- before and after, lost detail
await set('exposure', 1.5);
const now = await centre();
await press('#editBar [data-show="before"]');
const was = await centre();
check('before', was[1] < now[1] - 15 && ed.show === 'before', [now, was]);
await press('#editBar [data-show="before"]');
check('and after', near((await centre())[1], now[1], 3), 'different');
await set('exposure', 4);
await press('.limit.right');
check('limits are marked', ed.show === 'limits' && ed.histogram.white > 0, ed.histogram.white);
await shot('2-limits');
await press('.limit.right');
await press('[data-edit="reset"]');

// ---- white balance: the shirt is a little blue
await press('[data-edit="dropper"]');
check('dropper in hand', ed.tool === 'dropper' && editor.dataset.tool === 'dropper', ed.tool);
const spread = c => Math.max(...c) - Math.min(...c), shirt = () => look(0.42, 0.56, 0.006), blue = await shirt();
await drag(editor, ...screenPoint(0.42, 0.56));
check('what was clicked is neutral', spread(await shirt()) < Math.max(4, spread(blue) * 0.5) && ed.tool === null, [blue, await shirt()]);
await press('[data-edit="reset"]');

// ---- spots
$('.panel[data-panel="spots"]').open = true;
await wait(100);
await press('#spotTools [data-edit="spots"]');
check('spot tool in hand', ed.tool === 'spots', ed.tool);
ed.size = 40;
const basket = [0.29, 0.61], spots = () => adjustOf().spots, there = () => look(...basket, 0.004), old = await there();
await drag(editor, ...screenPoint(...basket));
check('a click makes a spot with a source', spots().length === 1 && spots()[0].points.length === 1 && Math.hypot(...spots()[0].from) > 0.02, spots());
check('the photo changed there', (await there()).reduce((sum, v, i) => sum + Math.abs(v - old[i]), 0) > 6, [old, await there()]);
check('it is selected and shows its source', !!$('#editMarks g.on .source'), $('#editMarks').innerHTML.slice(0, 200));
await shot('3-spot');
await drag(editor, ...screenPoint(0.1, 0.92), 120, 12, 14);
check('painting makes a stroke', spots().length === 2 && spots()[1].points.length > 3, spots()[1]);
await shot('4-stroke');
const stroke = spots()[1], from = [...stroke.from];
await drag(editor, ...screenPoint(stroke.points[0][0] + from[0], stroke.points[0][1] + from[1]), 30, -40);
check('dragging the source moves only that', stroke.from[0] > from[0] && stroke.from[1] < from[1] && near(stroke.points[0][0], 0.1, 0.01), [from, stroke.from]);
await drag(editor, ...screenPoint(...spots()[0].points[0]), 25, 0);
check('dragging a spot moves it', ed.spot === 0 && spots()[0].points[0][0] > basket[0] + 0.01, spots()[0].points);
const structure = $('input[data-bind="edit.structure"]');
structure.checked = true;
structure.dispatchEvent(new Event('change', { bubbles: true }));
await edited();
const grey = await look(0.5, 0.5, 0.3);
check('structure view', ed.show === 'structure' && Math.abs(grey[0] - grey[2]) < 2, grey);
await shot('5-structure');
await tap('Delete');
check('delete puts the spot back', spots().length === 1, spots().length);
await tap('z', { metaKey: true });
check('undo brings the spot back', spots().length === 2 && S.editing, spots().length);
await tap('Escape');
check('escape puts the tool down', ed.tool === null && ed.show === 'photo' && S.editing, [ed.tool, ed.show]);

// ---- other photos
await tap('ArrowRight');
check('arrow: next photo', S.sel === 1 && selPhoto().path !== first, S.sel);
await until(() => ed.sharp);
await edited();
check('it is unedited', !isEdited(adjustOf()), adjustOf());
await set('contrast', 30);
await press('[data-edit="all"]');
check('copied to all, spots stay their own', S.doc.photos.every(p => p.adjust.contrast === 30) && S.doc.photos[0].adjust.spots.length === 2 && !S.doc.photos[2].adjust.spots.length, S.doc.photos.map(p => p.adjust.spots.length));
await press($$('#thumbs .thumb')[0]);
check('library changes the photo', selPhoto().path === first, S.sel);
await until(() => $$('.thumb .edited').length === 4, 4000);
check('library shows the edits', $$('.thumb .edited').length === 4, $$('.thumb .edited').length);
await press('[data-edit="done"]');
check('done: back on the sheet', !S.editing && !$('#page').hidden && editor.hidden && !$('#printBar').hidden, S.editing);
await shot('6-sheet');
await tap('e');
check('E opens the editor', S.editing, S.editing);
await tap('Escape');
check('escape closes it', !S.editing, S.editing);
return finish();
