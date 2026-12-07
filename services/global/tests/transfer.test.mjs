import test from 'node:test';
import assert from 'node:assert/strict';
import {fixture,OWNER,OTHER} from './fixture.mjs';
import {digest} from '../src/common.mjs';
import * as github from '../src/github.mjs';

async function frame(values){
  const parts=await Promise.all(values.map(async value=>({sha256:await digest(value),size:value.length})));
  const metadata=new TextEncoder().encode(JSON.stringify(parts)),size=values.reduce((n,v)=>n+v.length,0);
  const result=new Uint8Array(size+metadata.length+4);let offset=0;
  for(const value of values){result.set(value,offset);offset+=value.length;}
  result.set(metadata,size);new DataView(result.buffer).setUint32(result.length-4,metadata.length,true);
  return {body:result,parts};
}
test('1700 small files share bounded assets and retain individual verified hashes',async()=>{
  const f=await fixture(),owner=await f.login(OWNER),id=await f.create(owner);const chunks=[];
  for(let start=0;start<1700;start+=32){
    const values=Array.from({length:Math.min(32,1700-start)},(_,i)=>new TextEncoder().encode(`config fixture ${start+i}`));
    const batch=await frame(values);chunks.push(...batch.parts);
    const response=await f.request(`instances/${id}/chunk-batches`,owner,batch.body,'POST');assert.equal(response.status,200,JSON.stringify(response.value));
  }
  assert.equal(f.assets.size,54);assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM chunks WHERE instance_id=?').get(id).n,1700);
  const query=await f.request(`instances/${id}/chunks-present`,owner,{hashes:chunks.slice(0,64).map(c=>c.sha256)});assert.equal(query.value.chunks.length,64);
  // One question covers a large pack: 1,700 stored hashes plus unknown ones, up to 2,048.
  const unknown=Array.from({length:348},(_,i)=>i.toString(16).padStart(64,'0'));
  const wide=await f.request(`instances/${id}/chunks-present`,owner,{hashes:[...chunks.map(c=>c.sha256),...unknown]});
  assert.equal(wide.status,200);assert.equal(wide.value.chunks.length,1700);
  assert.equal((await f.request(`instances/${id}/chunks-present`,owner,{hashes:[...chunks.map(c=>c.sha256),...unknown,'f'.repeat(64)]})).status,400,'Above 2,048 hashes');
  const first=chunks[0];f.db.prepare('UPDATE chunks SET published=1 WHERE instance_id=?').run(id);
  assert.equal((await f.request(`instances/${id}/chunks/${first.sha256}`,owner)).status,409,'Old client must request an update rather than write bundle bytes as a mod');
  const location=await f.request(`instances/${id}/chunk-locations/${first.sha256}`,owner);
  assert.equal(location.status,200);const asset=[...f.assets.values()].find(a=>a.browser_download_url===location.value.url);
  assert.equal(await digest(asset.content.subarray(location.value.range.offset,location.value.range.offset+first.size)),first.sha256);
  const duplicate=await frame([new TextEncoder().encode('config fixture 0')]);
  await f.request(`instances/${id}/chunk-batches`,owner,duplicate.body,'POST');assert.equal(f.assets.size,54,'Resume never creates a second asset for verified data');
  f.db.close();
});
test('batch upload checks permission, body digests and immutable standalone promotion',async()=>{
  const f=await fixture(),owner=await f.login(OWNER),other=await f.login(OTHER),id=await f.create(owner);
  const value=new TextEncoder().encode('fixture icon'),batch=await frame([value]);
  assert.equal((await f.request(`instances/${id}/chunk-batches`,other,batch.body,'POST')).status,403);
  const corrupt=batch.body.slice();corrupt[0]^=1;assert.equal((await f.request(`instances/${id}/chunk-batches`,owner,corrupt,'POST')).status,400);assert.equal(f.assets.size,0);
  assert.equal((await f.request(`instances/${id}/chunk-batches`,owner,batch.body,'POST')).status,200);
  const hash=batch.parts[0].sha256;
  await f.publish(id,owner);
  assert.equal((await f.request(`instances/${id}/artwork`,owner,{reference:`custom:${hash}`,expected_revision:1})).status,400,'Artwork must never expose an encoded range descriptor as a URL');
  assert.equal((await f.request(`instances/${id}/chunks/${hash}`,owner,value,'PUT')).status,200);
  assert.equal((await f.request(`instances/${id}/artwork`,owner,{reference:`custom:${hash}`,expected_revision:1})).status,200);
  assert.ok(!f.db.prepare('SELECT url FROM chunks WHERE instance_id=? AND sha256=?').get(id,hash).url.startsWith('{'),'Icons can still be fetched by old clients');
  f.db.close();
});
test('resume creation only reuses an uncommitted owned instance with identical metadata and no other members',async()=>{
  const f=await fixture(),owner=await f.login(OWNER),id=await f.create(owner);
  const metadata={name:'Summer',minecraft:'1.21.1',loader:'fabric',loader_version:'0.16.10'};
  const again=await f.request('instances',owner,metadata,'POST',{'X-Noxmera-Resume':'1'});
  assert.equal(again.value.instance_id,id);assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM instances').get().n,1);
  await f.publish(id,owner);
  assert.notEqual((await f.request('instances',owner,metadata,'POST',{'X-Noxmera-Resume':'1'})).value.instance_id,id);
  f.db.close();
});
test('GitHub quota and permission errors stay distinct without echoing upstream credentials',async()=>{
  for(const [status,headers,message,expected,errors]of [[403,{'x-ratelimit-remaining':'0','x-ratelimit-reset':String(Math.floor(Date.now()/1000)+300)},'API rate limit exceeded',429],[429,{'retry-after':'7200'},'Secondary rate limit',429],[403,{},'Resource not accessible',503],[502,{},'Gateway',503],[422,{},'Validation failed',422,[{code:'too_many',message:'private-fixture-secret'}]]]){
    const env={GITHUB_REPOSITORY:'owner/downloads',GITHUB_TOKEN:'private-fixture-secret',OUTBOUND_FETCH:async()=>Response.json({message:`${message} private-fixture-secret`,errors},{status,headers})};
    await assert.rejects(()=>github.upload(env,{id:'1'.repeat(32),release_id:123},'a'.repeat(64),new Uint8Array([1])),error=>{assert.equal(error.status,expected);assert.ok(!error.message.includes(env.GITHUB_TOKEN));if(expected===429)assert.ok(error.retryAfter>=60);if(headers['retry-after'])assert.equal(error.retryAfter,7200);return true;});
  }
});

test('full 4 MiB batches preserve last-byte offsets and reject excessive frames',async()=>{
  const f=await fixture(),owner=await f.login(OWNER),id=await f.create(owner);
  const values=Array.from({length:4},(_,i)=>new Uint8Array(1024*1024).fill(i+1));
  const batch=await frame(values);
  assert.equal((await f.request(`instances/${id}/chunk-batches`,owner,batch.body,'POST')).status,200);
  assert.equal(f.assets.size,1);
  f.db.prepare('UPDATE chunks SET published=1 WHERE instance_id=?').run(id);
  const last=batch.parts.at(-1),where=await f.request(`instances/${id}/chunk-locations/${last.sha256}`,owner);
  assert.equal(where.value.range.offset,3*1024*1024);assert.equal(where.value.range.total,4*1024*1024);
  const asset=[...f.assets.values()][0];assert.equal(await digest(asset.content.subarray(where.value.range.offset)),last.sha256);
  const tooMany=await frame(Array.from({length:33},(_,i)=>new Uint8Array([i])));
  assert.equal((await f.request(`instances/${id}/chunk-batches`,owner,tooMany.body,'POST')).status,400);
  assert.equal(f.assets.size,1);f.db.close();
});
