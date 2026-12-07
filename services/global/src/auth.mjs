import {fail, identifier, identity, keys, now, random, digest, outbound, json, bytes,hex} from './common.mjs';
import * as certificate from './certificate.mjs';

export async function challenge(request, env) {
  const value = await json(request); keys(value, ['uuid','name']); identity(value);
  const time = now();
  const ipHash = await digest(new TextEncoder().encode(request.headers.get('CF-Connecting-IP') || 'local'));
  const bucket = `${ipHash}:${Math.floor(time / 600)}`;
  const count = await env.DB.prepare('INSERT INTO rates(bucket,count,expires) VALUES(?,1,?) ON CONFLICT(bucket) DO UPDATE SET count=count+1 RETURNING count').bind(bucket, time + 1200).first();
  if (count.count > 20) fail(429, 'Too many authentication attempts; try again later');
  await env.DB.batch([
    env.DB.prepare('DELETE FROM challenges WHERE expires < ?').bind(time),
    env.DB.prepare('DELETE FROM sessions WHERE expires < ?').bind(time),
    env.DB.prepare('DELETE FROM rates WHERE expires < ?').bind(time),
  ]);
  const id = random(16);
  // Domain separation prevents a malicious service from relaying the launcher's
  // proof into an unrelated Minecraft server's login handshake.
  const serverId = hex(await crypto.subtle.digest('SHA-1',new TextEncoder().encode(`Noxmera Global v1\n${new URL(request.url).origin}\n${id}`)));
  await env.DB.prepare('INSERT INTO challenges(id,server_id,uuid,name,expires) VALUES(?,?,?,?,?)').bind(id, serverId, value.uuid, value.name, time + 120).run();
  return {id, server_id:serverId, expires:time + 120};
}
export async function complete(request, env) {
  const value = await json(request); keys(value, ['id','certificate','signature','profile']); identifier(value.id);
  const proof = await env.DB.prepare('DELETE FROM challenges WHERE id=? RETURNING *').bind(value.id).first();
  if (!proof || proof.expires < now()) fail(401, 'Authentication challenge expired');
  let account;
  if(value.certificate!==undefined) {
    account=await certificate.verify(env,request,proof,value);
  } else {
  // Legacy session proof; the certificate path avoids Mojang blocking server IPs.
  // The Minecraft access token is sent only by the launcher to Mojang's /join.
  // This service sees only the one-use server hash and Mojang's verified result.
  const url = new URL('https://sessionserver.mojang.com/session/minecraft/hasJoined');
  url.searchParams.set('username', proof.name); url.searchParams.set('serverId', proof.server_id);
  const response = await outbound(env, url.toString(), {redirect:'manual', headers:{'User-Agent':'NoxmeraGlobal/1'}});
  if (response.status !== 200) fail(response.status === 204 ? 401 : 503, `Minecraft could not verify the Global login (HTTP ${response.status})`);
  let profile;
  try { profile = JSON.parse(new TextDecoder().decode(await bytes(response, 16384))); }
  catch (error) { if (error?.status) throw error; fail(503, 'Invalid Minecraft verification response'); }
  account = identity({uuid:profile.id, name:profile.name});
  if (account.uuid !== proof.uuid) fail(401, 'Minecraft identity does not match');
  }
  const token = random(32), expires = now() + 3600;
  await env.DB.batch([
    env.DB.prepare('INSERT INTO users(uuid,name) VALUES(?,?) ON CONFLICT(uuid) DO UPDATE SET name=excluded.name').bind(account.uuid, account.name),
    env.DB.prepare('INSERT INTO sessions(hash,uuid,expires) VALUES(?,?,?)').bind(await digest(new TextEncoder().encode(token)), account.uuid, expires),
  ]);
  return {token, expires, identity:account};
}
export async function actor(request, env) {
  const authorization = request.headers.get('Authorization') || '';
  if (!/^Bearer [a-f0-9]{64}$/.test(authorization)) fail(401, 'Sign in with Minecraft to use Global');
  const hash = await digest(new TextEncoder().encode(authorization.substring(7)));
  const account = await env.DB.prepare('SELECT users.uuid,users.name FROM sessions JOIN users USING(uuid) WHERE hash=? AND expires>?').bind(hash, now()).first();
  if (!account) fail(401, 'Global login expired');
  return account;
}
