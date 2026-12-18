import test from 'node:test';
import assert from 'node:assert/strict';
import {fixture, OWNER, FRIEND, OTHER} from './fixture.mjs';
import worker from '../src/worker.mjs';
import './curseforge.test.mjs';
import './pack.test.mjs';
import './transfer.test.mjs';
import './r2.test.mjs';
import './server.test.mjs';
import './share.test.mjs';
import './share-page.test.mjs';

test('only the authenticated administrator can retire another publisher pack, with a reviewed revision',async()=>{
  const f=await fixture(),admin=await f.login(OWNER),friend=await f.login(FRIEND),spoof=await f.login({...OTHER,name:OWNER.name});
  assert.deepEqual((await f.request('moderation-capabilities',admin)).value,{can_retire:true});
  assert.deepEqual((await f.request('moderation-capabilities',friend)).value,{can_retire:false});
  assert.equal((await f.request('moderation-capabilities')).status,401);
  await f.request('publishers',admin,{uuid:FRIEND.uuid,enabled:true});
  const id=await f.create(friend,'Friend pack'),other=await f.create(admin);
  await f.publish(id,friend);await f.publish(other,admin);
  await f.request(`instances/${id}/membership`,admin,{installed_revision:1});
  const members=f.db.prepare('SELECT * FROM members WHERE instance_id=?').all(id);
  const path=`instances/${id}/admin-retire`;
  assert.equal((await f.request(`instances/${id}`,admin,undefined,'DELETE')).status,403,'Original owner-only deletion stays owner-only');
  assert.equal((await f.request(path,friend,{expected_revision:1})).status,403,'Approved publisher is not an administrator');
  assert.equal((await f.request(path,spoof,{expected_revision:1})).status,403,'A matching username grants no privileges');
  assert.equal((await f.request(path,admin,{expected_revision:1,uuid:OWNER.uuid})).status,400);
  assert.equal((await f.request(path,admin,{expected_revision:0})).status,400);
  await f.publish(id,friend,2);
  assert.equal((await f.request(path,admin,{expected_revision:1})).status,409,'A newer publication must be reviewed first');
  assert.equal((await f.request(`instances/${id}`,friend)).status,200);
  assert.equal((await f.request(path,admin,{expected_revision:2})).status,200);
  assert.equal((await f.request(`instances/${id}`,friend)).status,404);
  assert.equal((await f.request(`instances/${other}`,admin)).status,200);
  const retired=f.db.prepare('SELECT * FROM instances WHERE id=?').get(id);
  assert.equal(retired.owner_uuid,FRIEND.uuid);assert.equal(retired.published,0);assert.equal(retired.manifest,null);
  assert.deepEqual(f.db.prepare('SELECT * FROM members WHERE instance_id=?').all(id),members);
  assert.equal(f.releases.has(`noxmera-global-${id}`),false);
  assert.equal([...f.repositoryFiles().keys()].some(p=>p.startsWith(`global/${id}/`)),false);
  f.db.close();
});

test('administrator retirement uses durable cleanup and respects active writers',async()=>{
  const f=await fixture(),admin=await f.login(OWNER),friend=await f.login(FRIEND);
  await f.request('publishers',admin,{uuid:FRIEND.uuid,enabled:true});
  const id=await f.create(friend);await f.publish(id,friend);
  f.db.prepare('INSERT INTO global_writes(token,instance_id,expires) VALUES(?,?,?)').run('active',id,Math.floor(Date.now()/1000)+600);
  assert.equal((await f.request(`instances/${id}/admin-retire`,admin,{expected_revision:1})).status,200);
  assert.equal(f.releases.has(`noxmera-global-${id}`),true);
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM global_cleanup WHERE instance_id=?').get(id).n,1);
  f.db.prepare('UPDATE global_writes SET expires=0 WHERE instance_id=?').run(id);
  await scheduled(f);
  assert.equal(f.releases.has(`noxmera-global-${id}`),false);
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM global_cleanup WHERE instance_id=?').get(id).n,0);
  f.db.close();
});

