// Builds definitions.json for the Litematica Sync editor from public jars:
// newest Litematica/malilib for labels, defaults and choices, plus one
// Litematica per Minecraft version to find when booleans gained a hotkey.
import fs from 'node:fs';
import { execFileSync } from 'node:child_process';
import { parseClass, runClinit } from './classfile.mjs';
const [jars, out] = process.argv.slice(2);
const UA = 'noxmera-dev';
const get = async (url) => {
  const r = await fetch(url, { headers: { 'User-Agent': UA } });
  if (!r.ok) throw new Error(`${r.status} ${url}`);
  return r;
};
const read = (jar, entry) => { try { return execFileSync('unzip', ['-p', jar, entry], { maxBuffer: 64 << 20, stdio: ['ignore', 'pipe', 'ignore'] }); } catch { return null; } };
const list = (jar) => execFileSync('unzip', ['-Z1', jar], { maxBuffer: 64 << 20 }).toString().split('\n');
const CATEGORIES = { Generic: 'Configs$Generic', InfoOverlays: 'Configs$InfoOverlays', Visuals: 'Configs$Visuals', Colors: 'Configs$Colors', Hotkeys: 'Hotkeys' };

// One Litematica per Minecraft version (newest build for it).
const versions = await (await get('https://api.modrinth.com/v2/project/litematica/version?loaders=%5B%22fabric%22%5D')).json();
const wanted = ['1.16.5', '1.17.1', '1.18.2', '1.19.2', '1.19.4', '1.20.1', '1.20.4', '1.20.6', '1.21.1', '1.21.4', '1.21.5', '1.21.8', '1.21.10', '26.1', '26.1.2', '26.2', '26.3'];
const picked = new Map();
for (const v of versions) {
  for (const g of v.game_versions) {
    if (wanted.includes(g) && v.version_type === 'release' && !picked.has(g)) picked.set(g, v);
  }
}
fs.mkdirSync(jars, { recursive: true });
const shapes = []; // [{litematica, game, options: {category.name: kind}}]
const kindOf = (cls) => cls.split('/').pop();
const configs = (jar) => {
  const result = {};
  for (const [category, simple] of Object.entries(CATEGORIES)) {
    const entry = list(jar).find((e) => e.endsWith(`litematica/config/${simple}.class`));
    if (!entry) continue;
    const { built } = runClinit(parseClass(read(jar, entry)));
    result[category] = built.filter((o) => typeof o.args?.[0] === 'string' && kindOf(o.cls).startsWith('Config'));
  }
  return result;
};
for (const [game, v] of picked) {
  const file = v.files.find((f) => f.primary) ?? v.files[0];
  const path = `${jars}/litematica-${game}.jar`;
  if (!fs.existsSync(path)) fs.writeFileSync(path, Buffer.from(await (await get(file.url)).arrayBuffer()));
  const meta = JSON.parse(read(path, 'fabric.mod.json'));
  try {
    const options = {};
    for (const [category, objects] of Object.entries(configs(path))) {
      for (const o of objects) options[`${category}.${o.args[0]}`] = kindOf(o.cls);
    }
    shapes.push({ game, litematica: meta.version, options });
    console.log(game, meta.version, Object.keys(options).length);
  } catch (e) {
    console.log(game, meta.version, 'ERROR', e.message);
  }
}
const parse = (v) => v.split(/[^0-9]+/).filter(Boolean).slice(0, 3).map(Number);
const cmp = (a, b) => { const x = parse(a), y = parse(b); for (let i = 0; i < 3; i++) if ((x[i] ?? 0) !== (y[i] ?? 0)) return (x[i] ?? 0) - (y[i] ?? 0); return 0; };
shapes.sort((a, b) => cmp(a.litematica, b.litematica));

