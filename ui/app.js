'use strict';
const $ = id => document.getElementById(id);
const GB = 1024 ** 3, MB = 1024 ** 2;
const nf = (n, d = 0) => n.toLocaleString('es-PE', {minimumFractionDigits: d, maximumFractionDigits: d});
const size = n => Math.abs(n) >= GB ? nf(n / GB, 1) + ' GB' : Math.abs(n) >= MB ? nf(n / MB) + ' MB' : n ? nf(Math.ceil(n / 1024)) + ' KB' : '0 MB';
const plural = (n, one, many) => nf(n) + ' ' + (n === 1 ? one : many);
// Datos del sistema: llegan con cada estado
let OS = {name: 'Windows', sep: '\\', fast: false, tools: []};
const isWin = () => OS.sep === '\\';
const has = id => OS.tools.includes(id);
const base = p => p.split(OS.sep).filter(Boolean).pop() || p;
const short = root => isWin() ? root.slice(0, 2) : root;
const within = (p, root) => p === root || p.startsWith(root.endsWith(OS.sep) ? root : root + OS.sep);
const rootOf = p => [...new Set([...state.drives.map(d => d.root), ...Object.keys(info.scans)])].filter(r => within(p, r)).sort((a, b) => b.length - a.length)[0] || '';
const driveName = d => isWin() ? `${short(d.root)} ${d.label}`.trim() : d.label;
const day = t => new Date(t * 1000).toLocaleDateString('es-PE', {day: 'numeric', month: 'short', year: 'numeric'});
function ago(t) {
  const m = Math.round((Date.now() / 1000 - t) / 60);
  if (m < 1) return 'hace un momento';
  if (m < 60) return `hace ${m} min`;
  if (m < 1440) return `hace ${Math.round(m / 60)} h`;
  return m < 43200 ? 'hace ' + plural(Math.round(m / 1440), 'día', 'días') : 'el ' + day(t);
}
const KINDS = {tuyo: 'Archivos tuyos', apps: 'Datos de programas', programas: 'Programas', cache: 'Caché y temporales', sistema: 'Sistema', mixto: 'Mixto'};

function h(tag, props, ...kids) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(props || {})) {
    if (v == null || v === false) continue;
    if (k.startsWith('on')) e[k] = v;
    else if (k === 'style') Object.assign(e.style, v);
    else e.setAttribute(k, v === true ? '' : v);
  }
  e.append(...kids.flat(9).filter(x => x != null && x !== false));
  return e;
}
// replaceChildren escribe «null» y «[object…]»: aquí se aplanan las listas y se quitan los vacíos
const fill = (e, ...kids) => e.replaceChildren(...kids.flat(9).filter(x => x != null && x !== false));
function icon(name) {
  const s = document.createElementNS('http://www.w3.org/2000/svg', 'svg'), u = document.createElementNS('http://www.w3.org/2000/svg', 'use');
  s.setAttribute('aria-hidden', 'true'); u.setAttribute('href', '#i-' + name); s.append(u); return s;
}
const btn = (label, onclick, cls = '', props = {}) => h('button', {type: 'button', class: 'btn ' + cls, onclick, ...props}, label);
const bar = (parts, cls = '') => h('div', {class: 'bar ' + cls, 'aria-hidden': 'true'}, parts.map(([k, pct]) => h('i', {class: 'k-' + k, style: {width: Math.max(0, pct) + '%'}})));
const tag = k => h('span', {class: 'tag'}, h('i', {class: 'dot k-' + k}), KINDS[k]);
const head = (title, text, ...actions) => h('div', {class: 'head'}, h('div', {}, h('h1', {}, title), text && h('p', {}, text)), h('div', {class: 'actions'}, actions));
const panel = (title, body, extra) => h('section', {class: 'panel'}, title && h('header', {}, h('h2', {}, title), extra), body);
const empty = (text, action) => h('div', {class: 'empty'}, h('p', {}, text), action);
const skeleton = (n = 5) => h('div', {class: 'panel', 'aria-busy': 'true'}, Array.from({length: n}, (_, i) => h('div', {class: 'item'}, h('div', {class: 'skel', style: {width: 75 - i * 9 + '%'}}))));

function toast(text) {
  $('toast').textContent = text; $('toast').classList.add('on');
  clearTimeout(toast.t); toast.t = setTimeout(() => $('toast').classList.remove('on'), 5000);
}
async function api(name, body = {}) {
  try { return await window.__TAURI__.core.invoke('api', {name, body}); }
  catch (e) { throw new Error(typeof e === 'string' ? e : 'La aplicación no respondió.'); }
}
const attempt = fn => async (...a) => { try { return await fn(...a); } catch (e) { toast(e.message); } };
const reveal = path => attempt(async () => { await api('open', {path}); });
const tool = id => attempt(() => api('tool', {id}));

// ---------- Estado compartido ----------
let state = {drives: [], scan: {}, job: {}}, info = {scans: {}}, cats = null, catsJob = null, lastClean = null;
const checked = new Set();
const catTotal = () => cats ? cats.reduce((a, c) => a + (c.blocked ? 0 : c.size), 0) : 0;
function loadCats(force) {
  if (force || !catsJob) catsJob = api('categories').then(c => { cats = c; drawSide(); return c; }).catch(e => { catsJob = null; throw e; });
  return catsJob;
}
const scan = attempt(async (...roots) => { await api('scan', {drives: roots}); await poll(); });
const scanAll = () => scan(...state.drives.map(d => d.root));
const scanFast = attempt(async () => { await api('scan', {drives: state.drives.map(d => d.root), fast: true}); await poll(); });
const working = () => state.scan.running || state.job.running;
// Analizar solo lee: mientras tanto se puede borrar y mover
const busy = () => !!state.job.running;
function note(text) {
  $('note').replaceChildren(h('span', {class: 'path'}, text), btn('Cerrar aviso', () => { $('note').hidden = true; }));
  $('note').hidden = false;
}

let updateShown = '';
function drawUpdate() {
  if (!state.update || updateShown === state.update) return;
  updateShown = state.update;
  $('note').replaceChildren(h('span', {class: 'grow'}, `La versión ${state.update} está lista.`), btn('Actualizar ahora', attempt(() => api('install_update')), 'primary'), btn('Más tarde', () => { $('note').hidden = true; }));
  $('note').hidden = false;
}

const NAV = [['resumen', 'Resumen'], ['borrar', 'Qué borrar'], ['limpieza', 'Limpieza'], ['explorador', 'Explorador'], ['archivos', 'Archivos grandes'], ['duplicados', 'Duplicados'], ['programas', 'Programas'], ['historial', 'Historial'], ['ajustes', 'Ajustes']];
const NAV_COLOR = {resumen: 'programas', borrar: 'rosa', limpieza: 'acc', explorador: 'cache', archivos: 'cielo', duplicados: 'apps', programas: 'rosa', historial: 'tuyo', ajustes: 'sistema'};
const health = d => { const p = 100 * d.used / d.total; return p > 90 ? 'bad' : p > 75 ? 'mid' : 'good'; };
function drawSide() {
  const cur = route().name;
  $('nav').replaceChildren(...NAV.map(([id, label]) => h('a', {class: 'nav-item c-' + NAV_COLOR[id], href: '#' + id, 'aria-current': id === cur ? 'page' : null}, icon(id === 'borrar' ? 'papelera' : id), label,
    id === 'limpieza' && catTotal() ? h('span', {class: 'n'}, size(catTotal())) : null)));
  $('side-drives').replaceChildren(...state.drives.map(d => {
    const pct = 100 * d.used / d.total, low = pct > 90;
    return h('a', {class: 'mini', href: '#explorador?ruta=' + encodeURIComponent(d.root)},
      h('div', {}, h('span', {}, driveName(d)), h('span', {class: low ? 'low' : ''}, size(d.free) + ' libres')), bar([[health(d), pct]]));
  }));
}
function drawScan() {
  const s = state.scan, j = state.job;
  $('scanbar').hidden = !working();
  if (j.running) {
    const pct = j.total ? Math.min(100, 100 * j.done / j.total) : 0;
    $('scanbar').replaceChildren(h('div', {class: 'cur'}, h('b', {}, `${j.title} ${nf(pct)} %`), h('span', {class: 'mut'}, '  ' + j.current)),
      btn('Cancelar', attempt(() => api('cancel')), '', {disabled: j.fixed}), bar([['plain', pct]]));
    return;
  }
  if (!s.running) return;
  const pct = Math.min(99, 100 * s.bytes / (s.used || 1));
  $('scanbar').replaceChildren(
    h('div', {class: 'cur'}, h('b', {}, `Analizando ${short(s.drive)} ${nf(pct)} %`), h('span', {class: 'mut'}, `  ${nf(s.files)} archivos` + (s.queue.length > 1 ? `, faltan ${s.queue.length - 1} discos` : '') + `  ${s.current}`)),
    btn('Cancelar', attempt(() => api('cancel'))), bar([['plain', pct]]));
}
let timer, scanKey = '', jobKey = false;
async function poll() {
  clearTimeout(timer);
  try {
    state = await api('state');
    OS = state.os; KINDS.sistema = OS.name;
    drawSide(); drawScan(); drawUpdate();
    const key = state.scan.running + state.scan.queue.join();
    if (scanKey && key !== scanKey) {
      info = await api('report');
      if (!state.scan.running) toast(state.scan.error || 'Análisis terminado.');
      if (!['limpieza', 'borrar'].includes(route().name)) render(true);
    }
    scanKey = key;
    if (jobKey && !state.job.running) {
      note(state.job.error || state.job.result);
      info = await api('report'); render(true);
    }
    jobKey = state.job.running;
  } catch (e) { toast(e.message); }
  timer = setTimeout(poll, working() ? 1000 : 20000);
}

