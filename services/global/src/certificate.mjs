// Mojang-signed public data only; Minecraft bearer/private keys never enter here.
import PINNED from './minecraft-publickeys.json' with {type:'json'};
import {bytes, fail, identity, keys, now, outbound} from './common.mjs';

let cachedRoots;
let cacheUntil=0;
const imported=new Map();
function decode(value,max) {
  if(typeof value!=='string' || !value || value.length>max || !/^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/.test(value)) fail(400,'Invalid Minecraft certificate encoding');
  let binary;
  try {binary=atob(value);} catch {fail(400,'Invalid Minecraft certificate encoding');}
  return Uint8Array.from(binary,c=>c.charCodeAt(0));
}
async function roots(env) {
  const fixture=typeof env.OUTBOUND_FETCH==='function';
  if(!fixture && cachedRoots && cacheUntil>now()) return cachedRoots;
  let value=PINNED;
  try {
    const response=await outbound(env,'https://api.minecraftservices.com/publickeys',{redirect:'manual',headers:{'User-Agent':'NoxmeraGlobal/1'}});
    if(response.ok) {
      const live=JSON.parse(new TextDecoder().decode(await bytes(response,65536)));
      if(['profilePropertyKeys','playerCertificateKeys'].every(group=>Array.isArray(live[group]) && live[group].length>0 && live[group].length<=8 && live[group].every(key=>typeof key.publicKey==='string' && key.publicKey.length<=2048))) value=live;
    }
  } catch { /* Offline fallback is the public Mojang key set shipped with this Worker. */ }
  if(!fixture) {cachedRoots=value;cacheUntil=now()+21600;}
  return value;
}
async function rsa(publicKey,hash) {
  const id=`${hash}:${publicKey}`;
  if(imported.has(id)) return imported.get(id);
  let key;
  try {key=await crypto.subtle.importKey('spki',decode(publicKey,8192),{name:'RSASSA-PKCS1-v1_5',hash},false,['verify']);}
  catch {fail(400,'Invalid Minecraft public key');}
  if(key.algorithm.modulusLength<2048 || key.algorithm.modulusLength>4096) fail(400,'Unsupported Minecraft public key');
  if(imported.size>=32) imported.delete(imported.keys().next().value);
  imported.set(id,key);
  return key;
}
async function signedBy(roots,signature,data) {
  const decoded=decode(signature,2048);
  for(const root of roots) if(await crypto.subtle.verify('RSASSA-PKCS1-v1_5',await rsa(root.publicKey,'SHA-1'),decoded,data)) return true;
  return false;
}
export function proofData(origin,id,uuid) {
  return new TextEncoder().encode(`Noxmera Global certificate v1\n${origin}\n${id}\n${uuid}`);
}
export async function verify(env,request,challenge,value) {
  keys(value.certificate,['public_key','expires','signature']);
  keys(value.profile,['value','signature']);
  const certificate=value.certificate;
  const expires=typeof certificate.expires==='string' && certificate.expires.length<=40 && /Z$/.test(certificate.expires)?Date.parse(certificate.expires):NaN;
  if(!Number.isSafeInteger(expires) || expires<=Date.now() || expires>Date.now()+7*86400000) fail(401,'Minecraft certificate expired or invalid');
  const publicDer=decode(certificate.public_key,8192);
  const payload=new Uint8Array(24+publicDer.length);
  for(let i=0;i<16;i++) payload[i]=parseInt(challenge.uuid.slice(i*2,i*2+2),16);
  new DataView(payload.buffer).setBigInt64(16,BigInt(expires));
  payload.set(publicDer,24);
  const official=await roots(env);
  if(!await signedBy(official.playerCertificateKeys,certificate.signature,payload)) fail(401,'Minecraft certificate does not belong to this UUID');
  const data=proofData(new URL(request.url).origin,challenge.id,challenge.uuid);
  if(!await crypto.subtle.verify('RSASSA-PKCS1-v1_5',await rsa(certificate.public_key,'SHA-256'),decode(value.signature,2048),data)) fail(401,'Minecraft certificate proof does not match');
  // Signed textures also bind the canonical username to this UUID. The private
  // certificate proof, not this publicly readable texture property, proves login.
  if(typeof value.profile.value!=='string' || value.profile.value.length>16384) fail(400,'Invalid Minecraft profile proof');
  if(!await signedBy(official.profilePropertyKeys,value.profile.signature,new TextEncoder().encode(value.profile.value))) fail(401,'Minecraft profile proof is not signed');
  let profile;
  try {profile=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(decode(value.profile.value,16384)));}
  catch {fail(400,'Invalid Minecraft profile proof');}
  const account=identity({uuid:profile.profileId,name:profile.profileName});
  if(account.uuid!==challenge.uuid || !Number.isSafeInteger(profile.timestamp) || profile.timestamp<Date.now()-86400000 || profile.timestamp>Date.now()+300000) fail(401,'Minecraft profile proof is stale or belongs to another UUID');
  return account;
}
