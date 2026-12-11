// Shared instances ("Compartir enlace"): any signed-in player shares one
// instance at a time for two hours. Mods from Modrinth are only referenced; the
// launcher uploads configuration and files no catalog has. Storage is bounded
// per share and in total, and the cron removes everything once a share expires.
import {CHUNK,MANIFEST_LIMIT,HttpError,fail,identifier,integer,keys,metadata,portable,now,random,bytes,json,reply} from './common.mjs';
import {CHECKER,expiredPage,language,sharePage} from './share-page.mjs';
import {ASSETS,URLS} from './share-assets.mjs';

export const LIFETIME=2*3600;
// Downloads that already started may finish after the link stops opening.
export const GRACE=600;
export const SHARE_BYTES=500*1024*1024;
const DEFAULT_TOTAL=3*1024*1024*1024;
const MAX_FILES=16384, MAX_MODS=2048, PER_HOUR=6;
// Custom instance icons are normalized 128×128 PNGs (the launcher caps them).
const ICON_BYTES=256*1024;
const BUILTIN_ICON=/^builtin:(minecraft|fabric|forge|neoforge|quilt)$/, CUSTOM_ICON=/^custom:([0-9a-f]{64})$/;
const ROOTS=['mods','resourcepacks','shaderpacks','config','defaultconfigs','kubejs','scripts','datapacks','global_packs','openloader','paxi','resources','patchouli_books','fancymenu_data'];
const total=env=>{const value=Number(env.SHARE_TOTAL_BYTES);return Number.isSafeInteger(value)&&value>0?value:DEFAULT_TOTAL;};
const objectKey=(token,hash)=>`shares/${identifier(token)}/${identifier(hash,64)}`;