// Panel para pantallas sin datos: invita a analizar o avisa que ya está en marcha
const needScan = (text, label, fn) => state.scan.running
  ? empty(`Analizando ${short(state.scan.drive)}. El resultado aparecerá aquí al terminar; puedes seguir usando la PC.`)
  : empty(text, btn(label, fn, 'primary'));

// ---------- Resumen ----------
const TYPE_ORDER = o => Object.entries(o).filter(t => t[1]).sort((a, b) => b[1] - a[1]);
const TYPE_COLOR = {Sistema: 'sistema', Programas: 'programas', Videos: 'rosa', 'Imágenes': 'cielo', Audio: 'apps', Documentos: 'mid', Comprimidos: 'cache',
  'Modelos de IA': 'apps', 'Datos de juegos': 'rosa', 'Bases de datos': 'cielo', 'Código y proyectos': 'tuyo', 'Cachés': 'cache', 'Datos de programas': 'apps', 'Discos virtuales': 'mid'};
const KIND_ICON = {tuyo: 'persona', apps: 'datos', programas: 'programas', cache: 'limpieza', sistema: 'ventanas'};
const chip = (name, color) => h('span', {class: 'chip c-' + color}, icon(name));
let picked = '';
const explore = p => '#explorador?ruta=' + encodeURIComponent(p);

function donut(parts, label, sub) {
  const NS = 'http://www.w3.org/2000/svg', svg = document.createElementNS(NS, 'svg'), R = 42, L = 2 * Math.PI * R;
  svg.setAttribute('viewBox', '0 0 100 100'); svg.setAttribute('aria-hidden', 'true');
  let at = 0;
  for (const [k, share] of parts) {
    const c = document.createElementNS(NS, 'circle'), len = share * L;
    for (const [n, v] of Object.entries({cx: 50, cy: 50, r: R, class: 's-' + k, 'stroke-dasharray': `${Math.max(0, len - (len > 2 ? .9 : 0))} ${L}`, 'stroke-dashoffset': -at})) c.setAttribute(n, v);
    svg.append(c); at += len;
  }
  return h('div', {class: 'donut'}, svg, h('div', {class: 'mid'}, h('b', {}, label), h('span', {class: 'mut'}, sub)));
}
function driveTile(d) {
  const s = info.scans[d.root];
  return h('button', {type: 'button', class: 'tile h-' + health(d), 'aria-pressed': String(d.root === picked), onclick: () => { picked = d.root; render(true); }},
    h('div', {class: 'top'}, h('span', {class: 'letter'}, isWin() ? d.root[0] : icon('disco')), h('div', {}, h('div', {class: 'strong'}, d.label || 'Disco ' + short(d.root)), h('div', {class: 'small mut'}, s ? ago(s.time).replace(/^h/, 'H') : 'Sin analizar'))),
    h('div', {class: 'free'}, size(d.free), h('span', {}, ' libres')), bar([[health(d), 100 * d.used / d.total]]),
    h('div', {class: 'small mut'}, `${nf(100 * d.used / d.total)} % de ${size(d.total)}`));
}
function driveDetail(d) {
  const s = info.scans[d.root], free = d.free / d.total;
  const actions = h('div', {class: 'actions'}, s ? h('a', {class: 'btn', href: explore(d.root)}, 'Explorar carpetas') : null, s ? btn('Actualizar', () => scan(d.root), '', {disabled: working()}) : null);
  const title = `Qué ocupa ${driveName(d)}`;
  if (!s) return panel(title, h('div', {class: 'detail'}, donut([['plain', 1 - free], ['libre', free]], size(d.free), 'libres'),
    h('div', {}, needScan(`Analiza ${driveName(d)} para ver qué parte es tuya, de programas, de caché o de ${OS.name}. Solo lee, no cambia nada.`, 'Analizar ' + driveName(d), () => scan(d.root)))), actions);
  const kinds = Object.keys(KIND_ICON).filter(k => s.kinds[k]).sort((a, b) => s.kinds[b] - s.kinds[a]);
  const sum = kinds.reduce((a, k) => a + s.kinds[k], 0) || 1, top = s.kinds[kinds[0]] || 1;
  return panel(title, h('div', {class: 'detail'}, donut([...kinds.map(k => [k, (1 - free) * s.kinds[k] / sum]), ['libre', free]], size(d.free), 'libres de ' + size(d.total)),
    h('div', {}, kinds.map(k => h('div', {class: 'part'}, chip(KIND_ICON[k], k), h('div', {}, h('div', {class: 'strong'}, KINDS[k]), bar([[k, 100 * s.kinds[k] / top]])),
      h('div', {class: 'num strong'}, size(s.kinds[k])), h('div', {class: 'num mut'}, nf(100 * s.kinds[k] / sum) + ' %'))))), actions);
}
const GROUP_ICON = {cache: ['limpieza', 'cache'], build: ['datos', 'apps'], vieja: ['historial', 'acc'], descargas: ['archivo', 'cielo'], antiguos: ['archivos', 'tuyo']};
const toolRow = t => h('div', {class: 'item'}, chip('ventanas', 'sistema'), h('div', {class: 'grow'}, h('div', {class: 'strong'}, t.title), h('div', {class: 'small mut'}, t.detail)), h('div', {class: 'num strong'}, size(t.size)), btn('Abrir', tool(t.tool), '', {'aria-label': 'Abrir ' + t.title}));
const trashRow = (d, [bytes, items]) => bytes > MB ? h('div', {class: 'item'}, chip('papelera', 'rosa'), h('div', {class: 'grow'}, h('div', {class: 'strong'}, 'Papelera de ' + driveName(d)), h('div', {class: 'small mut'}, plural(items, 'elemento', 'elementos') + '. Ocupa espacio hasta que la vacíes.')),
  h('div', {class: 'num strong'}, size(bytes)), has('recycle') ? btn('Ver', tool('recycle'), 'link', {'aria-label': 'Ver papelera'}) : null, btn('Vaciar', () => emptyDialog(d, bytes, items), '', {disabled: busy()})) : null;
const toDelete = root => '#borrar?disco=' + encodeURIComponent(root);
function tipSummary(d, t) {
  const rows = [trashRow(d, t.trash), ...t.groups.map(g => h('div', {class: 'item'}, chip(...GROUP_ICON[g.id]), h('div', {class: 'grow'}, h('div', {class: 'strong'}, g.name), h('div', {class: 'small mut'}, g.why)), h('div', {class: 'num strong'}, size(g.size)), h('a', {class: 'btn', href: toDelete(d.root), 'aria-label': 'Elegir en ' + g.name}, 'Elegir'))), ...t.tools.map(toolRow)].filter(Boolean);
  return rows.length ? rows : empty('No encontré nada claro para borrar en este disco.');
}
const offer = () => catTotal() > 100 * MB ? h('div', {class: 'offer'}, icon('limpieza'), h('div', {class: 'grow'}, h('b', {}, `Puedes liberar ${size(catTotal())} ahora`), h('div', {}, 'Cachés y temporales que tus programas crean otra vez cuando los necesitan.')),
  h('a', {class: 'btn', href: '#limpieza'}, 'Revisar y limpiar')) : null;
