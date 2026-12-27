// Run in a disposable CI checkout after psina-versions.mjs --ci.
// The two products have independent auth checks. A successful Tide replay
// is not permission for Shnir to show a card or follow a source link.
import assert from 'node:assert/strict'
import {spawnSync} from 'node:child_process'
import {randomUUID} from 'node:crypto'
import {readFileSync,writeFileSync,unlinkSync} from 'node:fs'
import {join,resolve,delimiter} from 'node:path'
import {release} from '../suite/profile.mjs'

const lab=resolve('target/psina'),product=join(lab,'product')
const versions=JSON.parse(readFileSync('target/versions.json'))
const pins=JSON.parse(readFileSync('suite/compatibility.json')).integration_ci
assert.equal(versions.candidate,true)
assert.equal(versions.revision,process.env.GITHUB_SHA)
assert.equal(versions.smelter,pins.smelter)
assert.equal(versions.psina,pins.issuer)
assert.equal(versions.lode,pins.lode)
assert.equal(versions.binaries.shnir.version,release)
const env={...process.env,SHNIR_ROOT:resolve('.'),
  PATH:join(lab,'source/lode/target/debug')+delimiter+process.env.PATH}
function run(file){
  // Do not publish raw issuer output, local paths or synthetic subjects.
  const child=spawnSync(process.execPath,[file,lab],{cwd:product,env,encoding:'utf8',
    windowsHide:true,timeout:600000,maxBuffer:8*1024*1024})
  if(child.status!==0){
    // Include only source locations, never response bodies or command arguments.
    const frames=[...String(child.stderr).matchAll(/([a-zA-Z0-9_-]+\.mjs:\d+:\d+)/g)]
    console.error('Smelter test failed',file,child.status,frames.slice(0,6).map(m=>m[1]))
    throw Error('Smelter fixture failed')
  }
  return child.stdout.split(/\r?\n/)
}
const rows=run('tests/psina-a14.mjs').filter(s=>s.startsWith('{"A14":true')).map(s=>JSON.parse(s))
assert.deepEqual(rows.map(r=>r.floor),[9,10])
const migrations=rows.map(({source,sha256,protocol,floor,T142,T143,T144})=>{
  assert.equal(source,pins.smelter)
  assert.equal(sha256,versions.binaries.smelter.sha256)
  assert.equal(protocol,1)
  assert.ok(T142.streamStopMs>=0&&T142.streamStopMs<=5000)
  assert.equal(T143.staleLinkDenied,true)
  assert.equal(T144.deliveries,2)
  assert.equal(T144.launches,1)
  assert.equal(T144.rollback,true)
  return {floor,rollback:T144.rollback,streamStopMs:T142.streamStopMs}
})
console.log('PASS Smelter 1.4.1 A14, floors 9 and 10, rollback and stale link')

// The upstream Tide harness pins rc.1. Adapt only that expectation in
// temporary siblings, retaining its four SHA-256 checks on Shnir tests.
const created=[],id=randomUUID()
function copy(name,from,to){
  const dir=join(product,'tests')
  const src=readFileSync(join(dir,name),'utf8')
  assert.equal(src.split(from).length,2)
  const dest=id+'-'+name
  writeFileSync(join(dir,dest),src.replace(from,to),{flag:'wx'})
  created.push(join(dir,dest))
  return dest
}
try{
  const tide=copy('psina-tide.mjs','shnir 1.0.0-rc.1','shnir '+release)
  const suite=copy('psina-suite.mjs','./psina-tide.mjs','./'+tide)
  const prefix='PSina / Smelter / Shnir / Lode Tide passed '
  const lines=run(join('tests',suite)).filter(s=>s.startsWith(prefix))
  assert.equal(lines.length,1)
  const r=JSON.parse(lines[0].slice(prefix.length))
  assert.equal(r.project,'tide')
  assert.ok(r.pipeline_id&&r.run_id&&r.attempt_id)
  assert.match(r.sha256,/^[a-f0-9]{64}$/)
  assert.equal(r.revision,2)
  assert.equal(r.head,3)
  const report={platform:process.platform,revision:versions.revision,smelter:pins.smelter,
    psina:pins.issuer,lode:pins.lode,migrations,source_build:true,adapted_fixture:true,
    exact_attempt:true,revision_read:r.revision,head:r.head,sha256:r.sha256,joint:false}
  writeFileSync('target/attempt.json',JSON.stringify(report)+'\n')
  console.log(JSON.stringify(report))
}finally{
  for(const path of created)unlinkSync(path)
}
