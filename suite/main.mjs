import {execFileSync} from 'node:child_process'
import {readFileSync} from 'node:fs'
import {join,isAbsolute} from 'node:path'
import {pathToFileURL} from 'node:url'
import {DatabaseSync} from 'node:sqlite'
import {loadProfile,digest,requireThat as need,release} from './profile.mjs'
import {supervise} from './channel.mjs'
import {connect,instance,enroll,libraries} from './runtime.mjs'
import {startWeb} from './web.mjs'
import {gateway} from './gateway.mjs'
import {discover,summary,mcp} from './agent.mjs'

const read=path=>JSON.parse(readFileSync(path))
const secret=path=>readFileSync(path,'utf8').trim()
const matrix=read(new URL('./compatibility.json',import.meta.url))
const run=(bin,...args)=>execFileSync(bin,args,{encoding:'utf8',stdio:['ignore','pipe','pipe'],windowsHide:true,timeout:60000})
function snapshot(c,p){
  need(isAbsolute(c.binary)&&digest(readFileSync(c.binary))===c.binary_sha256,'binary_mismatch')
  need(run(c.binary,'--version').trim()==='shnir '+release,'unsupported_version')
  const db=new DatabaseSync(join(c.data,'shnir.db'),{readOnly:true})
  const {installation_id,local_project}=p.products.shnir
  try{
    need(db.prepare('PRAGMA user_version').get().user_version===5,'unsupported_schema')
    db.prepare('SELECT digest FROM psina_retired LIMIT 0').all()
    db.prepare('SELECT source FROM sessions LIMIT 0').all()
    const project=db.prepare('SELECT generation FROM projects WHERE id=? AND archived=0').get(local_project)
    need(project,'project_unavailable')
    const links=db.prepare('SELECT * FROM psina_links WHERE project=?').all(local_project)
    const [link]=links
    need(!link||links.length===1&&link.actor===c.actor&&link.subject===c.subject&&
      link.installation===installation_id,'binding_mismatch')
    const keys=db.prepare('SELECT * FROM keys WHERE project=? ORDER BY actor').all(local_project)
    const people=keys.filter(k=>['operator','reader'].includes(k.role)&&!k.revoked&&k.expires>Date.now()/1000)
    need(people.some(k=>k.actor===c.actor),'actor_unavailable')
    need(people.length===1,'multiple_actors_unsupported')
    const roles={}
    for(const role of ['reader','operator','ingest','publisher','agent']){
      roles[role]=keys.filter(k=>k.role===role&&!k.revoked&&(!k.expires||k.expires>Date.now()/1000)).length
    }
    return {linked:Boolean(link),mode:link?.mode??'standalone',roles,fingerprint:digest(JSON.stringify([keys,links,project]))}
  }finally{db.close()}
}

