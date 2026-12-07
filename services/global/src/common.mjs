export const CHUNK = 4 * 1024 * 1024;
export const JSON_LIMIT = 1024 * 1024;
// Large modpack manifests (thousands of config/script files); matches the launcher.
export const MANIFEST_LIMIT = 8 * 1024 * 1024;
export const MAX_PACK_FILES = 16384;
export class HttpError extends Error {
  constructor(status, message, retryAfter) { super(message); this.status = status; this.retryAfter=retryAfter; }
}
export const fail = (status, message) => { throw new HttpError(status, message); };
export const now = () => Math.floor(Date.now() / 1000);
export const hex = bytes => [...new Uint8Array(bytes)].map(byte => byte.toString(16).padStart(2, '0')).join('');
export const random = bytes => hex(crypto.getRandomValues(new Uint8Array(bytes)));
export const digest = async bytes => hex(await crypto.subtle.digest('SHA-256', bytes));
export function identifier(value, length = 32) {
  if (typeof value !== 'string' || value.length !== length || !/^[a-f0-9]+$/.test(value)) fail(400, 'Invalid identifier');
  return value;
}
export function identity(value) {
  identifier(value?.uuid);
  if (typeof value.name !== 'string' || !/^[A-Za-z0-9_]{1,16}$/.test(value.name)) fail(400, 'Invalid Minecraft identity');
  return {uuid: value.uuid, name: value.name};
}
export function keys(value, allowed) {
  if (!value || typeof value !== 'object' || Array.isArray(value) || Object.keys(value).some(key => !allowed.includes(key))) fail(400, 'Unsupported fields');
}
export function integer(value, min = 0, max = Number.MAX_SAFE_INTEGER) {
  if (!Number.isSafeInteger(value) || value < min || value > max) fail(400, 'Invalid number');
  return value;
}
export function portable(value) {
  if (typeof value !== 'string' || !value || new TextEncoder().encode(value).length > 255 || /[\x00-\x1f<>:"/\\|?*]/.test(value) || /[ .]$/.test(value) || value === '.' || value === '..' || /^(con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)/i.test(value)) fail(400, 'Invalid filename');
  return value;
}
export function metadata(value) {
  portable(value.name); portable(value.minecraft);
  if (!(value.loader == null && value.loader_version == null) && !(value.loader === 'vanilla' && value.loader_version == null)) {
    if (!['fabric','quilt','forge','neoforge'].includes(value.loader)) fail(400, 'Invalid modloader');
    portable(value.loader_version);
  }
}
const PACK_ROOTS = ['config','defaultconfigs','kubejs','scripts','datapacks','global_packs','openloader','paxi','resources','patchouli_books','fancymenu_data','shaderpacks'];
function packPath(name) {
  if(typeof name!=='string' || new TextEncoder().encode(name).length>512) fail(400,'Invalid modpack path');
  const parts=name.split('/');
  if(parts.length<2 || parts.length>17 || !PACK_ROOTS.includes(parts[0])) fail(400,'Invalid modpack path');
  for(const part of parts) {portable(part);const lower=part.toLowerCase();if(lower.startsWith('.') || lower.startsWith('noxmera-') || ['accounts.json','credentials.json','tokens.json','session.lock'].includes(lower)) fail(400,'Private modpack path');}
}
export function manifest(value, extended = false, pack = false) {
  keys(value, ['schema','instance_id','revision','name','minecraft','loader','loader_version','mods', ...(extended ? ['content'] : [])]);
  if (value.schema !== 1) fail(400, 'Unsupported manifest schema');
  identifier(value.instance_id); integer(value.revision, 1); metadata(value);
  if (!Array.isArray(value.mods) || value.mods.length > 2048) fail(400, 'Too many mods');
  let total = 0;
  const groups = [[value.mods,false]];
  if (extended && Object.hasOwn(value,'content')) {
    const content=value.content;
    keys(content,['resource_packs','servers','active_resource_packs','default_server',...(pack ? ['pack_files'] : [])]);
    if (!Array.isArray(content.resource_packs) || content.resource_packs.length>256 || !Array.isArray(content.servers) || content.servers.length>128 || !Array.isArray(content.active_resource_packs)) fail(400,'Invalid shared content');
    const addresses=new Set();
    for(const server of content.servers) {
      keys(server,['name','address']);
      if(typeof server.name!=='string' || server.name!==server.name.trim() || !server.name || [...server.name].length>128 || /[\x00-\x1f\x7f-\x9f]/.test(server.name) || typeof server.address!=='string' || server.address.length>255) fail(400,'Invalid shared server');
      let match;
      if(server.address.startsWith('[')) {
        match=/^\[([0-9a-fA-F:.]+)\](?::(\+?\d+))?$/.exec(server.address);
        try {if(!match) throw new Error(); new URL(`http://[${match[1]}]`);} catch {fail(400,'Invalid shared server');}
      } else {match=/^([a-zA-Z0-9._-]+)(?::(\+?\d+))?$/.exec(server.address);}
      if(!match || match[2]!==undefined && (!Number.isInteger(Number(match[2])) || Number(match[2])<1 || Number(match[2])>65535)) fail(400,'Invalid shared server');
      const key=server.address.toLowerCase(); if(addresses.has(key)) fail(400,'Duplicate shared server'); addresses.add(key);
    }
    // The server new copies list first; it must be one of the shared servers.
    if(Object.hasOwn(content,'default_server') && !content.servers.some(server=>server.address===content.default_server)) fail(400,'Invalid default server');
    const active=new Set();
    for(const reference of content.active_resource_packs) {
      if(typeof reference!=='string') fail(400,'Invalid resource pack order');
      const name=reference.startsWith('file/') ? reference.slice(5) : reference;
      if(active.has(name) || !content.resource_packs.some(file=>file.name===name)) fail(400,'Invalid resource pack order'); active.add(name);
    }
    groups.push([content.resource_packs,true]);
    if(Object.hasOwn(content,'pack_files')) {
      if(!Array.isArray(content.pack_files) || content.pack_files.length>MAX_PACK_FILES) fail(400,'Too many modpack files');
      const paths=new Map();
      for(const file of content.pack_files) {
        packPath(file?.name);const parts=file.name.split('/');
        for(let i=1;i<=parts.length;i++) {
          const path=parts.slice(0,i).join('/'),key=path.toLowerCase(),directory=i<parts.length,old=paths.get(key);
          if(old && (old.path!==path || !directory || !old.directory)) fail(400,'Conflicting modpack paths');
          paths.set(key,{path,directory});
        }
      }
      groups.push([content.pack_files,false,true]);
    }
  }
  for (const [files,resource,packFiles=false] of groups) { const names = new Set(); for (const file of files) {
    keys(file, ['name','size','sha1','sha256','chunks']); if(packFiles) packPath(file.name); else portable(file.name);
    if (!packFiles && (resource ? !file.name.endsWith('.zip') : !file.name.endsWith('.jar') && !file.name.endsWith('.jar.disabled'))) fail(400, 'Invalid shared file type');
    if (names.has(file.name.toLowerCase())) fail(400, 'Duplicate mod filename');
    names.add(file.name.toLowerCase()); integer(file.size, packFiles ? 0 : 1, 512 * 1024 * 1024);
    identifier(file.sha1, 40); identifier(file.sha256, 64); total += file.size;
    if (!Array.isArray(file.chunks) || (!file.chunks.length !== (packFiles && file.size===0)) || file.chunks.length > 128) fail(400, 'Invalid chunks');
    let bytes = 0;
    for (const [index, part] of file.chunks.entries()) {
      keys(part, ['sha256','size']); identifier(part.sha256, 64); integer(part.size, 1, CHUNK);
      if (index + 1 < file.chunks.length && part.size !== CHUNK) fail(400, 'Invalid chunk boundary');
      bytes += part.size;
    }
    if (bytes !== file.size) fail(400, 'Chunk sizes do not match');
  }}
  if (total > 8 * 1024 * 1024 * 1024) fail(400, 'Global instance exceeds 8 GiB');
  return value;
}
export async function bytes(request, limit) {
  // Response bodies may already be decoded while their headers still describe
  // the compressed wire representation. Bound the stream itself in both cases;
  // an exact advertised byte count only applies to incoming request bodies.
  const advertised = request instanceof Request ? request.headers.get('Content-Length') : null;
  if (advertised !== null && (!/^\d+$/.test(advertised) || Number(advertised) > limit)) fail(413, 'Request too large');
  const reader = request.body?.getReader(); const chunks = []; let size = 0;
  if (reader) {
    try {
      for (;;) { const {done, value} = await reader.read(); if (done) break;
        size += value.byteLength; if (size > limit) { await reader.cancel(); fail(413, 'Request too large'); }
        chunks.push(value);
      }
    } finally { reader.releaseLock(); }
  }
  if (advertised !== null && size !== Number(advertised)) fail(400, 'Incomplete request');
  const result = new Uint8Array(size); let offset = 0;
  for (const chunk of chunks) { result.set(chunk, offset); offset += chunk.byteLength; }
  return result;
}
export async function json(request, limit = JSON_LIMIT) {
  try { return JSON.parse(new TextDecoder('utf-8', {fatal:true}).decode(await bytes(request, limit))); }
  catch (error) { if (error instanceof HttpError) throw error; fail(400, 'Invalid JSON'); }
}
export function reply(value, status = 200) {
  return Response.json(value, {status, headers:{'Cache-Control':'no-store', 'X-Content-Type-Options':'nosniff'}});
}
export function outbound(env, url, options) {
  return typeof env.OUTBOUND_FETCH === 'function' ? env.OUTBOUND_FETCH(url, options) : fetch(url, options);
}
