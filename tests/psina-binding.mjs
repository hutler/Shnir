// No credentials, real requests or capability overrides. Exercise the same
// target response check as resolveEvidence, behind the closed detail gate.
import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'
import {checkEvidenceAtTarget,digest,resolveEvidence} from '../suite/profile.mjs'

const suite=JSON.parse(readFileSync('examples/suite.json'))
const profile=JSON.parse(readFileSync('examples/psina.json'))
const source={installation_id:'source-a',project_id:'tide',local_project:'game',
  depot_id:17,branch:'main',revision:2,path:'Content/Environment/rock.txt',object_id:digest('fixture-a')}
const build={installation_id:'ci-a',project_id:'tide',local_project:'tide',
  pipeline_id:'11111111-1111-4111-8111-111111111111',run_id:'22222222-2222-4222-8222-222222222222',
  attempt_id:'33333333-3333-4333-8333-333333333333',path:'builds/game.zip',size:9,sha256:digest('fixture-a')}

// The user still has an old link but a newly pinned profile names a new
// depot. Reject the old identity even before checking revision.read or detail.read.
const renewed=structuredClone(profile)
renewed.installations.find(i=>i.product==='lode').projects[0].depot_id=18
let calls=0
await assert.rejects(resolveEvidence(suite,renewed,'lode',source,async()=>{calls++}),{code:'binding_mismatch'})
assert.equal(calls,0)

for(const [name,locator] of [['lode',source],['smelter',build]]){
  const lode=name==='lode'
  const operation=lode?'revision.read':'runs.read'
  const request={name,operation,origin:suite[name].origin,locator}
  const original=structuredClone(request)
  const correct=lode?{installation_id:'source-a',depot:'game',depot_id:17,branch:'main',
    revision:2,path:source.path,object_id:source.object_id}:
    {path:build.path,size:build.size,sha256:build.sha256}
  let observed=correct,allowed=true,reads=0,offline=false
  async function lookup(query){
    reads++
    assert.deepEqual(query,original)
    if(offline)throw Error('private upstream details')
    // Even an exact echo plus allowed=true must not override changed live data.
    return {allowed,locator:query.locator,observed}
  }
  if(lode){
    await assert.rejects(checkEvidenceAtTarget({...request,operation:'path.read'},lookup),
      {code:'unsupported_operation'})
    assert.equal(reads,0)
  }
  const check=()=>checkEvidenceAtTarget(request,lookup)
  const deny=async()=>assert.rejects(check(),{code:'denied',message:'denied'})
  assert.equal(await check(),undefined)
  const changes=lode?[
    null, // deleted
    {...correct,depot_id:18}, // same name, same content, different active depot
    {...correct,depot_id:Number.MAX_SAFE_INTEGER+1},
    {...correct,depot_id:undefined},
    {...correct,depot:'renamed'},
    {...correct,installation_id:'other'},
    {...correct,branch:'other'},
    {...correct,revision:3},
    {...correct,path:'Content/Private/rock.txt'},
    {path:source.path,revision:2,object_id:source.object_id}, // legacy M10 reply
    {...correct,object_id:digest('fixture-b')},
    {...correct,object_id:undefined}
  ]:[
    null,
    {...correct,sha256:digest('fixture-b')}, // same length, valid but different digest
    {...correct,sha256:undefined},
    {...correct,size:10},
    {...correct,path:'builds/other.zip'}
  ]
  for(observed of changes)await deny()
  observed=correct
  allowed=false
  await deny()
  allowed=true
  offline=true
  await deny()
  assert.equal(reads,changes.length+3)
  assert.deepEqual(request,original)
}
console.log('PASS replaced depot, changed object or artifact, revoked and offline target on repeated resolution')
