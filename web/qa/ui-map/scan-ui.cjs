// Lists every control of noevia's web app from its source: buttons, links, switches, menus, fields.
//   node scan-ui.cjs <repo>/web            compares with ui-map.json: what has no place, what is gone
//   node scan-ui.cjs <repo>/web --write    starts over: writes ui-today.json new. Only when the owner says so
// Needs the repo's own "typescript". It only reads files.
const fs = require('fs'), path = require('path');
const web = path.resolve(process.argv[2] || '.'), check = !process.argv.includes('--write');
let ts; for (const at of [web, __dirname, process.cwd()]) { try { ts = require(require.resolve('typescript', { paths: [at] })); break; } catch { /* next */ } }
if (!ts) { console.error('typescript not found: run this where the web app is installed'); process.exit(2); }
const src = path.join(web, 'src/v2');
const walk = (d) => fs.readdirSync(d, { withFileTypes: true }).flatMap((e) => e.isDirectory() ? walk(path.join(d, e.name)) : [path.join(d, e.name)]);
const all = walk(src);
// English words by key
const words = new Map();
for (const f of all.filter((x) => /i18n[\\/].*en-GB\.ts$/.test(x))) {
  ts.forEachChild(ts.createSourceFile(f, fs.readFileSync(f, 'utf8'), ts.ScriptTarget.Latest, true), function go(n) {
    if (ts.isPropertyAssignment(n) && ts.isStringLiteralLike(n.name) && ts.isStringLiteralLike(n.initializer)) words.set(n.name.text, n.initializer.text);
    ts.forEachChild(n, go);
  });
}
const TAGS = new Set(['button', 'a', 'input', 'textarea', 'select', 'summary']);
const ACTS = /^(on(Click|Press|Select|CheckedChange|ValueChange|Change|Submit|Toggle|Open|Pick|Choose|DoubleClick|LongPress)|href)$/;
const out = [];
for (const f of all.filter((x) => /\.tsx$/.test(x) && !/[\\/](i18n|components[\\/]ui)[\\/]/.test(x))) {
  const text = fs.readFileSync(f, 'utf8'), sf = ts.createSourceFile(f, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX), rel = path.relative(src, f).replace(/\\/g, '/');
  const consts = new Map(); // const LABEL = { a: 'key' } and const X = 'key'
  const say = (n, deep = 0) => { // every known word inside a node
    const got = [];
    (function go(m) {
      if (deep && (ts.isJsxElement(m) || ts.isJsxSelfClosingElement(m)) && m !== n && control(m)) return;
      if (ts.isStringLiteralLike(m) && words.has(m.text)) got.push([m.text, words.get(m.text)]);
      else if (ts.isJsxText(m) && /[A-Za-z]{2}/.test(m.text)) got.push(['', m.text.trim().replace(/\s+/g, ' ')]);
      else if (ts.isIdentifier(m) && consts.has(m.text)) got.push(...consts.get(m.text));
      ts.forEachChild(m, go);
    })(n);
    return got;
  };
  ts.forEachChild(sf, function go(n) { if (ts.isVariableDeclaration(n) && ts.isIdentifier(n.name) && n.initializer && !ts.isArrowFunction(n.initializer) && !ts.isFunctionExpression(n.initializer) && n.parent.parent.parent === sf) { const g = say(n.initializer); if (g.length && g.length < 9) consts.set(n.name.text, g); } ts.forEachChild(n, go); });
  function open(n) { return ts.isJsxElement(n) ? n.openingElement : n; }
  function attrs(n) { return open(n).attributes.properties.filter(ts.isJsxAttribute); }
  function control(n) {
    const tag = open(n).tagName.getText(sf), a = attrs(n).map((x) => x.name.getText(sf));
    if (tag === 'input' && /type="?(hidden)/.test(open(n).getText(sf))) return false;
    return TAGS.has(tag) || /^(Button|Switch|Checkbox|Select|Input|Textarea|FloatingButton|.*(Item|Trigger|Button|Row|Link|Switch|Picker))$/.test(tag) && a.some((x) => ACTS.test(x)) || /^[a-z]/.test(tag) && a.some((x) => /^on(Click|DoubleClick)$/.test(x));
  }
  let where = '';
  (function go(n, fn) {
    if ((ts.isFunctionDeclaration(n) && n.name && /^[A-Z]/.test(n.name.text))) fn = n.name.text;
    else if (ts.isVariableDeclaration(n) && ts.isIdentifier(n.name) && /^[A-Z][a-z]/.test(n.name.text) && n.initializer && /=>|function|memo|forwardRef/.test(n.initializer.getText(sf).slice(0, 400))) fn = n.name.text;
    if ((ts.isJsxElement(n) || ts.isJsxSelfClosingElement(n)) && control(n)) {
      const a = attrs(n), pick = a.filter((x) => /^(aria-label|label|title|placeholder|name|text|heading)$/.test(x.name.getText(sf)) && x.initializer), test = a.find((x) => /^data-/.test(x.name.getText(sf)));
      let l = pick.flatMap((x) => ts.isStringLiteral(x.initializer) && !words.has(x.initializer.text) ? [['', x.initializer.text]] : say(x.initializer)); if (!l.length && ts.isJsxElement(n)) l = n.children.flatMap((c) => say(c, 1));
      const seen = new Set(), label = l.filter(([, v]) => !seen.has(v) && seen.add(v)).slice(0, 4);
      out.push({ file: rel, in: fn || '', tag: open(n).tagName.getText(sf), label: label.map((x) => x[1]).join(' / ').slice(0, 160), keys: label.map((x) => x[0]).filter(Boolean), mark: test ? test.name.getText(sf) : '', line: sf.getLineAndCharacterOfPosition(n.getStart(sf)).line + 1 });
    }
    ts.forEachChild(n, (c) => go(c, fn));
  })(sf, '');
}
// A name that survives moving lines around: file, part, and what it says (or its mark).
const times = new Map();
for (const c of out) { const base = `${c.file}#${c.in}#${c.keys[0] || c.mark || c.label || c.tag}`, n = (times.get(base) || 0) + 1; times.set(base, n); c.id = n > 1 ? `${base}~${n}` : base; }
if (!check) { fs.writeFileSync(path.join(__dirname, 'ui-today.json'), JSON.stringify(out.map(({ line, ...c }) => c), null, 1) + '\n'); console.log(`${out.length} controls in ${new Set(out.map((c) => c.file)).size} files`); console.log(`${out.filter((c) => !c.label).length} without a readable label`); }
else {
  const map = JSON.parse(fs.readFileSync(path.join(__dirname, 'ui-map.json'), 'utf8')), was = JSON.parse(fs.readFileSync(path.join(__dirname, 'ui-today.json'), 'utf8')), now = new Set(out.map((c) => c.id));
  const said = new Set(out.flatMap((c) => c.keys));
  const placeOf = (c) => map.controls[c.id] || (map.parts || {})[`${c.file}#${c.in}`] || map.files[c.file];
  const none = out.filter((c) => !placeOf(c)), gone = was.filter((c) => !now.has(c.id) && !(c.keys.length && c.keys.every((k) => said.has(k))) && !(map.removed || {})[c.id] && !(map.removed || {})[c.file]);
  const open_ = [...new Set(out.map((c) => placeOf(c)).filter((p) => p && p.ask).map((p) => p.ask))];
  console.log(`${out.length} controls now, ${was.length} at the start`);
  console.log(`NO PLACE: ${none.length}`); for (const c of none.slice(0, 60)) console.log('  ' + c.id + '  "' + c.label + '"');
  console.log(`GONE, and nobody said why: ${gone.length}`); for (const c of gone.slice(0, 60)) console.log('  ' + c.id + '  "' + c.label + '"');
  console.log(`WAITING FOR THE OWNER: ${open_.length}`); for (const q of open_) console.log('  ' + q);
  console.log(none.length || gone.length ? 'FAIL' : 'PASS'); process.exitCode = none.length || gone.length ? 1 : 0;
}