test('shared content is atomic, validated and invisible to strict legacy manifests',async()=>{
  const f=await fixture(),owner=await f.login(OWNER),friend=await f.login(FRIEND);
  const id=await f.create(owner);
  assert.equal((await f.request('content-capabilities',owner)).value.enabled,true);
  const initial=await f.publish(id,owner);
  const value=structuredClone(initial.value.manifest);value.revision=2;
  const payload=new TextEncoder().encode('resource pack fixture'),hash=await (await import('../src/common.mjs')).digest(payload);
  value.content={resource_packs:[{name:'Textures.zip',size:payload.length,sha1:'b'.repeat(40),sha256:hash,chunks:[{sha256:hash,size:payload.length}]}],servers:[{name:'Friends',address:'play.example.test:25565'}],active_resource_packs:['file/Textures.zip']};
  assert.equal((await f.request(`instances/${id}/content`,owner,value)).status,409,'All chunks are required before one commit');
  assert.equal((await f.request(`instances/${id}/content`,friend,value)).status,403);
  await f.request(`instances/${id}/chunks/${hash}`,owner,payload,'PUT');
  assert.equal((await f.request(`instances/${id}/publish`,owner,value)).status,400,'Legacy schema stays strict');
  assert.equal((await f.request(`instances/${id}/content`,owner,value)).status,200);
  assert.deepEqual((await f.request(`instances/${id}/content`,friend)).value.manifest,value);
  const old=(await f.request(`instances/${id}`,friend)).value;
  assert.equal(old.manifest.revision,2);assert.equal(Object.hasOwn(old.manifest,'content'),false);
  old.manifest.revision=3;
  assert.equal((await f.request(`instances/${id}/publish`,owner,old.manifest)).status,409,'Old publishers cannot discard new content');
  for(const bad of [
    {resource_packs:[{...value.content.resource_packs[0],name:'../options.txt'}]},
    {active_resource_packs:['file/missing.zip']},
    {servers:[{name:'Unsafe',address:'https://bad.test'}]},
    {servers:[value.content.servers[0],value.content.servers[0]]},
    {options:{key_forward:'x'}},
  ]) {
    const next=structuredClone(value);next.revision=3;next.content={...next.content,...bad};
    assert.equal((await f.request(`instances/${id}/content`,owner,next)).status,400);
  }
  assert.equal((await f.request(`instances/${id}/content`,friend)).value.manifest.revision,2);
  await f.request(`instances/${id}/members`,owner,{...FRIEND,role:'blocked',expected_revision:1});
  assert.equal((await f.request(`instances/${id}/content`,friend)).status,403);
  assert.equal((await f.request(`instances/${id}/chunks/${hash}`,friend)).status,403);
  f.db.close();
});

async function scheduled(f) {
  let task; await worker.scheduled({},f.env,{waitUntil(value){task=value;}}); await task;
}

test('only the administrator grants OP; OP creates owned packs without managing other publishers or packs', async()=> {
  const f=await fixture(),owner=await f.login(OWNER),friend=await f.login(FRIEND),other=await f.login(OTHER);
  assert.deepEqual((await f.request('capabilities',friend)).value,{can_publish:false,is_admin:false});
  assert.equal((await f.request('publishers',friend)).status,403);
  assert.equal((await f.request('publishers',friend,{uuid:FRIEND.uuid,enabled:true})).status,403);
  assert.equal((await f.request('publishers',owner,{uuid:OWNER.uuid,enabled:false})).status,400);
  assert.equal((await f.request('publishers',owner,{uuid:'a'.repeat(32),enabled:true})).status,400);
  assert.equal((await f.request('publishers',owner,{uuid:FRIEND.uuid,enabled:true})).status,200);
  assert.deepEqual((await f.request('capabilities',friend)).value,{can_publish:true,is_admin:false});
  const owned=await f.create(friend,'Friend pack'),original=await f.create(owner);
  assert.equal((await f.publish(owned,friend)).status,200);
  assert.equal((await f.request(`instances/${owned}/members`,owner)).status,403);
  assert.equal((await f.request(`instances/${original}/members`,friend)).status,403);
  assert.equal((await f.request('publishers',friend,{uuid:OTHER.uuid,enabled:true})).status,403);
  assert.equal((await f.request('instances',other,{name:'Other',minecraft:'1.21.1'})).status,403);
  assert.equal((await f.request('publishers',owner,{uuid:FRIEND.uuid,enabled:false})).status,200);
  assert.equal((await f.request('instances',friend,{name:'Again',minecraft:'1.21.1'})).status,403);
  assert.equal((await f.publish(owned,friend,2)).status,200,'Revoking OP only prevents new packs');
  f.db.close();
});