async function resumen(root) {
  const scans = Object.keys(info.scans);
  if (!state.drives.some(d => d.root === picked)) picked = (state.drives.find(d => info.scans[d.root]) || state.drives[0])?.root || '';
  const cur = state.drives.find(d => d.root === picked), s = info.scans[picked], name = cur ? driveName(cur) : '';
  const top = h('div', {}, offer() || '');
  if (!cats) loadCats().then(() => top.isConnected && top.replaceChildren(offer() || '')).catch(() => {});
  const side = h('div', {class: 'stack'});
  if (s) {
    const types = TYPE_ORDER(s.types).slice(0, 9), max = types[0]?.[1] || 1, g = s.growth;
    side.append(panel('Tipos de archivo en ' + name, h('div', {class: 'meters'}, types.map(([t, n]) => h('div', {class: 'meter'}, h('span', {}, t === 'Sistema' ? OS.name : t), bar([[TYPE_COLOR[t] || 'mixto', 100 * n / max]]), h('span', {class: 'num'}, size(n)))))));
    side.append(panel('Qué cambió en ' + name, !g ? empty('Actualiza el análisis otro día y aquí verás qué carpetas crecieron.')
      : !g.items.length ? empty(`Sin cambios de más de 200 MB desde ${ago(g.since)}.`)
      : h('div', {}, g.items.map(i => h('div', {class: 'item'}, h('div', {class: 'grow'}, h('a', {href: explore(i.path)}, base(i.path)), h('div', {class: 'small mut path'}, i.path)), h('div', {class: 'num ' + (i.delta > 0 ? 'up' : 'down')}, (i.delta > 0 ? '+' : '') + size(i.delta))))),
      g && h('span', {class: 'small mut'}, 'desde ' + ago(g.since))));
  }
  const tips = h('div', {}, h('div', {class: 'item'}, h('div', {class: 'skel', style: {width: '60%'}})));
  const recs = cur && s ? panel('Qué puedes borrar en ' + name, tips, h('a', {class: 'btn primary', href: toDelete(picked)}, 'Elegir y borrar')) : '';
  if (recs) api('suggest', {root: picked}).then(t => fill(tips, tipSummary(cur, t))).catch(e => tips.replaceChildren(empty(e.message)));
  fill(root, 
    head('Resumen', 'Elige un disco para ver qué lo ocupa.' + (OS.fast ? ' El análisis rápido tarda mucho menos y pide permiso de administrador.' : ''), btn(scans.length ? 'Actualizar todos' : 'Analizar todos', scanAll, scans.length || OS.fast ? '' : 'primary', {disabled: working()}), OS.fast ? btn('Análisis rápido', scanFast, scans.length ? '' : 'primary', {disabled: working()}) : null),
    h('div', {class: 'tiles', role: 'group', 'aria-label': 'Discos'}, state.drives.map(driveTile)), top,
    h('div', {style: {margin: '14px 0'}}, recs), cur ? driveDetail(cur) : '', h('div', {class: 'cols even'}, [...side.children]));
}

// ---------- Qué borrar ----------
const tipSel = new Set();
async function borrar(root, q) {
  const d = state.drives.find(x => x.root === q.get('disco')) || state.drives.find(x => x.root === picked) || state.drives[0];
  if (!d) return;
  if (picked !== d.root) tipSel.clear();
  picked = d.root;
  const pick = select('Disco', d.root, state.drives.map(x => [x.root, `${driveName(x)}, ${size(x.free)} libres`]), v => { location.hash = toDelete(v); });
  const title = head('Qué borrar', 'Sugerencias para este disco, de lo más pesado a lo más ligero. Nada se borra hasta que confirmes.', pick, btn(info.scans[d.root] ? 'Actualizar' : 'Analizar', () => scan(d.root), '', {disabled: working()}));
  if (!info.scans[d.root]) return fill(root, title, h('div', {class: 'panel'}, needScan(`Analiza ${driveName(d)} para saber qué se puede borrar ahí. Solo lee, no cambia nada.`, 'Analizar ' + driveName(d), () => scan(d.root))));
  fill(root, title, skeleton());
  const t = await api('suggest', {root: d.root}); if (!root.isConnected) return;
  const all = new Map(t.groups.flatMap(g => g.items.map(i => [i.path, i])));
  for (const p of [...tipSel]) if (!all.has(p)) tipSel.delete(p);
  const foot = h('div', {class: 'sticky'});
  const sync = () => {
    const sel = [...tipSel].map(p => all.get(p)), total = sel.reduce((a, i) => a + i.size, 0);
    fill(foot, h('div', {class: 'grow'}, sel.length ? [h('b', {}, `${plural(sel.length, 'elemento marcado', 'elementos marcados')}, ${size(total)}`), h('div', {class: 'small mut'}, `${driveName(d)} tiene ${size(d.free)} libres`)] : h('span', {class: 'mut'}, 'Marca lo que quieras borrar.')),
      sel.length ? btn('Desmarcar todo', () => { tipSel.clear(); render(true); }) : '', btn('Borrar', () => tipDialog(sel, total), 'primary', {disabled: !sel.length || busy()}));
  };
  const group = g => {
    const boxes = [], master = h('input', {type: 'checkbox', 'aria-label': 'Marcar todo en ' + g.name});
    const look = () => { const n = boxes.filter(b => b.checked).length; master.checked = n === boxes.length; master.indeterminate = n > 0 && !master.checked; };
    const rows = g.items.map(i => {
      const box = h('input', {type: 'checkbox', checked: tipSel.has(i.path), onchange: e => { e.target.checked ? tipSel.add(i.path) : tipSel.delete(i.path); look(); sync(); }});
      boxes.push(box);
      return h('div', {class: 'item'}, h('label', {class: 'pick grow'}, box, h('span', {}, h('span', {class: 'strong path'}, base(i.path)), h('span', {class: 'small mut path'}, i.path + (i.mtime ? '. Modificado el ' + day(i.mtime) : '')))),
        h('div', {class: 'num strong'}, size(i.size)), i.dir ? h('a', {class: 'btn link', href: explore(i.path), 'aria-label': 'Ver dentro de ' + base(i.path)}, 'Ver dentro') : btn('Abrir ubicación', reveal(i.path), 'link'));
    });
    master.onchange = () => { boxes.forEach((b, n) => { b.checked = master.checked; master.checked ? tipSel.add(g.items[n].path) : tipSel.delete(g.items[n].path); }); sync(); };
    look();
    return h('section', {class: 'panel group'}, h('header', {}, h('label', {class: 'pick grow'}, master, h('span', {}, h('span', {class: 'strong'}, g.name), h('span', {class: 'small mut'}, g.why))), h('span', {class: 'num strong'}, size(g.size))), rows);
  };
  const extra = [trashRow(d, t.trash), rootOf(cats?.find(c => c.paths[0])?.paths[0] || '') === d.root && catTotal() > MB ? h('div', {class: 'item'}, chip('limpieza', 'cache'), h('div', {class: 'grow'}, h('div', {class: 'strong'}, 'Cachés y temporales conocidos'), h('div', {class: 'small mut'}, 'Navegadores, shaders, pip, npm y archivos temporales.')), h('div', {class: 'num strong'}, size(catTotal())), h('a', {class: 'btn', href: '#limpieza'}, 'Ir a Limpieza')) : null, ...t.tools.map(toolRow)].filter(Boolean);
  fill(root, title, h('div', {class: 'stack'}, extra.length ? panel(null, h('div', {}, extra)) : null, t.groups.map(group)),
    !t.groups.length && !extra.length ? h('div', {class: 'panel'}, empty('No encontré nada claro para borrar. En Explorador puedes entrar a cualquier carpeta tuya y quitarla.', h('a', {class: 'btn', href: explore(d.root)}, 'Abrir Explorador'))) : '',
    h('p', {class: 'small mut', style: {marginTop: '16px'}}, 'También puedes ', h('a', {href: '#duplicados'}, 'buscar duplicados'), ' o ', h('a', {href: explore(d.root)}, 'explorar las carpetas'), '.'), t.groups.length ? foot : '');
  sync();
}
function tipDialog(sel, total) {
  const d = $('dialog'), error = h('p', {class: 'low small', role: 'alert'}), no = btn('Cancelar', () => d.close(), '', {autofocus: true});
  const now = sel.filter(i => i.forever), bin = sel.filter(i => !i.forever), sum = l => l.reduce((a, i) => a + i.size, 0);
  let forever = now.length > 0;
  const yes = btn('', async () => {
    yes.disabled = no.disabled = true;
    try { await api('remove', {paths: sel.map(i => i.path), forever}); tipSel.clear(); d.close(); jobKey = true; await poll(); render(true); }
    catch (e) { no.disabled = false; error.textContent = e.message; }
  }, 'danger');
  const label = () => { yes.textContent = forever && !bin.length ? 'Borrar para siempre' : forever ? 'Borrar' : 'Enviar a la papelera'; }; label();
  const choice = (value, name, text) => h('label', {class: 'choice'}, h('input', {type: 'radio', name: 'how', checked: value === forever, onchange: () => { forever = value; label(); }}), h('div', {class: 'grow'}, h('div', {class: 'strong'}, name), h('div', {class: 'small mut'}, text)));
  d.setAttribute('aria-label', 'Confirmar borrado');
  fill(d, h('h2', {}, `¿Borrar ${size(total)}?`), h('p', {class: 'mut'}, 'Cierra antes los programas que usen estas carpetas.'),
    h('div', {class: 'files', tabindex: 0}, sel.map(i => h('div', {}, h('span', {class: 'path'}, i.path), h('span', {class: 'num'}, size(i.size))))),
    now.length ? [choice(true, `Borrar para siempre las cachés y compilaciones (${size(sum(now))})`, 'Libera el espacio ahora y no se puede deshacer. Sus programas las crean o descargan otra vez.'), choice(false, 'Enviar todo a la papelera', 'Lo puedes recuperar. El espacio se libera al vaciarla.')] : null,
    bin.length ? h('p', {class: 'small mut', style: {marginTop: '10px'}}, (now.length ? `Lo demás (${size(sum(bin))})` : 'Esto') + ' va a la papelera. El espacio se libera al vaciarla. Lo que no quepa se queda donde está.') : null,
    error, h('div', {class: 'actions'}, no, yes));
  d.showModal();
}
function emptyDialog(drive, bytes, items) {
  const d = $('dialog'), error = h('p', {class: 'low small', role: 'alert'}), no = btn('Cancelar', () => d.close(), '', {autofocus: true});
  const yes = btn('Vaciar', async () => {
    yes.disabled = no.disabled = true; yes.textContent = 'Vaciando…'; d.oncancel = e => e.preventDefault();
    try { const r = await api('empty_trash', {root: drive.root}); d.close(); note(`Liberaste ${size(r.freed)}.`); await poll(); render(true); }
    catch (e) { no.disabled = false; error.textContent = e.message; }
    d.oncancel = null;
  }, 'danger');
  d.setAttribute('aria-label', 'Vaciar papelera');
  fill(d, h('h2', {}, `¿Vaciar la papelera de ${driveName(drive)}?`), h('p', {class: 'mut'}, `Se borran para siempre ${plural(items, 'elemento', 'elementos')} (${size(bytes)}). No se puede deshacer.`), error, h('div', {class: 'actions'}, no, yes));
  d.showModal();
}

