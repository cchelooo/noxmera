import {fail, HttpError,outbound, bytes, JSON_LIMIT, random,identifier} from './common.mjs';

function signal(env,milliseconds=15000) {
  env.GITHUB_WRITE_SIGNAL?.throwIfAborted();
  const timeout=AbortSignal.timeout(milliseconds);
  return env.GITHUB_WRITE_SIGNAL ? AbortSignal.any([timeout,env.GITHUB_WRITE_SIGNAL]) : timeout;
}

function repository(env) {
  if (!/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(env.GITHUB_REPOSITORY || '') || !env.GITHUB_TOKEN) fail(503, 'Global publishing is not configured');
  return env.GITHUB_REPOSITORY;
}
async function call(env, path, options = {}) {
  return outbound(env, `https://api.github.com/repos/${repository(env)}${path}`, {
    ...options, signal:signal(env), redirect:'manual', headers:{'User-Agent':'NoxmeraGlobal/1','Accept':'application/vnd.github+json',
      'Authorization':`Bearer ${env.GITHUB_TOKEN}`, 'X-GitHub-Api-Version':'2022-11-28',
      'Content-Type':'application/json', ...options.headers},
  });
}
async function data(response, limit = JSON_LIMIT) {
  if (!response.ok) {
    let detail;try{detail=JSON.parse(new TextDecoder().decode(await bytes(response,16384)));}catch{}
    const message=typeof detail?.message==='string'?detail.message.toLowerCase():'';
    if(response.status===429 || response.status===403 && (response.headers.get('x-ratelimit-remaining')==='0'||response.headers.has('retry-after')||message.includes('rate limit'))){
      const reset=Number(response.headers.get('x-ratelimit-reset'))-Math.floor(Date.now()/1000);
      const raw=Number(response.headers.get('retry-after'));
      const delay=Math.max(60,Number.isSafeInteger(raw)&&raw>0?raw:0,Number.isSafeInteger(reset)&&response.headers.get('x-ratelimit-remaining')==='0'?reset:0);
      throw new HttpError(429,'GitHub upload rate limit reached; waiting before retry',delay);
    }
    if([401,403].includes(response.status))fail(503,`GitHub rejected Global publishing permissions (HTTP ${response.status})`);
    if(response.status>=500)throw new HttpError(503,`GitHub storage is temporarily unavailable (HTTP ${response.status})`,2);
    fail(503,`GitHub could not save Global content (HTTP ${response.status})`);
  }
  return JSON.parse(new TextDecoder().decode(await bytes(response, limit)));
}
export async function release(env, instance) {
  if (instance.release_id) return instance.release_id;
  const tag = `noxmera-global-${instance.id}`;
  let response = await call(env, '/releases', {method:'POST',body:JSON.stringify({tag_name:tag,name:`Global ${instance.name}`,
    target_commitish:env.GITHUB_BRANCH || 'main', draft:false, prerelease:true, make_latest:'false'})});
  if (response.status === 422) response = await call(env, `/releases/tags/${tag}`);
  const value = await data(response);
  if (!Number.isSafeInteger(value.id) || !value.prerelease || value.draft || value.tag_name !== tag) fail(503, 'Invalid Global asset release');
  await env.DB.prepare('UPDATE instances SET release_id=? WHERE id=? AND release_id IS NULL').bind(value.id, instance.id).run();
  return value.id;
}
export async function upload(env, instance, hash, content) {
  const releaseId = await release(env, instance);
  const name = `${hash}.bin`;
  const url = `https://uploads.github.com/repos/${repository(env)}/releases/${releaseId}/assets?name=${name}`;
  const response = await outbound(env, url, {method:'POST', signal:signal(env,45000), redirect:'manual', body:content,
    headers:{'User-Agent':'NoxmeraGlobal/1','Authorization':`Bearer ${env.GITHUB_TOKEN}`, 'Content-Type':'application/octet-stream', 'X-GitHub-Api-Version':'2022-11-28'}});
  let asset;
  if (response.status === 422) {
    let rejection;try{rejection=JSON.parse(new TextDecoder().decode(await bytes(response,16384)));}catch{}
    if(Array.isArray(rejection?.errors) && !rejection.errors.some(error=>error.code==='already_exists')){
      const limited=/limit|maximum|too_many/i.test(JSON.stringify(rejection.errors));
      fail(422,limited?'GitHub release asset limit reached; Global storage needs maintenance':'GitHub rejected the storage upload (HTTP 422)');
    }
    // Another valid upload may have won the immutable name concurrently.
    for (let page = 1; page <= 10; page++) {
      const values = await data(await call(env, `/releases/${releaseId}/assets?per_page=100&page=${page}`));
      asset = values.find(value => value.name === name);
      if (asset || values.length < 100) break;
    }
  } else { asset = await data(response); }
  const expected = `https://github.com/${repository(env)}/releases/download/noxmera-global-${instance.id}/${name}`;
  if (!asset || asset.size !== content.length || asset.browser_download_url !== expected || !Number.isSafeInteger(asset.id)) fail(503, 'Invalid GitHub chunk');
  return {asset_id:asset.id, url:expected};
}
export async function publishManifest(env, value) {
  const path = `global/${value.instance_id}/versions/${value.revision}-${random(8)}.json`;
  const content = new TextEncoder().encode(JSON.stringify(value));
  let binary = '';
  for (let offset = 0; offset < content.length; offset += 8192) binary += String.fromCharCode(...content.subarray(offset, offset + 8192));
  await data(await call(env, `/contents/${path}`, {method:'PUT', body:JSON.stringify({
    message:`Global ${value.instance_id} revision ${value.revision}`, content:btoa(binary), branch:env.GITHUB_BRANCH || 'main',
  })}));
  return path;
}

