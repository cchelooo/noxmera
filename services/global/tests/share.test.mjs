import test from 'node:test';
import assert from 'node:assert/strict';
import {fixture, OWNER, FRIEND, OTHER} from './fixture.mjs';
import {Bucket} from './r2-fixture.mjs';
import {CHUNK, digest} from '../src/common.mjs';
import worker from '../src/worker.mjs';
import {GRACE, cleanExpired} from '../src/shares.mjs';

async function setup() {
  const f=await fixture();f.env.GLOBAL_BUCKET=new Bucket();
  return {f,owner:await f.login(OWNER),friend:await f.login(FRIEND)};
}
async function file(path,text) {
  const content=new TextEncoder().encode(text),hash=await digest(content);
  return {content,entry:{path,size:content.length,sha256:hash,chunks:[{sha256:hash,size:content.length}]}};
}
function manifest(files,mods=[]) {
  return {schema:1,name:'Summer',minecraft:'1.21.1',loader:'fabric',loader_version:'0.16.10',mods,files};
}
const MOD={path:'mods/sodium.jar',size:10,sha1:'a'.repeat(40),sha512:'b'.repeat(128),url:'https://cdn.modrinth.com/data/AANobbMI/versions/x/sodium.jar'};
async function raw(f,path,token) {
  return worker.fetch(new Request(`https://global.test/${path}`,{headers:token?{Authorization:`Bearer ${token}`}:{}}),f.env);
}

test('a shared instance is uploaded once, read by link holders and limited to one per player',async()=>{
  const {f,owner,friend}=await setup();
  const config=await file('config/sodium.json','{"quality":"high"}');
  const servers=await file('servers.dat','nbt');
  const value=manifest([config.entry,servers.entry],[MOD]);
  assert.equal((await f.request('shares',null,value)).status,401);
  for(const bad of [
    manifest([config.entry],[{...MOD,url:'https://evil.test/sodium.jar'}]),
    manifest([{...config.entry,path:'saves/world/level.dat'}]),
    manifest([{...config.entry,path:'config/accounts.json'}]),
    manifest([{...config.entry,path:'options.txt'}]),
    manifest([config.entry,config.entry]),
    {...manifest([]),extra:true},
  ]) assert.equal((await f.request('shares',owner,bad)).status,400,JSON.stringify(bad).slice(0,80));
  const created=await f.request('shares',owner,value);
  assert.equal(created.status,201);
  const {token,expires}=created.value;
  assert.match(token,/^[a-f0-9]{32}$/);
  assert.ok(expires-Math.floor(Date.now()/1000)>7190);
  assert.equal((await f.request('shares',owner,value)).status,409,'One shared instance per player');
  assert.equal((await f.request(`shares/${token}`,friend)).status,404,'Not readable until complete');
  assert.deepEqual((await f.request('shares/mine',owner)).value,{token,name:'Summer',expires,ready:false});
  // Uploads: only the owner, only listed chunks, then complete.
  assert.equal((await f.request(`shares/${token}/chunks/${config.entry.sha256}`,friend,config.content,'PUT')).status,404);
  assert.equal((await f.request(`shares/${token}/chunks/${'c'.repeat(64)}`,owner,config.content,'PUT')).status,400);
  assert.equal((await f.request(`shares/${token}/chunks/${config.entry.sha256}`,owner,servers.content,'PUT')).status,400);
  assert.equal((await f.request(`shares/${token}/chunks/${config.entry.sha256}`,owner,config.content,'PUT')).status,200);
  assert.equal((await f.request(`shares/${token}/complete`,owner,{})).status,409,'Every file first');
  assert.equal((await f.request(`shares/${token}/chunks/${servers.entry.sha256}`,owner,servers.content,'PUT')).status,200);
  assert.equal((await f.request(`shares/${token}/complete`,owner,{})).value.ready,true);
  // A link holder reads the manifest and downloads the files.
  assert.equal((await raw(f,`v1/shares/${token}`)).status,401);
  const read=await f.request(`shares/${token}`,friend);
  assert.equal(read.status,200);
  assert.deepEqual({owner:read.value.owner,name:read.value.name},{owner:'Owner',name:'Summer'});
  assert.deepEqual(read.value.manifest,value);
  const chunk=await raw(f,`v1/shares/${token}/chunks/${config.entry.sha256}`,friend);
  assert.equal(chunk.status,200);
  assert.equal(new TextDecoder().decode(await chunk.arrayBuffer()),'{"quality":"high"}');
  // Stopping removes the rows and the stored files; then another share fits.
  assert.equal((await f.request('shares/mine',owner,undefined,'DELETE')).status,200);
  assert.equal((await f.request(`shares/${token}`,friend)).status,404);
  assert.equal(f.env.GLOBAL_BUCKET.objects.size,0);
  assert.equal((await f.request('shares/mine',owner)).value,null);
  assert.equal((await f.request('shares',owner,manifest([],[MOD]))).status,201);
  f.db.close();
});

