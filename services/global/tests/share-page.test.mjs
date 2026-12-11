// The web page behind a share link (/s/<token>), served without a session.
import test from 'node:test';
import assert from 'node:assert/strict';
import {fixture, OWNER} from './fixture.mjs';
import {Bucket} from './r2-fixture.mjs';
import {digest} from '../src/common.mjs';
import {contents, language, size} from '../src/share-page.mjs';
import {ASSETS, URLS} from '../src/share-assets.mjs';
import worker from '../src/worker.mjs';

const MOD={path:'mods/sodium-fabric-0.8.15+mc1.21.1.jar',size:1536*1024,sha1:'a'.repeat(40),sha512:'b'.repeat(128),url:'https://cdn.modrinth.com/data/AANobbMI/versions/x/sodium.jar'};
async function file(path,content) {
  const bytes=typeof content==='string'?new TextEncoder().encode(content):content,hash=await digest(bytes);
  return {bytes,entry:{path,size:bytes.length,sha256:hash,chunks:[{sha256:hash,size:bytes.length}]}};
}
async function setup() {
  const f=await fixture();f.env.GLOBAL_BUCKET=new Bucket();
  const owner=await f.login(OWNER);
  // Shares `files` (and an optional custom icon) and returns the link's token.
  const share=async(value={},files=[],icon)=>{
    const created=await f.request('shares',owner,{schema:1,name:'Summer',minecraft:'1.21.1',loader:'fabric',loader_version:'0.16.9',mods:[MOD],files:files.map(item=>item.entry),...value});
    assert.equal(created.status,201,JSON.stringify(created.value));
    for(const item of [...files,...(icon?[icon]:[])]) assert.equal((await f.request(`shares/${created.value.token}/chunks/${await digest(item.bytes)}`,owner,item.bytes,'PUT')).status,200);
    return created.value.token;
  };
  const complete=token=>f.request(`shares/${token}/complete`,owner,{});
  const get=(path,lang='es')=>worker.fetch(new Request(`https://global.test${path}`,{headers:{'Accept-Language':lang}}),f.env);
  return {f,owner,share,complete,get};
}

test('the page shows what a link installs, in the language of the browser',async()=>{
  const {f,share,complete,get}=await setup();
  const list=JSON.stringify([
    {displayName:'Distant Horizons',pattern:'dh.jar',url:'https://www.curseforge.com/dh',destination:'mods'},
    {displayName:'Sneaky',pattern:'sneaky.jar',url:'javascript:alert(1)',destination:'mods'},
    {displayName:'Again',pattern:MOD.path.slice(5),url:'https://www.curseforge.com/again',destination:'mods'},
    null,{pattern:7},{displayName:'Pack',pattern:'pack.zip',url:'https://www.curseforge.com/pack',destination:'resourcepacks'},
  ]);
  const files=[await file('config/missing_mods_checker.json',list),await file('config/a.json','{}'),await file('shaderpacks/Bliss.zip','zip'),await file('servers.dat','nbt')];
  const token=await share({},files);
  assert.equal((await get(`/s/${token}`)).status,404,'Nothing is shown until the upload ends');
  await complete(token);
  const response=await get(`/s/${token}`,'es-CL,es;q=0.9,en;q=0.8');
  assert.equal(response.status,200);
  assert.equal(response.headers.get('Cache-Control'),'no-store');
  const html=await response.text();
  for(const text of ['<html lang="es">','Owner te comparte esta instancia','<h1>Summer</h1>','Minecraft 1.21.1','Fabric 0.16.9',`href="noxmera://share/${token}"`,'data-p="AANobbMI"','Distant Horizons','Bliss','Lista de servidores',URLS.fabric,`https://global.test/s/${token}`])
    assert.ok(html.includes(text),text);
  assert.match(html,/<b>(?:2 h 0|1 h 59) min<\/b>/);
  assert.ok(!html.includes('javascript:'),'Only https links');
  assert.ok(!html.includes('Again'),'A file that is already listed appears once');
  assert.match(html,/>Configuración<span>2</,'The internal CurseForge list is not a configuration file');
  assert.match(html,/>Mods<span>3</);
  const english=await (await get(`/s/${token}`,'en-US,en;q=0.9,es;q=0.8')).text();
  assert.ok(english.includes('<html lang="en">') && english.includes('Owner is sharing this instance with you'));
  f.db.close();
});

