// Run from the pinned Shnir checkout. No network, grants or service changes.
import {isIPv4} from 'node:net'
import {resolve,join} from 'node:path'
import {pathToFileURL} from 'node:url'
import {readFileSync,mkdirSync,writeFileSync} from 'node:fs'
import assert from 'node:assert/strict'
const [ip,input,output]=process.argv.slice(2)
assert(isIPv4(ip)&&/^(10\.|192\.168\.|172\.(1[6-9]|2[0-9]|3[01])\.)/.test(ip),'private IPv4 required')
const read=file=>JSON.parse(readFileSync(file))
const {validate,digest}=await import(pathToFileURL(resolve('suite/profile.mjs')))
const suite=read('examples/suite.json'),profile=read('examples/psina.json')
const issuer='https://psina.studio.test:8443',adapter='https://psina.studio.test:8444'
const origins={shnir:'https://shnir.studio.test:8447',smelter:'https://smelter.studio.test:8446',lode:'https://lode.studio.test:8448'}
const b=input?read(input):read(new URL('./fixture.json',import.meta.url))
assert(b.project==='tide'&&b.shnir.installation==='shnir-tide')
profile.issuer=issuer
profile.installations=profile.installations.filter(i=>i.instance===suite[i.product].instance)
for(const i of profile.installations){
  const name=i.product
  i.origin=suite[name].origin=origins[name]
  i.installation_id=b[name].installation
  i.client_id=b[name].client
  i.capabilities={shnir:['detail.read'],smelter:['runs.read'],lode:['revision.read']}[name]
  if(name==='smelter')i.product_version='1.4.1'
  if(name==='lode')i.projects[0].depot_id=b.lode.depot_id
}
const p=validate(suite,profile)
assert.equal(p.web_origin,origins.shnir)
const str=v=>JSON.stringify(v,null,2)+'\n'
const c=read('examples/psina-private.template.json')
Object.assign(c,{bind:ip,listen:'127.0.0.1:7445',adapter_origin:adapter,navigation:false,
  suite_sha256:digest(str(suite)),profile_sha256:digest(str(profile)),
  binary:'/opt/shnir/target/release/shnir',psina_home:'/opt/psina-client',
  web_cert:'/run/shnir/web.pem',web_key:'/run/shnir/web-key.pem',
  client_secret:'/run/shnir/oidc',adapter_cert:'/run/shnir/mtls.pem',adapter_key:'/run/shnir/mtls-key.pem',
  enrollment:'/run/shnir/enrollment.json',operator_file:'/run/shnir/operator'})
if(output){
  assert(input&&typeof b.subject==='string'&&b.subject!=='REPLACE'&&/^[a-zA-Z0-9_-]{1,256}$/.test(b.subject))
  assert([b.binary_sha256,b.backup_sha256].every(x=>typeof x==='string'&&/^[a-f0-9]{64}$/.test(x)))
  assert(!profile.installations.some(i=>i.client_id.startsWith('fixture-')))
  Object.assign(c,{subject:b.subject,backup_sha256:b.backup_sha256,binary_sha256:b.binary_sha256})
  mkdirSync(output,{mode:0o700})
  for(const [name,value] of Object.entries({suite,psina:profile,private:c})){
    writeFileSync(join(output,name+'.json'),str(value),{mode:0o600,flag:'wx'})
  }
}
console.log(str({issuer,adapter,bind:ip,origin:p.web_origin,callback:p.web_origin+'/callback',
  logout:p.web_origin+'/backchannel',installation:p.products.shnir.installation_id,project:p.project_id,
  local:p.products.shnir.local_project,capabilities:p.products.shnir.capabilities,navigation:false,
  fixture:!input,written:!!output,online_checked:false}))