// ---------- Limpieza ----------
async function limpieza(root) {
  const title = extra => head('Limpieza', 'Lo que se puede borrar sin perder información tuya. Nada se borra hasta que confirmes.', extra);
  if (!cats) { fill(root, title(), skeleton(7)); await loadCats(); if (!root.isConnected) return; }
  const list = [...cats].sort((a, b) => b.size - a.size);
  const usable = list.filter(c => c.count && !c.blocked);
  for (const id of [...checked]) if (!usable.some(c => c.id === id)) checked.delete(id);
  const foot = h('div', {class: 'sticky'}), all = h('input', {type: 'checkbox', 'aria-label': 'Marcar todo'});
  const sync = () => {
    const sel = usable.filter(c => checked.has(c.id)), total = sel.reduce((a, c) => a + c.size, 0);
    const where = rootOf(list.find(c => c.paths[0])?.paths[0] || ''), d = state.drives.find(x => x.root === where);
    all.checked = sel.length > 0 && sel.length === usable.length; all.indeterminate = sel.length > 0 && !all.checked;
    fill(foot, h('div', {class: 'grow'}, sel.length ? [h('b', {}, size(total) + ' seleccionados'), d && h('div', {class: 'small mut'}, `${driveName(d)} pasaría de ${size(d.free)} a unos ${size(d.free + total)} libres`)] : h('span', {class: 'mut'}, 'Marca lo que quieras limpiar.')),
      btn('Limpiar', () => confirmClean(sel, total), 'primary', {disabled: !sel.length}));
  };
  all.disabled = !usable.length;
  all.onchange = () => { usable.forEach(c => all.checked ? checked.add(c.id) : checked.delete(c.id)); body.querySelectorAll('input:enabled').forEach(i => { i.checked = all.checked; }); sync(); };
  const body = h('tbody', {}, list.map(c => {
    const off = c.blocked || !c.count, sub = h('tr', {class: 'sub', hidden: true}, h('td', {colspan: 5}));
    const more = btn('Ver archivos', attempt(async () => {
      sub.hidden = !sub.hidden; more.setAttribute('aria-expanded', !sub.hidden); more.textContent = sub.hidden ? 'Ver archivos' : 'Ocultar';
      if (sub.hidden) return;
      const td = sub.firstChild; tfill(d, h('span', {class: 'mut'}, 'Buscando los archivos más pesados…'));
      const files = await api('preview', {id: c.id});
      tfill(d, h('div', {class: 'small mut'}, c.count > files.length ? `Los ${files.length} más pesados de ${nf(c.count)}. Carpetas: ` : 'Carpetas: ', c.paths.join('; ')),
        h('div', {class: 'files', tabindex: 0}, files.map(f => h('div', {}, h('span', {class: 'path'}, f.path), h('span', {class: 'num'}, size(f.size))))));
    }), 'link', {disabled: !c.count, 'aria-expanded': 'false'});
    return [h('tr', {}, h('td', {}, h('input', {type: 'checkbox', id: 'c-' + c.id, disabled: off, checked: checked.has(c.id), onchange: e => { e.target.checked ? checked.add(c.id) : checked.delete(c.id); sync(); }})),
      h('td', {}, h('label', {for: 'c-' + c.id, class: 'strong'}, c.name), h('div', {class: 'small mut'}, c.why), c.blocked && c.count ? h('div', {class: 'small low'}, 'Cierra el programa y pulsa Recalcular para poder limpiarla.') : null),
      h('td', {class: 'small mut opt'}, c.effect), h('td', {class: 'num strong'}, c.count ? size(c.size) : 'Vacía'), h('td', {class: 'num'}, more)), sub];
  }));
  const again = btn('Recalcular', attempt(async () => { again.disabled = true; again.textContent = 'Calculando…'; lastClean = null; try { await loadCats(true); } finally { render(true); } }));
  fill(root, title(again),
    lastClean ? h('div', {class: 'notice ok', role: 'status'}, lastClean) : '',
    h('div', {class: 'panel'}, h('table', {}, h('thead', {}, h('tr', {}, h('th', {}, all), h('th', {}, 'Categoría'), h('th', {class: 'opt'}, 'Qué pasa después'), h('th', {class: 'num'}, 'Ocupa'), h('th', {}, h('span', {})))), body)), foot,
    has('dism') ? h('div', {style: {marginTop: '28px'}}, panel('Limpieza de Windows', h('div', {}, [
      ['Liberador de espacio', 'Herramienta de Windows para archivos de actualización, miniaturas e instalaciones anteriores. Tú marcas qué quitar.', 'cleanmgr'],
      ['Componentes antiguos de Windows', 'Quita versiones reemplazadas por actualizaciones, con la herramienta oficial DISM. Puede tardar varios minutos.', 'dism']].map(([t, d, id]) =>
        h('div', {class: 'item'}, h('div', {class: 'grow'}, h('div', {class: 'strong'}, t), h('div', {class: 'small mut'}, d)), btn('Abrir', tool(id), '', {'aria-label': 'Abrir ' + t})))), h('span', {class: 'small mut'}, 'Pide permiso de administrador'))) : '',
    h('div', {style: {marginTop: '20px'}}, panel('Cómo te protege', h('ul', {class: 'rules'},
      ['Esta sección solo borra las categorías de la lista. En Qué borrar eliges tú; lo tuyo va siempre a la papelera.', 'Nunca toca documentos, fotos, partidas, proyectos ni archivos del sistema.', 'Omite los archivos en uso y no sigue accesos a otras carpetas.', 'Con el navegador abierto, su caché queda bloqueada.', 'Cada limpieza queda anotada en Historial.'].map(t => h('li', {}, t))))));
  sync();
}
function confirmClean(sel, total) {
  const d = $('dialog');
  const go = btn('Borrar ' + size(total), async () => {
    go.disabled = no.disabled = true; go.textContent = 'Borrando…'; d.oncancel = e => e.preventDefault();
    try {
      const r = Object.values(await api('clean', {ids: sel.map(c => c.id)})), sum = k => r.reduce((a, x) => a + x[k], 0);
      lastClean = `Liberaste ${size(sum('freed'))}. ${plural(sum('deleted'), 'archivo borrado', 'archivos borrados')}` + (sum('skipped') ? ` y ${nf(sum('skipped'))} omitidos por estar en uso.` : '.');
      checked.clear(); await loadCats(true); await poll(); info = await api('report');
    } catch (e) { toast(e.message); await loadCats(true).catch(() => {}); }
    d.oncancel = null; d.close(); render(true);
  }, 'danger');
  const no = btn('Cancelar', () => d.close(), '', {autofocus: true});
  fill(d, h('h2', {}, `¿Borrar ${size(total)}?`), h('p', {class: 'mut'}, 'El borrado es permanente: no pasa por la papelera. Cierra juegos e instaladores antes de seguir.'),
    h('ul', {}, sel.map(c => h('li', {}, h('span', {}, c.name), h('span', {class: 'num'}, size(c.size))))), h('div', {class: 'actions'}, no, go));
  d.setAttribute('aria-label', 'Confirmar limpieza'); d.showModal();
}

