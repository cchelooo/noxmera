import test from 'node:test';
import assert from 'node:assert/strict';
import {fixture,OWNER,FRIEND} from './fixture.mjs';
import {manifest,digest} from '../src/common.mjs';
import {Bucket} from './r2-fixture.mjs';

test('modpack configuration is negotiated, authorized, chunk-verified and blocked for older clients',async()=>{
  const f=await fixture(),owner=await f.login(OWNER),friend=await f.login(FRIEND),id=await f.create(owner);
  assert.deepEqual((await f.request('pack-capabilities',owner)).value,{enabled:true});
  const first=await f.publish(id,owner),value=structuredClone(first.value.manifest);
  value.revision=2;
  const payload=new TextEncoder().encode('// shared modpack script'),hash=await digest(payload);
  const file={name:'kubejs/server_scripts/main.js',size:payload.length,sha1:'b'.repeat(40),sha256:hash,chunks:[{sha256:hash,size:payload.length}]};
  value.content={resource_packs:[],servers:[],active_resource_packs:[],pack_files:[file,{name:'config/empty.txt',size:0,sha1:'c'.repeat(40),sha256:await digest(new Uint8Array()),chunks:[]}]};
  assert.equal((await f.request(`instances/${id}/content`,owner,value)).status,400);
  assert.equal((await f.request(`instances/${id}/pack`,friend,value)).status,403);
  assert.equal((await f.request(`instances/${id}/pack`,owner,value)).status,409);
  assert.equal(f.db.prepare('SELECT revision FROM instances WHERE id=?').get(id).revision,1);
  assert.equal((await f.request(`instances/${id}/chunks/${hash}`,owner,payload,'PUT')).status,200);
  assert.equal((await f.request(`instances/${id}/pack`,owner,value)).status,200);
  assert.deepEqual((await f.request(`instances/${id}/pack`,friend)).value.manifest,value);
  for(const endpoint of [`instances/${id}`,`instances/${id}/content`]) {
    const result=await f.request(endpoint,friend);assert.equal(result.status,409);assert.match(result.value.error,/Update the launcher/);
  }
  const legacy=structuredClone(first.value.manifest);legacy.revision=3;
  assert.equal((await f.request(`instances/${id}/publish`,owner,legacy)).status,409);
  const content=structuredClone(value);content.revision=3;delete content.content.pack_files;
  assert.equal((await f.request(`instances/${id}/content`,owner,content)).status,409);
  const remove=structuredClone(content);
  remove.content.pack_files=[];
  assert.equal((await f.request(`instances/${id}/pack`,owner,remove)).status,200);
  const older=await f.request(`instances/${id}/content`,friend);
  assert.equal(older.status,200);assert.equal(Object.hasOwn(older.value.manifest.content,'pack_files'),false);
  f.db.close();
});

test('modpack paths, collisions, empty files, counts and total bytes remain bounded',()=>{
  const file=name=>({name,size:1,sha1:'a'.repeat(40),sha256:'b'.repeat(64),chunks:[{sha256:'b'.repeat(64),size:1}]});
  const base={schema:1,instance_id:'a'.repeat(32),revision:1,name:'Pack',minecraft:'1.21.1',loader:null,loader_version:null,mods:[],content:{resource_packs:[],servers:[],active_resource_packs:[],pack_files:[]}};
  for(const name of ['config/../accounts.json','config\\outside.txt','/config/file.json','config/C:/file','config/.hidden','config/tokens.json','config/AUX.txt','config/session.lock','saves/world/level.dat','accounts.json','options.txt','instance.json','logs/latest.log','mods/extra.jar','config/file.']) {
    const value=structuredClone(base);value.content.pack_files=[file(name)];assert.throws(()=>manifest(value,true,true),undefined,name);
  }
  for(const names of [['config/a.json','config/a.json'],['config/A.json','config/a.json'],['config/dir','config/dir/file.json'],['config/Dir/a.json','config/dir/b.json']]) {
    const value=structuredClone(base);value.content.pack_files=names.map(file);assert.throws(()=>manifest(value,true,true));
  }
  for(const name of ['config/a.json','defaultconfigs/a.toml','kubejs/server_scripts/main.js','scripts/recipes.zs','datapacks/a.zip','shaderpacks/a.zip']) {
    const value=structuredClone(base);value.content.pack_files=[file(name)];assert.doesNotThrow(()=>manifest(value,true,true));
  }
  const most=structuredClone(base);most.content.pack_files=Array.from({length:16384},(_,i)=>file(`kubejs/${i}.js`));assert.doesNotThrow(()=>manifest(most,true,true),'Large packs such as Craftoria fit');
  const tooMany=structuredClone(base);tooMany.content.pack_files=Array.from({length:16385},(_,i)=>file(`config/${i}.json`));assert.throws(()=>manifest(tooMany,true,true));
  const tooLarge=structuredClone(base),large=file('config/a.json');large.size=512*1024*1024+1;tooLarge.content.pack_files=[large];assert.throws(()=>manifest(tooLarge,true,true));
  const empty=structuredClone(base);empty.content.pack_files=[{...file('config/empty.txt'),size:0,chunks:[]}];assert.doesNotThrow(()=>manifest(empty,true,true));
  empty.content.pack_files[0].chunks=[{sha256:'b'.repeat(64),size:1}];assert.throws(()=>manifest(empty,true,true));
});

