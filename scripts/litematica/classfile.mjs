// Minimal Java class reader: constant pool + a symbolic run of <clinit> that
// records `new X(args)` constructions assigned to static fields.
export function parseClass(buf) {
  let p = 0;
  const u1 = () => buf[p++];
  const u2 = () => { const v = buf.readUInt16BE(p); p += 2; return v; };
  const u4 = () => { const v = buf.readUInt32BE(p); p += 4; return v; };
  if (u4() !== 0xcafebabe) throw new Error('not a class');
  u2(); u2();
  const count = u2();
  const cp = [null];
  for (let i = 1; i < count; i++) {
    const tag = u1();
    switch (tag) {
      case 1: { const len = u2(); cp[i] = { tag, value: buf.toString('utf8', p, p + len) }; p += len; break; }
      case 3: cp[i] = { tag, value: buf.readInt32BE(p) }; p += 4; break;
      case 4: cp[i] = { tag, value: buf.readFloatBE(p) }; p += 4; break;
      case 5: cp[i] = { tag, value: Number(buf.readBigInt64BE(p)) }; p += 8; cp[++i] = null; break;
      case 6: cp[i] = { tag, value: buf.readDoubleBE(p) }; p += 8; cp[++i] = null; break;
      case 7: case 8: case 16: case 19: case 20: cp[i] = { tag, a: u2() }; break;
      case 9: case 10: case 11: case 12: case 17: case 18: cp[i] = { tag, a: u2(), b: u2() }; break;
      case 15: cp[i] = { tag, a: u1(), b: u2() }; break;
      default: throw new Error('cp tag ' + tag);
    }
  }
  const utf = (i) => cp[i].value;
  const cls = (i) => utf(cp[i].a);
  const nat = (i) => ({ name: utf(cp[i].a), desc: utf(cp[i].b) });
  const ref = (i) => ({ owner: cls(cp[i].a), ...nat(cp[i].b) });
  u2(); const thisClass = cls(u2()); u2();
  const ifaces = u2(); p += ifaces * 2;
  const skipAttrs = () => { const n = u2(); for (let i = 0; i < n; i++) { u2(); const len = u4(); p += len; } };
  const fields = u2();
  for (let i = 0; i < fields; i++) { u2(); u2(); u2(); skipAttrs(); }
  const methods = u2();
  let clinit = null;
  const codes = [];
  for (let i = 0; i < methods; i++) {
    u2(); const name = utf(u2()); u2();
    const attrs = u2();
    for (let j = 0; j < attrs; j++) {
      const an = utf(u2()); const len = u4(); const start = p;
      if (an === 'Code') {
        p += 4; const codeLen = u4(); const code = buf.subarray(p, p + codeLen);
        codes.push({ name, code });
        if (name === '<clinit>') clinit = code;
      }
      p = start + len;
    }
  }
  return { thisClass, cp, utf, cls, ref, clinit, codes };
}

const argCount = (desc) => {
  const params = desc.slice(1, desc.indexOf(')'));
  let n = 0;
  for (let i = 0; i < params.length; i++) {
    let c = params[i];
    while (c === '[') c = params[++i];
    if (c === 'L') i = params.indexOf(';', i);
    n++;
  }
  return n;
};

