'use strict';
// Browser-only stand-in for the Rust backend, so the UI can be opened directly in a
// browser while designing (open ui/index.html?demo). Inside the app this does nothing.
(() => {
  if (window.__TAURI__) return;

  const PAPERS = [
    ['4x6', '4 × 6 in (10 × 15 cm)', 101.6, 152.4, true], ['5x7', '5 × 7 in (13 × 18 cm)', 127, 177.8, true],
    ['3.5x5', '3.5 × 5 in (L, 9 × 13 cm)', 88.9, 127, true], ['16x9', '16:9 wide (102 × 181 mm)', 101.6, 180.6, true],
    ['8x10', '8 × 10 in (20 × 25 cm)', 203.2, 254, true], ['a4', 'A4 (210 × 297 mm)', 210, 297, false],
    ['letter', 'Letter (8.5 × 11 in)', 215.9, 279.4, false], ['a5', 'A5 (148 × 210 mm)', 148, 210, false],
    ['a6', 'A6 (105 × 148 mm)', 105, 148, true],
  ].map(([id, name, w_mm, h_mm, photo]) => ({ id, name, w_mm, h_mm, photo, supported: id !== 'letter', borderless: true, margin_mm: 3 }));

  const choices = list => list.map(([key, label]) => ({ key, label }));
  const DETAILS = {
    name: 'EPSON_L8050_Series', nickname: 'EPSON L8050 Series', source: 'ppd', sizes: [], disc: true,
    roles: { media_type: 'EPIJ_Medi', quality: 'EPIJ_Qual', source: 'EPIJ_FdSo', page_setup: 'EPIJ_PSrc', size_aux: 'EPIJ_Size' },
    papers: PAPERS,
    managed: ['PageSize', 'PageRegion', 'EPIJ_PSrc', 'EPIJ_Size'],
    qualities: { 0: ['302', '303', '304'], 12: ['305', '306'], 92: ['305', '306'], 13: ['308', '305', '306'], 15: ['308', '305', '306'], 145: ['308', '305', '306'], 26: ['306'] },
    options: [
      { key: 'EPIJ_PSrc', label: 'Page Setup', group: 'Epson', default: '2', choices: choices([['2', 'Standard'], ['3', 'Borderless'], ['25', 'CD/DVD']]) },
      { key: 'EPIJ_Medi', label: 'Media Type', group: 'Epson', default: '0', choices: choices([['0', 'Plain paper'], ['12', 'Epson Matte'], ['92', 'Epson Ultra Glossy'], ['13', 'Epson Premium Glossy'], ['15', 'Epson Premium Semigloss'], ['145', 'Photo Paper Glossy'], ['26', 'Disc Label']]) },
      { key: 'EPIJ_Qual', label: 'Print Quality', group: 'Epson', default: '303', choices: choices([['302', 'Economy'], ['303', 'Normal'], ['308', 'Draft'], ['304', 'Fine'], ['305', 'Quality'], ['306', 'High Quality']]) },
      { key: 'EPIJ_FdSo', label: 'Paper Source', group: 'Epson', default: '11', choices: choices([['11', 'Rear Paper Feed'], ['2', 'CD/DVD Tray']]) },
      { key: 'EPIJ_Ink_', label: 'Grayscale', group: 'Color', default: '1', choices: choices([['1', 'Color'], ['0', 'Black/Grayscale']]) },
      { key: 'EPIJ_CMat', label: 'Color Settings', group: 'Color', default: '0', choices: choices([['0', 'EPSON Color Controls'], ['1', 'ColorSync'], ['3', 'Off (No Color Adjustment)']]) },
      { key: 'EPIJ_Hori', label: 'Mirror Image', group: 'Extras', default: '0', choices: choices([['0', 'Off'], ['1', 'On']]) },
    ],
  };

  const hues = [205, 28, 140, 330, 260, 48, 175, 0];
  const hash = s => [...s].reduce((h, c) => (h * 31 + c.charCodeAt(0)) >>> 0, 7);
  const DIMS = {};
  function paintPhoto(ctx, path, x, y, w, h) {
    const hue = hues[hash(path) % hues.length];
    const g = ctx.createLinearGradient(x, y, x + w, y + h);
    g.addColorStop(0, `hsl(${hue} 70% 72%)`);
    g.addColorStop(1, `hsl(${(hue + 40) % 360} 65% 42%)`);
    ctx.fillStyle = g;
    ctx.fillRect(x, y, w, h);
    ctx.fillStyle = 'rgba(255,220,90,.95)';
    ctx.beginPath(); ctx.arc(x + w * 0.72, y + h * 0.28, Math.min(w, h) * 0.11, 0, 7); ctx.fill();
    ctx.fillStyle = `hsl(${(hue + 160) % 360} 35% 30% / .75)`;
    ctx.beginPath(); ctx.moveTo(x, y + h); ctx.lineTo(x + w * 0.35, y + h * 0.5); ctx.lineTo(x + w * 0.6, y + h * 0.78);
    ctx.lineTo(x + w * 0.78, y + h * 0.6); ctx.lineTo(x + w, y + h * 0.9); ctx.lineTo(x + w, y + h); ctx.fill();
  }
  const canvas = (w, h) => Object.assign(document.createElement('canvas'), { width: Math.round(w), height: Math.round(h) });

  function cellsFor(doc, w, h) {
    const grid = { borderless: [1, 1], bordered: [1, 1], '2up': [1, 2], '4up': [2, 2], '8up': [2, 4], index: [4, 5] }[doc.layout];
    if (doc.layout === 'borderless') return [{ x: 0, y: 0, w, h }];
    const [cols, rows] = w <= h ? grid : [grid[1], grid[0]];
    const m = Math.max(doc.margin_mm, 3), gap = doc.layout === 'index' ? 2 : 3;
    const cw = (w - 2 * m - gap * (cols - 1)) / cols, ch = (h - 2 * m - gap * (rows - 1)) / rows;
    const out = [];
    for (let r = 0; r < rows; r++) for (let c = 0; c < cols; c++) out.push({ x: m + c * (cw + gap), y: m + r * (ch + gap), w: cw, h: ch });
    return out;
  }

  const pageSize = doc => {
    const { w_mm, h_mm } = PAPERS.find(p => p.id === doc.paper);
    return doc.landscape ? [h_mm, w_mm] : [w_mm, h_mm];
  };

  /** Every print on every sheet. */
  function printsOf(doc) {
    if (doc.layout === 'free') return doc.placements;
    const rects = cellsFor(doc, ...pageSize(doc));
    return doc.photos.flatMap((p, i) => Array(p.copies).fill(i))
      .map((photo, k) => ({ photo, page: Math.floor(k / rects.length), tilt: 0, rotation: 0, zoom: 1, cx: 0.5, cy: 0.5, ...rects[k % rects.length] }));
  }

  /** Does what core/src/layout.rs does, less thoroughly. */
  function arrange({ doc, aspects, moves }) {
    if (doc.layout !== 'free') return printsOf(doc);
    const [w, h] = pageSize(doc), m = 3, left = doc.photos.map(p => p.copies);
    const out = doc.placements.filter(p => left[p.photo]-- > 0).map(p => ({ ...p }));
    const inside = p => p.x > -0.1 && p.y > -0.1 && p.x + p.w < w + 0.1 && p.y + p.h < h + 0.1;
    const stays = p => moves === 'lost' || (moves === 'outside' && inside(p));
    const placed = out.filter(stays);
    const place = p => {
      const free = q => p.x + p.w + m < q.x + 0.1 || q.x + q.w + m < p.x + 0.1 || p.y + p.h + m < q.y + 0.1 || q.y + q.h + m < p.y + 0.1;
      const starts = after => [m, ...after].sort((a, b) => a - b);
      for (p.page = 0; ; p.page++) {
        const here = placed.filter(q => q.page === p.page);
        for (p.y of starts(here.map(q => q.y + q.h + m))) {
          for (p.x of starts(here.map(q => q.x + q.w + m))) {
            if (!here.length || (p.x + p.w < w - m + 0.1 && p.y + p.h < h - m + 0.1 && here.every(free))) { placed.push(p); return; }
          }
        }
      }
    };
    out.filter(p => !stays(p)).forEach(place);
    doc.photos.forEach((photo, i) => {
      for (let n = out.filter(p => p.photo === i).length; n < photo.copies; n++) {
        const width = Math.min(aspects[i] < 1 ? 100 : 150, w - 2 * m, (h - 2 * m) * aspects[i]);
        const twin = out.filter(p => p.photo === i).pop();
        const p = { photo: i, w: width, h: width / aspects[i], tilt: 0, rotation: 0, zoom: 1, cx: 0.5, cy: 0.5, ...twin };
        place(p);
        out.push(p);
      }
    });
    return out;
  }

  function preview({ doc, page, max_px }) {
    if (doc.mode === 'disc') return discPreview(doc, max_px);
    const [w, h] = pageSize(doc);
    const s = Math.min(max_px, 1400) / Math.max(w, h);
    const cv = canvas(w * s, h * s), ctx = cv.getContext('2d');
    ctx.fillStyle = '#fff'; ctx.fillRect(0, 0, cv.width, cv.height);
    const prints = printsOf(doc).map((p, i) => ({ ...p, item: doc.layout === 'free' ? i : null }));
    const pages = Math.max(1, ...prints.map(p => p.page + 1));
    page = Math.min(page, pages - 1);
    const cells = prints.filter(p => p.page === page).map(p => {
      const { path, adjust } = doc.photos[p.photo];
      const [pw, ph] = p.rotation % 180 ? [p.h * s, p.w * s] : [p.w * s, p.h * s];
      ctx.save();
      ctx.translate((p.x + p.w / 2) * s, (p.y + p.h / 2) * s);
      ctx.rotate((p.tilt + p.rotation) * Math.PI / 180);
      ctx.globalAlpha = 1 - adjust.transparency / 100;
      ctx.filter = edits(adjust);
      paintPhoto(ctx, path, -pw / 2, -ph / 2, pw, ph);
      ctx.restore();
      return {
        x: p.x / w, y: p.y / h, w: p.w / w, h: p.h / h, tilt: p.tilt, item: p.item, size_mm: [p.w, p.h],
        target: { kind: 'photo', index: p.photo }, crop_w: 0.8, crop_h: 1, cx: p.cx, cy: p.cy, turn: p.rotation, ppi: p.photo === 3 ? 118 : 400,
      };
    });
    return { pages, page, w_mm: w, h_mm: h, image: cv.toDataURL('image/jpeg', 0.9), cells };
  }

  function arcText(ctx, text, cx, cy, r, size, top, color, bold) {
    ctx.font = `${bold ? 700 : 400} ${size}px -apple-system, "Segoe UI", sans-serif`;
    ctx.fillStyle = color;
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    const total = ctx.measureText(text).width;
    let s = -total / 2;
    for (const ch of text) {
      const cw = ctx.measureText(ch).width;
      const a = (s + cw / 2) / r;
      ctx.save();
      ctx.translate(cx, cy);
      ctx.rotate(top ? a : -a);
      ctx.translate(0, top ? -r : r);
      ctx.fillText(ch, 0, 0);
      ctx.restore();
      s += cw;
    }
  }

  function discPreview(doc, max_px) {
    const d = doc.disc;
    const S = Math.min(max_px, 1200);
    const cv = canvas(S, S), ctx = cv.getContext('2d');
    const px = S / 120, c = S / 2;
    ctx.fillStyle = '#d6d9e0'; ctx.fillRect(0, 0, S, S);
    ctx.fillStyle = '#eef0f4'; ctx.beginPath(); ctx.arc(c, c, 60 * px, 0, 7); ctx.fill();
    ctx.save();
    ctx.beginPath(); ctx.arc(c, c, d.outer_mm / 2 * px, 0, 2 * Math.PI);
    ctx.moveTo(c + d.inner_mm / 2 * px, c); ctx.arc(c, c, d.inner_mm / 2 * px, 0, 2 * Math.PI, true); ctx.clip();
    ctx.fillStyle = d.background; ctx.fillRect(0, 0, S, S);
    const o = d.outer_mm / 2 * px;
    if (d.photo) paintPhoto(ctx, d.photo.path, c - o, c - o, 2 * o, 2 * o);
    const ring = p => (d.inner_mm / 2 + p * (d.outer_mm - d.inner_mm) / 2) * px;
    for (const t of d.texts) {
      if (!t.text) continue;
      const size = t.size_pt * 25.4 / 72 * px;
      if (t.style === 'straight') {
        ctx.font = `${t.bold ? 700 : 400} ${size}px -apple-system, sans-serif`; ctx.fillStyle = t.color; ctx.textAlign = 'center';
        ctx.fillText(t.text, c, c + t.position * o);
      } else arcText(ctx, t.text, c, c, ring(t.position), size, t.style === 'arc_top', t.color, t.bold);
    }
    ctx.restore();
    ctx.fillStyle = '#d6d9e0'; ctx.beginPath(); ctx.arc(c, c, 7.5 * px, 0, 7); ctx.fill();
    const cells = d.photo ? [{ x: (c - o) / S, y: (c - o) / S, w: 2 * o / S, h: 2 * o / S, target: { kind: 'disc' }, crop_w: 1, crop_h: 0.66, cx: 0.5, cy: 0.5, ppi: 300 }] : [];
    return { pages: 1, page: 0, w_mm: 120, h_mm: 120, image: cv.toDataURL('image/jpeg', 0.9), cells };
  }

  function thumb(path, adjust) {
    const cv = canvas(240, 180), ctx = cv.getContext('2d');
    if (adjust) ctx.filter = edits(adjust);
    paintPhoto(ctx, path, 0, 0, 240, 180);
    return cv.toDataURL('image/jpeg', 0.85);
  }

  /** Very roughly what the editor's most important settings do, in browsers that have canvas filters. */
  const edits = a => `brightness(${2 ** (a.exposure * 0.45)}) contrast(${1 + a.contrast / 200}) saturate(${1 + (a.saturation + a.vibrance / 2) / 100}) ${a.sepia ? 'sepia(1)' : a.grayscale ? 'grayscale(1)' : ''}`;

  function editShow({ photo, view }) {
    const [x, y, w, h] = view.part, [pw, ph] = view.size, cv = canvas(pw, ph), ctx = cv.getContext('2d', { willReadFrequently: true });
    if (view.show !== 'before') ctx.filter = edits(photo.adjust);
    paintPhoto(ctx, photo.path, -x / w * pw, -y / h * ph, pw / w, ph / h);
    const small = canvas(120, 90), g = small.getContext('2d');
    g.drawImage(cv, 0, 0, 120, 90);
    const px = g.getImageData(0, 0, 120, 90).data, bins = [0, 1, 2].map(() => Array(256).fill(0));
    for (let i = 0; i < px.length; i += 4) bins.forEach((b, k) => { b[px[i + k]]++; });
    return { image: cv.toDataURL('image/jpeg', 0.9), histogram: { red: bins[0], green: bins[1], blue: bins[2], white: 0, black: 0 }, sharp: true };
  }

  const demoPhotos = ['IMG_2041.HEIC', 'IMG_2044.HEIC', 'beach-sunset.jpg', 'family-2026.jpg', 'IMG_2107.JPG', 'mountains.jpg', 'birthday-cake.png']
    .map(n => `/Users/me/Pictures/Goa/${n}`);
  const demo = new URLSearchParams(location.search).has('demo');
  const mode = new URLSearchParams(location.search).get('mode') || 'photos';

  let sent = 0; // when the last make-believe print began
  const handlers = {
    load_prefs: () => demo ? {
      doc: {
        mode, paper: '4x6', layout: new URLSearchParams(location.search).get('layout') || '4up',
        photos: demoPhotos.map((path, i) => ({ path, copies: i === 1 ? 2 : i === 6 ? 0 : 1, adjust: { grayscale: i === 4 } })),
        disc: { photo: { path: demoPhotos[2] }, background: '#ffffff', texts: [
          { text: 'GOA · SUMMER 2026', style: 'arc_top', font: 'sans', bold: true, size_pt: 15, color: '#ffffff', position: 0.62 },
          { text: 'Family holiday photos', style: 'arc_bottom', font: 'sans', bold: false, size_pt: 10, color: '#ffffff', position: 0.58 },
        ] },
      },
      printer: 'EPSON_L8050_Series', userOpts: { EPSON_L8050_Series: { EPIJ_Qual: '306' } }, copies: 1,
    } : null,
    papers: () => PAPERS,
    list_printers: () => [{ name: 'EPSON_L8050_Series', description: 'EPSON L8050 Series', is_default: true, state: 'idle' }],
    printer_details: () => DETAILS,
    printer_on: () => true,
    plan_options: ({ doc, options, colors }) => {
      const disc = doc.mode === 'disc';
      const o = Object.assign({ PageSize: disc ? 'EPCD' : 'EPKG', EPIJ_PSrc: disc ? '25' : doc.layout === 'borderless' ? '3' : '2' }, options, disc ? { EPIJ_Medi: '26', EPIJ_FdSo: '2' } : {});
      // Like the real planner: a quality this paper doesn't have becomes its best one.
      const available = DETAILS.qualities[o.EPIJ_Medi ?? '0'];
      if (!available.includes(o.EPIJ_Qual ?? '303')) o.EPIJ_Qual = available.at(-1);
      const profile = !disc && (o.EPIJ_Medi ?? '0') !== '0' ? '/mock/Photo Glossy.icc' : null;
      return { options: o, page_size: 'EPKG', borderless: doc.layout === 'borderless', colors: profile ? colors : 'printer', profile, warnings: [] };
    },
    load_photos: ({ paths }) => paths.map(path => {
      DIMS[path] = DIMS[path] || [4032, 3024];
      return { path, name: path.split('/').pop(), width: 4032, height: 3024, thumb: thumb(path), error: null };
    }),
    pick_photos: () => demoPhotos.slice(0, 3),
    find_photo: () => demoPhotos[0],
    resolutions: ({ doc }) => printsOf(doc).map(p => [p.photo, p.photo === 3 ? 118 : 400]),
    arrange,
    render_preview: preview,
    edit_show: editShow,
    edit_auto: ({ photo }) => ({ ...photo.adjust, exposure: 0.3, contrast: 8, shadows: 20, vibrance: 12 }),
    edit_neutral: () => [-12, 4],
    edit_cover: () => [0.12, 0.03],
    edited_thumb: ({ photo }) => thumb(photo.path, photo.adjust),
    print_doc: () => { sent = Date.now(); return { job_id: 'EPSON_L8050_Series-42', warnings: [] }; },
    job_state: ({ job_id }) => ({ id: job_id, state: !sent ? 'cancelled' : Date.now() - sent < 8000 ? 'printing' : 'done', problem: null }),
    open_jobs: () => [],
    cancel_job: () => { sent = 0; },
    diagnostics: () => '(diagnostics are only available in the app)',
  };

  if (new URLSearchParams(location.search).has('scroll')) {
    setTimeout(() => {
      document.querySelector('details.advanced')?.setAttribute('open', '');
      const el = document.getElementById('inspector');
      el.scrollTop = el.scrollHeight;
    }, 1500);
  }

  window.__TAURI__ = {
    core: {
      invoke: (cmd, args) => new Promise((resolve, reject) => setTimeout(() => {
        try { resolve(handlers[cmd] ? handlers[cmd](args || {}) : null); } catch (e) { reject(e); }
      }, 5)),
    },
  };
})();
