import test from 'node:test';
import assert from 'node:assert/strict';
import {fixture,OWNER,OTHER} from './fixture.mjs';
import {Bucket} from './r2-fixture.mjs';
import {digest} from '../src/common.mjs';

async function batch(values){
  const parts=await Promise.all(values.map(async bytes=>({sha256:await digest(bytes),size:bytes.length})));
  const header=new TextEncoder().encode(JSON.stringify(parts)),size=values.reduce((n,v)=>n+v.length,0),body=new Uint8Array(size+header.length+4);let offset=0;
  for(const bytes of values){body.set(bytes,offset);offset+=bytes.length;}
  body.set(header,size);new DataView(body.buffer).setUint32(body.length-4,header.length,true);return {body,parts};
}

async function waitFor(check){
  for(let n=0;!check();n++){assert.ok(n<1000,'R2 operation did not reach its barrier');await new Promise(resolve=>setTimeout(resolve,1));}
}

test('R2 stores at most four parts concurrently and registers only the completed batch',async()=>{
  const f=await fixture(),owner=await f.login(OWNER),id=await f.create(owner);
  const bucket=f.env.GLOBAL_BUCKET=new Bucket(),values=Array.from({length:32},(_,i)=>new TextEncoder().encode(`part-${i}`)),frame=await batch(values);
  const releases=[];let active=0,peak=0,entered=0;
  bucket.beforePut=async()=>{entered++;active++;peak=Math.max(peak,active);await new Promise(resolve=>releases.push(resolve));active--;};
  const uploading=f.request(`instances/${id}/chunk-batches`,owner,frame.body,'POST');
  for(let count=4;count<=32;count+=4){
    await waitFor(()=>entered===count);
    assert.equal(active,4);
    assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM chunks WHERE instance_id=?').get(id).n,0);
    for(const release of releases.splice(0))release();
  }
  assert.equal((await uploading).status,200);
  assert.equal(peak,4);
  assert.equal(bucket.objects.size,32);
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM chunks WHERE instance_id=?').get(id).n,32);
  f.db.close();
});

