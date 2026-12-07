import {webcrypto} from 'node:crypto';
const crypto=webcrypto;
const base64=bytes=>Buffer.from(bytes).toString('base64');
async function generate(hash) {
  return crypto.subtle.generateKey({name:'RSASSA-PKCS1-v1_5',modulusLength:2048,publicExponent:new Uint8Array([1,0,1]),hash},true,['sign','verify']);
}
export async function certificateFixture(f) {
  const root=await generate('SHA-1');
  const publicKey=base64(await crypto.subtle.exportKey('spki',root.publicKey));
  const upstream=f.env.OUTBOUND_FETCH;
  let sessionCalls=0;
  f.env.OUTBOUND_FETCH=async (url,options) => {
    if(new URL(url).hostname==='api.minecraftservices.com') {
      if(options.headers.Authorization) throw new Error('Minecraft credentials reached the Worker');
      return Response.json({playerCertificateKeys:[{publicKey}],profilePropertyKeys:[{publicKey}]});
    }
    if(new URL(url).hostname==='sessionserver.mojang.com') {sessionCalls++;return new Response(null,{status:403});}
    return upstream(url,options);
  };
  const leaves=new Map();
  async function packet(account,challenge,{origin='https://global.test',profileTimestamp=Date.now(),expires=Date.now()+3600000}={}) {
    if(!leaves.has(account.uuid)) leaves.set(account.uuid,await generate('SHA-256'));
    const leaf=leaves.get(account.uuid);
    const publicDer=new Uint8Array(await crypto.subtle.exportKey('spki',leaf.publicKey));
    const payload=new Uint8Array(24+publicDer.length);
    payload.set(Buffer.from(account.uuid,'hex'),0);
    new DataView(payload.buffer).setBigInt64(16,BigInt(expires));payload.set(publicDer,24);
    const certSignature=await crypto.subtle.sign('RSASSA-PKCS1-v1_5',root.privateKey,payload);
    const value=base64(new TextEncoder().encode(JSON.stringify({timestamp:profileTimestamp,profileId:account.uuid,profileName:account.name,textures:{}})));
    const profileSignature=await crypto.subtle.sign('RSASSA-PKCS1-v1_5',root.privateKey,new TextEncoder().encode(value));
    const proof=new TextEncoder().encode(`Noxmera Global certificate v1\n${origin}\n${challenge.id}\n${account.uuid}`);
    return {id:challenge.id,certificate:{public_key:base64(publicDer),expires:new Date(expires).toISOString(),signature:base64(certSignature)},
      signature:base64(await crypto.subtle.sign('RSASSA-PKCS1-v1_5',leaf.privateKey,proof)),profile:{value,signature:base64(profileSignature)}};
  }
  return {packet,get sessionCalls(){return sessionCalls;}};
}