test('artwork is bounded, per-instance, and separate from v1 manifests and catalogs',async()=> {
  const f=await fixture(),owner=await f.login(OWNER),friend=await f.login(FRIEND);
  const id=await f.create(owner);await f.publish(id,owner);
  const path=`instances/${id}/artwork`;
  assert.equal((await f.request(path,friend)).value,null);
  assert.equal((await f.request(path,friend,{reference:'builtin:fabric',expected_revision:1})).status,403);
  assert.equal((await f.request(path,owner,{reference:'../../options.txt',expected_revision:1})).status,400);
  assert.equal((await f.request(path,owner,{reference:'builtin:fabric',expected_revision:2})).status,409);
  assert.equal((await f.request(path,owner,{reference:'builtin:fabric',expected_revision:1})).status,200);
  const bytes=new Uint8Array([137,80,78,71]),hash=await digest(bytes);
  assert.equal((await f.request(path,owner,{reference:`custom:${hash}`,expected_revision:1})).status,400);
  await f.request(`instances/${id}/chunks/${hash}`,owner,bytes,'PUT');
  assert.equal((await f.request(path,owner,{reference:`custom:${hash}`,expected_revision:1})).status,200);
  assert.equal((await f.request(path,friend)).value.sha256,hash);
  assert.equal((await f.request(`instances/${id}/chunks/${hash}`,friend)).status,200);
  assert.deepEqual(Object.keys((await f.request(`instances/${id}`,friend)).value.manifest).sort(),['schema','instance_id','revision','name','minecraft','loader','loader_version','mods'].sort());
  assert.deepEqual((await f.request('catalog')).value.entries[0].artwork,{reference:`custom:${hash}`,sha256:hash,size:4},'Catalog lists icon identity, never its location');
  await f.request(`instances/${id}/members`,owner,{...FRIEND,role:'blocked',expected_revision:1});
  assert.equal((await f.request(path,friend)).status,403);
  assert.equal((await f.request(path,owner,{reference:null,expected_revision:1})).status,200);
  assert.equal((await f.request(path,owner)).value.reference,null);
  assert.equal((await f.request('catalog')).value.entries[0].artwork,null);
  f.db.close();
});
import {bytes, digest, HttpError} from '../src/common.mjs';
import {certificateFixture} from './certificate-fixture.mjs';

test('Mojang certificates prove identity and canonical username even when session-server traffic is blocked', async () => {
  const f=await fixture(), cert=await certificateFixture(f);
  const start=await f.request('auth/challenge',null,{...FRIEND,name:'UntrustedName'});
  const result=await f.request('auth/complete',null,await cert.packet(FRIEND,start.value));
  assert.equal(result.status,200);assert.deepEqual(result.value.identity,FRIEND);
  assert.equal(cert.sessionCalls,0);
  assert.equal((await f.request('instances',result.value.token,{name:'Unauthorized',minecraft:'1.21.1'})).status,403);
  const root=f.db.prepare('SELECT uuid,name FROM users WHERE uuid=?').get(FRIEND.uuid);
  assert.deepEqual({...root},FRIEND);
  f.db.close();
});