function sha(value) {
  if (typeof value!=='string' || !/^[a-f0-9]{40}$/.test(value)) fail(503,'Invalid GitHub tree');
  return value;
}
async function tree(env,id) {
  const value=await data(await call(env,`/git/trees/${sha(id)}`));
  if (value.truncated || !Array.isArray(value.tree)) fail(503,'Incomplete GitHub tree');
  return value.tree;
}
async function removeManifests(env,id) {
  const branch=env.GITHUB_BRANCH || 'main';
  if (!/^[A-Za-z0-9][A-Za-z0-9._/-]*$/.test(branch) || branch.includes('..')) fail(503,'Invalid Global branch');
  const ref=`heads/${encodeURIComponent(branch)}`;
  for (let attempt=0;attempt<3;attempt++) {
    const head=await data(await call(env,`/git/ref/${ref}`));
    const parent=sha(head.object?.sha);
    const commit=await data(await call(env,`/git/commits/${parent}`));
    const root=sha(commit.tree?.sha);
    const global=(await tree(env,root)).find(entry=>entry.path==='global');
    if (!global) return;
    if (global.type!=='tree' || global.mode!=='040000') fail(503,'Invalid Global directory');
    const entries=await tree(env,global.sha);
    const target=entries.find(entry=>entry.path===id);
    if (!target) return;
    if (target.type!=='tree' || target.mode!=='040000') fail(503,'Invalid instance directory');
    let replacement=null;
    if (entries.length>1) {
      const subtree=await data(await call(env,'/git/trees',{method:'POST',body:JSON.stringify({base_tree:sha(global.sha),tree:[{path:id,mode:'040000',type:'tree',sha:null}]})}));
      replacement=sha(subtree.sha);
    }
    // GitHub rejects an empty tree. When retiring the last pack, remove the
    // global entry from the repository root instead of creating an empty folder.
    const next=await data(await call(env,'/git/trees',{method:'POST',body:JSON.stringify({base_tree:root,tree:[{path:'global',mode:'040000',type:'tree',sha:replacement}]})}));
    const removal=await data(await call(env,'/git/commits',{method:'POST',body:JSON.stringify({message:`Remove retired Global ${id}`,tree:sha(next.sha),parents:[parent]})}));
    const updated=await call(env,`/git/refs/${ref}`,{method:'PATCH',body:JSON.stringify({sha:sha(removal.sha),force:false})});
    if (updated.ok) return;
    if (![409,422].includes(updated.status)) fail(503,'GitHub could not remove Global content');
  }
  fail(503,'GitHub branch changed during Global cleanup');
}
export async function removeInstance(env,item) {
  const id=identifier(item.id),tag=`noxmera-global-${id}`;
  // Never trust a numeric release ID alone: validate its dedicated tag and
  // prerelease status before deletion, keeping launcher releases out of scope.
  const response=await call(env,`/releases/tags/${tag}`);
  if (response.status!==404) {
    // Legacy packs may have hundreds of assets in the release metadata. Keep a
    // separate bounded allowance for cleanup, without widening normal API input.
    const value=await data(response,4*JSON_LIMIT);
    if (!Number.isSafeInteger(value.id) || value.tag_name!==tag || !value.prerelease || value.draft || (item.release_id!==null && item.release_id!==value.id)) fail(503,'Invalid Global cleanup release');
    const removed=await call(env,`/releases/${value.id}`,{method:'DELETE'});
    if (![204,404].includes(removed.status)) fail(503,'GitHub could not remove Global release');
  }
  const removedTag=await call(env,`/git/refs/tags/${tag}`,{method:'DELETE'});
  if (![204,404].includes(removedTag.status)) {
    // GitHub also returns 422 for an already missing reference. Confirm absence
    // with GET rather than treating all validation errors as successful removal.
    if (removedTag.status!==422 || (await call(env,`/git/ref/tags/${tag}`)).status!==404) fail(503,'GitHub could not remove Global tag');
  }
  await removeManifests(env,id);
}
