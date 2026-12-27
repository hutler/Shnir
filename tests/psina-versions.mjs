import assert from 'node:assert/strict'
import {execFileSync} from 'node:child_process'
import {readFileSync} from 'node:fs'
import {join,resolve} from 'node:path'
import {digest,issuerRevision,release} from '../suite/profile.mjs'
import {execute} from '../suite/main.mjs'

const versions=await execute(['capabilities'])
assert.ok(process.argv.length===2||process.argv.length===3&&['--candidate','--lode-t248','--ci'].includes(process.argv[2]))
const next=process.argv[2]?versions.next_lab:null
const ci=process.argv[2]==='--ci'?versions.integration_ci:null
const integrated=ci?{...versions.lode_t248,revision:ci.lode,version:ci.lode_version}:
  process.argv[2]==='--lode-t248'?versions.lode_t248:null
const smelter=next?.smelter??versions.smelter
const psina=next?.psina??versions.issuer
const lode=integrated??next?.lode??versions.lode
const read=(file,...args)=>execFileSync(file,args,{encoding:'utf8',windowsHide:true}).trim()
const revision=dir=>read('git','-C',dir,'rev-parse','HEAD')
const candidates=JSON.parse(readFileSync('target/psina/scripts/rc/products.json')).products
const expected=name=>candidates.find(r=>r.product===name)
assert.equal(revision('target/legacy'),expected('shnir').revision)
assert.equal(versions.issuer.revision,issuerRevision)
if(next){
  if(ci){
    assert.equal(revision('.'),process.env.GITHUB_SHA)
    assert.equal(ci.issuer,psina.revision)
    assert.equal(ci.smelter,smelter.revision)
    assert.equal(ci.joint,false)
  }else assert.equal(revision('.'),next.shnir.revision)
  assert.equal(release,next.shnir.version)
  const git=(...args)=>read('git','-C','target/psina/source',...args)
  if(integrated){
    assert.equal(integrated.apply_core_patch,false)
    assert.equal(git('rev-parse','HEAD:lode'),integrated.lode_tree)
    assert.equal(git('rev-parse','HEAD:lode/crates'),integrated.crates_tree)
    git('diff','--quiet','HEAD','--')
  }else{
    assert.equal(git('rev-parse',git('write-tree')+':lode'),lode.adapter_tree)
    git('diff','--quiet','--','lode')
  }
  for(const dir of ['.','target/psina','target/psina/product'])read('git','-C',dir,'diff','--quiet','HEAD','--')
}
assert.equal(revision('target/psina'),psina.revision)
assert.equal(revision('target/psina/product'),smelter.revision)
assert.equal(revision('target/psina/source'),lode.revision)
assert.equal(expected('lode').tree,versions.lode.adapter_tree)
assert.equal(expected('smelter').revision,versions.smelter.incompatible_patch_base)
assert.notEqual(expected('smelter').revision,smelter.revision)
assert.notEqual(expected('shnir').version,release)
assert.equal(versions.joint.available,false)
const report={candidate:Boolean(next),psina:psina.revision,smelter:smelter.revision,lode:lode.revision,core:integrated?.lode_tree??lode.adapter_tree,crates:integrated?.crates_tree,
  platform:process.platform,node:process.version,revision:revision('.'),joint:false,binaries:{}}
for(const [dir,product,version] of [
  ['.','shnir',release],['target/psina/product','smelter',smelter.version],
  ['target/psina/source/lode','lode',integrated?.version??next?.lode.version??versions.lode.version+'+psina.'+versions.lode.adapter_tree.slice(0,8)],
  ['target/psina/source/lode','loded',integrated?.version],['target/psina','psina']
]){
  const file=resolve(join(dir,'target','debug',product+(process.platform==='win32'?'.exe':'')))
  if(version)assert.equal(read(file,'--version'),product+' '+version)
  report.binaries[product]={version,sha256:digest(readFileSync(file))}
}
console.log(JSON.stringify(report))
