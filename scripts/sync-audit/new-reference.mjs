// Adds a fingerprint reference whose option classes live elsewhere than in existing entries
// (another package or class set), for an audited codec (schema) of that mod. Each outer class
// is taken with all of its nested classes, so exact matching stays strict. Usage:
// node new-reference.mjs <repo> <mod> <schema> <reference> <extractedJarDir> <outer/Class>...
import { createHash } from "node:crypto";
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join, relative, sep } from "node:path";
const [repo, mod, schema, reference, dir, ...outers] = process.argv.slice(2);
const path = join(repo, "crates/noxmera-core/src/mod_settings/fingerprints.json");
const original = readFileSync(path, "utf8");
const list = JSON.parse(original);
const format = (v) => JSON.stringify(v, null, 2).replace(/\n/g, "\r\n") + "\r\n";
if (format(list) !== original) throw new Error("fingerprints.json does not round-trip");
// A new codec (schema) must be implemented in the adapter first; NOXMERA_NEW_SCHEMA=1 allows it.
if (!process.env.NOXMERA_NEW_SCHEMA && !list.some((f) => f.mod === mod && f.schema === schema)) {
  throw new Error(`no ${mod} ${schema}`);
}
if (list.some((f) => f.mod === mod && f.reference === reference)) throw new Error("exists");
const files = [];
const walk = (d) => {
  for (const e of readdirSync(d, { withFileTypes: true })) {
    const p = join(d, e.name);
    if (e.isDirectory()) walk(p);
    else if (e.name.endsWith(".class")) files.push(relative(dir, p).split(sep).join("/"));
  }
};
walk(dir);
const classes = {};
for (const outer of outers) {
  const hits = files.filter((f) => f === `${outer}.class` || f.startsWith(`${outer}$`));
  if (!hits.includes(`${outer}.class`)) throw new Error(`missing ${outer}`);
  for (const name of hits.sort()) {
    classes[name] = createHash("sha256").update(readFileSync(join(dir, name))).digest("hex");
  }
}
const last = list.findLastIndex((f) => f.mod === mod);
list.splice(last + 1, 0, { mod, schema, reference, classes });
writeFileSync(path, format(list));
console.log(`${mod} ${reference}: ${Object.keys(classes).length} classes, schema ${schema}`);