// ---------- Quitar o mover ----------
const rowActions = k => [btn('Abrir ubicación', reveal(k.path), 'link'), k.can ? btn('Quitar', () => removeDialog(k), 'link', {'aria-label': 'Quitar o mover ' + base(k.path), disabled: busy()}) : k.kind === 'programas' && has('apps') ? btn('Desinstalar', tool('apps'), 'link', {'aria-label': 'Desinstalar ' + base(k.path)}) : null];
const refresh = async () => { info = await api('report'); await poll(); render(true); };
async function removeDialog(k) {
  const d = $('dialog'), close = btn('Cancelar', () => d.close(), '', {autofocus: true});
  const title = h('h2', {class: 'path'}, base(k.path)), where = h('p', {class: 'small mut path'}, k.path);
  d.setAttribute('aria-label', 'Quitar o mover');
  fill(d, title, where, h('div', {class: 'facts mut'}, 'Revisando el contenido…'), h('div', {class: 'actions'}, close));
  d.showModal();
  let i;
  try { i = await api('inspect', {path: k.path}); }
  catch (e) { if (d.open) fill(d, title, where, h('p', {class: 'facts'}, 'No se puede quitar desde aquí. ' + e.message), h('div', {class: 'actions'}, close)); return; }
  if (!d.open) return;
  const recent = i.newest && Date.now() / 1000 - i.newest < 30 * 86400;
  const drives = i.targets.filter(t => t.ok);
  const target = h('select', {class: 'field', 'aria-label': 'Disco de destino'}, drives.map(t => h('option', {value: t.root}, `${driveName(t)}, ${size(t.free)} libres`)));
  let mode = i.forever ? 'forever' : !i.trash ? 'trash' : drives.length ? 'move' : '';
  const go = btn('', async () => {
    go.disabled = close.disabled = true; d.oncancel = e => e.preventDefault();
    try {
      if (mode === 'move') { await api('move', {path: k.path, root: target.value}); }
      else if (mode === 'forever') { await api('remove', {paths: [k.path], forever: true}); jobKey = true; }
      else {
        go.textContent = 'Enviando…';
        const r = await api('trash', {path: k.path});
        note(r.kept ? `${base(k.path)} está en la papelera (${size(r.size)}). El espacio se libera al vaciarla.` : `${base(k.path)} ya no está en el disco, pero no se pudo confirmar que quedara en la papelera. Revísala.`);
      }
      d.oncancel = null; d.close(); await refresh();
    } catch (e) { d.oncancel = null; close.disabled = false; error.textContent = e.message; }
  });
  const error = h('p', {class: 'low small', role: 'alert'});
  const label = () => { go.textContent = mode === 'move' ? 'Mover' : mode === 'forever' ? 'Borrar para siempre' : 'Enviar a la papelera'; go.className = 'btn ' + (mode === 'move' ? 'primary' : 'danger'); go.disabled = !mode; };
  const choice = (id, name, text, off, extra) => h('label', {class: 'choice' + (off ? ' off' : '')}, h('input', {type: 'radio', name: 'mode', disabled: off, checked: mode === id, onchange: () => { mode = id; label(); }}),
    h('div', {class: 'grow'}, h('div', {class: 'strong'}, name), h('div', {class: 'small mut'}, text), extra));
  label();
  fill(d, title, where,
    h('div', {class: 'facts'}, h('div', {}, `${i.partial ? 'Más de ' : ''}${plural(i.files, 'archivo', 'archivos')}, ${size(i.size)}`), i.newest ? h('div', {class: recent ? 'low' : 'mut'}, `Último cambio ${ago(i.newest)}` + (recent ? '. Parece que todavía lo usas.' : '')) : null,
      i.git ? h('div', {class: 'low'}, 'Contiene un proyecto de código (Git).') : null),
    i.forever ? choice('forever', 'Borrar para siempre', 'Libera el espacio ahora y no se puede deshacer. Es caché o compilación: su programa la crea o descarga otra vez. Ciérralo antes.') : null,
    choice('trash', 'Enviar a la papelera', i.trash || 'Lo puedes recuperar. El espacio se libera al vaciarla.', !!i.trash),
    choice('move', 'Mover a otro disco', drives.length ? 'Copia, comprueba cada archivo y después quita el original. Los programas que usen la ruta anterior dejarán de encontrarlo.' : 'Ningún otro disco tiene sitio suficiente.', !drives.length, drives.length ? target : null),
    error, h('div', {class: 'actions'}, close, go));
}

// ---------- Explorador ----------
const go = path => { location.hash = 'explorador?ruta=' + encodeURIComponent(path); };
function squarify(items, W, H) {
  const out = [], sum = items.reduce((a, i) => a + i.size, 0) || 1;
  let rest = items.map(i => ({i, a: i.size / sum * W * H})).filter(r => r.a > 0), x = 0, y = 0, w = W, ht = H;
  while (rest.length) {
    const side = Math.min(w, ht); let n = 0, s = 0, best = Infinity;
    while (n < rest.length) {
      const t = s + rest[n].a, worst = Math.max(side * side * rest[0].a / (t * t), t * t / (side * side * rest[n].a));
      if (worst > best) break;
      best = worst; s = t; n++;
    }
    const thick = s / side; let off = 0;
    for (const r of rest.slice(0, n)) {
      const len = r.a / thick;
      out.push(w >= ht ? {i: r.i, x, y: y + off, w: thick, h: len} : {i: r.i, x: x + off, y, w: len, h: thick});
      off += len;
    }
    if (w >= ht) { x += thick; w -= thick; } else { y += thick; ht -= thick; }
    rest = rest.slice(n);
  }
  return out;
}
function treemap(f) {
  const items = f.kids.slice(0, 40), left = f.kids.slice(40).reduce((a, k) => a + k.size, 0) + f.rest;
  if (left) items.push({path: 'Archivos y carpetas pequeños', size: left, kind: 'mixto', other: true});
  items.sort((a, b) => b.size - a.size);
  const map = h('div', {class: 'map', role: 'group', 'aria-label': 'Mapa de tamaños. La tabla de abajo tiene los mismos datos.'});
  const paint = () => map.replaceChildren(...squarify(items, map.clientWidth, map.clientHeight).map(r => {
    const k = r.i, big = r.w > 62 && r.h > 42;
    return h(k.dir ? 'button' : 'div', {class: 't k-' + k.kind, tabindex: k.dir ? -1 : null, title: `${k.other ? k.path : base(k.path)}: ${size(k.size)}`, onclick: k.dir ? () => go(k.path) : null,
      style: {left: r.x + 'px', top: r.y + 'px', width: r.w + 'px', height: r.h + 'px', padding: big ? '' : '0'}}, big ? [h('b', {}, k.other ? k.path : base(k.path)), h('span', {}, size(k.size))] : null);
  }));
  new ResizeObserver(paint).observe(map);
  return map;
}
async function explorador(root, q) {
  const scans = Object.keys(info.scans), path = q.get('ruta') || state.drives.find(d => scans.includes(d.root))?.root || state.drives[0]?.root || '';
  const drive = rootOf(path), here = driveName(state.drives.find(d => d.root === drive) || {root: drive, label: drive});
  const pick = h('select', {class: 'field', 'aria-label': 'Disco', onchange: e => go(e.target.value)}, state.drives.map(d => h('option', {value: d.root, selected: d.root === drive}, driveName(d))));
  const title = head('Explorador', 'Entra en las carpetas más pesadas. Lo tuyo lo puedes enviar a la papelera o mover a otro disco.', pick, btn(info.scans[drive] ? 'Actualizar' : 'Analizar', () => scan(drive), '', {disabled: working()}));
  if (!info.scans[drive]) return fill(root, title, h('div', {class: 'panel'}, needScan(`Todavía no se analizó ${here}. Puede tardar varios minutos y puedes seguir usando la PC.`, 'Analizar ' + here, () => scan(drive))));
  const f = await api('folder', {path});
  if (!root.isConnected) return;
  const parts = [[here, drive]];
  for (const p of path.slice(drive.length).split(OS.sep).filter(Boolean)) {
    const up = parts.at(-1)[1];
    parts.push([p, up.endsWith(OS.sep) ? up + p : up + OS.sep + p]);
  }
  const crumbs = h('nav', {class: 'crumbs', 'aria-label': 'Ruta'}, parts.map(([p, full], i) =>
    [i ? icon('ir') : null, i === parts.length - 1 ? h('span', {'aria-current': 'page'}, p) : h('button', {onclick: () => go(full)}, p)]));
  const total = f.kids.reduce((a, k) => a + k.size, 0) + f.rest;
  if (!f.kids.length) return fill(root, title, crumbs, h('div', {class: 'panel'}, empty('Dentro solo hay archivos de menos de 50 MB cada uno. Ábrela para verlos.', btn('Abrir ubicación', reveal(path)))));
  const delta = f.kids.some(k => k.delta);
  fill(root, title, crumbs, treemap(f),
    h('div', {class: 'legend', style: {margin: '10px 0 18px'}}, [...new Set(f.kids.map(k => k.kind))].map(tag), h('span', {style: {marginLeft: 'auto'}}, `${size(total)} en total, analizado ${ago(f.time)}`)),
    h('div', {class: 'panel'}, h('table', {}, h('thead', {}, h('tr', {}, h('th', {}, 'Nombre'), h('th', {class: 'opt'}, 'Qué es'), delta ? h('th', {class: 'num opt'}, 'Cambio') : null, h('th', {class: 'opt'}, 'Proporción'), h('th', {class: 'num'}, 'Tamaño'), h('th', {}))),
      h('tbody', {}, f.kids.map(k => h('tr', {},
        h('td', {}, h('div', {class: 'name'}, icon(k.dir ? 'explorador' : 'archivo'), k.dir ? h('button', {onclick: () => go(k.path)}, base(k.path)) : h('span', {class: 'path'}, base(k.path)))),
        h('td', {class: 'opt'}, tag(k.kind), h('div', {class: 'small mut'}, k.advice)),
        delta ? h('td', {class: 'num opt ' + (k.delta > 0 ? 'up' : 'down')}, k.delta ? (k.delta > 0 ? '+' : '') + size(k.delta) : '') : null,
        h('td', {class: 'opt'}, h('div', {class: 'share'}, bar([[k.kind, 100 * k.size / total]]))),
        h('td', {class: 'num strong'}, size(k.size)),
        h('td', {class: 'num'}, rowActions(k)))),
      f.rest > MB ? h('tr', {}, h('td', {colspan: delta ? 4 : 3, class: 'mut'}, 'Archivos y carpetas de menos de 50 MB'), h('td', {class: 'num'}, size(f.rest)), h('td', {})) : null))));
}

