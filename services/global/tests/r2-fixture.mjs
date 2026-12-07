export class Bucket {
  objects=new Map();
  async put(key,bytes,options={}){const content=new Uint8Array(bytes).slice();if(this.beforePut)await this.beforePut(key);if(options.sha256){const hash=Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',content)),v=>v.toString(16).padStart(2,'0')).join('');if(hash!==options.sha256)throw Error('SHA-256 checksum mismatch');}this.objects.set(key,content);return {key,size:content.length};}
  async get(key,options={}){
    const content=this.objects.get(key);if(!content)return null;
    const {offset=0,length=content.length}=options.range??{};
    const part=content.subarray(offset,offset+length);
    return {size:content.length,body:new Response(part).body,text:async()=>new TextDecoder().decode(part)};
  }
  async list({prefix,limit}){const keys=[...this.objects.keys()].filter(key=>key.startsWith(prefix)).sort();return {objects:keys.slice(0,limit).map(key=>({key})),truncated:keys.length>limit};}
  async delete(keys){if(this.failDelete)throw Error('Fixture R2 outage');for(const key of Array.isArray(keys)?keys:[keys])this.objects.delete(key);}
}