function sharePath(name) {
  if(name==='servers.dat') return;
  if(typeof name!=='string' || new TextEncoder().encode(name).length>512) fail(400,'Invalid shared path');
  const parts=name.split('/');
  if(parts.length<2 || parts.length>17 || !ROOTS.includes(parts[0])) fail(400,'Invalid shared path');
  for(const part of parts) {
    portable(part);const lower=part.toLowerCase();
    if(lower.startsWith('.') || lower.startsWith('noxmera-') || ['accounts.json','credentials.json','tokens.json','session.lock'].includes(lower)) fail(400,'Private shared path');
  }
}
// A built-in icon is only named; a custom PNG travels as one chunk named by its hash.
function shareIcon(icon) {
  if(icon===undefined) return 0;
  if(typeof icon?.reference==='string' && BUILTIN_ICON.test(icon.reference)) {keys(icon,['reference']);return 0;}
  keys(icon,['reference','size']);
  if(typeof icon.reference!=='string' || !CUSTOM_ICON.test(icon.reference)) fail(400,'Invalid shared icon');
  return integer(icon.size,1,ICON_BYTES);
}
function validate(value) {
  keys(value,['schema','name','minecraft','loader','loader_version','mods','files','icon']);
  if(value.schema!==1) fail(400,'Unsupported share schema');
  metadata(value);
  if(!Array.isArray(value.mods) || value.mods.length>MAX_MODS || !Array.isArray(value.files) || value.files.length>MAX_FILES) fail(400,'Too many shared files');
  const paths=new Set(),seen=path=>{const key=path.toLowerCase();if(paths.has(key))fail(400,'Duplicate shared path');paths.add(key);};
  for(const mod of value.mods) {
    keys(mod,['path','size','sha1','sha512','url']);sharePath(mod.path);seen(mod.path);
    integer(mod.size,1,512*1024*1024);identifier(mod.sha1,40);identifier(mod.sha512,128);
    let url;try{url=new URL(mod.url);}catch{fail(400,'Invalid shared download');}
    if(url.protocol!=='https:' || url.hostname!=='cdn.modrinth.com' || url.username || url.password) fail(400,'Invalid shared download');
  }
  let size=0;
  for(const file of value.files) {
    keys(file,['path','size','sha256','chunks']);sharePath(file.path);seen(file.path);
    integer(file.size,0,512*1024*1024);identifier(file.sha256,64);
    if(!Array.isArray(file.chunks) || file.chunks.length>128 || (file.size===0)!==(file.chunks.length===0)) fail(400,'Invalid chunks');
    let bytes=0;
    for(const [index,part] of file.chunks.entries()) {
      keys(part,['sha256','size']);identifier(part.sha256,64);integer(part.size,1,CHUNK);
      if(index+1<file.chunks.length && part.size!==CHUNK) fail(400,'Invalid chunk boundary');
      bytes+=part.size;
    }
    if(bytes!==file.size) fail(400,'Chunk sizes do not match');
    size+=file.size;
  }
  if(size>SHARE_BYTES) fail(413,'A shared instance can upload at most 500 MB');
  return size+shareIcon(value.icon);
}
function chunks(manifest) {
  const result=new Map();
  const icon=CUSTOM_ICON.exec(manifest.icon?.reference??'');
  if(icon) result.set(icon[1],manifest.icon.size);
  for(const file of manifest.files) for(const part of file.chunks) {
    if(result.has(part.sha256) && result.get(part.sha256)!==part.size) fail(400,'Conflicting chunk sizes');
    result.set(part.sha256,part.size);
  }
  return result;
}
function bucket(env) {
  if(!env.GLOBAL_BUCKET) fail(503,'Sharing needs the storage bucket');
  return env.GLOBAL_BUCKET;
}
async function removeObjects(env,token) {
  const prefix=`shares/${identifier(token)}/`;
  for(let page=0;page<20;page++) {
    const listed=await bucket(env).list({prefix,limit:1000});
    if(listed.objects.some(object=>!object.key.startsWith(prefix))) fail(503,'Invalid share cleanup prefix');
    if(listed.objects.length) await env.GLOBAL_BUCKET.delete(listed.objects.map(object=>object.key));
    if(!listed.truncated) return;
  }
}
async function remove(env,token) {
  await removeObjects(env,token);
  await env.DB.batch([
    env.DB.prepare('DELETE FROM share_chunks WHERE token=?').bind(token),
    env.DB.prepare('DELETE FROM shares WHERE token=?').bind(token),
  ]);
}
const summary=row=>({token:row.token,name:row.name,expires:row.expires,ready:!!row.ready});