test('failed parallel R2 writes drain before retirement releases its lease and cleans late objects',async()=>{
  const f=await fixture(),owner=await f.login(OWNER),id=await f.create(owner);
  const bucket=f.env.GLOBAL_BUCKET=new Bucket(),frame=await batch(Array.from({length:12},(_,i)=>new TextEncoder().encode(`failure-${i}`)));
  const releases=[];let entered=0,rejectFirst,rejectLater;
  bucket.beforePut=async()=>{const index=entered++;await new Promise((resolve,reject)=>{if(index===0)rejectFirst=reject;else {releases.push(resolve);if(index===1)rejectLater=reject;}});};
  const uploading=f.request(`instances/${id}/chunk-batches`,owner,frame.body,'POST');
  await waitFor(()=>entered===4);
  rejectFirst(Error('fixture outage'));
  await new Promise(resolve=>setTimeout(resolve,5));
  assert.equal(entered,4,'Do not start more parts after failure');
  assert.equal((await f.request(`instances/${id}/chunk-batches`,owner,frame.body,'POST')).status,429,'Keep gate while started writes are pending');
  assert.equal((await f.request(`instances/${id}`,owner,undefined,'DELETE')).status,200);
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM global_writes WHERE instance_id=?').get(id).n,1);
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM global_cleanup WHERE instance_id=?').get(id).n,1);
  rejectLater(Error('SHA-256 checksum mismatch'));
  for(const release of releases)release();
  assert.equal((await uploading).status,503,'A later failure must not replace the first error');
  assert.equal(entered,4);
  assert.equal(bucket.objects.size,0,'Retirement removes late successful writes');
  for(const table of ['chunks','global_writes','global_cleanup'])assert.equal(f.db.prepare(`SELECT COUNT(*) AS n FROM ${table} WHERE instance_id=?`).get(id).n,0);
  f.db.close();
});
test('private R2 batches enforce publication and roles, read exact chunks and retire only their prefix',async()=>{
  const f=await fixture(),owner=await f.login(OWNER),other=await f.login(OTHER),id=await f.create(owner);
  const bucket=f.env.GLOBAL_BUCKET=new Bucket(),values=[new TextEncoder().encode('first'),new TextEncoder().encode('last chunk')],frame=await batch(values);
  const bad=frame.body.slice();bad[0]^=1;
  assert.equal((await f.request(`instances/${id}/chunk-batches`,owner,bad,'POST')).status,400);
  assert.equal(bucket.objects.has(`${id}/${frame.parts[0].sha256}.bin`),false,'R2 must reject an invalid native checksum');
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM chunks WHERE instance_id=?').get(id).n,0,'A partial batch is never registered');
  const uploaded=await f.request(`instances/${id}/chunk-batches`,owner,frame.body,'POST');assert.equal(uploaded.status,200,JSON.stringify(uploaded.value));
  assert.equal(bucket.objects.size,2);assert.equal(f.assets.size,0,'R2 content never creates a GitHub release asset');
  const hash=frame.parts[1].sha256,path=`instances/${id}/chunk-data/${hash}`;
  assert.equal((await f.request(path,owner)).status,404);
  await f.publish(id,owner);
  f.db.prepare('UPDATE chunks SET published=1 WHERE instance_id=?').run(id);
  const where=await f.request(`instances/${id}/chunk-locations/${hash}`,owner);
  assert.equal(where.value.url,`https://global.test/v1/${path}`);assert.equal(where.value.range,undefined);
  const worker=(await import('../src/worker.mjs')).default;
  const reply=await worker.fetch(new Request(where.value.url,{headers:{Authorization:`Bearer ${owner}`}}),f.env);
  assert.equal(reply.status,200);assert.equal(reply.headers.get('Content-Length'),String(values[1].length));assert.equal(await reply.text(),'last chunk');
  const objectKey=`${id}/${hash}.bin`,objectBytes=bucket.objects.get(objectKey);bucket.objects.delete(objectKey);
  assert.equal((await f.request(path,owner)).status,503,'Missing R2 content returns a bounded service error');
  bucket.objects.set(objectKey,objectBytes);
  await f.request(`instances/${id}/members`,owner,{...OTHER,role:'blocked',expected_revision:1});
  assert.equal((await f.request(path,other)).status,403);
  assert.equal((await f.request(`instances/${id}/chunks/${hash}`,owner)).status,409);
  bucket.objects.set(`${'f'.repeat(32)}/${'a'.repeat(64)}.bin`,new Uint8Array([9]));
  bucket.failDelete=true;
  assert.equal((await f.request(`instances/${id}`,owner,undefined,'DELETE')).status,200);
  assert.ok(f.db.prepare('SELECT 1 FROM global_cleanup WHERE instance_id=?').get(id));
  assert.equal((await f.request(path,owner)).status,404);
  bucket.failDelete=false;
  await (await import('../src/cleanup.mjs')).cleanOne(f.env,id);
  assert.equal(bucket.objects.size,1,'Unrelated prefixes are preserved');
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM chunks WHERE instance_id=?').get(id).n,0);
  f.db.close();
});

test('transfer gates expire and an older request cannot release a newer gate',async()=>{
  const f=await fixture(),owner=await f.login(OWNER),id=await f.create(owner);
  const frames=await Promise.all(['a','b','c'].map(value=>batch([new TextEncoder().encode(value)])));
  let firstRelease,secondRelease,entered=0;
  const firstHold=new Promise(resolve=>firstRelease=resolve),secondHold=new Promise(resolve=>secondRelease=resolve);
  f.env.beforeUpload=async()=>{entered++;await(entered===1?firstHold:secondHold);};
  const first=f.request(`instances/${id}/chunk-batches`,owner,frames[0].body,'POST');
  while(entered<1)await new Promise(resolve=>setTimeout(resolve,1));
  assert.equal((await f.request(`instances/${id}/chunk-batches`,owner,frames[2].body,'POST')).status,429);
  const clock=Date.now;Date.now=()=>clock()+241000;
  try{
    const second=f.request(`instances/${id}/chunk-batches`,owner,frames[1].body,'POST');
    while(entered<2)await new Promise(resolve=>setTimeout(resolve,1));
    firstRelease();assert.equal((await first).status,200);
    assert.equal((await f.request(`instances/${id}/chunk-batches`,owner,frames[2].body,'POST')).status,429,'Old finally must not unlock the current request');
    secondRelease();assert.equal((await second).status,200);
  }finally{Date.now=clock;firstRelease();secondRelease();}
  f.db.close();
});

