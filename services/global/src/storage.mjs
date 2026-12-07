// Private R2 objects. Existing GitHub locations remain readable without migration.
import {fail,identifier,random} from './common.mjs';
// D1 rows stop near 2 MB; large modpack manifests live in R2 and the row keeps
// only this pointer. The key is unique per publish and doubles as its fence.
const MANIFEST_POINTER='r2:';
export const CLEANUP_PAGE=1000, CLEANUP_PAGES=10;
export async function putManifest(env,item,value){
  const key=`${identifier(item.id)}/manifests/${value.revision}-${random(8)}.json`;
  const body=new TextEncoder().encode(JSON.stringify(value));
  let object;
  try{object=await env.GLOBAL_BUCKET.put(key,body,{httpMetadata:{contentType:'application/json'},storageClass:'Standard'});}
  catch{fail(503,'R2 could not store the Global manifest');}
  if(!object || object.size!==body.byteLength)fail(503,'R2 did not confirm the Global manifest');
  return {location:key,stored:`${MANIFEST_POINTER}${key}`};
}
export async function getManifest(env,item){
  if(!item.manifest)return null;
  if(!item.manifest.startsWith(MANIFEST_POINTER))return JSON.parse(item.manifest);
  const key=item.manifest.slice(MANIFEST_POINTER.length);
  if(!key.startsWith(`${identifier(item.id)}/manifests/`) || key!==item.github_path)fail(503,'Invalid Global manifest location');
  if(!env.GLOBAL_BUCKET)fail(503,'R2 storage is not available');
  const object=await env.GLOBAL_BUCKET.get(key);
  if(!object)fail(503,'Global manifest is missing');
  try{return JSON.parse(await object.text());}catch{fail(503,'Invalid Global manifest');}
}
export function key(item,name){return `${identifier(item.id)}/${identifier(name,64)}.bin`;}
export async function put(env,item,name,content){
  const nameKey=key(item,name);
  let object;
  try {object=await env.GLOBAL_BUCKET.put(nameKey,content,{sha256:name,httpMetadata:{contentType:'application/octet-stream'},storageClass:'Standard'});}
  catch(error){if(/checksum.*(match|invalid)|sha.?256.*(match|invalid)/i.test(String(error?.message)))fail(400,'Transfer hash does not match');fail(503,'R2 could not confirm the uploaded content');}
  if(!object || object.size!==content.byteLength)fail(503,'R2 did not confirm the uploaded content');
  return {asset_id:0,r2:nameKey};
}
export function descriptor(value,item){
  if(!value.url.startsWith('{'))return null;
  const info=JSON.parse(value.url);
  if(!info.r2)return null;
  const match=new RegExp(`^${identifier(item.id)}/([a-f0-9]{64})\\.bin$`).exec(info.r2);
  if(!match || !Number.isSafeInteger(info.offset)||!Number.isSafeInteger(info.total)||info.offset<0||info.total>16*1024*1024||info.offset+value.size>info.total)fail(503,'Invalid R2 content descriptor');
  return info;
}
export async function download(env,item,value){
  const info=descriptor(value,item);
  if(!info || !env.GLOBAL_BUCKET)fail(503,'R2 storage is not available');
  const object=await env.GLOBAL_BUCKET.get(info.r2,{range:{offset:info.offset,length:value.size}});
  if(!object || object.size!==info.total || !object.body)fail(503,'R2 content is missing or has changed');
  return new Response(object.body,{headers:{'Content-Type':'application/octet-stream','Content-Length':String(value.size),'Cache-Control':'private, no-store','X-Content-Type-Options':'nosniff'}});
}
export async function remove(env,item){
  // A tombstone persists until every object is gone. Never list another prefix.
  const stored=await env.DB.prepare("SELECT 1 AS found FROM chunks WHERE instance_id=? AND url LIKE '%\"r2\":%' LIMIT 1").bind(item.id).first();
  if(!env.GLOBAL_BUCKET){if(stored || env.GLOBAL_STORAGE==='r2')fail(503,'Reconnect R2 to finish Global cleanup');return true;}
  const prefix=`${identifier(item.id)}/`;
  // R2 lists and deletes up to 1,000 keys per call: a large pack (~6k objects)
  // leaves within its own retirement instead of one 1,024-object cron run each.
  for(let page=0;page<CLEANUP_PAGES;page++){
    const listed=await env.GLOBAL_BUCKET.list({prefix,limit:CLEANUP_PAGE});
    if(listed.objects.some(object=>!object.key.startsWith(prefix)))fail(503,'Invalid R2 cleanup prefix');
    if(listed.objects.length)await env.GLOBAL_BUCKET.delete(listed.objects.map(object=>object.key));
    if(!listed.truncated)return true;
  }
  return false;
}
// Batched follower download: one D1 lookup, then the R2 objects streamed back
// to back (never buffered whole). Frame: u32 LE header length, JSON header
// {parts:[{sha256,size}],missing:[hash]}, then each part's bytes in order.
// Missing/non-R2 chunks are listed so the client fetches them individually.
export const DOWNLOAD_PARTS=64, DOWNLOAD_BYTES=16*1024*1024;
export async function downloadBatch(env,item,hashes){
  // GitHub-stored services stream nothing: the client falls back per chunk.
  const rows=env.GLOBAL_BUCKET?(await env.DB.prepare('SELECT sha256,size,url FROM chunks WHERE instance_id=? AND published=1 AND sha256 IN (SELECT value FROM json_each(?))').bind(item.id,JSON.stringify(hashes)).all()).results:[];
  const found=new Map(rows.map(row=>[row.sha256,row]));
  const parts=[],missing=[];let total=0;
  for(const hash of hashes){
    const row=found.get(hash),info=row && descriptor(row,item);
    if(!info){missing.push(hash);continue;}
    total+=row.size;
    if(total>DOWNLOAD_BYTES)fail(413,'Global download batch is too large');
    parts.push({sha256:hash,size:row.size,info});
  }
  const header=new TextEncoder().encode(JSON.stringify({parts:parts.map(({sha256,size})=>({sha256,size})),missing}));
  const prefix=new Uint8Array(4+header.length);
  new DataView(prefix.buffer).setUint32(0,header.length,true);prefix.set(header,4);
  const length=prefix.length+total;
  const {readable,writable}=typeof FixedLengthStream==='function'?new FixedLengthStream(length):new TransformStream();
  const writer=writable.getWriter();
  (async()=>{
    try{
      await writer.write(prefix);
      for(const part of parts){
        const object=await env.GLOBAL_BUCKET.get(part.info.r2,{range:{offset:part.info.offset,length:part.size}});
        if(!object || object.size!==part.info.total || !object.body)throw new Error('R2 content changed');
        const reader=object.body.getReader();let sent=0;
        for(;;){const {done,value}=await reader.read();if(done)break;sent+=value.byteLength;if(sent>part.size)throw new Error('R2 content size changed');await writer.write(value);}
        if(sent!==part.size)throw new Error('R2 content size changed');
      }
      await writer.close();
    }catch(error){
      // A truncated stream fails the client's size/hash checks; nothing partial is trusted.
      console.warn('Global batch download aborted',JSON.stringify({instance_id:item.id}));
      await writer.abort(error).catch(()=>{});
    }
  })();
  return new Response(readable,{headers:{'Content-Type':'application/octet-stream','Content-Length':String(length),'Cache-Control':'private, no-store','X-Content-Type-Options':'nosniff'}});
}