test('public certificate data cannot impersonate another UUID, origin, nonce, key or signed profile', async () => {
  const f=await fixture(), cert=await certificateFixture(f);
  const start=async account=>(await f.request('auth/challenge',null,account)).value;
  let challenge=await start(FRIEND);
  let packet=await cert.packet(FRIEND,challenge);
  assert.equal((await f.request('auth/complete',null,packet)).status,200);
  assert.equal((await f.request('auth/complete',null,packet)).status,401,'one-use challenge');
  challenge=await start(OWNER);packet=await cert.packet(FRIEND,challenge);
  assert.equal((await f.request('auth/complete',null,packet)).status,401,'certificate binds UUID');
  challenge=await start(FRIEND);packet=await cert.packet(FRIEND,challenge,{origin:'https://evil.test'});
  assert.equal((await f.request('auth/complete',null,packet)).status,401,'proof binds origin');
  challenge=await start(FRIEND);packet=await cert.packet(FRIEND,challenge);
  const changed=Buffer.from(packet.signature,'base64');changed[0]^=1;packet.signature=changed.toString('base64');
  assert.equal((await f.request('auth/complete',null,packet)).status,401,'private key possession');
  challenge=await start(FRIEND);packet=await cert.packet(FRIEND,challenge);
  packet.profile.value=Buffer.from(JSON.stringify({timestamp:Date.now(),profileId:FRIEND.uuid,profileName:OWNER.name})).toString('base64');
  assert.equal((await f.request('auth/complete',null,packet)).status,401,'canonical name must be signed');
  challenge=await start(FRIEND);packet=await cert.packet(FRIEND,challenge,{profileTimestamp:Date.now()-2*86400000});
  assert.equal((await f.request('auth/complete',null,packet)).status,401,'stale name proof');
  challenge=await start(FRIEND);packet=await cert.packet(FRIEND,challenge,{expires:Date.now()-1000});
  assert.equal((await f.request('auth/complete',null,packet)).status,401,'expired certificate');
  challenge=await start(FRIEND);packet=await cert.packet(FRIEND,challenge);
  packet.certificate.expires=new Date(Date.parse(packet.certificate.expires)+1000).toISOString();
  assert.equal((await f.request('auth/complete',null,packet)).status,401,'certificate expiry is signed');
  f.db.close();
});

test('decoded upstream bodies keep a streaming size limit without trusting wire Content-Length', async () => {
  const content = JSON.stringify({name:'Decoded fixture',payload:'a'.repeat(1024)});
  const decoded = new Response(content,{headers:{'Content-Encoding':'gzip','Content-Length':'40'}});
  assert.equal(new TextDecoder().decode(await bytes(decoded,2048)),content);
  await assert.rejects(bytes(new Response('x'.repeat(4096),{headers:{'Content-Length':'1'}}),2048),error=>error instanceof HttpError && error.status===413);
  await assert.rejects(bytes(new Request('https://global.test',{method:'POST',headers:{'Content-Length':'1'},body:'larger'}),2048),error=>error instanceof HttpError && error.status===400);
});

test('GitHub redirects stop the request before credentials can be forwarded', async () => {
  const f=await fixture(), owner=await f.login(OWNER), id=await f.create(owner);
  const calls=[];
  f.env.OUTBOUND_FETCH=async (url,options) => {
    assert.equal(options.redirect,'manual');
    calls.push(new URL(url).host);
    return Response.redirect('https://unexpected.invalid/credentials',302);
  };
  assert.equal((await f.publish(id,owner)).status,503);
  assert.deepEqual(calls,['api.github.com']);
  f.db.close();
});

test('one-use Minecraft proof binds the requested UUID and never forwards Minecraft credentials', async () => {
  const f=await fixture();
  const start=await f.request('auth/challenge',null,FRIEND);
  assert.equal((await f.request('auth/complete',null,{id:start.value.id})).status,401);
  f.proof.set(start.value.server_id,FRIEND);
  assert.equal((await f.request('auth/complete',null,{id:start.value.id})).status,401);
  const second=await f.request('auth/challenge',null,FRIEND); f.proof.set(second.value.server_id,OTHER);
  assert.equal((await f.request('auth/complete',null,{id:second.value.id})).status,401);
  const token=await f.login(FRIEND);
  assert.equal((await f.request('instances',token,{name:'No',minecraft:'1.21.1'})).status,403);
  assert.equal((await f.request('instances','0'.repeat(64),{})).status,401);
  f.db.close();
});