/// Returns { statics: {field: value}, built: [objects] }.
// Operand bytes after each opcode (switches and wide handled separately).
const OPERANDS = (() => { const t = new Array(256).fill(0); t[16] = 1; t[17] = 2; t[18] = 1; t[19] = 2; t[20] = 2; for (let i = 21; i <= 25; i++) t[i] = 1; for (let i = 54; i <= 58; i++) t[i] = 1; t[132] = 2; for (let i = 153; i <= 168; i++) t[i] = 2; t[169] = 1; for (let i = 178; i <= 184; i++) t[i] = 2; t[185] = 4; t[186] = 4; t[187] = 2; t[188] = 1; t[189] = 2; t[192] = 2; t[193] = 2; t[197] = 3; t[198] = 2; t[199] = 2; t[200] = 4; t[201] = 4; return t; })();
export function runClinit(k, code = k.clinit, tolerant = false) {
  const statics = {}; const built = [];
  if (!code) return { statics, built };
  const stack = []; const locals = {};
  let pc = 0;
  const s2 = () => { const v = code.readInt16BE(pc); pc += 2; return v; };
  const u2 = () => { const v = code.readUInt16BE(pc); pc += 2; return v; };
  const constant = (i) => {
    const c = k.cp[i];
    if (c.tag === 8) return k.utf(c.a);
    if (c.tag === 7) return { classRef: k.utf(c.a) };
    if ([3, 4, 5, 6].includes(c.tag)) return c.value;
    return { unknown: c.tag };
  };
  while (pc < code.length) {
    const op = code[pc++];
    if (op === 1) stack.push(null);
    else if (op >= 2 && op <= 8) stack.push(op - 3);
    else if (op === 9 || op === 10) stack.push(op - 9);
    else if (op >= 11 && op <= 13) stack.push(op - 11);
    else if (op === 14 || op === 15) stack.push(op - 14);
    else if (op === 16) stack.push(code.readInt8(pc++));
    else if (op === 17) stack.push(s2());
    else if (op === 18) stack.push(constant(code[pc++]));
    else if (op === 19 || op === 20) stack.push(constant(u2()));
    else if (op === 187) { const o = { cls: k.cls(u2()), args: null }; stack.push(o); }
    else if (op === 89) stack.push(stack[stack.length - 1]);
    else if (op === 183 || op === 182 || op === 185 || op === 184) {
      const r = k.ref(u2());
      if (op === 185) pc += 2;
      const n = argCount(r.desc);
      const args = stack.splice(stack.length - n, n);
      const self = op === 184 ? null : stack.pop();
      const ret = r.desc.slice(r.desc.indexOf(')') + 1);
      if (op === 183 && r.name === '<init>') {
        if (self && self.cls && !self.args) { self.args = args; built.push(self); }
      } else if (ret !== 'V') {
        // Builders return themselves; other calls are opaque values.
        if (self && typeof self === 'object' && self.cls && ret === `L${self.cls};`) stack.push(self);
        else if (self && typeof self === 'object' && self.cls && ret.startsWith('L')) { self.calls = (self.calls || []).concat([{ name: r.name, args }]); stack.push(self); }
        else stack.push({ call: `${r.owner}.${r.name}`, args });
      } else if (self && typeof self === 'object' && self.cls) {
        self.calls = (self.calls || []).concat([{ name: r.name, args }]);
      }
    }
    else if (op === 186) { const r = k.cp[u2()]; pc += 2; const d = k.utf(k.cp[r.b].b); const n = argCount(d); stack.splice(stack.length - n, n); stack.push({ indy: true }); }
    else if (op === 178) { const r = k.ref(u2()); stack.push(r.owner === k.thisClass && r.name in statics ? statics[r.name] : { static: `${r.owner}.${r.name}` }); }
    else if (op === 179) { const r = k.ref(u2()); statics[r.name] = stack.pop(); }
    else if (op === 189) { u2(); stack.pop(); stack.push({ array: [] }); }
    else if (op === 188) { pc++; stack.pop(); stack.push({ array: [] }); }
    else if (op === 83 || op === 79 || op === 84 || op === 85 || op === 86) { const v = stack.pop(); const i = stack.pop(); const a = stack.pop(); if (a && a.array) a.array[i] = v; }
    else if (op === 192) pc += 2;
    else if (op === 87) stack.pop();
    else if (op === 88) { stack.pop(); stack.pop(); }
    else if (op >= 75 && op <= 78) locals[op - 75] = stack.pop();
    else if (op === 42 && !(0 in locals)) stack.push({ self: true });
    else if (op >= 42 && op <= 45) stack.push(locals[op - 42]);
    else if (op === 58) locals[code[pc++]] = stack.pop();
    else if (op === 25) stack.push(locals[code[pc++]]);
    else if (op === 177) break;
    else if (op === 180) { const r = k.ref(u2()); stack.pop(); stack.push({ field: r.name }); }
    else if (op === 181) { const r = k.ref(u2()); const v = stack.pop(); const o = stack.pop(); if (o && o.self) statics['this.' + r.name] = v; }
    else if (op === 132) { pc += 2; }
    else if (op === 133 || op === 134 || op === 135 || op === 141 || op === 138 || op === 139) { /* numeric casts keep value */ }
    else if (op === 116) stack.push(-stack.pop());
    else if (tolerant && op >= 153 && op <= 158) { stack.pop(); pc += 2; }
    else if (tolerant && op >= 159 && op <= 166) { stack.pop(); stack.pop(); pc += 2; }
    else if (tolerant && (op === 198 || op === 199)) { stack.pop(); pc += 2; }
    else if (tolerant && op === 167) { pc += 2; }
    else if (tolerant && (op === 170 || op === 171)) { const start = pc - 1; pc = start + 1 + ((4 - ((start + 1) % 4)) % 4); pc += 4; if (op === 170) { const lo = code.readInt32BE(pc); const hi = code.readInt32BE(pc + 4); pc += 8 + (hi - lo + 1) * 4; } else { const n = code.readInt32BE(pc); pc += 4 + n * 8; } stack.pop(); }
    else if (tolerant && op === 196) { const inner = code[pc++]; pc += inner === 132 ? 4 : 2; }
    else if (tolerant) { pc += OPERANDS[op]; }
    else throw new Error(`opcode ${op} at ${pc - 1} in ${k.thisClass}`);
  }
  return { statics, built };
}
