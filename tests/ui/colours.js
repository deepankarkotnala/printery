//! {"layout": "4up", "photos": ["1-wall.jpg", "2-garden.jpg", "3-dusk.jpg", "4-hills.jpg"]}
// Colours in print: matching the screen, the preview of it, brightness, and discs.
await ready();
check('matches the screen by default', S.colors === 'screen' && S.plan.colors === 'screen' && /Photo Glossy/.test(S.plan.profile), [S.colors, S.plan?.colors, S.plan?.profile]);
check('driver leaves colours alone', S.plan.options.EPIJ_CMat === '3', S.plan.options);
$('#colorsRow').scrollIntoView({ block: 'center' });
check('explains itself', /profile for this paper/.test($('#colorNote').textContent), $('#colorNote').textContent);
await wait(100);
await shot('1-printer');

// ---- print preview
const picture = async () => {
  const i = $('#pageImg'), c = document.createElement('canvas'), g = c.getContext('2d');
  await i.decode();
  [c.width, c.height] = [60, 85];
  g.drawImage(i, 0, 0, 60, 85);
  return [...g.getImageData(0, 0, 60, 85).data];
};
const plain = await picture();
await click('#proofBtn');
await wait(300);
const proof = await picture(), differ = plain.map((v, i) => Math.abs(v - proof[i]));
check('print preview changes the picture a little', S.proof && Math.max(...differ) > 6 && differ.reduce((a, b) => a + b) / differ.length < 14, [Math.max(...differ), differ.reduce((a, b) => a + b) / differ.length]);
check('white stays white', proof[0] === 255 && proof[1] === 255, proof.slice(0, 4));
check('button lights up', $('#proofBtn').classList.contains('on') && $('#stage').classList.contains('proofing'), 'no');
await shot('2-proof');

// ---- papers and the other way to print
await choose('select[data-opt="EPIJ_Medi"]', '0');
await wait(400);
check('plain paper: no profile, no choice', S.plan.profile === null && $('#colorsRow').hidden && S.plan.colors === 'printer' && proofFile() === null, S.plan);
await choose('select[data-opt="EPIJ_Medi"]', '145');
await wait(400);
check('glossy again: preview is back', !!proofFile(), S.plan.profile);
await click('.seg[data-bind="ui.colors"] button[data-value="printer"]');
await wait(400);
check('Epson look', S.plan.colors === 'printer' && S.plan.options.EPIJ_CMat !== '3' && !proofFile(), S.plan.options);
await click('#proofBtn');
check('says why there is no preview', toasts().some(t => /can’t be previewed/.test(t)), toasts());
await click('.seg[data-bind="ui.colors"] button[data-value="screen"]');
await wait(400);
await slide('ui.lighter', 40);
check('print brightness', S.lighter === 40 && $('input[type="number"][data-bind="ui.lighter"]').value === '40', S.lighter);
await print();
check('printed', toasts().some(t => /Sent to/.test(t)), toasts());
await click('[data-action="match-paper"]');
check('paper dialog', $('#matchDialog').open, 'closed');
await wait(200);
await shot('3-match');
await key('z', { metaKey: true });
check('keys do nothing behind it', $('#matchDialog').open, 'closed');
$('#matchDialog [data-close]').click();
check('and closes', !$('#matchDialog').open, 'open');
await wait(700);
const prefs = await invoke('load_prefs');
check('remembered', prefs.colors === 'screen' && prefs.lighter === 40, [prefs.colors, prefs.lighter]);

// ---- editing with the preview on, and on a disc
await openEdit();
check('editor uses the preview too', S.editing && !!proofFile(), proofFile());
await shot('4-edit-proof');
await press('[data-edit="done"]');
await click('#modeSwitch button[data-mode="disc"]');
await click($$('#thumbs .thumb')[0]);
await wait(300);
check('disc has the photo', S.doc.disc.photo && $('#proofBtn').hidden, S.doc.disc.photo);
check('the stage is dark again: discs have no print preview', !$('#stage').classList.contains('proofing'), 'still white');
await press('#modeSwitch button[data-mode="edit"]');
await set('exposure', 1);
check('disc photo has its own edits', S.doc.disc.photo.adjust.exposure === 1 && S.doc.photos[0].adjust.exposure === 0, S.doc.photos[0].adjust.exposure);
await press('[data-edit="done"]');
check('back on the disc', S.doc.mode === 'disc' && !S.editing && $('#page').classList.contains('disc'), S.doc.mode);
await shot('5-disc');
return finish();
