// Downloads, for each Minecraft version, the newest build of each Sync mod for one loader
// (a release if there is one) and checks its published SHA-512. Usage:
// node download-branch.mjs <metaDir> <outDir> <loader> <slug,slug,...> <minecraft>...
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
const [meta, out, loader, slugs, ...minecraft] = process.argv.slice(2);
for (const slug of slugs.split(",")) {
  const list = JSON.parse(readFileSync(join(meta, `${slug}.json`), "utf8"));
  mkdirSync(join(out, slug), { recursive: true });
  for (const mc of minecraft) {
    const hits = list
      .filter((x) => x.loaders.includes(loader) && x.game_versions.includes(mc))
      .sort((a, b) => b.date_published.localeCompare(a.date_published));
    const hit = hits.find((h) => h.version_type === "release") || hits[0];
    if (!hit) {
      console.log(`none\t${slug}\t${mc}`);
      continue;
    }
    const file = hit.files.find((f) => f.primary) || hit.files[0];
    const target = join(out, slug, file.filename);
    if (!existsSync(target)) {
      const response = await fetch(file.url, {
        headers: { "User-Agent": "noxmera-dev-audit/1.0" },
      });
      if (!response.ok) throw new Error(`${file.url}: ${response.status}`);
      const bytes = Buffer.from(await response.arrayBuffer());
      if (createHash("sha512").update(bytes).digest("hex") !== file.hashes.sha512) {
        throw new Error(`hash mismatch ${file.filename}`);
      }
      writeFileSync(target, bytes);
    }
    console.log(`ok\t${slug}\t${mc}\t${hit.version_number}\t${file.filename}`);
  }
}
