// Disposable local project. No external service, PSina assignment or LAN listener.
import assert from 'node:assert/strict'
import {execFileSync} from 'node:child_process'
import {readFileSync,writeFileSync,rmSync} from 'node:fs'
import {join,resolve} from 'node:path'
import {fileURLToPath,pathToFileURL} from 'node:url'
const load=path=>import(pathToFileURL(resolve(path)))
const {execute}=await load('suite/main.mjs')
const {digest}=await load('suite/profile.mjs')
const shared=process.argv[3]?await load(process.argv[3]):null
const local=await load('tests/live.mjs')
const {cli,init,start,stop,tmp,data,keyfile,exe}=local
const path=name=>join(tmp,name)
const save=(name,body)=>{writeFileSync(path(name),JSON.stringify(body));return path(name)}
const json=file=>JSON.parse(readFileSync(file))
const script=fileURLToPath(new URL('./profile.mjs',import.meta.url))
const run=(...args)=>JSON.parse(execFileSync(process.execPath,[script,...args],{stdio:'pipe'}))
const stopLocal=()=>stop(local.srv)
try{
  const ip='192.168.56.10'
  const {issuer,adapter,origin,callback,logout}=run(ip)
  assert.equal(issuer,'https://psina.studio.test:8443')
  assert.equal(adapter,'https://psina.studio.test:8444')
  assert.equal(origin,'https://shnir.studio.test:8447')
  assert.equal(callback,origin+'/callback')
  assert.equal(logout,origin+'/backchannel')
  if(shared){
    const common=shared.profile(ip)
    assert.deepEqual({issuer,adapter},{issuer:common.issuer,adapter:common.adapter})
    assert.deepEqual({name:'shnir',origin,callback,logout},common.clients.find(x=>x.name==='shnir'))
  }
  for(const bad of ['127.0.0.1','0.0.0.0','192.0.2.1','example.org'])assert.throws(()=>run(bad))
  init()
  await start()
  cli('admin','projects','create','tide','QA')
  cli('admin','token','issue','tide','artist','operator','--out',keyfile('artist'))
  await stopLocal()
  const backup=path('backup')
  const archive=cli(null,'backup',backup)
  const b=json(new URL('./fixture.json',import.meta.url))
  for(const name of ['shnir','lode','smelter'])b[name].client='test-'+name
  Object.assign(b,{subject:'test-person',backup_sha256:archive.manifest_sha256,binary_sha256:digest(readFileSync(exe))})
  const plan=run(ip,save('input',b),path('out'))
  assert.ok(plan.written&&!plan.online_checked&&!plan.navigation)
  const c=json(path('out/private.json'))
  assert.equal(c.bind,ip)
  assert.equal(c.listen,'127.0.0.1:7445')
  assert.equal(c.adapter_origin,adapter)
  assert.equal(c.navigation,false)
  const ca=join(data,'cert.pem')
  Object.assign(c,{binary:exe,psina_home:resolve(process.argv[2]),suite:path('out/suite.json'),profile:path('out/psina.json'),
    data,backup,operator_file:keyfile('artist'),enrollment:save('enroll',{id:'demo',challenge:'offline'}),
    ca,adapter_cert:ca,adapter_key:join(data,'key.pem')})
  const config=save('config',c)
  const result=await execute(['doctor',config])
  assert.ok(!result.linked&&!result.online_checked&&result.detail&&!result.joint)
  assert.ok((await execute(['plan',config,'prove'])).approval)
  await assert.rejects(execute(['joint',config]),/joint_unavailable/)
  console.log('PASS LAN profile, DNS names, listener addresses, isolated Shnir, backup, doctor, plan prove, navigation disabled')
}finally{
  await stopLocal()
  rmSync(tmp,{recursive:true,maxRetries:5})
}
