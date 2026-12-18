import {CHUNK, HttpError, MANIFEST_LIMIT, fail, identifier, identity, integer, keys, metadata, manifest, now, random, digest, bytes, json, reply} from './common.mjs';
import * as auth from './auth.mjs';
import * as github from './github.mjs';
import * as curseforge from './curseforge.mjs';
import * as transfer from './transfer.mjs';
import * as storage from './storage.mjs';
import * as shares from './shares.mjs';
import {withWrite,retire,adminRetire,cleanNext} from './cleanup.mjs';

async function instance(env, id, retired=false) {
  identifier(id);
  const value = await env.DB.prepare('SELECT instances.*,users.name AS owner_name FROM instances JOIN users ON owner_uuid=users.uuid WHERE instances.id=?').bind(id).first();
  if (!value || (!retired && !value.published)) fail(404, 'Global instance is no longer published');
  return value;
}
async function role(env, item, account) {
  if (item.owner_uuid === account.uuid) return 'owner';
  return (await env.DB.prepare('SELECT role FROM members WHERE instance_id=? AND uuid=?').bind(item.id, account.uuid).first())?.role || 'follower';
}
async function requireRole(env, item, account, publish = false, manage = false) {
  const value = await role(env, item, account);
  if (value === 'blocked') fail(403, 'Updates are blocked for this Global instance');
  if (manage && value !== 'owner') fail(403, 'Only the owner can manage this Global instance');
  if (publish && !['owner','editor'].includes(value)) fail(403, 'Only the owner or an editor can publish updates');
  return value;
}
async function access(env, item) {
  const members = (await env.DB.prepare("SELECT members.uuid,users.name,role FROM members JOIN users USING(uuid) WHERE instance_id=? AND role IN ('editor','blocked')").bind(item.id).all()).results;
  return {schema:1, instance_id:item.id, revision:item.access_revision,
    owner:{uuid:item.owner_uuid,name:item.owner_name}, editors:Object.fromEntries(members.filter(m => m.role === 'editor').map(m => [m.uuid,m.name])),
    blocked:members.filter(m => m.role === 'blocked').map(m => m.uuid).sort()};
}
async function catalog(env, url) {
  const offset = Number(url.searchParams.get('offset') || 0); integer(offset,0,10000);
  // Never read manifests here: large packs would make every catalog page slow.
  // Icons list identity only; their content still needs an authorized lookup.
  const rows = (await env.DB.prepare('SELECT i.id,i.revision,i.name,i.minecraft,i.loader,i.loader_version,i.owner_uuid,i.mod_count,users.name AS owner_name,a.reference AS art_reference,a.sha256 AS art_sha256,a.size AS art_size FROM instances i JOIN users ON i.owner_uuid=users.uuid LEFT JOIN artwork a ON a.instance_id=i.id WHERE i.published=1 AND i.revision>0 ORDER BY i.created,i.id LIMIT 41 OFFSET ?').bind(offset).all()).results;
  return {entries:rows.slice(0,40).map(row => ({instance_id:row.id, revision:row.revision,name:row.name,minecraft:row.minecraft,
    loader:row.loader,loader_version:row.loader_version,owner:{uuid:row.owner_uuid,name:row.owner_name},mod_count:row.mod_count,
    artwork:row.art_reference===null?null:{reference:row.art_reference,sha256:row.art_sha256,size:row.art_size}})), next_offset:rows.length > 40 ? offset+40 : null};
}
async function create(env, request, account) {
  if (!await canCreate(env,account)) fail(403, 'Only approved publishers can make instances global');
  const value = await json(request); keys(value,['name','minecraft','loader','loader_version']); metadata(value);
  if(request.headers.get('X-Noxmera-Resume')==='1'){
    const pending=await env.DB.prepare("SELECT i.id FROM instances i WHERE i.owner_uuid=? AND i.name=? AND i.minecraft=? AND i.loader IS ? AND i.loader_version IS ? AND i.published=1 AND i.revision=0 AND i.manifest IS NULL AND NOT EXISTS(SELECT 1 FROM members m WHERE m.instance_id=i.id AND (m.uuid<>? OR m.role<>'owner')) ORDER BY i.created DESC,i.id DESC LIMIT 1")
      .bind(account.uuid,value.name,value.minecraft,value.loader??null,value.loader_version??null,account.uuid).first();
    if(pending)return access(env,await instance(env,pending.id));
  }
  const bucket=`create:${account.uuid}:${Math.floor(now()/600)}`;
  const rate=await env.DB.prepare('INSERT INTO rates(bucket,count,expires) VALUES(?,1,?) ON CONFLICT(bucket) DO UPDATE SET count=count+1 RETURNING count').bind(bucket,now()+1200).first();
  if (rate.count>12) fail(429,'Too many new Global instances; try again in a few minutes');
  const count = await env.DB.prepare('SELECT COUNT(*) AS count FROM instances WHERE owner_uuid=? AND published=1').bind(account.uuid).first();
  if (count.count >= 128) fail(409, 'Global instance limit reached');
  const id = random(16);
  await env.DB.batch([
    env.DB.prepare('INSERT INTO instances(id,owner_uuid,name,minecraft,loader,loader_version,created) SELECT ?,?,?,?,?,?,? WHERE ?=? OR EXISTS(SELECT 1 FROM publishers WHERE uuid=?)').bind(id,account.uuid,value.name,value.minecraft,value.loader ?? null,value.loader_version ?? null,now(),account.uuid,env.PUBLISHER_UUID,account.uuid),
    env.DB.prepare("INSERT INTO members(instance_id,uuid,role) SELECT ?,?,'owner' WHERE EXISTS(SELECT 1 FROM instances WHERE id=?)").bind(id,account.uuid,id),
  ]);
  return access(env, await instance(env,id));
}
async function canCreate(env,account) {
  return account.uuid === env.PUBLISHER_UUID || !!await env.DB.prepare('SELECT 1 AS found FROM publishers WHERE uuid=?').bind(account.uuid).first();
}
async function publishers(env,request,account) {
  if (account.uuid !== env.PUBLISHER_UUID) fail(403,'Only the Global administrator can manage publishers');
  if (request.method === 'POST') {
    const value=await json(request); keys(value,['uuid','enabled']); identifier(value.uuid);
    if (typeof value.enabled !== 'boolean' || value.uuid === env.PUBLISHER_UUID) fail(400,'Invalid publisher permission');
    if (!await env.DB.prepare('SELECT 1 AS found FROM users WHERE uuid=?').bind(value.uuid).first()) fail(400,'Ask this player to open Global first');
    if (value.enabled) await env.DB.prepare('INSERT INTO publishers(uuid) VALUES(?) ON CONFLICT DO NOTHING').bind(value.uuid).run();
    else await env.DB.prepare('DELETE FROM publishers WHERE uuid=?').bind(value.uuid).run();
  }
  return (await env.DB.prepare('SELECT users.uuid,users.name,EXISTS(SELECT 1 FROM publishers WHERE publishers.uuid=users.uuid) AS enabled FROM users ORDER BY users.name LIMIT 2048').all()).results.map(user=>({...user,enabled:!!user.enabled}));
}
async function setArtwork(env,request,item,account) {
  await requireRole(env,item,account,true);
  const value=await json(request); keys(value,['reference','expected_revision']); integer(value.expected_revision,1);
  if (value.expected_revision !== item.revision) fail(409,'Global instance changed; reload before publishing');
  let hash=null,size=null,url=null;
  if (value.reference !== null) {
    if (typeof value.reference !== 'string') fail(400,'Invalid Global icon');
    if (value.reference.startsWith('custom:')) {
      hash=value.reference.slice(7); identifier(hash,64);
      const chunk=await env.DB.prepare('SELECT size,url FROM chunks WHERE instance_id=? AND sha256=?').bind(item.id,hash).first();
      if (!chunk || chunk.size>256*1024) fail(400,'Upload a PNG icon up to 256 KiB first');
      if(chunk.url.startsWith('{'))fail(400,'Upload the icon as a standalone chunk first');
      ({size,url}=chunk);
    } else if (!/^builtin:(minecraft|fabric|forge|neoforge|quilt)$/.test(value.reference)) fail(400,'Invalid Global icon');
  }
  const result=await env.DB.batch([
    env.DB.prepare("INSERT INTO artwork(instance_id,reference,sha256,size,url) SELECT ?,?,?,?,? WHERE EXISTS(SELECT 1 FROM instances WHERE id=? AND revision=? AND published=1 AND (owner_uuid=? OR EXISTS(SELECT 1 FROM members WHERE instance_id=instances.id AND uuid=? AND role='editor'))) ON CONFLICT(instance_id) DO UPDATE SET reference=excluded.reference,sha256=excluded.sha256,size=excluded.size,url=excluded.url")
      .bind(item.id,value.reference,hash,size,url,item.id,value.expected_revision,account.uuid,account.uuid),
    env.DB.prepare('UPDATE chunks SET published=1 WHERE instance_id=? AND sha256=? AND EXISTS(SELECT 1 FROM artwork WHERE instance_id=? AND sha256=?)').bind(item.id,hash,item.id,hash),
  ]);
  if (result[0].meta.changes!==1) fail(409,'Global instance or publishing permissions changed');
  return {reference:value.reference,sha256:hash,size,url};
}
async function putChunk(env, request, item, account, hash) {
  await requireRole(env,item,account,true); identifier(hash,64);
  const content = await bytes(request,CHUNK);
  if (!content.length || await digest(content) !== hash) fail(400,'Chunk hash or size does not match');
  const existing = await env.DB.prepare('SELECT size,url FROM chunks WHERE instance_id=? AND sha256=?').bind(item.id,hash).first();
  if (existing) {
    if (existing.size !== content.length) fail(409,'Chunk size conflict');
    if(!existing.url.startsWith('{'))return {stored:true};
  }
  const stored = await github.upload(env,item,hash,content);
  await requireRole(env,await instance(env,item.id),account,true);
  await env.DB.prepare('INSERT INTO chunks(instance_id,sha256,size,asset_id,url) VALUES(?,?,?,?,?) ON CONFLICT(instance_id,sha256) DO UPDATE SET asset_id=excluded.asset_id,url=excluded.url').bind(item.id,hash,content.length,stored.asset_id,stored.url).run();
  return {stored:true};
}
async function publish(env, request, item, account, extended = false, pack = false) {
  await requireRole(env,item,account,true);
  const value = manifest(await json(request,pack ? MANIFEST_LIMIT : undefined),extended,pack);
  const previous = (!pack || !extended) ? await storage.getManifest(env,item) : null;
  if (!pack && previous?.content?.pack_files?.length) fail(409,'Update the launcher before publishing modpack configuration');
  if (!extended && previous?.content) fail(409,'Update the launcher before publishing shared servers and resource packs');
  if (value.instance_id !== item.id || value.revision !== item.revision + 1) fail(409,'Global instance changed; reload before publishing');
  // The loader's version may move with a revision; Minecraft and the loader itself may not.
  if (value.minecraft !== item.minecraft || (value.loader ?? null) !== item.loader) fail(409,'Create a new Global instance when Minecraft or its loader changes');
  const wanted = new Map();
  for (const file of [...value.mods,...(value.content?.resource_packs ?? []),...(value.content?.pack_files ?? [])]) for (const chunk of file.chunks) {
    if (wanted.has(chunk.sha256) && wanted.get(chunk.sha256) !== chunk.size) fail(400,'Conflicting chunk sizes');
    wanted.set(chunk.sha256,chunk.size);
  }
  // Bound each json_each parameter well below D1's 2 MB value limit.
  const all = [...wanted.keys()], groups = [];
  for (let start = 0; start < all.length; start += 4096) groups.push(JSON.stringify(all.slice(start, start + 4096)));
  let found = 0;
  for (const hashes of groups) {
    const stored = (await env.DB.prepare('SELECT sha256,size FROM chunks WHERE instance_id=? AND sha256 IN (SELECT value FROM json_each(?))').bind(item.id,hashes).all()).results;
    if (stored.some(chunk => wanted.get(chunk.sha256) !== chunk.size)) fail(409,'Upload all mod chunks before publishing');
    found += stored.length;
  }
  if (found !== wanted.size) fail(409,'Upload all mod chunks before publishing');
  // R2 keeps the manifest outside the D1 row; GitHub storage keeps its old path.
  const {location:githubPath,stored:manifestColumn} = env.GLOBAL_BUCKET
    ? await storage.putManifest(env,item,value)
    : {location:await github.publishManifest(env,value),stored:JSON.stringify(value)};
  // Re-read permissions after the remote write. Revocation can win while a
  // GitHub upload is in flight; an orphan file must not become the active head.
  const current = await instance(env,item.id); await requireRole(env,current,account,true);
  const head = env.DB.prepare("UPDATE instances SET revision=?,name=?,loader_version=?,mod_count=?,manifest=?,github_path=? WHERE id=? AND revision=? AND published=1 AND (owner_uuid=? OR EXISTS(SELECT 1 FROM members WHERE instance_id=instances.id AND uuid=? AND role='editor'))")
    .bind(value.revision,value.name,value.loader_version ?? null,value.mods.length,manifestColumn,githubPath,item.id,item.revision,account.uuid,account.uuid);
  const result = await env.DB.batch([
    head,
    ...groups.map(hashes => env.DB.prepare('UPDATE chunks SET published=1 WHERE instance_id=? AND sha256 IN(SELECT value FROM json_each(?)) AND EXISTS(SELECT 1 FROM instances WHERE id=? AND github_path=?)').bind(item.id,hashes,item.id,githubPath)),
  ]);
  if (result[0].meta.changes !== 1) fail(409,'Global instance or publishing permissions changed');
  return {manifest:value,access:await access(env,await instance(env,item.id))};
}
async function manage(env, request, item, account) {
  await requireRole(env,item,account,false,true);
  const value = await json(request); keys(value,['uuid','name','role','expected_revision']);
  identity(value); integer(value.expected_revision,1);
  if (!['editor','follower','blocked'].includes(value.role) || value.uuid === item.owner_uuid) fail(400,'The owner cannot be changed or blocked');
  if (value.role === 'editor') {
    const editors = await env.DB.prepare("SELECT COUNT(*) AS count FROM members WHERE instance_id=? AND role='editor' AND uuid<>?").bind(item.id,value.uuid).first();
    if (editors.count >= 128) fail(409,'Global editor limit reached');
  }
  const size = await env.DB.prepare('SELECT COUNT(*) AS count FROM members WHERE instance_id=?').bind(item.id).first();
  if (size.count >= 2048 && !(await env.DB.prepare('SELECT 1 AS found FROM members WHERE instance_id=? AND uuid=?').bind(item.id,value.uuid).first())) fail(409,'Global member limit reached');
  const result = await env.DB.batch([
    env.DB.prepare('INSERT INTO users(uuid,name) VALUES(?,?) ON CONFLICT(uuid) DO NOTHING').bind(value.uuid,value.name),
    env.DB.prepare('INSERT INTO members(instance_id,uuid,role) SELECT ?,?,? WHERE EXISTS(SELECT 1 FROM instances WHERE id=? AND owner_uuid=? AND access_revision=? AND published=1) ON CONFLICT(instance_id,uuid) DO UPDATE SET role=excluded.role WHERE EXISTS(SELECT 1 FROM instances WHERE id=? AND owner_uuid=? AND access_revision=? AND published=1)')
      .bind(item.id,value.uuid,value.role,item.id,account.uuid,value.expected_revision,item.id,account.uuid,value.expected_revision),
    env.DB.prepare('UPDATE instances SET access_revision=access_revision+1 WHERE id=? AND owner_uuid=? AND access_revision=? AND published=1').bind(item.id,account.uuid,value.expected_revision),
  ]);
  if (result[2].meta.changes !== 1) fail(409,'Global permissions changed; reload before saving');
  return access(env,await instance(env,item.id));
}