test('two R2 slots are negotiated separately and a third transfer waits until a slot is released',async()=>{
  const f=await fixture(),owner=await f.login(OWNER),other=await f.login(OTHER),id=await f.create(owner);
  const path=`instances/${id}/transfer-settings`;
  assert.equal((await f.request(path)).status,401);
  assert.equal((await f.request(path,other)).status,403);
  f.env.GLOBAL_UPLOAD_SLOTS='2';
  assert.deepEqual((await f.request(path,owner)).value,{parallel_uploads:1},'GitHub remains serial');
  const bucket=f.env.GLOBAL_BUCKET=new Bucket();
  assert.deepEqual((await f.request(path,owner)).value,{parallel_uploads:2});
  assert.deepEqual((await f.request(`instances/${id}/transfer-capabilities`,owner)).value,{enabled:true},'Old strict clients keep their original response');
  const releases=[],entered=[];
  bucket.beforePut=async key=>{entered.push(key);await new Promise(resolve=>releases.push(resolve));};
  const frames=await Promise.all(['slot-a','slot-b','slot-c'].map(v=>batch([new TextEncoder().encode(v)])));
  const send=i=>f.request(`instances/${id}/chunk-batches`,owner,frames[i].body,'POST');
  const first=send(0),second=send(1);
  const waitFor=async count=>{for(let n=0;entered.length<count;n++){assert.ok(n<1000,'Upload did not enter its slot');await new Promise(resolve=>setTimeout(resolve,1));}};
  await waitFor(2);
  assert.equal((await send(2)).status,429);
  releases[0]();assert.equal((await first).status,200);
  const third=send(2);await waitFor(3);
  releases[1]();releases[2]();
  assert.equal((await second).status,200);assert.equal((await third).status,200);
  f.env.GLOBAL_UPLOAD_SLOTS='8';
  assert.deepEqual((await f.request(path,owner)).value,{parallel_uploads:8});
  for(const invalid of ['0','9','2.5','many']){
    f.env.GLOBAL_UPLOAD_SLOTS=invalid;
    assert.deepEqual((await f.request(path,owner)).value,{parallel_uploads:1},`Rejects ${invalid}`);
  }
  delete f.env.GLOBAL_UPLOAD_SLOTS;
  assert.deepEqual((await f.request(path,owner)).value,{parallel_uploads:1});
  f.db.close();
});

test('configured R2 slots admit that many concurrent transfers before answering 429',async()=>{
  const f=await fixture(),owner=await f.login(OWNER),id=await f.create(owner);
  const bucket=f.env.GLOBAL_BUCKET=new Bucket();f.env.GLOBAL_UPLOAD_SLOTS='6';
  const releases=[],entered=[];
  bucket.beforePut=async key=>{entered.push(key);await new Promise(resolve=>releases.push(resolve));};
  const frames=await Promise.all(Array.from({length:7},(_,i)=>batch([new TextEncoder().encode(`six-${i}`)])));
  const send=i=>f.request(`instances/${id}/chunk-batches`,owner,frames[i].body,'POST');
  const running=Array.from({length:6},(_,i)=>send(i));
  for(let n=0;entered.length<6;n++){assert.ok(n<1000,'Upload did not enter its slot');await new Promise(resolve=>setTimeout(resolve,1));}
  assert.equal((await send(6)).status,429,'A seventh transfer waits for a slot');
  releases.forEach(release=>release());
  for(const response of await Promise.all(running))assert.equal(response.status,200);
  f.db.close();
});

