import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'
import {validate,digest,resolveEvidence,loadProfile} from '../suite/profile.mjs'
import {execute} from '../suite/main.mjs'
import {mcp} from '../suite/agent.mjs'
import {Readable} from 'node:stream'

const suite='examples/suite.json',profile='examples/psina.json'
const pins={suite_sha256:digest(readFileSync(suite)),profile_sha256:digest(readFileSync(profile))}
const {s,p,profile:input}=loadProfile(suite,profile,pins)
assert.throws(()=>loadProfile(suite,profile,{...pins,profile_sha256:'0'.repeat(64)}))
assert.equal(p.products.smelter.installation_id,'ci-a')
for(const patch of [
  {contract_version:2},{client_id:'sample-source'},{installation_id:'ci-b'},
  {origin:'https://remote.test'},{instance:'other'},{capability_version:2},{token:'forbidden'},
  {origin:'https://ci.example.org/?return=bad'},{projects:[{project_id:'tide',local_project:'Tide'}]}
]){
  const x=structuredClone(input)
  Object.assign(x.installations[0],patch)
  assert.throws(()=>validate(s,x))
}
const x=structuredClone(input)
x.installations.find(i=>i.product==='shnir').product_version='1.0.0-rc.1'
assert.throws(()=>validate(s,x))
const source={installation_id:'source-a',project_id:'tide',local_project:'game',
  revision:2,object_id:'a'.repeat(64),path:'Content/Environment/rock.txt',depot_id:17}
const build={installation_id:'ci-a',project_id:'tide',local_project:'tide',pipeline_id:'22222222-2222-4222-8222-222222222222',
  run_id:'33333333-3333-4333-8333-333333333333',attempt_id:'44444444-4444-4444-8444-444444444444',path:'builds/game.zip',size:10,sha256:'a'.repeat(64)}
for(const [name,v] of [['lode',source],['smelter',build]]){
  let allowed=true,calls=0
  const verify=async({locator})=>{calls++;return {allowed,locator}}
  const read=(ref=v,fn=verify)=>resolveEvidence(s,input,name,ref,fn)
  assert.deepEqual(await read(),v)
  allowed=false
  await assert.rejects(read())
  for(const patch of [{installation_id:'ci-b'},{project_id:'other'},{path:'../private'},{url:'x'},
    name==='lode'?{depot_id:18}:{sha256:'wrong'}])await assert.rejects(read({...v,...patch}))
  assert.equal(calls,2)
  const differences=name==='lode'?[{depot_id:18},{revision:3},{object_id:'b'.repeat(64)}]:[{attempt_id:'B'},{sha256:'b'.repeat(64)}]
  for(const diff of differences)await assert.rejects(read(v,async()=>({allowed:true,locator:{...v,...diff}})))
  await assert.rejects(read(v,null),{code:'unsupported_operation'})
}
const rows=[]
await mcp(p,{},Readable.from(['initialize','notifications/initialized','tools/list','tools/call','tools/call'].map((method,id)=>
  JSON.stringify({method,jsonrpc:'2.0',id:id===1?undefined:id,params:{name:id===3?'get_context':'shnir_summary',
    arguments:id===4?{raw:true}:{}}})+'\n')),row=>rows.push(row))
assert.deepEqual(rows[1].result.tools.map(t=>t.name),['shnir_summary'])
assert.ok(rows[2].error&&rows[3].error)
assert.equal((await execute(['capabilities'])).joint.available,false)
console.log('PASS profile pins, project identity, immutable evidence, revocation and MCP isolation')
