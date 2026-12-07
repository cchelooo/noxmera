// Storage transport only: manifests keep their per-file hashes and 4 MiB chunks.
import {CHUNK,fail,HttpError,identifier,integer,keys,digest,json} from './common.mjs';
import * as github from './github.mjs';
import * as storage from './storage.mjs';
export const PAYLOAD=4*1024*1024, HEADER=16*1024, PARTS=32;
const active=new Set();
// Share the existing frame; never fan out more than four R2 requests per batch.
async function putParts(env,item,entries,frame){
  const objects=new Map();let next=0,failed=false,failure;
  const store=async()=>{
    while(!failed && next<entries.length){
      const entry=entries[next++];
      try{
        env.GITHUB_WRITE_SIGNAL?.throwIfAborted();
        objects.set(entry.sha256,await storage.put(env,item,entry.sha256,frame.subarray(entry.offset,entry.offset+entry.size)));
      }catch(error){if(!failed){failed=true;failure=error;}}
    }
  };
  // Drain started puts even on failure, before releasing the lease/gate. A late
  // write must not recreate objects after retirement has cleaned their prefix.
  await Promise.all(Array.from({length:Math.min(4,entries.length)},store));
  if(failed)throw failure;
  return objects;
}
// Each slot holds one bounded frame (≤4 MiB + header) in this isolate. Transfers
// are latency-bound (client → Worker beside D1/R2), so more slots mean more
// throughput; GitHub storage stays serial.
export const MAX_SLOTS=8;
export function settings(env){
  const slots=Number(env.GLOBAL_UPLOAD_SLOTS);
  return {parallel_uploads:env.GLOBAL_BUCKET && Number.isInteger(slots) && slots>=1 && slots<=MAX_SLOTS?slots:1};
}
// One JSON parameter instead of one bound value per hash (D1 allows 100), so a
// large pack asks a few times instead of ~90 sequential 64-hash questions.
export const PRESENT_HASHES=2048;
export async function present(env,request,item) {
  const value=await json(request,PRESENT_HASHES*70+1024);keys(value,['hashes']);
  if(!Array.isArray(value.hashes)||!value.hashes.length||value.hashes.length>PRESENT_HASHES)fail(400,'Invalid chunk query');
  const hashes=[...new Set(value.hashes.map(hash=>identifier(hash,64)))];
  const result=await env.DB.prepare('SELECT sha256,size FROM chunks WHERE instance_id=? AND sha256 IN (SELECT value FROM json_each(?))').bind(item.id,JSON.stringify(hashes)).all();
  return {chunks:result.results};
}
export function location(value,request,item) {
  if(!value.url.startsWith('{'))return value;
  const storage=JSON.parse(value.url);
  if(storage.r2)return {sha256:value.sha256,size:value.size,url:new URL(`/v1/instances/${item.id}/chunk-data/${value.sha256}`,request.url).href};
  return {sha256:value.sha256,size:value.size,url:storage.url,range:{offset:storage.offset,total:storage.total}};
}
export async function putBatch(env,request,item,beforeStore=async()=>{}) {
  if(env.GLOBAL_STORAGE==='r2' && !env.GLOBAL_BUCKET)fail(503,'R2 storage is not connected');
  const time=Date.now();
  for(const gate of active)if(gate.until<=time||gate.signal?.aborted)active.delete(gate);
  if(active.size>=settings(env).parallel_uploads){const until=Math.min(...[...active].map(gate=>gate.until));throw new HttpError(429,'Global is processing another transfer; retry shortly',Math.max(2,Math.min(30,Math.ceil((until-time)/1000))));}
  const gate={until:time+240000,signal:env.GITHUB_WRITE_SIGNAL};active.add(gate);
  try {
    const length=Number(request.headers.get('Content-Length'));
    if(!Number.isSafeInteger(length)||length<5)fail(413,'Invalid transfer size');
    if(length>PAYLOAD+HEADER+4)fail(413,'Update the launcher to publish using Global blocks up to 4 MiB');
    const frame=new Uint8Array(length),reader=request.body?.getReader();let offset=0;
    if(!reader)fail(400,'Missing transfer body');
    try {for(;;){const {done,value}=await reader.read();if(done)break;if(offset+value.length>length)fail(400,'Transfer size changed');frame.set(value,offset);offset+=value.length;}}finally{reader.releaseLock();}
    if(offset!==length)fail(400,'Incomplete transfer');
    const headerLength=new DataView(frame.buffer).getUint32(length-4,true),end=length-4-headerLength;
    if(headerLength<2||headerLength>HEADER||end<1||end>PAYLOAD)fail(400,'Invalid transfer header');
    let entries;try{entries=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(frame.subarray(end,length-4)));}catch{fail(400,'Invalid transfer header');}
    if(!Array.isArray(entries)||!entries.length||entries.length>PARTS)fail(400,'Invalid transfer entries');
    const seen=new Set();let position=0;
    for(const entry of entries){keys(entry,['sha256','size']);identifier(entry.sha256,64);integer(entry.size,1,CHUNK);
      if(seen.has(entry.sha256)||position+entry.size>end)fail(400,'Duplicate or invalid transfer part');seen.add(entry.sha256);
      entry.offset=position;
      // R2 validates its native SHA-256 checksum remotely, outside the Worker CPU budget.
      if(!env.GLOBAL_BUCKET && await digest(frame.subarray(position,position+entry.size))!==entry.sha256)fail(400,'Transfer hash does not match');
      position+=entry.size;
    }
    if(position!==end)fail(400,'Unexpected transfer bytes');
    const hashes=entries.map(entry=>entry.sha256);
    const existing=(await env.DB.prepare(`SELECT sha256,size FROM chunks WHERE instance_id=? AND sha256 IN (${hashes.map(()=>'?').join(',')})`).bind(item.id,...hashes).all()).results;
    for(const old of existing)if(entries.find(entry=>entry.sha256===old.sha256).size!==old.size)fail(409,'Chunk size conflict');
    const missing=entries.filter(entry=>!existing.some(old=>old.sha256===entry.sha256));
    if(missing.length){
      // Descriptor hash binds ordering, sizes and each verified content hash.
      let asset,objects=new Map();
      if(env.GLOBAL_BUCKET){
        objects=await putParts(env,item,missing,frame);
      }else{
        const name=await digest(frame.subarray(end,length-4));
        asset=await github.upload(env,item,name,frame.subarray(0,end));
      }
      await beforeStore();
      // Two SQL statements at most; each stays below D1's 100 bound parameters.
      // Leave room in the invocation budget for authentication and GitHub retries.
      const statements=[];
      for(let start=0;start<missing.length;start+=16){
        const group=missing.slice(start,start+16);
        statements.push(env.DB.prepare(`INSERT INTO chunks(instance_id,sha256,size,asset_id,url) VALUES ${group.map(()=>'(?,?,?,?,?)').join(',')} ON CONFLICT(instance_id,sha256) DO NOTHING`)
          .bind(...group.flatMap(entry=>{
            const stored=objects.get(entry.sha256)??asset;
            return [item.id,entry.sha256,entry.size,stored.asset_id,JSON.stringify(stored.r2?{r2:stored.r2,offset:0,total:entry.size}:{url:stored.url,offset:entry.offset,total:end})];
          })));
      }
      await env.DB.batch(statements);
    }
    return {stored:true};
  }finally{active.delete(gate);}
}
