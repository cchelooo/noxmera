import test from 'node:test';
import assert from 'node:assert/strict';
import {fixture,FRIEND,OTHER} from './fixture.mjs';
import {now} from '../src/common.mjs';
async function setup() {
  const f=await fixture(),token=await f.login(FRIEND),base=f.env.OUTBOUND_FETCH;
  f.env.CURSEFORGE_API_KEY='fixture-curseforge-secret';
  const calls=[];
  f.env.OUTBOUND_FETCH=async(url,options)=>{
    if(new URL(url).hostname!=='api.curseforge.com') return base(url,options);
    calls.push({url,options});
    assert.equal(options.redirect,'manual');
    assert.equal(options.headers['x-api-key'],f.env.CURSEFORGE_API_KEY);
    assert.equal(options.headers.Authorization,undefined);
    assert.equal(options.headers.Cookie,undefined);
    return f.answer ? f.answer(url,options) : Response.json({data:[]});
  };
  return {f,token,calls};
}
test('CurseForge metadata is authenticated, bounded to official routes, and keeps the key on the service',async()=>{
  const {f,token,calls}=await setup();
  const path='curseforge/mods/search?gameId=432&classId=6&searchFilter=conquest&modLoaderTypes=%5B1%5D&pageSize=100';
  assert.equal((await f.request(path)).status,401);
  assert.equal(calls.length,0);
  assert.deepEqual((await f.request(path,token)).value,{data:[]});
  assert.equal(new URL(calls[0].url).origin,'https://api.curseforge.com');
  assert.equal(new URL(calls[0].url).searchParams.get('searchFilter'),'conquest');
  for(const route of ['categories?gameId=432','categories?gameId=432&classesOnly=true','mods/search?gameId=432&classId=6&categoryIds=%5B406%2C407%5D','mods/1665946','mods/1665946/description','mods/1665946/files?pageSize=50&index=0','mods/1665946/files/8883362','mods/1665946/files/8883362/changelog']) {
    assert.equal((await f.request(`curseforge/${route}`,token)).status,200,route);
  }
  for(const [route,body] of [['mods',{modIds:[1,2]}],['mods/files',{fileIds:[8883362]}],['fingerprints/432',{fingerprints:[0,0,4294967295]}]]) {
    assert.equal((await f.request(`curseforge/${route}`,token,body)).status,200);
    assert.deepEqual(JSON.parse(calls.at(-1).options.body),body);
  }
  assert.equal((await f.request(path,token)).value.data.length,0);
  f.db.close();
});
test('CurseForge service rejects arbitrary URLs, credentials, games, pagination and malformed batches before forwarding',async()=>{
  const {f,token,calls}=await setup();
  for(const route of ['users','mods/0','mods/1/description/2','mods/1/description/2/changelog','mods/1/files/changelog','mods/1/changelog','mods/1/files/2/changelog/x','mods/search?gameId=1','categories?gameId=432&url=https://evil.test','mods/search?gameId=432&pageSize=101','mods/search?gameId=432&index=10000','mods/search?gameId=432&gameId=432','mods/search?gameId=432&modLoaderTypes=%5B99%5D','mods/search?gameId=432&categoryIds=%5B406%5D','mods/search?gameId=432&categoryIds=%5B0%2C1%5D','mods/search?gameId=432&categoryIds=%5B1%2C2%2C3%2C4%2C5%2C6%2C7%2C8%2C9%2C10%2C11%5D','mods/search?gameId=432&categoryIds=1%2C2','mods/1?api-key=leak']) {
    assert.ok([400,404].includes((await f.request(`curseforge/${route}`,token)).status),route);
  }
  for(const body of [{modIds:[]},{modIds:[1,1]},{modIds:['1']},{modIds:[0]},{modIds:Array.from({length:51},(_,i)=>i+1)},{modIds:[1],url:'https://evil.test'}]) {
    assert.equal((await f.request('curseforge/mods',token,body)).status,400);
  }
  assert.equal((await f.request('curseforge/mods/1',token,undefined,'DELETE')).status,404);
  assert.equal(calls.length,0);
  f.db.close();
});
test('CurseForge redirects, malformed responses, oversized bodies and upstream secrets never reach the client',async()=>{
  const {f,token,calls}=await setup();
  const route='curseforge/mods/1';
  for(const [answer,status] of [
    [()=>new Response(f.env.CURSEFORGE_API_KEY,{status:302,headers:{Location:'https://evil.test'}}),503],
    [()=>new Response(f.env.CURSEFORGE_API_KEY,{status:401}),503],
    [()=>new Response(f.env.CURSEFORGE_API_KEY,{status:503}),503],
    [()=>Response.json({key:f.env.CURSEFORGE_API_KEY}),502],
    [()=>new Response(`{"key":"${[...f.env.CURSEFORGE_API_KEY].map(c=>'\\u'+c.charCodeAt(0).toString(16).padStart(4,'0')).join('')}"}`),502],
    [()=>new Response('<html>not JSON</html>'),502],
    [()=>new Response('x'.repeat(4*1024*1024+1)),413],
  ]) {
    f.answer=answer; const result=await f.request(route,token);
    assert.equal(result.status,status);assert.ok(!JSON.stringify(result.value).includes(f.env.CURSEFORGE_API_KEY));
  }
  assert.equal(calls.length,7);
  assert.ok(calls.every(call=>new URL(call.url).hostname==='api.curseforge.com'));
  f.db.close();
});
test('CurseForge missing configuration and expired sessions fail without exposing local setup instructions',async()=>{
  const {f,token,calls}=await setup();
  delete f.env.CURSEFORGE_API_KEY;
  const result=await f.request('curseforge/mods/1',token);
  assert.equal(result.status,503);assert.match(result.value.error,/Noxmera service/);
  f.db.prepare('UPDATE sessions SET expires=0').run();
  assert.equal((await f.request('curseforge/mods/1',token)).status,401);
  assert.equal(calls.length,0);
  f.db.close();
});
test('CurseForge request limits apply to authenticated users without blocking other accounts',async()=>{
  const {f,token,calls}=await setup();
  const bucket=`curseforge:${FRIEND.uuid}:${Math.floor(now()/60)}`;
  f.db.prepare('INSERT INTO rates(bucket,count,expires) VALUES(?,300,?)').run(bucket,now()+1200);
  assert.equal((await f.request('curseforge/mods/1',token)).status,429);
  assert.equal(calls.length,0);
  const other=await f.login(OTHER);
  assert.equal((await f.request('curseforge/mods/1',other)).status,200);
  assert.equal(calls.length,1);
  f.db.close();
});
test('CurseForge author restrictions and official download URLs are preserved',async()=>{
  const {f,token}=await setup();
  const value={data:{id:8883362,modId:1665946,isAvailable:false,downloadUrl:null}};
  f.answer=()=>Response.json(value);
  assert.deepEqual((await f.request('curseforge/mods/1665946/files/8883362',token)).value,value);
  f.db.close();
});
