import assert from 'node:assert/strict'
import {execFileSync} from 'node:child_process'
import {randomUUID} from 'node:crypto'
import {DatabaseSync} from 'node:sqlite'
import {mkdirSync,readFileSync,writeFileSync} from 'node:fs'
import {join,resolve} from 'node:path'
import {peer} from '../target/psina/scripts/mtls.mjs'
import {spare} from '../target/psina/scripts/lode-server.mjs'
import {scopes} from '../suite/bridge.mjs'
import {supervise} from '../suite/channel.mjs'
import {instance,libraries,connect} from '../suite/runtime.mjs'
import {digest,loadProfile} from '../suite/profile.mjs'
import {execute} from '../suite/main.mjs'

export async function provision({lab,db,artists,owner,product,binary}){
  const who=artists.b,actor='artist',installation='shnir-test',project='tide'
  const path=file=>join(db.root,file)
  const data=path('clean'),backup=path('backup'),operator_file=path('key')
  const listen='127.0.0.1:'+await spare()
  const run=(...args)=>JSON.parse(execFileSync(binary,['--data-dir',data,'--json',...args],{stdio:'pipe',windowsHide:true}))
  run('init')
  const ch=supervise(binary,data,listen)
  try{
    await ch.call('inventory',{installation,project})
    const admin=(...args)=>run('--server','https://'+listen,'--token-file',join(data,'admin.token'),...args)
    admin('projects','create',project,'QA')
    admin('token','issue',project,actor,'operator','--out',operator_file)
  }finally{await ch.close()}
  const archive=run('backup',backup)
  const api=async(action,body={},user=owner)=>{
    const result=await user.client.post('adapter',{action,installation,...body})
    assert.equal(result.status,200,action)
    return result.body
  }
  await api('register',{product:'shnir',fingerprint:peer(lab,'d').fingerprint,owner:product.id,
    adapter_version:'1.0',contract_version:1,capability_version:1})
  await api('map',{project,local_project:project,targets:scopes(project).map(t=>({...t,local_role:t.operation}))})
  const {id,challenge}=await api('begin-link',{},who)
  const origin='https://127.0.0.2:'+await spare()
  const {client_id,client_secret}=lab.command('oidc-client','web',origin+'/callback',origin+'/backchannel')
  const s=JSON.parse(readFileSync('../../examples/suite.json')),profile=JSON.parse(readFileSync(process.env.SHNIR_TEST_PROFILE??'../../examples/psina.json'))
  s.shnir.origin=origin
  profile.issuer=lab.base
  Object.assign(profile.installations.find(i=>i.product==='shnir'),{origin,client_id,installation_id:installation})
  const save=(file,v)=>writeFileSync(file,JSON.stringify(v),{mode:0o600})
  const sha=file=>digest(readFileSync(file))
  const config=path('private.json'),suite=path('suite.json'),binding=path('binding.json'),enrollment=path('enrollment')
  save(suite,s)
  save(binding,profile)
  save(enrollment,{id,challenge})
  writeFileSync(path('client'),client_secret,{mode:0o600})
  const c={binary,binary_sha256:sha(binary),psina_home:resolve('.'),data,backup,backup_sha256:archive.manifest_sha256,
    actor,subject:who.id,enrollment,operator_file,suite,profile:binding,suite_sha256:sha(suite),profile_sha256:sha(binding),
    client_secret:path('client'),adapter_origin:lab.adapterBase,ca:path('tls/ca.pem'),
    adapter_cert:path('tls/d-cert.pem'),adapter_key:path('tls/d-key.pem'),state_file:path('enroll.sqlite')}
  save(config,c)
  const call=(op,arg)=>execute([op,config,arg])
  const apply=async op=>call(op,(await call('plan',op)).approval)
  assert.equal((await call('doctor')).linked,false)
  await assert.rejects(call('prove','wrong'),/approval_mismatch/)
  for(const schema of [4,999]){
    const dir=path('schema-'+schema)
    mkdirSync(dir)
    const tmp=new DatabaseSync(join(dir,'shnir.db'))
    tmp.exec('PRAGMA user_version='+schema)
    tmp.close()
    const before=sha(join(dir,'shnir.db'))
    save(config,{...c,data:dir})
    await assert.rejects(call('doctor'),/unsupported_schema/)
    assert.equal(sha(join(dir,'shnir.db')),before)
  }
  save(config,{...c,binary_sha256:'0'.repeat(64)})
  await assert.rejects(call('doctor'),/binary_mismatch/)
  save(config,{...c,backup_sha256:'0'.repeat(64)})
  await assert.rejects(call('plan','prove'),/backup_mismatch/)
  save(config,c)
  assert.equal((await apply('prove')).linked,false)
  assert.equal((await api('report',{id},who)).local_id,actor)
  await api('consent',{id,local_id:actor,accept:true},who)
  save(enrollment,{id,receipt_id:randomUUID()})
  assert.equal((await apply('activate')).changed,true)
  assert.equal((await apply('activate')).changed,false)
  await api('bind-client',{client_id})
  const transition=async mode=>{
    const {inventory_id}=await apply('inventory')
    await api('mode',{inventory_id,mode,pilot:mode==='pilot'?[actor]:[],confirm:true})
    if(mode==='pilot'){
      const {p}=loadProfile(suite,binding,c)
      const libs=await libraries(c.psina_home)
      const send=libs.createTransport({origin:c.adapter_origin,installation,ca:lab.ca,
        cert:readFileSync(c.adapter_cert),key:readFileSync(c.adapter_key)})
      const channel=supervise(binary,data,'127.0.0.1:0')
      try{
        await assert.rejects(connect(instance(p,c,channel.call),p,{...libs,ca:lab.ca,clientSecret:client_secret,
          stateFile:c.state_file,verifyRecovery:async()=>false,send:body=>{
            if(body.action==='ack')throw Error('interrupted')
            return send(body)
          }}),/interrupted/)
      }finally{await channel.close()}
      assert.equal((await call('doctor')).mode,'pilot')
    }
    await apply('inventory')
    assert.equal((await call('doctor')).mode,mode)
  }
  for(const mode of ['pilot','managed','standalone'])await transition(mode)
  console.log('PASS clean install, recovery check, M06 proof, consent, repeat, mode transitions and rollback')
}