// Newest jars: labels, defaults, choices.
const lite = `${jars}/litematica-26.3.jar`;
const mali = `${jars}/malilib-26.3.jar`;
const en = JSON.parse(read(lite, 'assets/litematica/lang/en_us.json'));
const es = JSON.parse(read(lite, 'assets/litematica/lang/es_es.json'));
const men = JSON.parse(read(mali, 'assets/malilib/lang/en_us.json'));
const mes = JSON.parse(read(mali, 'assets/malilib/lang/es_es.json') ?? '{}');
const t = (key, lang, fallback) => lang[key] ?? fallback;
const enums = new Map();
const choices = (ref) => {
  const [cls] = ref.split('.');
  if (!enums.has(cls)) {
    const bytes = read(lite, cls + '.class') ?? read(mali, cls + '.class');
    const { built } = runClinit(parseClass(bytes));
    enums.set(cls, built.filter((o) => o.cls === cls).map((o) => {
      const [name, , value, key] = o.args;
      const english = t(key, en, t(key, men, value));
      return { field: name, value, english, spanish: t(key, es, t(key, mes, english)) };
    }));
  }
  return enums.get(cls);
};
const humanize = (name) => name.replace(/([A-Z])/g, ' $1').replace(/^./, (c) => c.toUpperCase()).replace(/ ([A-Z])/g, (_, c) => ' ' + c.toLowerCase());
// Ranges computed at runtime (e.g. CPU threads) are left open.
const num = (v) => (typeof v === 'number' ? v : undefined);
const plain = (text) => text.replace(/§./g, '');
const definitions = [];
const newest = configs(lite);
for (const [category, objects] of Object.entries(newest)) {
  const prefix = category === 'Hotkeys' ? 'litematica.config.hotkeys' : `litematica.config.${category.replace(/([a-z])([A-Z])/g, '$1_$2').toLowerCase()}`;
  for (const o of objects) {
    const [name, ...args] = o.args;
    const kind = kindOf(o.cls);
    const pretty = en[`${prefix}.prettyName.${name}`];
    const d = {
      category, name,
      english: pretty && pretty !== name ? pretty : humanize(name),
      spanish: es[`${prefix}.prettyName.${name}`] && es[`${prefix}.prettyName.${name}`] !== name ? es[`${prefix}.prettyName.${name}`] : (pretty && pretty !== name ? pretty : humanize(name)),
      description: plain(en[`${prefix}.comment.${name}`] ?? '').replace(/\s*\n\s*/g, ' ').trim(),
      spanishDescription: plain(es[`${prefix}.comment.${name}`] ?? en[`${prefix}.comment.${name}`] ?? '').replace(/\s*\n\s*/g, ' ').trim(),
    };
    if (kind === 'ConfigBoolean') Object.assign(d, { kind: 'bool', default: args[0] === 1 });
    else if (kind === 'ConfigBooleanHotkeyed') Object.assign(d, { kind: 'toggle', default: args[0] === 1, keys: typeof args[1] === 'string' ? args[1] : '' });
    else if (kind === 'ConfigInteger') Object.assign(d, { kind: 'integer', default: args[0], min: num(args[1]), max: num(args[2]) });
    else if (kind === 'ConfigDouble' || kind === 'ConfigFloat') Object.assign(d, { kind: 'number', default: args[0], min: num(args[1]), max: num(args[2]) });
    else if (kind === 'ConfigString') { if (typeof args[0] !== 'string') continue; Object.assign(d, { kind: 'string', default: args[0] }); }
    else if (kind === 'ConfigColor') Object.assign(d, { kind: 'color', default: args[0] });
    else if (kind === 'ConfigOptionList') { if (!args[0]?.static) { console.log('option list without enum default', name, JSON.stringify(args[0])); continue; } const c = choices(args[0].static); Object.assign(d, { kind: 'choice', default: c.find((x) => `${args[0].static}`.endsWith('.' + x.field)).value, choices: c.map(({ value, english, spanish }) => ({ value, english, spanish })) }); }
    else if (kind === 'ConfigHotkey') Object.assign(d, { kind: 'hotkey', default: args[0] });
    else continue;
    // First Litematica version from which the option is a toggle.
    if (d.kind === 'toggle' || d.kind === 'bool') {
      const key = `${category}.${name}`;
      const first = shapes.find((s) => s.options[key] === 'ConfigBooleanHotkeyed');
      const monotonic = first && shapes.filter((s) => cmp(s.litematica, first.litematica) >= 0 && s.options[key]).every((s) => s.options[key] === 'ConfigBooleanHotkeyed');
      if (first) d.toggleSince = first.litematica;
      if (first && !monotonic) d.toggleMixed = true;
    }
    definitions.push(d);
  }
}
fs.writeFileSync(`${out}/definitions.json`, JSON.stringify(definitions, null, 1) + '\n');
const count = (k) => definitions.filter((d) => d.kind === k).length;
console.log('definitions', definitions.length, ['bool', 'toggle', 'integer', 'number', 'string', 'color', 'choice', 'hotkey'].map((k) => `${k}=${count(k)}`).join(' '));
console.log('toggleSince', [...new Set(definitions.filter((d) => d.toggleSince).map((d) => d.toggleSince))].join(','), 'mixed', definitions.filter((d) => d.toggleMixed).map((d) => d.name).join(','));