async function create(env,request,account) {
  bucket(env);
  const value=await json(request,MANIFEST_LIMIT);
  const size=validate(value);
  const time=now();
  const existing=await env.DB.prepare('SELECT * FROM shares WHERE owner_uuid=?').bind(account.uuid).first();
  if(existing && existing.expires>time) fail(409,'You are already sharing an instance; stop sharing it first');
  if(existing) await remove(env,existing.token);
  const rate=await env.DB.prepare('INSERT INTO rates(bucket,count,expires) VALUES(?,1,?) ON CONFLICT(bucket) DO UPDATE SET count=count+1 RETURNING count')
    .bind(`share:${account.uuid}:${Math.floor(time/3600)}`,time+7200).first();
  if(rate.count>PER_HOUR) fail(429,'Too many shared instances; try again later');
  const used=await env.DB.prepare('SELECT COALESCE(SUM(bytes),0) AS bytes FROM shares WHERE expires+?>?').bind(GRACE,time).first();
  if(used.bytes+size>total(env)) fail(507,'Sharing is full right now; try again later');
  const token=random(16),expires=time+LIFETIME;
  const result=await env.DB.prepare('INSERT INTO shares(token,owner_uuid,name,bytes,manifest,ready,created,expires) VALUES(?,?,?,?,?,0,?,?) ON CONFLICT(owner_uuid) DO NOTHING')
    .bind(token,account.uuid,value.name,size,JSON.stringify(value),time,expires).run();
  if(result.meta.changes!==1) fail(409,'You are already sharing an instance; stop sharing it first');
  return {token,expires,ready:size===0};
}
async function owned(env,token,account) {
  identifier(token);
  const row=await env.DB.prepare('SELECT * FROM shares WHERE token=? AND owner_uuid=?').bind(token,account.uuid).first();
  if(!row || row.expires<=now()) fail(404,'This shared instance has expired');
  return row;
}
async function putChunk(env,request,token,hash,account) {
  const row=await owned(env,token,account);
  if(row.ready) fail(409,'This shared instance is already complete');
  const wanted=chunks(JSON.parse(row.manifest)).get(identifier(hash,64));
  if(!wanted) fail(400,'Unknown shared chunk');
  const content=await bytes(request,CHUNK);
  if(content.length!==wanted) fail(400,'Chunk size does not match');
  let object;
  try{object=await bucket(env).put(objectKey(token,hash),content,{sha256:hash,httpMetadata:{contentType:'application/octet-stream'}});}
  catch(error){if(/checksum|sha.?256/i.test(String(error?.message)))fail(400,'Transfer hash does not match');fail(503,'Storage could not confirm the shared file');}
  if(!object || object.size!==content.length) fail(503,'Storage could not confirm the shared file');
  await env.DB.prepare('INSERT INTO share_chunks(token,sha256,size) VALUES(?,?,?) ON CONFLICT DO NOTHING').bind(token,hash,content.length).run();
  return {stored:true};
}
async function complete(env,token,account) {
  const row=await owned(env,token,account);
  const wanted=chunks(JSON.parse(row.manifest));
  const stored=(await env.DB.prepare('SELECT sha256,size FROM share_chunks WHERE token=?').bind(token).all()).results;
  if(stored.length!==wanted.size || stored.some(chunk=>wanted.get(chunk.sha256)!==chunk.size)) fail(409,'Upload every shared file first');
  await env.DB.prepare('UPDATE shares SET ready=1 WHERE token=?').bind(token).run();
  return summary({...row,ready:1});
}
// The link opens until it expires and its files stay a little longer for
// downloads already under way. Installing needs a session; the web page (/s/)
// shows what the link installs to anyone who has it.
async function readable(env,token,grace) {
  identifier(token);
  const row=await env.DB.prepare('SELECT shares.*,users.name AS owner_name FROM shares JOIN users ON users.uuid=shares.owner_uuid WHERE token=? AND ready=1').bind(token).first();
  if(!row || row.expires+(grace?GRACE:0)<=now()) fail(404,'This shared instance has expired');
  return row;
}