function recovery(c){
  const report=JSON.parse(run(c.binary,'--json','--data-dir',c.data,'verify-backup',c.backup))
  need(report.ok&&report.manifest_sha256===c.backup_sha256,'backup_mismatch')
  const admin=digest(secret(join(c.data,'admin.token')))
  const db=new DatabaseSync(join(c.data,'shnir.db'),{readOnly:true})
  try{
    need(db.prepare("SELECT 1 FROM keys WHERE role='admin' AND revoked=0 AND digest=?").get(admin),'recovery_required')
  }finally{db.close()}
  return true
}
export async function execute([action,path,approval]){
  if(action==='capabilities')return matrix
  const c=read(path)
  const {p,s,profile}=loadProfile(c.suite,c.profile,c)
  if(action==='discover')return discover(p,readFileSync(c.ca))
  if(action==='summary')return summary(p,c)
  if(action==='mcp')return mcp(p,c)
  if(action==='joint'&&!c.navigation)throw Error('joint_unavailable')
  // joint is a local preflight. Never load a target host or contact an
  // issuer just to validate the catalog and its bindings.
  const libs=action==='joint'?null:await libraries(c.psina_home)
  if(action==='login'){
    need(c.native_id&&!Object.values(p.products).some(a=>a.client_id===c.native_id))
    await libs.nativeLogin({issuer:p.issuer,clientId:c.native_id,ca:readFileSync(c.ca)})
    return {authenticated:true,authorized:false}
  }
  const state=snapshot(c,p)
  const info={version:release,schema:5,mode:state.mode,linked:state.linked,joint:matrix.joint.available,
    roles:state.roles,exceptions:['emergency_admin','ingest','publisher'],detail:p.products.shnir.capabilities.includes('detail.read')}
  const navigation=['doctor','joint','serve'].includes(action)?gateway(c,s,profile):null
  if(navigation){
    info.navigation=navigation.diagnostics
    if(action==='serve')need(state.linked&&['pilot','managed'].includes(state.mode),'link_required')
    if(action==='joint')info.next=state.linked?'doctor':'prove'
  }
  if(action==='doctor'||action==='joint')return {...info,online_checked:false}
  const operation=action==='plan'?approval:action
  need(['prove','activate','inventory','serve'].includes(operation),'unsupported_operation')
  const ca=readFileSync(c.ca),cert=readFileSync(c.adapter_cert),key=readFileSync(c.adapter_key)
  const send=libs.createTransport({origin:c.adapter_origin,installation:p.products.shnir.installation_id,ca,cert,key})
  const linking=['prove','activate'].includes(operation)
  const request=linking&&!state.linked?read(c.enrollment):null
  if(operation!=='serve'){
    recovery(c)
    const fingerprint=digest(JSON.stringify([operation,state,c,request,digest(ca),digest(cert)]))
    const until=action==='plan'?Date.now()+300000:Number(approval?.split('.')[0])
    const expected=until+'.'+digest(fingerprint+until)
    if(action==='plan')return {...info,operation,approval:expected,until}
    need(Date.now()<until&&until<=Date.now()+300000&&approval===expected,'approval_mismatch')
  }
  need(linking||state.linked,'link_required')
  const ch=supervise(c.binary,c.data,operation==='serve'?c.listen:'127.0.0.1:0')
  let site,close,closeGateway
  try{
    const ins=instance(p,c,ch.call)
    const actual=await ins.inventory()
    need(actual.mode===state.mode&&actual.linked===state.linked,'state_changed')
    if(linking)return await enroll(operation,ins,send,request??{id:'already-linked'},
      state.linked?null:secret(c.operator_file))
    need(isAbsolute(c.state_file))
    site=await connect(ins,p,{...libs,send,ca,clientSecret:secret(c.client_secret),stateFile:c.state_file,
      verifyRecovery:async()=>recovery(c)})
    if(action==='inventory'){
      const {inventory_id}=await site.client.inventory()
      return {inventory_id,next:'confirm_mode_in_psina'}
    }
    site.client.start()
    closeGateway=await navigation?.start()
    close=await startWeb({site,adapter:ins.adapter,origin:p.web_origin,bind:c.bind,navigation,
      cert:readFileSync(c.web_cert),key:readFileSync(c.web_key)})
    const stop=new Promise(resolve=>{
      process.once('SIGINT',resolve)
      process.once('SIGTERM',resolve)
    })
    await Promise.race([ch.stopped.then(()=>{throw Error('offline')}),stop])
    return {stopped:true}
  }finally{
    try{await closeGateway?.()}finally{await close?.()}
    site?.client.close()
    await ch.close()
  }
}

if(import.meta.url===pathToFileURL(process.argv[1]).href){
  const known=['capabilities','discover','summary','mcp','joint','login','doctor','plan','prove','activate','inventory','serve']
  const stage=known.includes(process.argv[2])?process.argv[2]:'unsupported'
  const context={schema_version:1,product:'shnir',stage,mode:null}
  try{
    need(stage!=='unsupported','unsupported_operation')
    const result=await execute(process.argv.slice(2))
    if(result!==undefined)console.log(JSON.stringify({...context,mode:result.mode??null,ok:true,code:'ok',
      retryable:false,next:result.next??null,data:result}))
  }catch(e){
    const codes=['joint_unavailable','invalid_profile','trust_mismatch','binding_mismatch','unsupported_version',
      'unsupported_adapter','unsupported_schema','binary_mismatch','approval_mismatch','state_changed','link_required',
      'multiple_actors_unsupported','actor_unavailable','project_unavailable','backup_mismatch','recovery_required','unsupported_operation']
    const code=codes.includes(e.message)?e.message:'denied_or_offline'
    const next=({joint_unavailable:'wait_for_joint_approval',approval_mismatch:'plan',
      backup_mismatch:'verify_backup',link_required:'prove',denied_or_offline:'check_connectivity_and_grant'})[code]??'verify_configuration'
    console.log(JSON.stringify({...context,ok:false,code,retryable:code==='state_changed',next,error:{code}}))
    process.exitCode=1
  }
}
