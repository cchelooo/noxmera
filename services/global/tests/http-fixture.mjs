// Loopback integration fixture. Never shipped with the Worker or launcher.
import {createServer} from 'node:http';
import {fixture, OWNER, FRIEND, OTHER} from './fixture.mjs';
import worker from '../src/worker.mjs';
import {Bucket} from './r2-fixture.mjs';

const f = await fixture();
if(process.env.NOXMERA_GLOBAL_FIXTURE_R2==='1'){f.env.GLOBAL_BUCKET=new Bucket();f.env.GLOBAL_UPLOAD_SLOTS='2';}
f.env.CURSEFORGE_API_KEY='fixture-curseforge-secret';
const outbound=f.env.OUTBOUND_FETCH;
f.env.OUTBOUND_FETCH=async(url,options)=>{
  const parsed=new URL(url);
  if(parsed.hostname!=='api.curseforge.com') return outbound(url,options);
  if(options.headers['x-api-key']!==f.env.CURSEFORGE_API_KEY || options.headers.Authorization || options.redirect!=='manual') throw new Error('Invalid CurseForge credentials');
  if(parsed.pathname==='/v1/mods/search') return Response.json({data:[{id:1665946,name:'Conquest fixture',summary:'Fixture',logo:null,authors:[],links:{websiteUrl:'https://www.curseforge.com/minecraft/mc-mods/conquest-of-westeros'}}],pagination:{totalCount:1}});
  if(parsed.pathname==='/v1/mods/1665946/files/8883362') return Response.json({data:{id:8883362,modId:1665946,displayName:'Conquest fixture',fileName:'COW.jar',fileDate:'2026-09-15T00:00:00Z',fileLength:33,downloadUrl:'https://mediafilez.forgecdn.net/files/8883/362/COW.jar',gameVersions:['1.20.1','Forge'],hashes:[{algo:1,value:'a'.repeat(40)}],releaseType:1}});
  if(parsed.pathname==='/v1/fingerprints/432') return Response.json({data:{exactMatches:[]}});
  return new Response('{}',{status:404});
};
const sessions = await Promise.all([OWNER,FRIEND,OTHER].map(async identity => ({identity,token:await f.login(identity)})));
const corrupt = new Set();
let uploads = 0;
let legacy = false;
let grouped = true;
let activeBatches=0,peakBatches=0,missingSettings=false;
const server = createServer(async (incoming,outgoing) => {
  let counted=false;
  try {
    const url = new URL(incoming.url,`http://127.0.0.1:${server.address().port}`);
    if (url.pathname === '/test/legacy') {
      legacy=url.searchParams.get('enabled')==='1';outgoing.writeHead(204);outgoing.end();return;
    }
    if(url.pathname==='/test/transfer'){
      grouped=url.searchParams.get('enabled')!=='0';outgoing.writeHead(204);outgoing.end();return;
    }
    if(url.pathname==='/test/parallel'){
      f.env.GLOBAL_UPLOAD_SLOTS=/^[1-8]$/.test(url.searchParams.get('slots')??'')?url.searchParams.get('slots'):'1';
      const delay=Math.min(1000,Math.max(0,Number(url.searchParams.get('delay'))||0));
      if(f.env.GLOBAL_BUCKET)f.env.GLOBAL_BUCKET.beforePut=()=>new Promise(resolve=>setTimeout(resolve,delay));
      missingSettings=url.searchParams.get('missing')==='1';peakBatches=0;uploads=0;
      outgoing.writeHead(204);outgoing.end();return;
    }
    if((missingSettings||legacy||!grouped) && url.pathname.endsWith('/transfer-settings')){outgoing.writeHead(404,{'Content-Type':'application/json'});outgoing.end(JSON.stringify({error:'Unknown Global endpoint'}));return;}
    if(!grouped && (url.pathname.endsWith('/transfer-capabilities')||url.pathname.includes('/chunk-locations/'))){outgoing.writeHead(404,{'Content-Type':'application/json'});outgoing.end(JSON.stringify({error:'Unknown Global endpoint'}));return;}
    if (legacy && (['/v1/capabilities','/v1/publishers'].includes(url.pathname) || url.pathname.endsWith('/artwork') || url.pathname.endsWith('/transfer-capabilities') || url.pathname.includes('/chunk-locations/'))) {
      outgoing.writeHead(404,{'Content-Type':'application/json'});outgoing.end(JSON.stringify({error:'Unknown Global endpoint'}));return;
    }
    if (url.pathname === '/test/stats') {
      outgoing.writeHead(200,{'Content-Type':'application/json'}); outgoing.end(JSON.stringify({uploads,active_batches:activeBatches,peak_batches:peakBatches})); return;
    }
    if (incoming.method === 'PUT' && url.pathname.includes('/chunks/')) uploads++;
    if(incoming.method==='POST' && url.pathname.endsWith('/chunk-batches')){uploads++;counted=true;activeBatches++;peakBatches=Math.max(peakBatches,activeBatches);}
    if (url.pathname.startsWith('/download/')) {
      if (incoming.headers.authorization) throw new Error('Credentials attached to a mod download');
      const hash = url.pathname.split('/').at(-1);
      const asset = [...f.assets.values()].find(asset => asset.name === `${hash}.bin`);
      if (!asset) { outgoing.writeHead(404); outgoing.end(); return; }
      const content = new Uint8Array(asset.content);
      if (corrupt.has(hash)) content[0] ^= 1;
      for(const broken of corrupt){
        const row=f.db.prepare('SELECT url FROM chunks WHERE sha256=?').get(broken);
        if(row?.url.startsWith('{')){const info=JSON.parse(row.url);if(info.url.endsWith(`/${hash}.bin`))content[info.offset]^=1;}
      }
      if(incoming.headers.range){
        const match=/^bytes=(\d+)-(\d+)$/.exec(incoming.headers.range),start=Number(match?.[1]),end=Number(match?.[2]);
        if(!match||start>end||end>=content.length){outgoing.writeHead(416);outgoing.end();return;}
        outgoing.writeHead(206,{'Content-Type':'application/octet-stream','Content-Range':`bytes ${start}-${end}/${content.length}`});outgoing.end(content.subarray(start,end+1));return;
      }
      outgoing.writeHead(200,{'Content-Type':'application/octet-stream'});
      outgoing.end(content); return;
    }
    if (url.pathname === '/test/corrupt') {
      corrupt.add(url.searchParams.get('hash')); outgoing.writeHead(204); outgoing.end(); return;
    }
    const parts=[]; let length=0;
    for await (const part of incoming) {
      length += part.length;
      if (length > 16*1024*1024+16388) throw new Error('Fixture request too large');
      parts.push(part);
    }
    const content = Buffer.concat(parts);
    const response = await worker.fetch(new Request(url,{method:incoming.method,headers:incoming.headers,
      body:['GET','HEAD'].includes(incoming.method)?undefined:content}),f.env);
    outgoing.writeHead(response.status,Object.fromEntries(response.headers));
    outgoing.end(new Uint8Array(await response.arrayBuffer()));
  } catch {
    outgoing.writeHead(500); outgoing.end('Fixture failed');
  }finally{if(counted)activeBatches--;}
});
server.listen(0,'127.0.0.1',() => {
  process.stdout.write(JSON.stringify({endpoint:`http://127.0.0.1:${server.address().port}/`,sessions})+'\n');
});