function html(content,status,nonce) {
  return new Response(content,{status,headers:{'Content-Type':'text/html; charset=utf-8','Cache-Control':'no-store','Vary':'Accept-Language','X-Content-Type-Options':'nosniff','Referrer-Policy':'no-referrer',
    'Content-Security-Policy':`default-src 'none'; style-src 'nonce-${nonce}'; script-src 'nonce-${nonce}'; font-src 'self'; img-src 'self' https://cdn.modrinth.com; connect-src https://api.modrinth.com; base-uri 'none'; form-action 'none'; frame-ancestors 'none'`}});
}
// CurseForge files the launcher downloads separately; a bad list only hides them.
async function manual(env,token,manifest) {
  const file=manifest.files.find(entry=>entry.path===CHECKER);
  if(!file || file.chunks.length!==1 || file.size>1024*1024) return [];
  try {
    const object=await bucket(env).get(objectKey(token,file.chunks[0].sha256));
    const list=JSON.parse(await object.text());
    return Array.isArray(list)?list.slice(0,MAX_MODS):[];
  } catch { return []; }
}
function iconUrl(token,manifest) {
  const reference=manifest.icon?.reference??'';
  if(CUSTOM_ICON.test(reference)) return `/s/${token}/icon`;
  return URLS[BUILTIN_ICON.exec(reference)?.[1]??manifest.loader] ?? URLS.minecraft;
}
// The web page of a link, readable by whoever has it (no session).
export async function page(env,request,token) {
  const lang=language(request.headers.get('Accept-Language')),nonce=random(16);
  try {
    const row=await readable(env,token,false),manifest=JSON.parse(row.manifest);
    return html(sharePage({token,link:`${new URL(request.url).origin}/s/${token}`,lang,name:row.name,owner:row.owner_name,expires:row.expires,now:now(),
      manifest,manual:await manual(env,token,manifest),icon:iconUrl(token,manifest),nonce}),200,nonce);
  } catch(error) {
    if(error instanceof HttpError && [400,404].includes(error.status)) return html(expiredPage({lang,nonce}),404,nonce);
    throw error;
  }
}
export async function icon(env,token) {
  const row=await readable(env,token,false),custom=CUSTOM_ICON.exec(JSON.parse(row.manifest).icon?.reference??'');
  const object=custom && await bucket(env).get(objectKey(token,custom[1]));
  if(!object || !object.body) fail(404,'This shared instance has expired');
  return new Response(object.body,{headers:{'Content-Type':'image/png','Content-Length':String(object.size),'Cache-Control':'private, max-age=3600','X-Content-Type-Options':'nosniff','Content-Security-Policy':"default-src 'none'"}});
}
// Fonts and pictures of the page; their names carry a hash of their content.
export function asset(name) {
  if(!Object.hasOwn(ASSETS,name)) fail(404,'Unknown file');
  const {type,data}=ASSETS[name];
  return new Response(Uint8Array.from(atob(data),char=>char.charCodeAt(0)),{headers:{'Content-Type':type,'Cache-Control':'public, max-age=31536000, immutable','X-Content-Type-Options':'nosniff','Content-Security-Policy':"default-src 'none'; style-src 'unsafe-inline'"}});
}

// Authenticated routes under /v1/shares; null when the path is not a share route.
export async function route(env,request,path,account) {
  if(path==='/v1/shares' && request.method==='POST') return reply(await create(env,request,account),201);
  if(path==='/v1/shares/mine' && request.method==='GET') {
    const row=await env.DB.prepare('SELECT * FROM shares WHERE owner_uuid=? AND expires>?').bind(account.uuid,now()).first();
    return reply(row?summary(row):null);
  }
  if(path==='/v1/shares/mine' && request.method==='DELETE') {
    const row=await env.DB.prepare('SELECT token FROM shares WHERE owner_uuid=?').bind(account.uuid).first();
    if(row) await remove(env,row.token);
    return reply({stopped:true});
  }
  const match=/^\/v1\/shares\/([a-f0-9]{32})(?:\/(complete|chunks\/([a-f0-9]{64})))?$/.exec(path);
  if(!match) return null;
  const [,token,action,hash]=match;
  if(!action && request.method==='GET') {
    const row=await readable(env,token,false);
    return reply({name:row.name,owner:row.owner_name,expires:row.expires,manifest:JSON.parse(row.manifest)});
  }
  if(action==='complete' && request.method==='POST') return reply(await complete(env,token,account));
  if(hash && request.method==='PUT') return reply(await putChunk(env,request,token,hash,account));
  if(hash && request.method==='GET') {
    const row=await readable(env,token,true);
    if(!chunks(JSON.parse(row.manifest)).has(hash)) fail(404,'Unknown shared chunk');
    const object=await bucket(env).get(objectKey(token,hash));
    if(!object || !object.body) fail(404,'This shared instance has expired');
    return new Response(object.body,{headers:{'Content-Type':'application/octet-stream','Content-Length':String(object.size),'Cache-Control':'private, no-store','X-Content-Type-Options':'nosniff'}});
  }
  return null;
}

// Cron: remove shares whose link and download grace are over.
export async function cleanExpired(env) {
  if(!env.GLOBAL_BUCKET) return;
  const rows=(await env.DB.prepare('SELECT token FROM shares WHERE expires+?<=? ORDER BY expires LIMIT 5').bind(GRACE,now()).all()).results;
  for(const row of rows) await remove(env,row.token);
}