// ---------- Tablas con filtros ----------
function grid(cols, rows, sort) {
  const box = h('div', {class: 'panel'});
  const draw = () => {
    const c = cols.find(x => x.key === sort.key), list = [...rows].sort((a, b) => (typeof a[c.key] === 'string' ? a[c.key].localeCompare(b[c.key], 'es') : a[c.key] - b[c.key]) * sort.dir);
    box.replaceChildren(h('table', {}, h('thead', {}, h('tr', {}, cols.map(k => h('th', {class: k.cls, 'aria-sort': k.key && k.key === sort.key ? (sort.dir > 0 ? 'ascending' : 'descending') : null},
      k.key ? h('button', {onclick: () => { sort.dir = sort.key === k.key ? -sort.dir : (k.first || -1); sort.key = k.key; draw(); }}, k.label) : k.label || '')))),
      h('tbody', {}, list.slice(0, 300).map(r => h('tr', {}, cols.map(k => h('td', {class: k.cls}, k.cell(r))))))));
  };
  draw(); return box;
}
const fSort = {key: 'size', dir: -1}, pSort = {key: 'size', dir: -1};
const FF = {text: '', drive: '', type: '', age: 0};
const select = (label, value, options, set) => h('select', {class: 'field', 'aria-label': label, onchange: e => set(e.target.value)}, options.map(([v, t]) => h('option', {value: v, selected: String(v) === String(value)}, t)));
async function archivos(root, q) {
  if (q.has('edad')) FF.age = +q.get('edad');
  const title = head('Archivos grandes', 'Archivos de más de 200 MB en los discos analizados.');
  if (!Object.keys(info.scans).length) return fill(root, title, h('div', {class: 'panel'}, needScan('Analiza tus discos para encontrar los archivos más pesados.', 'Analizar todos', scanAll)));
  fill(root, title, skeleton());
  const files = await api('files'); if (!root.isConnected) return;
  files.forEach(f => { f.name = base(f.path); });
  const out = h('div', {}), count = h('p', {class: 'small mut', style: {marginBottom: '10px'}});
  const draw = () => {
    const limit = Date.now() / 1000 - FF.age * 86400, t = FF.text.toLowerCase();
    const list = files.filter(f => (!t || f.path.toLowerCase().includes(t)) && (!FF.drive || rootOf(f.path) === FF.drive) && (!FF.type || f.type === FF.type) && (!FF.age || f.mtime < limit));
    count.textContent = `${plural(list.length, 'archivo', 'archivos')}, ${size(list.reduce((a, f) => a + f.size, 0))}` + (list.length > 300 ? '. Se muestran 300; usa los filtros para afinar.' : '');
    out.replaceChildren(list.length ? grid([
      {key: 'name', label: 'Archivo', first: 1, cell: f => [h('div', {class: 'path'}, f.name), h('div', {class: 'small mut path'}, f.path.slice(0, -f.name.length - 1))]},
      {key: 'type', label: 'Tipo', first: 1, cls: 'opt', cell: f => f.type}, {key: 'kind', label: 'Qué es', first: 1, cls: 'opt', cell: f => tag(f.kind)},
      {key: 'mtime', label: 'Modificado', cls: 'num opt', cell: f => day(f.mtime)}, {key: 'size', label: 'Tamaño', cls: 'num', cell: f => h('b', {}, size(f.size))},
      {cls: 'num', cell: rowActions}], list, fSort) : h('div', {class: 'panel'}, empty('Ningún archivo coincide con los filtros.', btn('Quitar filtros', () => { Object.assign(FF, {text: '', drive: '', type: '', age: 0}); q.has('edad') ? location.hash = 'archivos' : render(); }))));
  };
  const set = k => v => { FF[k] = k === 'age' ? +v : v; draw(); };
  fill(root, title, h('div', {class: 'filters'}, h('input', {class: 'field', type: 'search', placeholder: 'Buscar por nombre o carpeta', 'aria-label': 'Buscar', value: FF.text, oninput: e => set('text')(e.target.value)}),
    select('Disco', FF.drive, [['', 'Todos los discos'], ...Object.keys(info.scans).map(r => [r, short(r)])], set('drive')),
    select('Tipo', FF.type, [['', 'Todos los tipos'], ...[...new Set(files.map(f => f.type))].sort().map(t => [t, t])], set('type')),
    select('Antigüedad', FF.age, [[0, 'Cualquier fecha'], [90, 'Sin cambios en 3 meses'], [180, 'Sin cambios en 6 meses'], [365, 'Sin cambios en 1 año']], set('age'))), count, out);
  draw();
}

