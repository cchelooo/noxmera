// Generates crates/noxmera-core/src/minecraft_settings/keybinds.rs from
// Mojang's public client jars: vanilla keybinds, their in-game category and
// order, defaults, the first release that has each one, and Minecraft's own
// English/Spanish names. Maintenance only; never part of the build.
//   node scripts/minecraft/keybinds-build.mjs <cache dir> <output .rs>
import fs from 'node:fs';
import { execFileSync } from 'node:child_process';
import { parseClass, runClinit } from '../litematica/classfile.mjs';

const [cache, output] = process.argv.slice(2);
const UA = { headers: { 'User-Agent': 'noxmera-dev' } };
// Every release where the vanilla keybind list changed, plus neighbours that
// prove each boundary.
const VERSIONS = ['1.8.9', '1.9.4', '1.11.2', '1.12', '1.12.2', '1.13.2', '1.15.2', '1.16.1', '1.16.3', '1.16.4', '1.20.6', '1.21.5', '1.21.6', '1.21.8', '1.21.9', '1.21.10', '1.21.11', '26.1', '26.2', '26.3'];
// Twitch streaming keys (1.8 only) are gone; swapHands is written by the core
// as an alias of swapOffhand for 1.9-1.15.
const SKIP = /^key\.stream|^key\.swapHands$/;
fs.mkdirSync(cache, { recursive: true });
const manifest = await (await fetch('https://piston-meta.mojang.com/mc/game/version_manifest_v2.json', UA)).json();
const meta = async (id) => {
  const path = `${cache}/${id}.json`;
  if (!fs.existsSync(path)) fs.writeFileSync(path, JSON.stringify(await (await fetch(manifest.versions.find((v) => v.id === id).url, UA)).json()));
  return JSON.parse(fs.readFileSync(path, 'utf8'));
};
const clientJar = async (id) => {
  const path = `${cache}/${id}.jar`;
  if (!fs.existsSync(path)) fs.writeFileSync(path, Buffer.from(await (await fetch((await meta(id)).downloads.client.url, UA)).arrayBuffer()));
  return path;
};
const classes = (jar) => {
  const dir = `${jar}.classes`;
  if (!fs.existsSync(dir)) {
    fs.mkdirSync(dir);
    try { execFileSync('unzip', ['-q', '-o', jar, '-x', 'assets/*', 'data/*', 'META-INF/*', '-d', dir], { stdio: 'ignore' }); } catch { /* exclusions absent in old jars */ }
  }
  const files = [];
  const walk = (d) => { for (const e of fs.readdirSync(d, { withFileTypes: true })) { const p = `${d}/${e.name}`; if (e.isDirectory()) walk(p); else if (e.name.endsWith('.class')) files.push(p); } };
  walk(dir);
  return files;
};
const isCategory = (a) => (typeof a === 'string' && a.startsWith('key.categories.')) || (a && typeof a === 'object' && a.static && !/InputConstants|Type\./.test(a.static));
const keybinds = (jar) => {
  const found = [];
  for (const file of classes(jar)) {
    const bytes = fs.readFileSync(file);
    if (!bytes.includes('key.jump') || !bytes.includes('key.sneak')) continue;
    const k = parseClass(bytes);
    for (const method of k.codes) {
      try {
        for (const o of runClinit(k, method.code, true).built) {
          if (typeof o.args?.[0] === 'string' && /^key\.[\w.]+$/.test(o.args[0])) found.push(o.args);
        }
      } catch { /* not a keybind method */ }
    }
  }
  const jump = found.find((a) => a[0] === 'key.jump' && a.some(isCategory));
  const owner = typeof jump.find(isCategory) === 'string' ? null : jump.find(isCategory).static.split('.')[0];
  const keys = {};
  for (const args of found) {
    const cat = args.find((a) => (owner ? a?.static?.split('.')[0] === owner : typeof a === 'string' && a.startsWith('key.categories.')));
    if (!cat) continue;
    const index = args.indexOf(cat);
    const before = args.slice(1, index);
    const after = args.slice(index + 1);
    keys[args[0]] = {
      category: typeof cat === 'string' ? cat.replace('key.categories.', '') : cat.static.split('.').pop().toLowerCase(),
      mouse: before.some((a) => a?.static && /MOUSE$/.test(a.static)),
      code: before.find((a) => typeof a === 'number') ?? null,
      order: after.length === 1 && typeof after[0] === 'number' ? after[0] : 0,
    };
  }
  return keys;
};
// Key names as options.txt stores them, from each era's codes.
const GLFW = { 32: 'space', 39: 'apostrophe', 44: 'comma', 45: 'minus', 46: 'period', 47: 'slash', 59: 'semicolon', 61: 'equal', 91: 'left.bracket', 92: 'backslash', 93: 'right.bracket', 96: 'grave.accent', 256: 'escape', 257: 'enter', 258: 'tab', 259: 'backspace', 260: 'insert', 261: 'delete', 262: 'right', 263: 'left', 264: 'down', 265: 'up', 266: 'page.up', 267: 'page.down', 268: 'home', 269: 'end', 280: 'caps.lock', 281: 'scroll.lock', 282: 'num.lock', 283: 'print.screen', 284: 'pause', 340: 'left.shift', 341: 'left.control', 342: 'left.alt', 343: 'left.win', 344: 'right.shift', 345: 'right.control', 346: 'right.alt', 347: 'right.win', 348: 'menu' };
const glfw = (code) => code >= 65 && code <= 90 ? String.fromCharCode(code + 32) : code >= 48 && code <= 57 ? String.fromCharCode(code) : code >= 290 && code <= 314 ? `f${code - 289}` : code >= 320 && code <= 329 ? `keypad.${code - 320}` : GLFW[code];
const SDL = { 40: 'enter', 41: 'escape', 42: 'backspace', 43: 'tab', 44: 'space', 45: 'minus', 46: 'equal', 47: 'left.bracket', 48: 'right.bracket', 49: 'backslash', 51: 'semicolon', 52: 'apostrophe', 53: 'grave.accent', 54: 'comma', 55: 'period', 56: 'slash', 57: 'caps.lock', 224: 'left.control', 225: 'left.shift', 226: 'left.alt', 227: 'left.win', 228: 'right.control', 229: 'right.shift', 230: 'right.alt', 231: 'right.win' };
const sdl = (code) => code >= 4 && code <= 29 ? String.fromCharCode(code + 93) : code >= 30 && code <= 38 ? String(code - 29) : code === 39 ? '0' : code >= 58 && code <= 69 ? `f${code - 57}` : SDL[code];
const name = (entry, scheme) => {
  if (entry.code === null) return 'key.keyboard.unknown';
  if (entry.mouse) {
    const buttons = scheme === 'sdl' ? { 1: 'left', 2: 'middle', 3: 'right' } : { 0: 'left', 1: 'right', 2: 'middle' };
    return `key.mouse.${buttons[entry.code] ?? entry.code + (scheme === 'sdl' ? 0 : 1)}`;
  }
  const key = scheme === 'sdl' ? sdl(entry.code) : glfw(entry.code);
  if (!key) throw new Error(`unknown ${scheme} code ${entry.code}`);
  return `key.keyboard.${key}`;
};