test('oversized modpack metadata is rejected before GitHub or D1 publication',async()=>{
  const f=await fixture(),owner=await f.login(OWNER),id=await f.create(owner);
  const file=i=>({name:`config/${'a'.repeat(240)}/${'b'.repeat(220)}-${i}.json`,size:0,sha1:'a'.repeat(40),sha256:'b'.repeat(64),chunks:[]});
  const value={schema:1,instance_id:id,revision:1,name:'Pack',minecraft:'1.21.1',loader:'fabric',loader_version:'0.16.10',mods:[],content:{resource_packs:[],servers:[],active_resource_packs:[],pack_files:Array.from({length:16384},(_,i)=>file(i))}};
  const result=await f.request(`instances/${id}/pack`,owner,value);
  assert.equal(result.status,413);assert.equal(f.commits.length,0);
  assert.equal(f.db.prepare('SELECT revision FROM instances WHERE id=?').get(id).revision,0);
  f.db.close();
});

test('large modpack manifests live in R2, keep D1 rows small and leave with retirement',async()=>{
  const f=await fixture(),owner=await f.login(OWNER),friend=await f.login(FRIEND),id=await f.create(owner);
  const first=await f.publish(id,owner);assert.equal(first.status,200);
  assert.ok(f.db.prepare('SELECT manifest FROM instances WHERE id=?').get(id).manifest.startsWith('{'),'GitHub storage keeps inline manifests');
  const bucket=f.env.GLOBAL_BUCKET=new Bucket(),commits=f.commits.length,empty=await digest(new Uint8Array());
  const value=structuredClone(first.value.manifest);value.revision=2;
  value.content={resource_packs:[],servers:[],active_resource_packs:[],pack_files:Array.from({length:6000},(_,i)=>({name:`kubejs/data/${String(i).padStart(5,'0')}.js`,size:0,sha1:'c'.repeat(40),sha256:empty,chunks:[]}))};
  const published=await f.request(`instances/${id}/pack`,owner,value);assert.equal(published.status,200,JSON.stringify(published.value));
  const row=f.db.prepare('SELECT manifest,github_path FROM instances WHERE id=?').get(id);
  assert.equal(row.manifest,`r2:${row.github_path}`,'D1 keeps only the pointer');
  assert.ok(row.github_path.startsWith(`${id}/manifests/2-`)&&bucket.objects.has(row.github_path));
  assert.equal(f.commits.length,commits,'R2 manifests never write to the public repository');
  assert.deepEqual((await f.request(`instances/${id}/pack`,friend)).value.manifest,value);
  assert.equal((await f.request('catalog')).value.entries[0].mod_count,1,'Catalog never needs the manifest');
  f.db.prepare('UPDATE instances SET github_path=? WHERE id=?').run(`${id}/manifests/other.json`,id);
  assert.equal((await f.request(`instances/${id}/pack`,friend)).status,503,'A pointer must match its fenced location');
  f.db.prepare('UPDATE instances SET github_path=? WHERE id=?').run(row.github_path,id);
  assert.equal((await f.request(`instances/${id}`,owner,undefined,'DELETE')).status,200);
  await (await import('../src/cleanup.mjs')).cleanOne(f.env,id);
  assert.equal([...bucket.objects.keys()].some(key=>key.startsWith(`${id}/`)),false,'Retirement removes manifests with the prefix');
  f.db.close();
});
