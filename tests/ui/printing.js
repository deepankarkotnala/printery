//! [{"as": "large", "paper": "a4", "layout": "4up", "photos": ["1-wall.jpg", "2-garden.jpg", "3-dusk.jpg", "portrait.png"]}, {"as": "small", "window": [1040, 660], "light": true, "paper": "a4", "layout": "4up", "photos": ["1-wall.jpg", "2-garden.jpg", "3-dusk.jpg", "portrait.png"]}]
// Nothing is printed without asking; the printer's state, and what becomes of a print.
await ready();
const sent = [];
let on = true, jobs = {};
answer({
  print_doc: args => { sent.push(args.request); const id = `TEST-${sent.length}`; jobs[id] = { state: 'printing', problem: null }; return { job_id: id, warnings: [] }; },
  job_state: ({ job_id }) => ({ id: job_id, ...jobs[job_id] }),
  cancel_job: ({ job_id }) => { jobs[job_id] = { state: 'cancelled', problem: null }; },
  open_jobs: () => [],
  printer_on: () => on,
});
const dialog = $('#printDialog'), pill = () => [$('#printerPill .dot').className.replace('dot', '').trim(), $('#printerPill .name').textContent];
const asked = () => Object.fromEntries($$('#askList dt').map(dt => [dt.textContent, dt.nextElementSibling.textContent]));
await checkPrinter();
check('the dot is green when the printer answers', pill()[0] === 'on' && $('#cancelBtn').hidden, pill());

// ---- asking
await click('#printBtn');
await until(() => dialog.open);
check('Print asks first', dialog.open && !sent.length, sent);
check('and says how much', $('#askTitle').textContent === 'Print 1 sheet?', $('#askTitle').textContent);
check('the paper and how it is used', /^A4 .*, with a white border$/.test(asked().Paper) && asked()['Paper type'] === 'Photo Paper Glossy' && asked().Quality === 'High Quality', asked());
check('colours and number of prints', asked().Colours === 'Match screen' && asked().Prints === '4 on 1 sheet', asked());
check('Return would print', document.activeElement === $('#askPrint'), document.activeElement?.id);
check('no warnings', !$$('#askNotes .hint').some(n => !n.hidden), $('#askNotes').textContent);
await wait(150);
await shot('1-asking');
await key('p', { metaKey: true });
check('⌘P changes nothing while it asks', !sent.length && dialog.open, sent);
await click('#printDialog [data-close]');
check('Cancel prints nothing', !dialog.open && !sent.length && !S.jobs.length, sent);

// ---- ⌘P, also in the photo editor
await key('p', { metaKey: true });
await until(() => dialog.open);
check('⌘P asks as well', dialog.open && !sent.length, sent);
dialog.close();
await openEdit();
await tap('p', { metaKey: true });
await until(() => dialog.open);
check('and in the editor, where the settings are out of sight', dialog.open && S.editing && !sent.length, sent);
dialog.close();
await press('[data-edit="done"]');

