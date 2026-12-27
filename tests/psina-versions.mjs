import assert from 'node:assert/strict'
import {execFileSync} from 'node:child_process'
import {readFileSync} from 'node:fs'
import {join,resolve} from 'node:path'
import {digest,issuerRevision,release} from '../suite/profile.mjs'
import {execute} from '../suite/main.mjs'

const versions=await execute(['capabilities'])
const read=(file,...args)=>execFileSync(file,args,{encoding:'utf8',windowsHide:true}).trim()
const revision=dir=>read('git','-C',dir,'rev-parse','HEAD')
const candidates=JSON.parse(readFileSync('target/psina/scripts/rc/products.json')).products
const expected=name=>candidates.find(r=>r.product===name)
assert.equal(revision('target/legacy'),expected('shnir').revision)
assert.equal(versions.issuer.revision,issuerRevision)
assert.equal(revision('target/psina'),issuerRevision)
assert.equal(revision('target/psina/product'),versions.smelter.revision)
assert.equal(revision('target/psina/source'),versions.lode.revision)
assert.equal(expected('lode').tree,versions.lode.adapter_tree)
assert.equal(expected('smelter').revision,versions.smelter.incompatible_patch_base)
assert.notEqual(expected('smelter').revision,versions.smelter.revision)
assert.notEqual(expected('shnir').version,release)
assert.equal(versions.joint.available,false)
const report={platform:process.platform,node:process.version,revision:revision('.'),joint:false,binaries:{}}
for(const [dir,product,version] of [
  ['.','shnir',release],['target/psina/product','smelter',versions.smelter.version],
  ['target/psina/source/lode','lode',versions.lode.version+'+psina.'+versions.lode.adapter_tree.slice(0,8)],
  ['target/psina/source/lode','loded'],['target/psina','psina']
]){
  const file=resolve(join(dir,'target','debug',product+(process.platform==='win32'?'.exe':'')))
  if(version)assert.equal(read(file,'--version'),product+' '+version)
  report.binaries[product]={version,sha256:digest(readFileSync(file))}
}
console.log(JSON.stringify(report))
