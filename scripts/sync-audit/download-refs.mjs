// Downloads exact Modrinth version files and checks their published SHA-512.
// Usage: node download-refs.mjs <metaDir> <outDir> <slug> <version_number>...
import { readFileSync, writeFileSync, existsSync, mkdirSync } from "node:fs";
import { createHash } from "node:crypto";
import { join } from "node:path";
const [meta, out, slug, ...versions] = process.argv.slice(2);
const list = JSON.parse(readFileSync(join(meta, `${slug}.json`), "utf8"));
mkdirSync(join(out, slug), { recursive: true });
for (const v of versions) {
  const hit = list.find((x) => x.version_number === v && x.loaders.includes("fabric"));
  if (!hit) {
    console.log(`MISSING ${slug} ${v}`);
    continue;
  }
  const file = hit.files.find((f) => f.primary) || hit.files[0];
  const target = join(out, slug, file.filename);
  if (!existsSync(target)) {
    const response = await fetch(file.url, { headers: { "User-Agent": "noxmera-dev-audit/1.0" } });
    if (!response.ok) throw new Error(`${file.url}: ${response.status}`);
    const bytes = Buffer.from(await response.arrayBuffer());
    if (createHash("sha512").update(bytes).digest("hex") !== file.hashes.sha512) {
      throw new Error(`hash mismatch ${file.filename}`);
    }
    writeFileSync(target, bytes);
  }
  console.log(`ok ${slug} ${v} -> ${file.filename}`);
}
