// Prints the UTF-8 constants of one .class file read from stdin (field names, annotation values,
// literals), one per line. Used to compare config keys between builds without running Java.
// Usage: unzip -p mod.jar path/Options.class | node class-strings.mjs
const chunks = [];
for await (const chunk of process.stdin) chunks.push(chunk);
const b = Buffer.concat(chunks);
if (b.readUInt32BE(0) !== 0xcafebabe) throw new Error("not a class file");
const count = b.readUInt16BE(8);
let at = 10;
for (let i = 1; i < count; i++) {
  const tag = b[at++];
  if (tag === 1) {
    const length = b.readUInt16BE(at);
    console.log(b.subarray(at + 2, at + 2 + length).toString("utf8"));
    at += 2 + length;
  } else if (tag === 5 || tag === 6) {
    at += 8;
    i++;
  } else if ([3, 4, 9, 10, 11, 12, 17, 18].includes(tag)) {
    at += 4;
  } else if (tag === 15) {
    at += 3;
  } else if ([7, 8, 16, 19, 20].includes(tag)) {
    at += 2;
  } else {
    throw new Error(`constant tag ${tag}`);
  }
}