// ---------- Duplicados ----------
const dupeSel = new Set(), DF = {text: '', shown: 60};
const jobStart = async (name, body) => { await api(name, body); jobKey = true; await poll(); await render(true); };
async function duplicados(root) {
  const scans = Object.keys(info.scans);
  const start = attempt(async () => { dupeSel.clear(); await jobStart('dupes', {start: true}); });
  const data = await api('dupes'); if (!root.isConnected) return;
  const title = head('Duplicados', 'Archivos tuyos de más de 20 MB con contenido idéntico. Marca las copias que sobran; siempre se conserva al menos una.',
    data.groups ? btn('Buscar otra vez', start, '', {disabled: working()}) : null);
  if (!scans.length) return fill(root, title, h('div', {class: 'panel'}, needScan('Primero analiza tus discos para saber qué archivos comparar.', 'Analizar todos', scanAll)));
  if (state.job.running && state.job.type === 'duplicados') return fill(root, title, h('div', {class: 'panel'}, empty('Comparando archivos. El resultado aparecerá aquí al terminar.')));
  if (!data.groups) return fill(root, title, h('div', {class: 'panel'}, empty(`Compara el contenido, no solo el nombre. Buscará en ${scans.map(short).join(', ')}.`, btn('Buscar duplicados', start, 'primary', {disabled: working()}))));
  if (!data.groups.length) return fill(root, title, h('div', {class: 'panel'}, empty('No hay archivos idénticos en los discos analizados.')));

  const all = new Map(data.groups.flatMap(g => g.files.map(f => [f.path, g])));
  for (const p of [...dupeSel]) if (!all.has(p)) dupeSel.delete(p);
  const extra = data.groups.reduce((a, g) => a + g.size * (g.files.length - 1), 0);
  const list = h('div', {}), count = h('p', {class: 'small mut', style: {margin: '0 0 10px'}}), foot = h('div', {class: 'sticky'});
  const matching = () => data.groups.filter(g => !DF.text || g.files.some(f => f.path.toLowerCase().includes(DF.text.toLowerCase())));
  const sync = () => {
    const sel = [...dupeSel], total = sel.reduce((a, p) => a + all.get(p).size, 0);
    fill(foot, h('div', {class: 'grow'}, sel.length ? [h('b', {}, `${plural(sel.length, 'copia marcada', 'copias marcadas')}, ${size(total)}`), h('div', {class: 'small mut'}, 'Queda al menos una copia de cada archivo.')] : h('span', {class: 'mut'}, 'Marca las copias que quieras quitar.')),
      sel.length ? btn('Desmarcar todo', () => { dupeSel.clear(); draw(); }) : '', btn('Quitar marcadas', () => dupeDialog(sel, total), 'primary', {disabled: !sel.length || busy()}));
  };
  const card = g => {
    const boxes = [];
    const limit = () => { const free = boxes.filter(b => !b.checked); boxes.forEach(b => { b.disabled = busy() || (free.length === 1 && b === free[0]); b.title = b.disabled && !busy() ? 'Se conserva: es la última copia sin marcar' : ''; }); };
    const el = h('section', {class: 'panel group'}, h('header', {}, h('h2', {class: 'path'}, base(g.files[0].path)), h('span', {class: 'num'}, `${g.files.length} copias de ${size(g.size)}`)),
      g.files.map(f => {
        const box = h('input', {type: 'checkbox', checked: dupeSel.has(f.path), onchange: e => { e.target.checked ? dupeSel.add(f.path) : dupeSel.delete(f.path); limit(); sync(); }});
        boxes.push(box);
        return h('div', {class: 'item'}, h('label', {class: 'pick grow'}, box, h('span', {}, h('span', {class: 'path'}, f.path), h('span', {class: 'small mut'}, 'Modificado el ' + day(f.mtime)))), btn('Abrir ubicación', reveal(f.path), 'link'));
      }));
    limit(); return el;
  };
  const draw = () => {
    const m = matching(), rest = m.length - DF.shown;
    count.textContent = DF.text ? `${plural(m.length, 'grupo coincide', 'grupos coinciden')}` : `${plural(m.length, 'grupo', 'grupos')}, ${size(extra)} repetidos. Búsqueda de ${ago(data.time)}.`;
    list.replaceChildren(...m.slice(0, DF.shown).map(card), rest > 0 ? h('div', {class: 'empty'}, btn(`Mostrar más (faltan ${nf(rest)})`, () => { DF.shown += 60; draw(); })) : '');
    sync();
  };
  // Marca todas las copias de cada grupo visible menos la que se conserva
  const mark = rule => {
    if (!rule) return;
    let n = 0;
    for (const g of matching()) {
      const byDate = [...g.files].sort((a, b) => b.mtime - a.mtime);
      const keep = rule === 'new' ? byDate[0] : rule === 'old' ? byDate.at(-1) : g.files.find(f => rootOf(f.path) === rule);
      if (!keep) continue;
      g.files.forEach(f => { if (f === keep) dupeSel.delete(f.path); else { dupeSel.add(f.path); n++; } });
    }
    draw(); toast(n ? `${plural(n, 'copia marcada', 'copias marcadas')}. Revísalas antes de quitarlas.` : 'Ningún grupo tiene una copia ahí.');
  };
  const letters = [...new Set(data.groups.flatMap(g => g.files.map(f => rootOf(f.path))))].sort();
  const auto = select('Marcar automáticamente', '', [['', 'Marcar automáticamente…'], ['new', 'Conservar la más reciente'], ['old', 'Conservar la más antigua'], ...letters.map(l => [l, `Conservar la de ${short(l)}`])], v => { mark(v); auto.value = ''; });
  auto.disabled = busy();
  fill(root, title, compareResult(data.compare) || '', twinPanel(data.folders) || '',
    h('h2', {style: {margin: '24px 0 10px'}}, 'Archivo por archivo'),
    h('div', {class: 'filters'}, h('input', {class: 'field', type: 'search', placeholder: 'Filtrar por nombre o carpeta', 'aria-label': 'Filtrar', value: DF.text, oninput: e => { DF.text = e.target.value; DF.shown = 60; draw(); }}), auto),
    count, list, foot);
  draw();
}
function twinPanel(folders) {
  if (!folders?.length) return null;
  const side = (f, i) => h('div', {class: 'side-copy'}, h('div', {class: 'grow path'}, f.paths[i]),
    btn('Abrir ubicación', reveal(f.paths[i]), 'link'), btn(rootOf(f.paths[0]) === rootOf(f.paths[1]) ? 'Quitar esta' : `Quitar la de ${short(rootOf(f.paths[i]))}`, attempt(() => jobStart('compare', {target: f.paths[i], keep: f.paths[1 - i]})), '', {disabled: busy(), 'aria-label': 'Quitar ' + f.paths[i]}));
  return panel('Carpetas repetidas', h('div', {}, folders.map(f => h('div', {class: 'item'}, chip('explorador', 'apps'), h('div', {class: 'grow'}, h('div', {class: 'strong path'}, base(f.paths[0])), side(f, 0), side(f, 1)),
    h('div', {class: 'num'}, size(f.size), h('div', {class: 'small mut'}, plural(f.files, 'archivo grande', 'archivos grandes')))))),
    h('span', {class: 'small mut'}, 'Primero compara cada archivo. No borra nada hasta que confirmes.'));
}
function compareResult(c) {
  if (!c) return null;
  return h('section', {class: 'panel', style: {marginBottom: '20px'}}, h('header', {}, h('h2', {}, 'Resultado de la comparación')),
    h('div', {class: 'item'}, h('div', {class: 'grow'}, h('div', {class: 'strong path'}, c.target), h('div', {class: 'small mut path'}, 'Se conserva ' + c.keep),
      h('div', {style: {marginTop: '8px'}}, `${plural(c.same, 'archivo idéntico', 'archivos idénticos')}, ${size(c.size)}. ` + (c.other ? `${plural(c.other, 'archivo es distinto o no está', 'archivos son distintos o no están')} en la otra carpeta: se quedan donde están.` : 'Todo está también en la otra carpeta.')),
      c.sample.length ? h('details', {}, h('summary', {}, 'Ver los que se quedan'), h('div', {class: 'files'}, c.sample.map(p => h('div', {class: 'path'}, p)))) : null),
    btn(`Borrar ${size(c.size)}`, () => confirmFolder(c), 'danger', {disabled: !c.same || busy()})));
}
function confirmFolder(c) {
  const d = $('dialog'), error = h('p', {class: 'low small', role: 'alert'}), no = btn('Cancelar', () => d.close(), '', {autofocus: true});
  const yes = btn('Borrar para siempre', async () => {
    yes.disabled = no.disabled = true;
    try { await api('remove_folder', {target: c.target, keep: c.keep}); d.close(); jobKey = true; await poll(); render(true); }
    catch (e) { no.disabled = false; error.textContent = e.message; }
  }, 'danger');
  d.setAttribute('aria-label', 'Borrar carpeta repetida');
  fill(d, h('h2', {}, `¿Borrar ${size(c.size)} de ${short(rootOf(c.target))}?`), h('p', {class: 'path'}, c.target),
    h('p', {class: 'mut', style: {marginTop: '10px'}}, 'No pasa por la papelera y no se puede deshacer. Si es un juego o programa que abres desde esta carpeta, usa la otra copia desde ahora.'),
    h('div', {class: 'facts small'}, h('div', {class: 'mut'}, 'Se conserva:'), h('div', {class: 'path'}, c.keep)), error, h('div', {class: 'actions'}, no, yes));
  d.showModal();
}
function dupeDialog(paths, total) {
  const d = $('dialog'), error = h('p', {class: 'low small', role: 'alert'}), no = btn('Cancelar', () => d.close(), '', {autofocus: true});
  let forever = false;
  const yes = btn('Enviar a la papelera', async () => {
    yes.disabled = no.disabled = true;
    try { await api('remove_dupes', {paths, forever}); dupeSel.clear(); d.close(); jobKey = true; await poll(); render(true); }
    catch (e) { no.disabled = false; error.textContent = e.message; }
  }, 'danger');
  const choice = (value, name, text) => h('label', {class: 'choice'}, h('input', {type: 'radio', name: 'how', checked: value === forever, onchange: () => { forever = value; yes.textContent = value ? 'Borrar para siempre' : 'Enviar a la papelera'; }}), h('div', {class: 'grow'}, h('div', {class: 'strong'}, name), h('div', {class: 'small mut'}, text)));
  d.setAttribute('aria-label', 'Quitar copias');
  fill(d, h('h2', {}, `¿Quitar ${plural(paths.length, 'copia', 'copias')} (${size(total)})?`), h('p', {class: 'mut'}, 'Si una copia pertenece a un juego o proyecto, ese juego o proyecto puede dejar de funcionar.'),
    h('div', {class: 'files', tabindex: 0}, paths.map(p => h('div', {class: 'path'}, p))),
    choice(false, 'Enviar a la papelera', 'Las puedes recuperar. Lo que no quepa en la papelera se queda donde está.'),
    choice(true, 'Borrar para siempre', 'Libera el espacio ahora. No se puede deshacer, aunque queda otra copia idéntica.'), error, h('div', {class: 'actions'}, no, yes));
  d.showModal();
}

