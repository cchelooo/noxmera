// Adds "structure" (from byte-exact audited JARs) to matching fingerprints.json entries.
// Usage: node merge-structures.mjs <repo> <structures.jsonl>
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
const [repo, jsonl] = process.argv.slice(2);
const path = join(repo, "crates/noxmera-core/src/mod_settings/fingerprints.json");
const original = readFileSync(path, "utf8");
const list = JSON.parse(original);
const format = (v) => JSON.stringify(v, null, 2).replace(/\n/g, "\r\n") + "\r\n";
if (format(list) !== original) throw new Error("fingerprints.json does not round-trip");
const found = new Map();
for (const line of readFileSync(jsonl, "utf8").trim().split("\n")) {
  const r = JSON.parse(line);
  const key = `${r.mod}|${r.reference}`;
  const value = JSON.stringify(r.structure);
  if (found.has(key) && found.get(key) !== value) throw new Error(`conflict ${key}`);
  found.set(key, value);
}
let added = 0;
for (const f of list) {
  const value = found.get(`${f.mod}|${f.reference}`);
  if (!value) {
    console.log(`no audited JAR: ${f.mod} ${f.reference}`);
    continue;
  }
  const structure = JSON.parse(value);
  if (Object.keys(structure).sort().join() !== Object.keys(f.classes).sort().join()) {
    throw new Error(`class set differs: ${f.mod} ${f.reference}`);
  }
  f.structure = structure;
  added++;
}
writeFileSync(path, format(list));
console.log(`structure recorded for ${added}/${list.length} references`);
