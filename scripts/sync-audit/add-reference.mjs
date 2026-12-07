// Adds a fingerprint reference for another build of an audited version, using the same
// class list as an existing entry of that mod. Usage:
// node add-reference.mjs <repo> <mod> <existingReference> <newReference> <extractedJarDir>
import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
const [repo, mod, from, reference, dir] = process.argv.slice(2);
const path = join(repo, "crates/noxmera-core/src/mod_settings/fingerprints.json");
const original = readFileSync(path, "utf8");
const list = JSON.parse(original);
const format = (v) => JSON.stringify(v, null, 2).replace(/\n/g, "\r\n") + "\r\n";
if (format(list) !== original) throw new Error("fingerprints.json does not round-trip");
const base = list.find((f) => f.mod === mod && f.reference === from);
if (!base) throw new Error(`no ${mod} ${from}`);
if (list.some((f) => f.mod === mod && f.reference === reference)) throw new Error("exists");
const classes = {};
for (const name of Object.keys(base.classes)) {
  classes[name] = createHash("sha256").update(readFileSync(join(dir, name))).digest("hex");
}
list.splice(list.indexOf(base) + 1, 0, { mod, schema: base.schema, reference, classes });
writeFileSync(path, format(list));
console.log(`${mod} ${reference}: ${Object.keys(classes).length} classes, schema ${base.schema}`);