test('shares expire after two hours, keep files for downloads under way, then the cron removes them',async()=>{
  const {f,owner,friend}=await setup();
  const config=await file('config/a.toml','a=1');
  const {token}=(await f.request('shares',owner,manifest([config.entry]))).value;
  await f.request(`shares/${token}/chunks/${config.entry.sha256}`,owner,config.content,'PUT');
  await f.request(`shares/${token}/complete`,owner,{});
  const time=Math.floor(Date.now()/1000);
  f.db.prepare('UPDATE shares SET expires=? WHERE token=?').run(time-1,token);
  assert.equal((await f.request(`shares/${token}`,friend)).status,404,'The link stops opening');
  assert.equal((await raw(f,`v1/shares/${token}/chunks/${config.entry.sha256}`,friend)).status,200,'A download under way can finish');
  assert.equal((await f.request('shares/mine',owner)).value,null);
  await cleanExpired(f.env);
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM shares').get().n,1,'Kept during the grace period');
  f.db.prepare('UPDATE shares SET expires=? WHERE token=?').run(time-GRACE-1,token);
  assert.equal((await raw(f,`v1/shares/${token}/chunks/${config.entry.sha256}`,friend)).status,404);
  await cleanExpired(f.env);
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM shares').get().n,0);
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM share_chunks').get().n,0);
  assert.equal(f.env.GLOBAL_BUCKET.objects.size,0);
  // An expired share does not block a new one, even before the cron runs.
  const second=(await f.request('shares',owner,manifest([config.entry]))).value.token;
  await f.request(`shares/${second}/chunks/${config.entry.sha256}`,owner,config.content,'PUT');
  f.db.prepare('UPDATE shares SET expires=? WHERE token=?').run(time-1,second);
  assert.equal((await f.request('shares',owner,manifest([]))).status,201);
  assert.equal(f.env.GLOBAL_BUCKET.objects.size,0,'The expired share left with its files');
  f.db.close();
});

test('storage limits: 500 MB per share, a total ceiling and six shares an hour',async()=>{
  const {f,owner,friend}=await setup();
  const big=(path)=>({path,size:300*1024*1024,sha256:'d'.repeat(64),chunks:Array.from({length:75},(_,i)=>({sha256:i.toString(16).padStart(64,'0'),size:CHUNK}))});
  assert.equal((await f.request('shares',owner,manifest([big('mods/a.jar'),big('mods/b.jar')]))).status,413);
  f.env.SHARE_TOTAL_BYTES=String(400*1024*1024);
  assert.equal((await f.request('shares',owner,manifest([big('mods/a.jar')]))).status,201);
  assert.equal((await f.request('shares',friend,manifest([big('mods/b.jar')]))).status,507,'Total ceiling reached');
  delete f.env.SHARE_TOTAL_BYTES;
  const other=await f.login(OTHER);
  for(let n=0;n<6;n++) {
    assert.equal((await f.request('shares',other,manifest([]))).status,201);
    await f.request('shares/mine',other,undefined,'DELETE');
  }
  assert.equal((await f.request('shares',other,manifest([]))).status,429);
  f.db.close();
});

test('the share page opens the launcher and reveals nothing about the instance',async()=>{
  const {f,owner}=await setup();
  const {token}=(await f.request('shares',owner,manifest([],[MOD]))).value;
  const response=await raw(f,`s/${token}`);
  assert.equal(response.status,200);
  assert.match(response.headers.get('Content-Security-Policy'),/default-src 'none'/);
  const html=await response.text();
  assert.ok(html.includes(`noxmera://share/${token}`));
  assert.ok(!html.includes('Summer') && !html.includes('Owner'));
  assert.equal((await raw(f,'s/nope')).status,404);
  f.db.close();
});

test('a shared instance carries its icon: a built-in name, or a custom PNG as one more chunk',async()=>{
  const {f,owner,friend}=await setup();
  const png=await file('icon','not really a png');
  const custom={reference:`custom:${png.entry.sha256}`,size:png.content.length};
  for(const icon of [
    {reference:'builtin:minecraft',size:1},
    {reference:'builtin:unknown'},
    {reference:'custom:'+'A'.repeat(64),size:10},
    {reference:custom.reference},
    {...custom,size:256*1024+1},
    {...custom,extra:true},
    'builtin:fabric',
  ]) assert.equal((await f.request('shares',owner,{...manifest([]),icon})).status,400,JSON.stringify(icon));
  const builtin=await f.request('shares',owner,{...manifest([]),icon:{reference:'builtin:fabric'}});
  assert.equal(builtin.status,201);
  assert.equal(builtin.value.ready,true,'A named icon uploads nothing');
  await f.request('shares/mine',owner,undefined,'DELETE');
  const value={...manifest([]),icon:custom};
  const {token,ready}=(await f.request('shares',owner,value)).value;
  assert.equal(ready,false,'The custom icon is uploaded first');
  assert.equal((await f.request(`shares/${token}/complete`,owner,{})).status,409);
  assert.equal((await f.request(`shares/${token}/chunks/${png.entry.sha256}`,owner,png.content,'PUT')).status,200);
  assert.equal((await f.request(`shares/${token}/complete`,owner,{})).value.ready,true);
  assert.deepEqual((await f.request(`shares/${token}`,friend)).value.manifest,value);
  const chunk=await raw(f,`v1/shares/${token}/chunks/${png.entry.sha256}`,friend);
  assert.equal(new TextDecoder().decode(await chunk.arrayBuffer()),'not really a png');
  f.db.close();
});
