
import assert from 'node:assert/strict';
import {DatabaseSync} from 'node:sqlite';
import {readFile} from 'node:fs/promises';
import worker from '../src/worker.mjs';
import {digest} from '../src/common.mjs';

export const OWNER = {uuid:'1'.repeat(32),name:'Owner'};
export const FRIEND = {uuid:'2'.repeat(32),name:'Friend'};
export const OTHER = {uuid:'3'.repeat(32),name:'Other'};
export class D1 {
  constructor(db) { this.db = db; }
  prepare(sql) {
    const db = this.db;
    const wrap = args => ({bind(...values) { return wrap(values); },
      async first() { return db.prepare(sql).get(...args) ?? null; },
      async all() { return {results:db.prepare(sql).all(...args)}; },
      async run() { return {meta:{changes:Number(db.prepare(sql).run(...args).changes)}}; },
      execute() { return {meta:{changes:Number(db.prepare(sql).run(...args).changes)}}; },
    });
    return wrap([]);
  }
  async batch(statements) {
    this.db.exec('BEGIN IMMEDIATE');
    try { const result = statements.map(statement => statement.execute()); this.db.exec('COMMIT'); return result; }
    catch(error) { this.db.exec('ROLLBACK'); throw error; }
  }
}
export async function fixture() {
  const db = new DatabaseSync(':memory:');
  db.exec(await readFile(new URL('../schema.sql',import.meta.url),'utf8'));
  const proof = new Map(), assets = new Map(), commits = [];
  let assetId = 100, releaseId = 10;
  const releases = new Map();
  const tags=new Map(), trees=new Map(), gitCommits=new Map(), blobs=new Map();
  let objectId=1;
  const object=()=> (objectId++).toString(16).padStart(40,'0');
  const tree=entries=>{const sha=object();trees.set(sha,structuredClone(entries));return sha;};
  const blob=content=>{const sha=object();blobs.set(sha,content);return sha;};
  const commit=(root,parent)=>{const sha=object();gitCommits.set(sha,{tree:{sha:root},parents:parent?[parent]:[]});return sha;};
  let head=commit(tree([{path:'README.md',mode:'100644',type:'blob',sha:blob('launcher downloads')}]),null);
  function setPath(root,parts,content) {
    const entries=structuredClone(trees.get(root)),name=parts[0];
    const previous=entries.find(entry=>entry.path===name);
    const entry=parts.length===1 ? {path:name,mode:'100644',type:'blob',sha:blob(content)} :
      {path:name,mode:'040000',type:'tree',sha:setPath(previous?.sha || tree([]),parts.slice(1),content)};
    return tree([...entries.filter(entry=>entry.path!==name),entry]);
  }
  function writeRepositoryFile(path,content) { head=commit(setPath(gitCommits.get(head).tree.sha,path.split('/'),content),head); }
  function repositoryFiles(root=gitCommits.get(head).tree.sha,prefix='') {
    const result=new Map();
    for(const entry of trees.get(root)) {
      const path=prefix+entry.path;
      if(entry.type==='tree') for(const pair of repositoryFiles(entry.sha,path+'/')) result.set(...pair);
      else result.set(path,blobs.get(entry.sha));
    }
    return result;
  }
  const env = {DB:new D1(db),GITHUB_TOKEN:'test-github-secret',GITHUB_REPOSITORY:'owner/downloads',PUBLISHER_UUID:OWNER.uuid,
    async OUTBOUND_FETCH(url,options={}) {
      assert.equal(options.redirect,'manual','Worker fetches must reject redirects using the supported manual mode');
      url = new URL(url);
      if (url.hostname === 'sessionserver.mojang.com') {
        assert.equal(options.headers.Authorization,undefined);
        const account = proof.get(url.searchParams.get('serverId'));
        return account ? Response.json({id:account.uuid,name:account.name}) : new Response(null,{status:204});
      }
      assert.equal(options.headers.Authorization,`Bearer ${env.GITHUB_TOKEN}`);
      if (url.hostname === 'uploads.github.com') {
        if(env.beforeUpload) await env.beforeUpload();
        const hash = url.searchParams.get('name');
        const id = Number(url.pathname.split('/').at(-2));
        const key = `${id}/${hash}`;
        if (assets.has(key)) return Response.json({}, {status:422});
        const tag = [...releases.values()].find(release => release.id === id).tag_name;
        const content = new Uint8Array(options.body);
        const asset = {id:assetId++,name:hash,size:content.byteLength,
          browser_download_url:`https://github.com/owner/downloads/releases/download/${tag}/${hash}`};
        assets.set(key,{...asset,content,release_id:id}); return Response.json(asset,{status:201});
      }
      if (url.pathname.endsWith('/releases') && options.method === 'POST') {
        const value = JSON.parse(options.body);
        assert.equal(value.prerelease,true); assert.equal(value.draft,false); assert.equal(value.make_latest,'false');
        if (releases.has(value.tag_name)) return Response.json({}, {status:422});
        const release = {...value,id:releaseId++}; releases.set(value.tag_name,release);tags.set(value.tag_name,head);
        return Response.json(release,{status:201});
      }
      if (url.pathname.includes('/releases/tags/')) {
        const value=releases.get(url.pathname.split('/').at(-1));
        return value ? Response.json(value) : new Response(null,{status:404});
      }
      if (/\/releases\/\d+$/.test(url.pathname) && options.method==='DELETE') {
        const id=Number(url.pathname.split('/').at(-1));
        const item=[...releases.values()].find(item=>item.id===id);
        if(!item) return new Response(null,{status:404});
        releases.delete(item.tag_name);
        for(const [key,value] of assets) if(value.release_id===id) assets.delete(key);
        return new Response(null,{status:204});
      }
      if(url.pathname.includes('/git/refs/tags/') && options.method==='DELETE') {
        return new Response(null,{status:tags.delete(url.pathname.split('/').at(-1))?204:422});
      }
      if(url.pathname.includes('/git/ref/tags/')) {
        const sha=tags.get(url.pathname.split('/').at(-1));
        return sha ? Response.json({object:{sha}}) : new Response(null,{status:404});
      }
      if(url.pathname.endsWith('/git/ref/heads/main')) return Response.json({object:{sha:head}});
      if(/\/git\/commits\/[a-f0-9]{40}$/.test(url.pathname)) return Response.json(gitCommits.get(url.pathname.split('/').at(-1)));
      if(/\/git\/trees\/[a-f0-9]{40}$/.test(url.pathname)) {
        const sha=url.pathname.split('/').at(-1);return Response.json({sha,tree:trees.get(sha),truncated:false});
      }
      if(url.pathname.endsWith('/git/trees') && options.method==='POST') {
        const value=JSON.parse(options.body),entries=structuredClone(trees.get(value.base_tree));
        for(const entry of value.tree) {
          const index=entries.findIndex(previous=>previous.path===entry.path);
          if(index>=0) entries.splice(index,1);
          if(entry.sha!==null) entries.push(entry);
        }
        if(!entries.length) return Response.json({message:'Git Tree cannot be empty'},{status:422});
        return Response.json({sha:tree(entries)},{status:201});
      }
      if(url.pathname.endsWith('/git/commits') && options.method==='POST') {
        const value=JSON.parse(options.body);return Response.json({sha:commit(value.tree,value.parents[0])},{status:201});
      }
      if(url.pathname.endsWith('/git/refs/heads/main') && options.method==='PATCH') {
        const value=JSON.parse(options.body);assert.equal(value.force,false);
        if(env.beforeRefUpdate) await env.beforeRefUpdate();
        if(gitCommits.get(value.sha).parents[0]!==head) return Response.json({},{status:422});
        head=value.sha;return Response.json({object:{sha:head}});
      }
      if (url.pathname.endsWith('/assets')) return Response.json([...assets.values()].filter(asset => asset.release_id === Number(url.pathname.split('/').at(-2))).map(({content,...asset}) => asset));
      if (url.pathname.includes('/contents/')) {
        const value = JSON.parse(options.body); commits.push(JSON.parse(Buffer.from(value.content,'base64').toString()));
        if (env.beforeCommit) await env.beforeCommit();
        writeRepositoryFile(url.pathname.split('/contents/')[1],JSON.parse(Buffer.from(value.content,'base64').toString()));
        return Response.json({content:{sha:'fixture'}},{status:201});
      }
      throw new Error(`Unexpected outbound request ${url}`);
    },
  };
  async function request(path, token, body, method=body === undefined?'GET':'POST',extra={}) {
    const headers = token ? {...extra,Authorization:`Bearer ${token}`} : {...extra};
    let payload;
    if (body instanceof Uint8Array) { payload=body; headers['Content-Type']='application/octet-stream';headers['Content-Length']=String(body.length); }
    else if (body !== undefined) { payload=JSON.stringify(body); headers['Content-Type']='application/json'; }
    const response = await worker.fetch(new Request(`https://global.test/v1/${path}`,{method,headers,body:payload}),env);
    const value = await response.json();
    assert.ok(!JSON.stringify(value).includes(env.GITHUB_TOKEN),'GitHub credential must never leave the service');
    return {status:response.status,value};
  }
  async function login(account) {
    const challenge = await request('auth/challenge',null,account);
    assert.equal(challenge.status,200); proof.set(challenge.value.server_id,account);
    const complete = await request('auth/complete',null,{id:challenge.value.id});
    assert.equal(complete.status,200); return complete.value.token;
  }
  async function create(token, title='Summer') {
    const result = await request('instances',token,{name:title,minecraft:'1.21.1',loader:'fabric',loader_version:'0.16.10'});
    assert.equal(result.status,201); return result.value.instance_id;
  }
  async function publish(id,token,revision=1,content=new TextEncoder().encode('fixture mod')) {
    const hash = await digest(content);
    const upload = await request(`instances/${id}/chunks/${hash}`,token,content,'PUT');
    if (upload.status !== 200) return upload;
    const value = {schema:1,instance_id:id,revision,name:'Summer',minecraft:'1.21.1',loader:'fabric',loader_version:'0.16.10',
      mods:[{name:'fixture.jar',size:content.byteLength,sha1:'a'.repeat(40),sha256:hash,chunks:[{sha256:hash,size:content.byteLength}]}]};
    return request(`instances/${id}/publish`,token,value);
  }
  return {env,db,proof,assets,commits,releases,tags,repositoryFiles,writeRepositoryFile,request,login,create,publish};
}