test('what the sharer wrote cannot become markup or scripts',async()=>{
  const {f,share,complete,get}=await setup();
  const evil='"><img src=x onerror=alert(1)>';
  const list=JSON.stringify([{displayName:`</script>${evil}`,pattern:evil,url:'https://x.test/"onmouseover="alert(1)',destination:'__proto__'}]);
  const token=await share({name:"A & B's 'pack'"},[await file('config/missing_mods_checker.json',list)]);
  await complete(token);
  const response=await get(`/s/${token}`),html=await response.text();
  assert.ok(!html.includes('<img src=x') && !html.includes('"onmouseover'));
  assert.ok(html.includes('<h1>A &amp; B&#39;s &#39;pack&#39;</h1>'));
  // Only this response's own script runs.
  const policy=response.headers.get('Content-Security-Policy'),nonce=/script-src 'nonce-([a-f0-9]{32})'/.exec(policy)[1];
  assert.match(policy,/default-src 'none'/);assert.doesNotMatch(policy,/unsafe/);
  const scripts=[...html.matchAll(/<script([^>]*)>([\s\S]*?)<\/script>/g)];
  assert.equal(scripts.length,1);
  assert.equal(scripts[0][1],` nonce="${nonce}"`);
  new Function(scripts[0][2]);
  assert.notEqual(/nonce-([a-f0-9]{32})/.exec((await get(`/s/${token}`)).headers.get('Content-Security-Policy'))[1],nonce);
  f.db.close();
});

test('expired and unknown links get a page that says so',async()=>{
  const {f,share,complete,get}=await setup();
  const token=await share();await complete(token);
  assert.equal((await get(`/s/${token}`)).status,200);
  f.db.prepare('UPDATE shares SET expires=? WHERE token=?').run(Math.floor(Date.now()/1000)-1,token);
  for(const path of [`/s/${token}`,`/s/${'0'.repeat(32)}`,'/s/nope']) {
    const response=await get(path),html=await response.text();
    assert.equal(response.status,404,path);
    assert.match(response.headers.get('Content-Type'),/^text\/html/);
    assert.ok(html.includes('Este enlace ya caducó') && !html.includes('Summer') && !html.includes('noxmera://'));
  }
  assert.equal((await get(`/s/${token}/icon`)).status,404);
  f.db.close();
});

test('the icon is the instance’s own picture or the one of its loader',async()=>{
  const {f,owner,share,complete,get}=await setup();
  const picture={bytes:new Uint8Array([137,80,78,71,1,2,3])},hash=await digest(picture.bytes);
  const token=await share({icon:{reference:`custom:${hash}`,size:picture.bytes.length}},[],picture);
  await complete(token);
  assert.ok((await (await get(`/s/${token}`)).text()).includes(`<img src="/s/${token}/icon" alt="">`));
  const icon=await get(`/s/${token}/icon`);
  assert.equal(icon.headers.get('Content-Type'),'image/png');
  assert.equal(icon.headers.get('X-Content-Type-Options'),'nosniff');
  assert.deepEqual(new Uint8Array(await icon.arrayBuffer()),picture.bytes);
  for(const [value,url] of [[{icon:{reference:'builtin:quilt'}},URLS.quilt],[{loader:null,loader_version:null},URLS.minecraft],[{loader:'neoforge',loader_version:'21.1.1'},URLS.neoforge]]) {
    await f.request('shares/mine',owner,undefined,'DELETE');
    const next=await share(value);await complete(next);
    assert.ok((await (await get(`/s/${next}`)).text()).includes(`<img src="${url}" alt="">`),url);
    assert.equal((await get(`/s/${next}/icon`)).status,404);
  }
  f.db.close();
});

test('fonts and pictures are cached for good under a name that follows their content',async()=>{
  const {f,get}=await setup();
  for(const url of Object.values(URLS)) {
    const response=await get(url);
    assert.equal(response.status,200,url);
    assert.match(response.headers.get('Cache-Control'),/immutable/);
    assert.ok(url.includes((await digest(new Uint8Array(await response.arrayBuffer()))).slice(0,12)),url);
  }
  assert.equal(Object.keys(ASSETS).length,Object.keys(URLS).length);
  for(const path of ['/s/assets/none.png','/s/assets/constructor','/s/assets/..%2Fworker.mjs']) assert.equal((await get(path)).status,404,path);
  f.db.close();
});

test('names, sizes and languages read naturally',()=>{
  const entry=(path,bytes=10)=>({path,size:bytes,url:''});
  const {groups,folders,bytes}=contents({mods:[entry('mods/sodium-fabric-0.8.15+mc1.21.1.jar'),entry('mods/BetterF3-11.0.3-Fabric.jar.disabled'),entry('mods/3dskinlayers.jar')],files:[entry('mods/own.jar'),entry('kubejs/a/b.js',5),entry('kubejs/c.js',5)]});
  assert.deepEqual(groups.mods.map(item=>[item.name,item.tag]),[['3dskinlayers',undefined],['Better F3','disabled'],['Own','included'],['Sodium',undefined]]);
  assert.deepEqual(folders,[{name:'kubejs',count:2,size:10}]);
  assert.equal(bytes,50);
  assert.deepEqual([0,1023,2048,1536*1024,54*1024*1024].map(size),['0 B','1023 B','2 KB','1.5 MB','54 MB']);
  assert.deepEqual(['es-CL,es;q=0.9','en-US,es;q=0.8','pt-BR,pt;q=0.9,es;q=0.8,en;q=0.7','fr',null].map(language),['es','en','es','en','en']);
});