test('blacklist is per-instance, preserves reported installation, and can be revoked by the owner', async () => {
  const f=await fixture(), owner=await f.login(OWNER), friend=await f.login(FRIEND);
  const first=await f.create(owner), second=await f.create(owner,'Winter');
  assert.equal((await f.publish(first,owner)).status,200);
  assert.equal((await f.publish(second,owner)).status,200);
  assert.equal((await f.request(`instances/${first}/membership`,friend,{installed_revision:1})).status,200);
  assert.equal((await f.request(`instances/${first}/members`,owner,{...FRIEND,role:'blocked',expected_revision:1})).status,200);
  assert.equal((await f.request(`instances/${first}`,friend)).status,403);
  assert.equal((await f.request(`instances/${second}`,friend)).status,200);
  const members=await f.request(`instances/${first}/members`,owner);
  const member=members.value.find(member=>member.uuid===FRIEND.uuid);
  assert.equal(member.role,'blocked'); assert.equal(member.installed_revision,1);
  assert.equal((await f.request(`instances/${first}/members`,owner,{...OWNER,role:'blocked',expected_revision:2})).status,400);
  assert.equal((await f.request(`instances/${first}/members`,friend)).status,403);
  assert.equal((await f.request(`instances/${first}/members`,owner,{...FRIEND,role:'follower',expected_revision:1})).status,409);
  assert.equal((await f.request(`instances/${first}/members`,owner,{...FRIEND,role:'follower',expected_revision:2})).status,200);
  assert.equal((await f.request(`instances/${first}`,friend)).status,200);
  f.db.close();
});

test('editor permissions are scoped and owner revocation wins over a publication in flight', async () => {
  const f=await fixture(), owner=await f.login(OWNER), friend=await f.login(FRIEND);
  const first=await f.create(owner), second=await f.create(owner,'Other');
  await f.publish(first,owner); await f.publish(second,owner);
  assert.equal((await f.request(`instances/${first}/members`,owner,{...FRIEND,role:'editor',expected_revision:1})).status,200);
  assert.equal((await f.publish(first,friend,2)).status,200);
  assert.equal((await f.publish(second,friend,2)).status,403);
  f.env.beforeCommit=async()=> {
    f.env.beforeCommit=null;
    assert.equal((await f.request(`instances/${first}/members`,owner,{...FRIEND,role:'blocked',expected_revision:2})).status,200);
  };
  assert.equal((await f.publish(first,friend,3)).status,403);
  assert.equal((await f.request(`instances/${first}`,owner)).value.manifest.revision,2);
  f.db.close();
});

test('only complete mods-only manifests can become an active revision; retries do not replace heads', async () => {
  const f=await fixture(), owner=await f.login(OWNER), id=await f.create(owner);
  const success=await f.publish(id,owner); assert.equal(success.status,200);
  const invalid=structuredClone(success.value.manifest); invalid.revision=2; invalid.config={'options.txt':'key_forward:x'};
  assert.equal((await f.request(`instances/${id}/publish`,owner,invalid)).status,400);
  delete invalid.config; invalid.mods[0].chunks[0].sha256='0'.repeat(64);
  assert.equal((await f.request(`instances/${id}/publish`,owner,invalid)).status,409);
  assert.equal((await f.publish(id,owner,1)).status,409);
  const bad=new TextEncoder().encode('bad');
  assert.equal((await f.request(`instances/${id}/chunks/${'0'.repeat(64)}`,owner,bad,'PUT')).status,400);
  assert.equal((await f.request(`instances/${id}`,owner)).value.manifest.revision,1);
  f.db.close();
});

test('unpublishing and unfollowing leave installation reports/files alone and block future updates', async () => {
  const f=await fixture(), owner=await f.login(OWNER), friend=await f.login(FRIEND), id=await f.create(owner);
  await f.publish(id,owner);
  await f.request(`instances/${id}/membership`,friend,{installed_revision:1});
  assert.equal((await f.request(`instances/${id}`,friend,undefined,'DELETE')).status,403);
  assert.equal((await f.request(`instances/${id}`,owner,undefined,'DELETE')).status,200);
  assert.equal((await f.request('catalog')).value.entries.length,0);
  assert.equal((await f.request(`instances/${id}`,friend)).status,404);
  assert.equal(f.db.prepare('SELECT installed_revision FROM members WHERE instance_id=? AND uuid=?').get(id,FRIEND.uuid).installed_revision,1);
  assert.equal((await f.request(`instances/${id}/membership`,friend,undefined,'DELETE')).status,200);
  f.db.close();
});

