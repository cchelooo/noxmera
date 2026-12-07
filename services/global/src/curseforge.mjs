// Authenticated metadata access. The application key stays on this service;
// content uses only the official download URL and the launcher's hash checks.
import {bytes, fail, integer, keys, now, outbound, reply} from './common.mjs';
const PREFIX='/v1/curseforge';
const ID='[1-9][0-9]{0,9}';
// A file's changelog is read-only text for the catalog's Changelog tab.
const LOOKUP=new RegExp(`^/mods/(${ID})(?:/(description|files)(?:/(${ID})(?:/(changelog))?)?)?$`);
function number(value,min,max) {
  if(!/^[0-9]+$/.test(value)) fail(400,'Invalid CurseForge parameter');
  integer(Number(value),min,max);
}
function parameters(url,path) {
  const allowed=path==='/categories' ? ['gameId','classId','classesOnly'] : path==='/mods/search'
    ? ['gameId','classId','categoryId','categoryIds','searchFilter','sortField','sortOrder','index','pageSize','gameVersion','modLoaderType','modLoaderTypes']
    : /^\/mods\/\d+\/files$/.test(path) ? ['index','pageSize','gameVersion','modLoaderType'] : [];
  const seen=new Set();
  for(const [key,value] of url.searchParams) {
    if(!allowed.includes(key) || seen.has(key) || value.length>512 || /[\x00-\x1f\x7f]/.test(value)) fail(400,'Invalid CurseForge parameter');
    seen.add(key);
    if(key==='gameId' && value!=='432') fail(400,'Only Minecraft is supported');
    if(key==='classesOnly' && !['true','false'].includes(value)) fail(400,'Invalid class filter');
    if(['classId','categoryId'].includes(key)) number(value,1,2147483647);
    if(key==='index') number(value,0,9999);
    if(key==='pageSize') number(value,1,100);
    if(key==='sortField') number(value,1,14);
    if(key==='sortOrder' && !['asc','desc'].includes(value)) fail(400,'Invalid sort order');
    if(key==='modLoaderType') number(value,0,6);
    // Several categories (any of them); CurseForge accepts at most 10 IDs.
    if(key==='categoryIds' && !/^\[[1-9][0-9]{0,9}(?:,[1-9][0-9]{0,9}){1,9}\]$/.test(value)) fail(400,'Invalid category filter');
    if(key==='modLoaderTypes' && !/^\[(?:[0-6](?:,[0-6]){0,6})?\]$/.test(value)) fail(400,'Invalid loader filter');
    if(key==='gameVersion' && (value.length>64 || !/^[a-zA-Z0-9._+\- ]+$/.test(value))) fail(400,'Invalid game version');
  }
  if(['/categories','/mods/search'].includes(path) && url.searchParams.get('gameId')!=='432') fail(400,'Minecraft gameId is required');
}
async function rate(env,account) {
  const time=now();
  for(const [name,max] of [[account.uuid,300],['all',3000]]) {
    const count=await env.DB.prepare('INSERT INTO rates(bucket,count,expires) VALUES(?,1,?) ON CONFLICT(bucket) DO UPDATE SET count=count+1 RETURNING count')
      .bind(`curseforge:${name}:${Math.floor(time/60)}`,time+1200).first();
    if(count.count>max) fail(429,'Too many CurseForge requests; try again shortly');
  }
}
export async function metadata(request,env,account) {
  const url=new URL(request.url),path=url.pathname.slice(PREFIX.length);
  const lookup=LOOKUP.exec(path);
  const get=request.method==='GET' && (path==='/categories' || path==='/mods/search' || (lookup && !(lookup[2]==='description' && lookup[3])));
  const post=request.method==='POST' && ['/mods','/mods/files','/fingerprints/432'].includes(path);
  if(!get && !post) fail(404,'Unknown CurseForge service endpoint');
  if(lookup) { number(lookup[1],1,4294967295); if(lookup[3]) number(lookup[3],1,4294967295); }
  parameters(url,path);
  let body;
  if(post) {
    let value;
    try {value=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(await bytes(request,8192)));}
    catch(error){if(error?.status)throw error;fail(400,'Invalid CurseForge JSON');}
    const fingerprints=path==='/fingerprints/432';
    const key=fingerprints?'fingerprints':path==='/mods'?'modIds':'fileIds'; keys(value,[key]);
    if(!Array.isArray(value[key]) || !value[key].length || value[key].length>(fingerprints?100:50) || (!fingerprints && new Set(value[key]).size!==value[key].length)) fail(400,'Invalid CurseForge batch');
    for(const id of value[key]) integer(id,fingerprints?0:1,4294967295);
    body=JSON.stringify(value);
  }
  if(typeof env.CURSEFORGE_API_KEY!=='string' || !env.CURSEFORGE_API_KEY.trim()) fail(503,'CurseForge is not configured on the Noxmera service');
  await rate(env,account);
  let response;
  try { response=await outbound(env,`https://api.curseforge.com/v1${path}${url.search}`,{
    method:request.method,redirect:'manual',signal:AbortSignal.timeout(25000),
    headers:{'x-api-key':env.CURSEFORGE_API_KEY,'User-Agent':'NoxmeraLauncher/1','Accept':'application/json',...(post?{'Content-Type':'application/json'}:{})},body,
  }); } catch {fail(503,'Could not connect to CurseForge');}
  if(response.status!==200) {
    await response.body?.cancel();
    fail(response.status===404?404:response.status===429?429:503,
      response.status===404?'CurseForge content not found':response.status===429?'CurseForge request limit reached':'CurseForge is temporarily unavailable');
  }
  const raw=new TextDecoder('utf-8',{fatal:true}).decode(await bytes(response,4*1024*1024));
  if(raw.includes(env.CURSEFORGE_API_KEY)) fail(502,'Invalid CurseForge response');
  let value; try {value=JSON.parse(raw);}catch{fail(502,'Invalid CurseForge response');}
  if(JSON.stringify(value).includes(env.CURSEFORGE_API_KEY)) fail(502,'Invalid CurseForge response');
  return reply(value);
}
