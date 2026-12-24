//! {"paper": "a4", "layout": "free", "photos": ["portrait.png", "../gone/IMG_1.jpg", "../gone/IMG_2.jpg", "1-wall.jpg"], "photo": {"adjust": {"exposure": 0.7, "spots": [{"points": [[0.5, 0.5]], "radius": 0.01, "from": [0.1, 0]}]}}, "doc": {"placements": [{"photo": 0, "page": 0, "x": 10, "y": 10, "w": 80, "h": 80}, {"photo": 1, "page": 0, "x": 110, "y": 10, "w": 80, "h": 80}, {"photo": 2, "page": 0, "x": 10, "y": 110, "w": 80, "h": 80}, {"photo": 3, "page": 0, "x": 110, "y": 110, "w": 80, "h": 80}]}}
// Photos that can't be found at the start, as when their disk isn't connected.
await ready();
const lost = () => S.doc.photos.filter(p => !opened(p)), before = placed();
check('they keep their place in the library and on the sheet', S.doc.photos.length === 4 && lost().length === 2 && S.doc.placements.length === 4, [S.doc.photos.length, S.doc.placements.length]);
check('it says so', toasts().some(t => /2 photos can’t be opened\. They keep their place and edits/.test(t)), toasts());
check('the library shows which ones', $$('.thumb.bad').length === 2 && $('.thumb.bad').textContent.includes('IMG_1.jpg') && $('.thumb.bad .badge').textContent === 'Missing', $('.thumb.bad')?.textContent);
check('and so does the sheet', $$('#cells .lowres').filter(l => l.textContent === 'Photo missing').length === 2, $$('#cells .lowres').map(l => l.textContent));
await wait(900);
const saved = await invoke('load_prefs');
check('nothing is lost when the settings are saved', saved.doc.photos.length === 4 && saved.doc.photos[1].adjust.exposure === 0.7 && saved.doc.photos[1].adjust.spots.length === 1, saved.doc.photos[1]);

await click($$('#thumbs .thumb')[1]);
check('its panel says what is wrong', /IMG_1\.jpg can’t be found/.test($('#inspector').textContent) && $('[data-action="find-photo"]'), $('#inspector').textContent.slice(0, 300));
await shot('1-missing');
await key('e');
check('it can’t be edited', !S.editing, S.editing);
await click('#printBtn');
await until(() => $('#printDialog').open);
check('it won’t print without it', $('#askPrint').disabled && /IMG_1\.jpg, IMG_2\.jpg can’t be found/.test($('#askNotes').textContent), $('#askNotes').textContent);
await shot('2-asking');
$('#printDialog').close();

// The editor goes past them.
await click($$('#thumbs .thumb')[0]);
await openEdit();
await tap('ArrowRight');
check('the arrow keys in the editor skip them', S.editing && S.sel === 3, S.sel);
await click($$('#thumbs .thumb')[1]);
check('and a click there only explains', S.editing && S.sel === 3, S.sel);
await press('[data-edit="done"]');

// Their folder was moved: showing one of them is enough.
const folder = S.doc.photos[0].path.replace(/[^/]+$/, '');
const real = window.__TAURI__.core.invoke, here = { 'IMG_1.jpg': 'landscape.png', 'IMG_2.jpg': 'tall.png' };
const asFile = path => { const name = path.split('/').pop(); return path.startsWith('/new/') && here[name] ? folder + here[name] : path; };
answer({
  find_photo: ({ name }) => `/new/${name}`,
  load_photos: async ({ paths }) => (await real('load_photos', { paths: paths.map(asFile) })).map((m, i) => ({ ...m, path: paths[i] })),
  render_preview: args => real('render_preview', { ...args, doc: { ...args.doc, photos: args.doc.photos.map(p => ({ ...p, path: asFile(p.path) })) } }),
  edited_thumb: ({ photo }) => real('edited_thumb', { photo: { ...photo, path: asFile(photo.path) } }),
});
await click($$('#thumbs .thumb')[1]);
$('#toasts').replaceChildren();
await click('[data-action="find-photo"]');
await until(() => !lost().length, 5000);
await settle();
check('Find brings back both', !lost().length && S.doc.photos[1].path === '/new/IMG_1.jpg' && S.doc.photos[2].path === '/new/IMG_2.jpg', S.doc.photos.map(p => p.path));
check('with their edits and places', S.doc.photos[2].adjust.exposure === 0.7 && placed() === before, S.doc.placements);
check('and says so', toasts().includes('Found 2 photos'), toasts());
await shot('3-found');
await wait(500);
await key('z', { metaKey: true });
check('that can be undone', lost().length === 2, lost().length);

// The disk is connected again.
answer({ load_photos: async ({ paths }) => (await real('load_photos', { paths: paths.map(p => folder + (here[p.split('/').pop()] ?? p.split('/').pop())) })).map((m, i) => ({ ...m, path: paths[i] })) });
window.dispatchEvent(new Event('focus'));
await until(() => !lost().length, 5000);
await settle();
check('coming back to Printery finds them by itself', !lost().length && !$('.thumb.bad') && placed() === before, lost().length);
return finish();