test('retiring removes all instance versions, chunks, artwork, release and tag while preserving other packs and launcher releases',async()=> {
  const f=await fixture(),owner=await f.login(OWNER),first=await f.create(owner),other=await f.create(owner);
  await f.publish(first,owner);await f.publish(first,owner,2);await f.publish(other,owner);
  await f.request(`instances/${first}/artwork`,owner,{reference:'builtin:fabric',expected_revision:2});
  f.releases.set('v0.1.9',{id:500,tag_name:'v0.1.9',prerelease:false,draft:false});f.tags.set('v0.1.9','launcher');
  assert.equal([...f.repositoryFiles().keys()].filter(path=>path.startsWith(`global/${first}/`)).length,2);
  f.env.beforeRefUpdate=async()=>{f.env.beforeRefUpdate=null;f.writeRepositoryFile('README.md','concurrent launcher edit');};
  assert.equal((await f.request(`instances/${first}`,owner,undefined,'DELETE')).status,200);
  assert.equal([...f.repositoryFiles().keys()].some(path=>path.startsWith(`global/${first}/`)),false);
  assert.equal([...f.repositoryFiles().keys()].some(path=>path.startsWith(`global/${other}/`)),true);
  assert.equal(f.repositoryFiles().get('README.md'),'concurrent launcher edit');
  assert.equal(f.releases.has(`noxmera-global-${first}`),false);assert.equal(f.tags.has(`noxmera-global-${first}`),false);
  assert.equal(f.releases.has(`noxmera-global-${other}`),true);assert.equal(f.releases.has('v0.1.9'),true);assert.equal(f.tags.has('v0.1.9'),true);
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM chunks WHERE instance_id=?').get(first).n,0);
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM artwork WHERE instance_id=?').get(first).n,0);
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM global_cleanup').get().n,0);
  assert.equal(f.assets.size,1);
  assert.equal((await f.request(`instances/${first}`,owner,undefined,'DELETE')).status,200,'idempotent owner retry');
  f.db.close();
});

test('partial GitHub failure leaves durable cleanup which retries after release deletion and never removes a launcher release',async()=> {
  const f=await fixture(),owner=await f.login(OWNER),id=await f.create(owner);await f.publish(id,owner);
  const outbound=f.env.OUTBOUND_FETCH;let unavailable=true;
  f.env.OUTBOUND_FETCH=async(url,options)=> unavailable && url.includes('/git/trees/') ? new Response(null,{status:503}) : outbound(url,options);
  assert.equal((await f.request(`instances/${id}`,owner,undefined,'DELETE')).status,200);
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM global_cleanup').get().n,1);
  assert.equal(f.releases.has(`noxmera-global-${id}`),false);
  assert.equal((await f.request('catalog')).value.entries.length,0);
  unavailable=false;await scheduled(f);
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM global_cleanup').get().n,0);
  assert.equal([...f.repositoryFiles().keys()].some(path=>path.startsWith(`global/${id}/`)),false);
  const second=await f.create(owner);await f.publish(second,owner);
  const tag=`noxmera-global-${second}`,expected=f.releases.get(tag);
  f.releases.set(tag,{...expected,tag_name:'v0.1.9',prerelease:false});
  await f.request(`instances/${second}`,owner,undefined,'DELETE');
  assert.equal(f.releases.has(tag),true,'mismatched release is never deleted');
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM global_cleanup').get().n,1);
  f.releases.set(tag,expected);await scheduled(f);
  assert.equal(f.releases.has(tag),false);
  f.db.close();
});