test('retiring a large R2 pack removes thousands of objects within the retirement itself',async()=>{
  const f=await fixture(),owner=await f.login(OWNER),id=await f.create(owner);
  assert.equal((await f.publish(id,owner)).status,200);
  const bucket=f.env.GLOBAL_BUCKET=new Bucket();
  for(let i=0;i<2500;i++)bucket.objects.set(`${id}/${i.toString(16).padStart(64,'0')}.bin`,new Uint8Array([1]));
  bucket.objects.set(`${'e'.repeat(32)}/${'a'.repeat(64)}.bin`,new Uint8Array([2]));
  let lists=0;const list=bucket.list.bind(bucket);bucket.list=options=>{lists++;return list(options);};
  assert.equal((await f.request(`instances/${id}`,owner,undefined,'DELETE')).status,200);
  assert.equal([...bucket.objects.keys()].filter(key=>key.startsWith(`${id}/`)).length,0,'No cron round trips for a ~2.5k object pack');
  assert.equal(lists,3,'1,000 keys per listing');
  assert.equal(bucket.objects.size,1,'Other prefixes stay');
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM global_cleanup WHERE instance_id=?').get(id).n,0);
  f.db.close();
});

test('followers download many published R2 chunks in one streamed frame',async()=>{
  const f=await fixture(),owner=await f.login(OWNER),other=await f.login(OTHER),id=await f.create(owner);
  f.env.GLOBAL_BUCKET=new Bucket();
  const values=Array.from({length:5},(_,i)=>new TextEncoder().encode(`config-${i}-`.repeat(i+1))),frame=await batch(values);
  assert.equal((await f.request(`instances/${id}/chunk-batches`,owner,frame.body,'POST')).status,200);
  await f.publish(id,owner);
  const worker=(await import('../src/worker.mjs')).default;
  const post=(token,hashes)=>worker.fetch(new Request(`https://global.test/v1/instances/${id}/chunk-batch`,{method:'POST',headers:{Authorization:`Bearer ${token}`,'Content-Type':'application/json'},body:JSON.stringify({hashes})}),f.env);
  const hashes=frame.parts.map(part=>part.sha256),unknown='e'.repeat(64);
  assert.equal((await post(other,hashes)).status,200,'Followers may read published content');
  const unpublished=await post(owner,hashes);
  // Unpublished chunks are reported missing instead of streamed.
  f.db.prepare('UPDATE chunks SET published=1 WHERE instance_id=?').run(id);
  const reply=await post(other,[hashes[3],unknown,hashes[0]]);
  assert.equal(reply.status,200);
  const bytes=new Uint8Array(await reply.arrayBuffer());
  assert.equal(Number(reply.headers.get('Content-Length')),bytes.length);
  const length=new DataView(bytes.buffer).getUint32(0,true);
  const header=JSON.parse(new TextDecoder().decode(bytes.subarray(4,4+length)));
  assert.deepEqual(header,{parts:[{sha256:hashes[3],size:values[3].length},{sha256:hashes[0],size:values[0].length}],missing:[unknown]});
  let offset=4+length;
  for(const index of [3,0]){assert.deepEqual(bytes.subarray(offset,offset+values[index].length),values[index]);offset+=values[index].length;}
  assert.equal(offset,bytes.length);
  const early=JSON.parse(new TextDecoder().decode((b=>b.subarray(4,4+new DataView(b.buffer).getUint32(0,true)))(new Uint8Array(await unpublished.arrayBuffer()))));
  assert.equal(early.parts.length,0);assert.equal(early.missing.length,5);
  const bucket=f.env.GLOBAL_BUCKET;delete f.env.GLOBAL_BUCKET;
  const github=new Uint8Array(await (await post(other,hashes)).arrayBuffer());
  assert.deepEqual(JSON.parse(new TextDecoder().decode(github.subarray(4,4+new DataView(github.buffer).getUint32(0,true)))),{parts:[],missing:hashes},'GitHub storage falls back per chunk');
  f.env.GLOBAL_BUCKET=bucket;
  assert.equal((await post(other,[hashes[0],hashes[0]])).status,400);
  assert.equal((await post(other,Array.from({length:65},(_,i)=>i.toString(16).padStart(64,'0')))).status,400);
  await f.request(`instances/${id}/members`,owner,{...OTHER,role:'blocked',expected_revision:1});
  assert.equal((await post(other,hashes)).status,403);
  f.db.close();
});