// ---- things worth knowing before printing
S.copies = 3;
$('input[type="range"][data-bind="ui.lighter"]').value = 20;
await slide('ui.lighter', 20);
await click('[data-action="layout"][data-value="borderless"]');
S.doc.photos[3].zoom = 4;
await key('p', { metaKey: true });
await until(() => dialog.open);
check('counts sheets and copies', $('#askTitle').textContent === 'Print 12 sheets?' && asked().Prints === '4 on 4 sheets, 3 times', [$('#askTitle').textContent, asked()]);
check('borderless, and lighter than on screen', /to the edge$/.test(asked().Paper) && /brightness \+20$/.test(asked().Colours), asked());
check('warns about a print that will look blurred, on any sheet', /One print has a low resolution \(\d+ pixels/.test($('#askNotes').textContent), $('#askNotes').textContent);
on = false;
await checkPrinter();
check('says that the printer is off, even while it asks', !$('#askOff').hidden && /doesn’t answer/.test($('#askOff').textContent), $('#askOff').textContent);
await shot('2-warnings');
dialog.close();
check('the dot says it too', pill()[0] === 'off' && /not answering$/.test(pill()[1]), pill());
S.copies = 1;
S.doc.photos[3].zoom = 1;
await slide('ui.lighter', 0);

// ---- what becomes of a print
await print();
check('Print in the dialog prints', sent.length === 1 && S.jobs.length === 1, [sent.length, S.jobs]);
check('with the settings it showed', sent[0].copies === 1 && sent[0].colors === 'screen' && sent[0].options.EPIJ_Medi === '145', sent[0]);
await wait(300);
check('while the printer is off, it says why nothing happens', pill()[0] === 'problem' && /off or not connected/.test(pill()[1]), pill());
const box = id => $(id).getBoundingClientRect();
check('which leaves room for the buttons in the middle', box('#printerPill').left > box('#modeSwitch').right + 8 && box('#cancelBtn').right <= innerWidth, [box('#printerPill').left, box('#modeSwitch').right, box('#cancelBtn').right]);
await shot('3-off');
on = true;
await checkPrinter();
check('printing', pill()[0] === 'printing' && /^(Printing on|Waiting for)/.test(pill()[1]) && $('#cancelBtn').textContent === 'Cancel print', pill());
jobs['TEST-1'].problem = 'Connecting to the printer…';
await until(() => /^Connecting/.test(pill()[1]), 6000);
check('connecting is no reason to worry', pill()[0] === 'printing', pill());
jobs['TEST-1'].problem = 'The printer is out of paper';
await until(() => pill()[0] === 'problem', 6000);
check('out of paper', pill()[1] === 'The printer is out of paper', pill());
await shot('4-problem');
await click('#cancelBtn');
check('Cancel is only needed once', $('#cancelBtn').disabled || !S.jobs.length, 'still on');
await until(() => !S.jobs.length, 8000);
check('cancelled, and it says so', toasts().includes('Print cancelled') && $('#cancelBtn').hidden && !toasts().includes('Print job finished'), toasts());

$('#toasts').replaceChildren();
await print();
jobs['TEST-2'] = { state: 'failed', problem: 'Filter failed' };
await until(() => !S.jobs.length, 8000);
check('a failed print is not called finished', toasts().some(t => /failed: Filter failed/.test(t)) && !toasts().includes('Print job finished'), toasts());
$('#toasts').replaceChildren();
await print();
jobs['TEST-3'] = { state: 'done', problem: null };
await until(() => !S.jobs.length, 8000);
check('a finished one is', toasts().includes('Print job finished') && pill()[0] === 'on', [toasts(), pill()]);

// ---- prints from the last time
jobs = { 'OLD-7': { state: 'waiting', problem: null }, 'OLD-8': { state: 'waiting', problem: null } };
answer({ open_jobs: () => Object.entries(jobs).map(([id, j]) => ({ id, ...j })) });
await followOpenJobs();
await followOpenJobs();
check('waiting prints from the last time show up once', S.jobs.length === 2 && $('#cancelBtn').textContent === 'Cancel 2 prints', S.jobs);
await click('#cancelBtn');
await until(() => !S.jobs.length, 8000);
check('and can all be cancelled', !S.jobs.length, S.jobs);

// ---- the paper type stays what it was
const typeNow = () => $('select[data-opt="EPIJ_Medi"]').selectedOptions[0].textContent;
await paperTo('5x7');
check('a size that was never used gets the last paper type', typeNow() === 'Photo Paper Glossy' && S.plan.options.EPIJ_Medi === '145', typeNow());
await choose('select[data-opt="EPIJ_Medi"]', '12');
await wait(300);
$('#toasts').replaceChildren();
await paperTo('a4');
check('a size with its own type gets that back, and it says so', typeNow() === 'Photo Paper Glossy' && toasts().some(t => /Paper type is now Photo Paper Glossy, as last time/.test(t)), [typeNow(), toasts()]);
await paperTo('a6');
check('and a new one the type that was in use', typeNow() === 'Photo Paper Glossy', typeNow());
await paperTo('letter');
await choose('select[data-opt="EPIJ_Medi"]', '0');
await wait(300);
await paperTo('a5');
check('plain paper is taken over by document sizes', typeNow() === 'Plain paper', typeNow());
await paperTo('3.5x5');
check('but not by photo sizes', /Glossy/.test(typeNow()), typeNow());
return finish();
