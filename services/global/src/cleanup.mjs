// Retire first, then remove only this instance's remote storage. Persistent jobs
// survive upstream outages and Worker termination; live writers fence deletion.
import {fail, now, random} from './common.mjs';
import * as github from './github.mjs';
import * as storage from './storage.mjs';

export async function withWrite(env,item,account,work) {
  const token=random(16);
  const lease=await env.DB.prepare("INSERT INTO global_writes(token,instance_id,expires) SELECT ?,?,? WHERE EXISTS(SELECT 1 FROM instances WHERE id=? AND published=1 AND (owner_uuid=? OR EXISTS(SELECT 1 FROM members WHERE instance_id=instances.id AND uuid=? AND role='editor')))")
    .bind(token,item.id,now()+600,item.id,account.uuid,account.uuid).run();
  if (lease.meta.changes!==1) fail(409,'Global instance or publishing permissions changed');
  try {
    return await work({...env,GITHUB_WRITE_SIGNAL:AbortSignal.timeout(240000)});
  } finally {
    await env.DB.prepare('DELETE FROM global_writes WHERE token=?').bind(token).run();
    await cleanOne(env,item.id);
  }
}
export async function retire(env,item,account) {
  if (item.owner_uuid!==account.uuid) fail(403,'Only the owner can manage this Global instance');
  await env.DB.batch([
    env.DB.prepare('UPDATE instances SET published=0,access_revision=access_revision+1 WHERE id=? AND owner_uuid=? AND published=1').bind(item.id,account.uuid),
    env.DB.prepare('INSERT INTO global_cleanup(instance_id,created) SELECT id,? FROM instances WHERE id=? AND owner_uuid=? AND published=0 ON CONFLICT DO NOTHING').bind(now(),item.id,account.uuid),
  ]);
  await cleanOne(env,item.id);
}
export async function adminRetire(env,item,account,revision) {
  if (!env.PUBLISHER_UUID || account.uuid!==env.PUBLISHER_UUID) fail(403,'Only the Global administrator can retire other instances');
  const result=await env.DB.batch([
    env.DB.prepare('UPDATE instances SET published=0,access_revision=access_revision+1 WHERE id=? AND revision=? AND published=1').bind(item.id,revision),
    env.DB.prepare('INSERT INTO global_cleanup(instance_id,created) SELECT id,? FROM instances WHERE id=? AND revision=? AND published=0 ON CONFLICT DO NOTHING').bind(now(),item.id,revision),
  ]);
  if (result[0].meta.changes!==1) fail(409,'Global changed; refresh before deleting');
  await cleanOne(env,item.id);
}
export async function cleanOne(env,id) {
  const item=await env.DB.prepare('SELECT instances.* FROM instances JOIN global_cleanup ON instances.id=global_cleanup.instance_id WHERE instances.id=? AND published=0').bind(id).first();
  if (!item || await env.DB.prepare('SELECT 1 AS active FROM global_writes WHERE instance_id=? AND expires>?').bind(id,now()).first()) return;
  let stage='r2';
  try {
    if(!await storage.remove(env,item))return;
    stage='github';
    await github.removeInstance(env,item);
    stage='database';
    await env.DB.batch([
      env.DB.prepare('DELETE FROM chunks WHERE instance_id=?').bind(id),
      env.DB.prepare('DELETE FROM artwork WHERE instance_id=?').bind(id),
      env.DB.prepare('DELETE FROM global_writes WHERE instance_id=?').bind(id),
      env.DB.prepare('UPDATE instances SET manifest=NULL,github_path=NULL,release_id=NULL WHERE id=? AND published=0').bind(id),
      env.DB.prepare('DELETE FROM global_cleanup WHERE instance_id=?').bind(id),
    ]);
  } catch (error) {
    // No credential-bearing upstream exception is logged or sent to clients.
    // The tombstone and cleanup job remain for the next scheduled attempt.
    console.warn('Global cleanup pending',JSON.stringify({instance_id:id,stage,status:Number.isInteger(error?.status)?error.status:0}));
  }
}
export async function cleanNext(env) {
  // One job per run keeps subrequests bounded (R2 paging in storage.remove). Skip blocked
  // jobs so one still-running upload cannot starve other retired instances.
  const job=await env.DB.prepare('SELECT instance_id FROM global_cleanup WHERE NOT EXISTS(SELECT 1 FROM global_writes WHERE instance_id=global_cleanup.instance_id AND expires>?) ORDER BY created,instance_id LIMIT 1').bind(now()).first();
  if (job) await cleanOne(env,job.instance_id);
}