const matrix = {};
for (const id of VERSIONS) {
  matrix[id] = keybinds(await clientJar(id));
  console.log(id, Object.keys(matrix[id]).length);
}
const newest = VERSIONS[VERSIONS.length - 1];
const lastGlfw = '26.2';
const enLang = JSON.parse(execFileSync('unzip', ['-p', await clientJar(newest), 'assets/minecraft/lang/en_us.json']));
const index = await (await fetch((await meta(newest)).assetIndex.url, UA)).json();
const esHash = index.objects['minecraft/lang/es_es.json'].hash;
const esLang = await (await fetch(`https://resources.download.minecraft.net/${esHash.slice(0, 2)}/${esHash}`, UA)).json();
const GROUPS = ['movement', 'misc', 'multiplayer', 'gameplay', 'inventory', 'creative', 'spectator', 'debug'];
const rows = [];
for (const key of Object.keys(matrix[newest])) {
  if (SKIP.test(key)) continue;
  const present = VERSIONS.filter((v) => matrix[v][key]);
  const first = present[0];
  const entry = matrix[lastGlfw][key] ?? matrix[newest][key];
  const scheme = matrix[lastGlfw][key] ? 'glfw' : 'sdl';
  const label = (lang) => lang[key] ?? key;
  rows.push({
    key: `key_${key}`,
    group: matrix[newest][key].category,
    order: matrix[newest][key].order,
    english: label(enLang),
    spanish: label(esLang),
    default: name(entry, scheme),
    // swapOffhand is written as swapHands before 1.16 (since 1.9).
    since: key === 'key.swapOffhand' ? '1.9' : first === VERSIONS[0] ? null : first,
  });
}
for (const row of rows) if (!GROUPS.includes(row.group)) throw new Error(`group ${row.group}`);
const quote = (s) => JSON.stringify(s);
let rust = '//! Generated by scripts/minecraft/keybinds-build.mjs from Mojang\'s client jars\n';
rust += `//! (${VERSIONS.join(', ')}). Vanilla keybinds in the in-game order.\n`;
rust += 'use super::Keybind;\n\n';
rust += '/// Keybind categories in the order of the game\'s Key Binds screen.\n';
rust += 'pub const GROUPS: &[(&str, &str, &str)] = &[\n';
for (const g of GROUPS) rust += `    (${quote(g)}, ${quote(enLang[`key.category.minecraft.${g}`])}, ${quote(esLang[`key.category.minecraft.${g}`])}),\n`;
rust += '];\n\npub const KEYBINDS: &[Keybind] = &[\n';
for (const r of rows) {
  rust += `    Keybind {\n        key: ${quote(r.key)},\n        group: ${quote(r.group)},\n        order: ${r.order},\n        english: ${quote(r.english)},\n        spanish: ${quote(r.spanish)},\n        default: ${quote(r.default)},\n        since: ${r.since ? `Some(${quote(r.since)})` : 'None'},\n    },\n`;
}
rust += '];\n\n/// Minecraft\'s own key names (`key.keyboard.left.shift` → Left Shift).\n';
rust += 'pub const KEY_NAMES: &[(&str, &str, &str)] = &[\n';
for (const k of Object.keys(enLang).filter((k) => /^key\.(keyboard|mouse)\./.test(k)).sort()) {
  rust += `    (${quote(k)}, ${quote(enLang[k])}, ${quote(esLang[k] ?? enLang[k])}),\n`;
}
rust += '];\n';
const button = (lang, fallback) => (lang['key.mouse'] ?? fallback).replace('%1$s', '%s').replace('%s$s', '%s');
rust += `/// Other mouse buttons; \`%s\` is the number.\npub const MOUSE_BUTTON: (&str, &str) = (${quote(button(enLang, 'Button %s'))}, ${quote(button(esLang, 'Botón %s'))});\n`;
fs.writeFileSync(output, rust);
console.log('keybinds', rows.length, 'groups', GROUPS.map((g) => `${g}=${rows.filter((r) => r.group === g).length}`).join(' '));
