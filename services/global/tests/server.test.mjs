import test from 'node:test';
import assert from 'node:assert/strict';
import {fixture, OWNER} from './fixture.mjs';

test('a default server must be one of the shared servers',async()=>{
  const f=await fixture(),owner=await f.login(OWNER);
  const id=await f.create(owner);
  const initial=await f.publish(id,owner);
  const value=structuredClone(initial.value.manifest);value.revision=2;
  value.content={resource_packs:[],servers:[{name:'Friends',address:'play.example.test'}],active_resource_packs:[],default_server:'other.example.test'};
  assert.equal((await f.request(`instances/${id}/pack`,owner,value)).status,400);
  value.content.default_server='play.example.test';
  const published=await f.request(`instances/${id}/pack`,owner,value);
  assert.equal(published.status,200);
  assert.equal(published.value.manifest.content.default_server,'play.example.test');
  f.db.close();
});