export default {
  async scheduled(_event,env,ctx) { ctx.waitUntil(Promise.all([cleanNext(env),shares.cleanExpired(env)])); },
  async fetch(request,env) {
    try {
      const url = new URL(request.url), path = url.pathname.replace(/\/$/,'');
      if (path === '/v1/status' && request.method === 'GET') return reply({schema:1,publisher_uuid:env.PUBLISHER_UUID || '',repository:env.GITHUB_REPOSITORY || ''});
      if (path === '/v1/catalog' && request.method === 'GET') return reply(await catalog(env,url));
      if (path.startsWith('/s/') && request.method === 'GET') {
        const shared = /^\/s\/([a-f0-9]{32})(\/icon)?$/.exec(path), file = /^\/s\/assets\/([\w.-]+)$/.exec(path);
        if (file) return shares.asset(file[1]);
        if (shared?.[2]) return await shares.icon(env,shared[1]);
        return await shares.page(env,request,shared?.[1] ?? '');
      }
      if (path.startsWith('/s/')) fail(404,'This shared instance has expired');
      if (path === '/v1/auth/challenge' && request.method === 'POST') return reply(await auth.challenge(request,env));
      if (path === '/v1/auth/complete' && request.method === 'POST') return reply(await auth.complete(request,env));
      const account = await auth.actor(request,env);
      if(path.startsWith('/v1/curseforge/')) return await curseforge.metadata(request,env,account);
      if(path.startsWith('/v1/shares')) return (await shares.route(env,request,path,account)) ?? fail(404,'Unknown Global endpoint');
      if (path === '/v1/content-capabilities' && request.method === 'GET') return reply({enabled:true});
      if (path === '/v1/pack-capabilities' && request.method === 'GET') return reply({enabled:true});
      if (path === '/v1/moderation-capabilities' && request.method === 'GET') return reply({can_retire:!!env.PUBLISHER_UUID && account.uuid===env.PUBLISHER_UUID});
      if (path === '/v1/capabilities' && request.method === 'GET') return reply({can_publish:await canCreate(env,account),is_admin:account.uuid===env.PUBLISHER_UUID});
      if (path === '/v1/publishers' && ['GET','POST'].includes(request.method)) return reply(await publishers(env,request,account));
      if (path === '/v1/instances' && request.method === 'POST') return reply(await create(env,request,account),201);
      const route = /^\/v1\/instances\/([a-f0-9]{32})(?:\/(.*))?$/.exec(path);
      if (!route) fail(404,'Unknown Global endpoint');
      const [,id,action=''] = route;
      // Unfollowing works after a blacklist or unpublication too. It never
      // mutates another account or removes any already installed local file.
      if (action === 'membership' && request.method === 'DELETE') {
        await env.DB.prepare("DELETE FROM members WHERE instance_id=? AND uuid=? AND role='follower'").bind(id,account.uuid).run();
        return reply({unfollowed:true});
      }
      if (action === '' && request.method === 'DELETE') {
        await retire(env,await instance(env,id,true),account);
        return reply({unpublished:true});
      }
      const item = await instance(env,id);
      if (action === 'admin-retire' && request.method === 'POST') {
        if (!env.PUBLISHER_UUID || account.uuid!==env.PUBLISHER_UUID) fail(403,'Only the Global administrator can retire other instances');
        const value=await json(request); keys(value,['expected_revision']); integer(value.expected_revision,1);
        await adminRetire(env,item,account,value.expected_revision);
        return reply({unpublished:true});
      }
      if (['content','pack'].includes(action) && request.method === 'GET') {
        await requireRole(env,item,account);
        if (!item.manifest) fail(404,'Global instance has no published version');
        const value=await storage.getManifest(env,item);
        if(action!=='pack' && value.content?.pack_files?.length) fail(409,'Update the launcher to install this modpack with its configuration');
        if(action==='content' && value.content) delete value.content.pack_files;
        return reply({manifest:value,access:await access(env,item)});
      }
      if (action === 'content' && request.method === 'POST') {
        await requireRole(env,item,account,true);
        return reply(await withWrite(env,item,account,writing=>publish(writing,request,item,account,true)));
      }
      if (action === 'pack' && request.method === 'POST') {
        await requireRole(env,item,account,true);
        return reply(await withWrite(env,item,account,writing=>publish(writing,request,item,account,true,true)));
      }
      if (action === 'artwork' && request.method === 'POST') return reply(await setArtwork(env,request,item,account));
      if (action === 'artwork' && request.method === 'GET') {
        await requireRole(env,item,account);
        return reply(await env.DB.prepare('SELECT reference,sha256,size,url FROM artwork WHERE instance_id=?').bind(id).first());
      }
      if (action === '' && request.method === 'GET') {
        await requireRole(env,item,account);
        if (!item.manifest) fail(404,'Global instance has no published version');
        const value=await storage.getManifest(env,item);
        if(value.content?.pack_files?.length) fail(409,'Update the launcher to install this modpack with its configuration');
        delete value.content;
        return reply({manifest:value,access:await access(env,item)});
      }
      if (action === 'publish' && request.method === 'POST') {
        await requireRole(env,item,account,true);
        return reply(await withWrite(env,item,account,writing=>publish(writing,request,item,account)));
      }
      if (action === 'members' && request.method === 'POST') return reply(await manage(env,request,item,account));
      if (action === 'members' && request.method === 'GET') {
        await requireRole(env,item,account,false,true);
        const result = await env.DB.prepare('SELECT members.uuid,users.name,installed_revision,role FROM members JOIN users USING(uuid) WHERE instance_id=? ORDER BY role,users.name LIMIT 2048').bind(id).all();
        return reply(result.results);
      }
      if (action === 'membership' && request.method === 'POST') {
        const memberRole = await requireRole(env,item,account);
        const value = await json(request); keys(value,['installed_revision']); integer(value.installed_revision,1,item.revision);
        const count = await env.DB.prepare('SELECT COUNT(*) AS count FROM members WHERE instance_id=?').bind(id).first();
        if (count.count >= 2048 && !(await env.DB.prepare('SELECT 1 AS found FROM members WHERE instance_id=? AND uuid=?').bind(id,account.uuid).first())) fail(409,'Global member limit reached');
        await env.DB.prepare('INSERT INTO members(instance_id,uuid,role,installed_revision) VALUES(?,?,?,?) ON CONFLICT(instance_id,uuid) DO UPDATE SET installed_revision=MAX(installed_revision,excluded.installed_revision) WHERE role<>\'blocked\'').bind(id,account.uuid,memberRole,value.installed_revision).run();
        return reply({registered:true});
      }
      const chunk = /^chunks\/([a-f0-9]{64})$/.exec(action);
      if(action==='transfer-capabilities' && request.method==='GET') {
        await requireRole(env,item,account,true);return reply({enabled:true});
      }
      if(action==='chunks-present' && request.method==='POST') {
        await requireRole(env,item,account,true);return reply(await transfer.present(env,request,item));
      }
      if(action==='chunk-batches' && request.method==='POST') {
        await requireRole(env,item,account,true);
        return reply(await withWrite(env,item,account,writing=>transfer.putBatch(writing,request,item,async()=>requireRole(env,await instance(env,item.id),account,true))));
      }
      const location=/^chunk-locations\/([a-f0-9]{64})$/.exec(action);
      if(location && request.method==='GET'){
        await requireRole(env,item,account);
        const value=await env.DB.prepare('SELECT url,size,sha256 FROM chunks WHERE instance_id=? AND sha256=? AND published=1').bind(id,location[1]).first();
        if(!value)fail(404,'Global mod chunk was not published');
          return reply(transfer.location(value,request,item));
      }
        if(action==='chunk-batch' && request.method==='POST'){
          await requireRole(env,item,account);
          const value=await json(request,storage.DOWNLOAD_PARTS*70+1024);keys(value,['hashes']);
          if(!Array.isArray(value.hashes)||!value.hashes.length||value.hashes.length>storage.DOWNLOAD_PARTS)fail(400,'Invalid chunk batch');
          const hashes=value.hashes.map(hash=>identifier(hash,64));
          if(new Set(hashes).size!==hashes.length)fail(400,'Duplicate chunk in batch');
          return await storage.downloadBatch(env,item,hashes);
        }
        const data=/^chunk-data\/([a-f0-9]{64})$/.exec(action);
        if(data && request.method==='GET'){
          await requireRole(env,item,account);
          const value=await env.DB.prepare('SELECT url,size,sha256 FROM chunks WHERE instance_id=? AND sha256=? AND published=1').bind(id,data[1]).first();
          if(!value)fail(404,'Global content was not published');
          return await storage.download(env,item,value);
        }
        if(action==='transfer-settings' && request.method==='GET') {
          await requireRole(env,item,account,true);return reply(transfer.settings(env));
        }
      if (chunk && request.method === 'PUT') {
        await requireRole(env,item,account,true);
        return reply(await withWrite(env,item,account,writing=>putChunk(writing,request,item,account,chunk[1])));
      }
      if (chunk && request.method === 'GET') {
        await requireRole(env,item,account);
        const value = await env.DB.prepare('SELECT url,size,sha256 FROM chunks WHERE instance_id=? AND sha256=? AND published=1').bind(id,chunk[1]).first();
        if (!value) fail(404,'Global mod chunk was not published');
        if(value.url.startsWith('{'))fail(409,'Update the launcher to download this Global transfer');
        return reply(value);
      }
      fail(404,'Unknown Global endpoint');
    } catch (error) {
      if (error instanceof HttpError) return reply({error:error.message,...(error.retryAfter?{retry_after:error.retryAfter}:{})},error.status);
      // Upstream failures and SQL errors must never reflect credentials or
      // request bodies into public responses/logs.
      return reply({error:'Global service is temporarily unavailable'},503);
    }
  },
};
