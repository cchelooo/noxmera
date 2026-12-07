// Lists Modrinth Fabric files whose version string matches each audited reference.
import { readFileSync } from "node:fs";
import { join } from "node:path";
const meta = process.argv[2];
const wanted = {
  sodium: ["0.2.0", "0.4.0-alpha5", "0.4.4", "0.5.13", "0.7.3", "0.8.9", "0.9.2"],
  "sodium-extra": ["0.4.18", "0.3.6", "0.3.7", "0.4.7", "0.5.4", "0.6.0", "0.8.7", "0.9.4"],
  "xaeros-minimap": ["26.6.0"],
  "xaeros-world-map": ["1.47.0"],
  jei: ["30.42.0.236"],
  rei: ["26.2.820"],
  emi: ["1.1.24"],
  "cloth-config": ["26.2.155"],
  mezzconfig: ["0.6.10"],
};
for (const [slug, versions] of Object.entries(wanted)) {
  let list;
  try {
    list = JSON.parse(readFileSync(join(meta, `${slug}.json`), "utf8"));
  } catch {
    console.log(`${slug}: no metadata`);
    continue;
  }
  for (const v of versions) {
    const hits = list.filter(
      (x) =>
        x.loaders.includes("fabric") &&
        (x.version_number.split(/[-+]/).includes(v) || x.version_number.includes(v)),
    );
    for (const h of hits.slice(0, 6)) {
      const f = h.files.find((f) => f.primary) || h.files[0];
      console.log(`${slug}\t${v}\t${h.version_number}\t${h.game_versions.join(",")}\t${f.filename}\t${f.url}`);
    }
    if (!hits.length) console.log(`${slug}\t${v}\tMISSING`);
  }
}
