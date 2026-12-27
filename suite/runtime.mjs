import {readFileSync} from 'node:fs'
import {join,resolve} from 'node:path'
import {pathToFileURL} from 'node:url'
import {bridge,scopes} from './bridge.mjs'
import {digest,requireThat as need} from './profile.mjs'

// PSina is a separately installed, owner-controlled dependency. Never load code
// from a project profile, callback, user-supplied deep link or a remote URL.
export async function libraries(root) {
  const files=JSON.parse(readFileSync(new URL('./runtime-lock.json',import.meta.url)))
  for(const [path,sha] of Object.entries(files)){
    const bytes=readFileSync(join(root,path),'utf8').replaceAll('\r\n','\n')
    need(digest(bytes)===sha,'unsupported_adapter')
  }
  const load=path=>import(pathToFileURL(resolve(root,path)).href)
  const {createClient}=await load('examples/oidc/client.mjs')
  const {Adapter,createTransport}=await load('examples/adapter/client.mjs')
  const {nativeLogin}=await load('examples/oidc/native.mjs')
  return {createClient,Adapter,createTransport,nativeLogin}
}

export function instance(p,owner,call) {
  const {installation_id:installation,local_project:project,client_id:clientId}=p.products.shnir
  const {actor,subject}=owner
  need(typeof actor==='string'&&/^[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}$/.test(actor)&&
    typeof subject==='string'&&/^[a-zA-Z0-9_-]{1,256}$/.test(subject))
  const ref={installation,project,actor,subject}
  const details=p.products.shnir.capabilities?.includes('detail.read')===true
  const adapter=bridge({installation,project,call,details,projectId:p.project_id,clientId})
  return {adapter,ref,clientId,inventory:()=>call('inventory',ref)}
}

// M06: the human proves the local key, then separately confirms the link in PSina.
// The subject and expected actor are supplied in the private enrollment record.
export async function enroll(action,instance,send,{id,challenge,receipt_id},key){
  const {adapter,ref,inventory}=instance
  need(['prove','activate'].includes(action)&&typeof id==='string'&&id.length>0)
  if((await inventory()).linked){
    await adapter.resume(ref.actor,ref.subject)
    return {changed:false,linked:true}
  }
  need(await adapter.identify(key)===ref.actor,'wrong_actor')
  if(action==='prove'){
    need(typeof challenge==='string'&&challenge.length>0)
    need((await send({action:'prove',id,challenge,local_id:ref.actor,method:'interactive'})).ok,'denied')
    return {changed:true,linked:false,next:'confirm_in_psina'}
  }
  need(typeof receipt_id==='string'&&receipt_id.length>0)
  const granted=await send({action:'activate',id,local_id:ref.actor,receipt_id})
  need(granted.ok&&granted.link_id&&granted.id===id&&granted.local_id===ref.actor&&
    granted.receipt_id===receipt_id,'denied')
  await adapter.link(ref.actor,ref.subject)
  return {changed:true,linked:true}
}

export async function connect(instance,p,options) {
  const {adapter,ref,clientId}=instance
  const {installation,subject,actor:local_id,project:local_project}=ref
  const {Adapter,send,stateFile,verifyRecovery,createClient,ca,clientSecret}=options
  const project=p.project_id,targets=scopes(local_project,adapter.details)
  let mode=await adapter.resume(local_id,subject)
  async function apply() {
    const state=client.state()
    // On restart the durable ACK is replayed before the first full snapshot.
    // Reapply its transition idempotently. Reads still require a fresh sync.
    need(!state.reconcile||state.pendingAck,'reconcile')
    if(state.mode!==mode){
      need(state.inventory_id&&state.pendingAck,'inventory_required')
      await adapter.mode(state.mode,state.pilot)
      mode=state.mode
    }
  }
  const client=new Adapter({installation,file:stateFile,users:[local_id],authorship:[local_id],
    verifyRecovery,exceptions:options.exceptions??[],
    accepts:r=>r.local_project===local_project&&targets.some(t=>t.object_type===r.object_type&&
      t.object_id===r.object_id&&t.operation===r.operation),
    authorize:r=>r.principal_id===subject&&r.local_id===local_id&&r.project_id===project,
    async post(body){
      if(body.action==='ack')await apply()
      return send(body)
    }
  })
  // No offline cache, including on summary reads. A stale sync never counts as a grant.
  async function check(access_token,target){
    const state=client.state()
    if(state.pendingAck||state.reconcile||mode==='standalone'||state.mode!==mode)return false
    const {sequence,generation}=state
    const r=await send({action:'check',access_token,principal_id:subject,project_id:project,
      local_id,...target,sequence,generation})
    const after=client.state()
    if(target.operation==='detail.read'&&(r.read!==false||r.ttl_ms!==0))return false
    return r.allowed===true&&r.sequence===sequence&&r.generation===generation&&
      after.sequence===sequence&&after.generation===generation&&!after.pendingAck&&!after.reconcile
  }
  try{
    await client.sync()
    await client.sync()
    await apply()
    const rp=await createClient({issuer:p.issuer,clientId,clientSecret,ca,redirectUri:p.web_origin+'/callback'})
    return {issuer:p.issuer,installation,subject,project,local_id,local_project,clientId,client,send,check,rp}
  } catch(e){client.close();throw e}
}