// ---------- Ajustes ----------
async function ajustes(root) {
  const c = await api('settings'); if (!root.isConnected) return;
  const save = async (el, data) => {
    el.disabled = true;
    try { await api('settings', data); toast('Guardado.'); } catch (e) { toast(e.message); }
    render(true);
  };
  const check = (id, title, text, on, key) => h('div', {class: 'setting'}, h('div', {class: 'grow'}, h('label', {for: id, class: 'strong'}, title), h('div', {class: 'small mut'}, text)), h('input', {type: 'checkbox', id, checked: on, onchange: e => save(e.target, {[key]: e.target.checked})}));
  const number = (id, title, text, value, unit, key, max) => h('div', {class: 'setting'}, h('div', {class: 'grow'}, h('label', {for: id, class: 'strong'}, title), h('div', {class: 'small mut'}, text)),
    h('div', {class: 'unit'}, h('input', {class: 'field', type: 'number', id, min: 1, max, value, onchange: e => e.target.reportValidity() && e.target.value && save(e.target, {[key]: +e.target.value})}), unit));
  fill(root, head('Ajustes', 'Los avisos solo leen e informan. Nunca borran nada.'),
    panel('Avisos automáticos', h('div', {},
      check('s-task', 'Revisar mis discos cada día', `Crea una tarea de ${OS.name} a la 1 p. m.` + (OS.name === 'macOS' ? '' : ' Si la PC estaba apagada, revisa al encenderla.'), c.task, 'task'),
      check('s-week', 'Analizar los discos cada semana', 'Necesita la revisión diaria activada. Usa el modo normal y prioridad baja.', c.weekly, 'weekly'),
      number('s-low', 'Avisar si queda poco espacio', 'Porcentaje libre de cada disco.', c.low, '%', 'low', 50),
      number('s-grow', 'Avisar si una carpeta crece mucho', 'Crecimiento entre dos análisis.', c.growth, 'GB', 'growth', 500)),
      btn('Probar aviso', attempt(async () => { await api('notify'); toast('Aviso enviado. Míralo en la esquina de la pantalla.'); }))),
    h('p', {class: 'small mut', style: {marginTop: '16px'}}, `Versión ${state.version}. Se actualiza sola desde GitHub al abrirla.`));
}

// ---------- Programas ----------
async function programas(root) {
  const title = head('Programas', `Programas instalados según ${OS.name}. Algunos no informan su tamaño.`, has('apps') ? btn(isWin() ? 'Desinstalar en Windows' : 'Abrir Aplicaciones', tool('apps'), 'primary') : null);
  fill(root, title, skeleton());
  const list = await api('programs'); if (!root.isConnected) return;
  const out = h('div', {}), count = h('p', {class: 'small mut', style: {marginBottom: '10px'}});
  const draw = t => {
    const rows = list.filter(p => (p.name + ' ' + p.publisher).toLowerCase().includes(t.toLowerCase()));
    count.textContent = `${plural(rows.length, 'programa', 'programas')}, ${size(rows.reduce((a, p) => a + p.size, 0))} informados`;
    out.replaceChildren(rows.length ? grid([
      {key: 'name', label: 'Programa', first: 1, cell: p => [h('div', {class: 'strong'}, p.name), h('div', {class: 'small mut'}, p.publisher)]},
      {key: 'version', label: 'Versión', first: 1, cls: 'opt', cell: p => h('span', {class: 'mut path'}, p.version)}, {key: 'drive', label: 'Disco', first: 1, cls: 'opt', cell: p => p.drive || h('span', {class: 'mut'}, 'Sin dato')},
      {key: 'date', label: 'Instalado', cls: 'num opt', cell: p => p.date ? day(Date.parse(p.date + 'T12:00') / 1000) : h('span', {class: 'mut'}, 'Sin dato')},
      {key: 'size', label: 'Tamaño', cls: 'num', cell: p => p.size ? h('b', {}, size(p.size)) : h('span', {class: 'mut'}, 'Sin dato')}], rows, pSort) : h('div', {class: 'panel'}, empty('Ningún programa coincide con la búsqueda.')));
  };
  fill(root, title, h('div', {class: 'filters'}, h('input', {class: 'field', type: 'search', placeholder: 'Buscar programa o fabricante', 'aria-label': 'Buscar', oninput: e => draw(e.target.value)})), count, out);
  draw('');
}

// ---------- Historial ----------
async function historial(root) {
  const list = await api('history'); if (!root.isConnected) return;
  const total = list.reduce((a, r) => a + r.items.reduce((b, i) => b + i.freed, 0), 0);
  fill(root, head('Historial', list.length ? `${plural(list.length, 'acción', 'acciones')}, ${size(total)} liberados en total.` : 'Todo lo que limpias, envías a la papelera o mueves queda anotado aquí.'),
    h('div', {class: 'panel'}, !list.length ? empty('Todavía no hiciste ninguna limpieza.', h('a', {class: 'btn', href: '#limpieza'}, 'Ir a Limpieza')) :
      h('table', {}, h('thead', {}, h('tr', {}, h('th', {}, 'Fecha'), h('th', {}, 'Categoría'), h('th', {class: 'num opt'}, 'Borrados'), h('th', {class: 'num opt'}, 'Omitidos'), h('th', {class: 'num'}, 'Liberado'))),
        h('tbody', {}, list.flatMap(r => r.items.map((i, n) => h('tr', {}, h('td', {class: 'mut'}, n ? '' : r.date), h('td', {}, i.name, i.detail ? h('div', {class: 'small mut path'}, i.detail) : null), h('td', {class: 'num opt'}, i.deleted == null ? '' : nf(i.deleted)), h('td', {class: 'num opt'}, i.skipped == null ? '' : nf(i.skipped)), h('td', {class: 'num strong'}, i.freed || !i.moved ? size(i.freed) : h('span', {class: 'mut'}, size(i.moved) + (i.name.startsWith('Env') ? ' en papelera' : ' copiados'))))))))));
}

// ---------- Navegación ----------
const VIEWS = {resumen, borrar, limpieza, explorador, archivos, duplicados, programas, historial, ajustes};
function route() {
  const [name, query] = location.hash.slice(1).split('?');
  return {name: VIEWS[name] ? name : 'resumen', q: new URLSearchParams(query)};
}
async function render(keep) {
  const {name, q} = route(), scroller = document.querySelector('.main'), top = scroller.scrollTop, box = h('div', {});
  document.title = NAV.find(n => n[0] === name)[1] + ' · Limpiador de disco';
  drawSide();
  const old = $('view').firstChild;
  if (keep && old) { box.hidden = true; $('view').append(box); } else $('view').replaceChildren(box);
  try { await VIEWS[name](box, q); }
  catch (e) { if (box.isConnected) box.replaceChildren(h('div', {class: 'panel'}, empty(e.message, btn('Reintentar', () => render())))); }
  if (!box.isConnected) return;
  box.hidden = false; $('view').replaceChildren(box); scroller.scrollTop = keep === true ? top : 0;
}
onhashchange = () => { if (route().name !== 'limpieza') lastClean = null; render(); $('view').focus({preventScroll: true}); };

const THEMES = {'': 'Tema: automático', light: 'Tema: claro', dark: 'Tema: oscuro'};
function theme(t) { if (t) document.documentElement.dataset.theme = t; else delete document.documentElement.dataset.theme; $('theme').lastElementChild.textContent = THEMES[t]; localStorage.setItem('tema', t); }
$('theme').onclick = () => { const k = Object.keys(THEMES); theme(k[(k.indexOf(document.documentElement.dataset.theme || '') + 1) % 3]); };
$('quit').onclick = attempt(async () => {
  await api('quit');
});
(async () => {
  theme(THEMES[localStorage.getItem('tema')] ? localStorage.getItem('tema') : '');
  await poll();
  try { info = await api('report'); } catch (e) { toast(e.message); }
  render(); loadCats().catch(() => {});
})();