test('cleanup accepts bounded legacy release metadata with hundreds of assets',async()=> {
  const f=await fixture(),owner=await f.login(OWNER),id=await f.create(owner);await f.publish(id,owner);
  const outbound=f.env.OUTBOUND_FETCH,tag=`noxmera-global-${id}`;
  let inspected=false;
  f.env.OUTBOUND_FETCH=async(url,options)=>{
    const response=await outbound(url,options);
    if(url.endsWith(`/releases/tags/${tag}`)&&response.status===200){
      const value=await response.json();
      value.assets=Array.from({length:950},(_,index)=>({id:index,name:`${index}.bin`,description:'x'.repeat(1200)}));
      const encoded=JSON.stringify(value);assert.ok(encoded.length>1024*1024);inspected=true;
      return new Response(encoded,{headers:{'Content-Type':'application/json'}});
    }
    return response;
  };
  assert.equal((await f.request(`instances/${id}`,owner,undefined,'DELETE')).status,200);
  assert.equal(inspected,true);
  assert.equal(f.releases.has(tag),false);
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM global_cleanup WHERE instance_id=?').get(id).n,0);
  f.db.close();
});

test('unpublication fences uploads and manifests already in flight; cleanup waits and removes late files',async()=> {
  for(const hook of ['beforeCommit','beforeUpload']) {
    const f=await fixture(),owner=await f.login(OWNER),id=await f.create(owner);await f.publish(id,owner);
    f.env[hook]=async()=> {
      f.env[hook]=null;
      assert.equal((await f.request(`instances/${id}`,owner,undefined,'DELETE')).status,200);
      assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM global_cleanup').get().n,1);
      assert.equal(f.releases.has(`noxmera-global-${id}`),true,'do not delete beneath an active writer');
      await scheduled(f);
      assert.equal(f.releases.has(`noxmera-global-${id}`),true);
    };
    assert.equal((await f.publish(id,owner,2,new TextEncoder().encode('new contents'))).status,404);
    assert.equal(f.releases.has(`noxmera-global-${id}`),false);
    assert.equal(f.assets.size,0);
    assert.equal([...f.repositoryFiles().keys()].some(path=>path.startsWith(`global/${id}/`)),false);
    assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM global_cleanup').get().n,0);
    f.db.close();
  }
});

test('expired writer leases recover after Worker termination and creation bursts are limited per publisher',async()=> {
  const f=await fixture(),owner=await f.login(OWNER),id=await f.create(owner);await f.publish(id,owner);
  f.db.prepare('INSERT INTO global_writes(token,instance_id,expires) VALUES(?,?,?)').run('crashed',id,Math.floor(Date.now()/1000)+600);
  await f.request(`instances/${id}`,owner,undefined,'DELETE');await scheduled(f);
  assert.equal(f.releases.has(`noxmera-global-${id}`),true);
  f.db.prepare('UPDATE global_writes SET expires=0').run();await scheduled(f);
  assert.equal(f.releases.has(`noxmera-global-${id}`),false);
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM global_writes').get().n,0);
  for(let index=1;index<12;index++) await f.create(owner);
  const denied=await f.request('instances',owner,{name:'Spam',minecraft:'1.21.1'});
  assert.equal(denied.status,429);
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM instances').get().n,12);
  f.db.close();
});

test('a revision may change the loader version, never Minecraft or the loader itself', async () => {
  const f=await fixture(),owner=await f.login(OWNER);
  const id=await f.create(owner);
  const first=(await f.publish(id,owner)).value.manifest;
  const send=change=>f.request(`instances/${id}/publish`,owner,{...first,revision:2,...change});
  assert.equal((await send({minecraft:'1.21.4'})).status,409);
  assert.equal((await send({loader:'quilt'})).status,409);
  assert.equal((await send({loader:null,loader_version:null})).status,409);
  const result=await send({loader_version:'0.20.1'});
  assert.equal(result.status,200);
  assert.equal(result.value.manifest.loader_version,'0.20.1');
  assert.equal(f.db.prepare('SELECT loader_version FROM instances WHERE id=?').get(id).loader_version,'0.20.1');
  // Launchers up to 1.3.0 always send the version they have: the next plain revision still works.
  assert.equal((await f.request(`instances/${id}/publish`,owner,{...first,loader_version:'0.20.1',revision:3})).status,200);
  f.db.close();
});
